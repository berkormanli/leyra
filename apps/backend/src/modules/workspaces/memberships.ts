import { and, count, eq } from "drizzle-orm";
import { memberships, users } from "@leyra/db/src/schema";
import { hasRole, isRole, type Role } from "@leyra/shared";
import { db } from "../../db";
import { badRequest, conflict, forbidden, notFound } from "../../http";
import { normalizeEmail } from "../auth/service";

export type { Role };

export class MembershipsService {
  async list(workspaceId: string) {
    return db
      .select({
        id: memberships.id,
        role: memberships.role,
        userId: memberships.userId,
        email: users.email,
        name: users.name,
        createdAt: memberships.createdAt
      })
      .from(memberships)
      .innerJoin(users, eq(users.id, memberships.userId))
      .where(eq(memberships.workspaceId, workspaceId))
      .orderBy(memberships.createdAt);
  }

  async get(workspaceId: string, userId: string) {
    const [row] = await db
      .select()
      .from(memberships)
      .where(and(eq(memberships.workspaceId, workspaceId), eq(memberships.userId, userId)))
      .limit(1);
    return row ?? null;
  }

  /** Resolves an invitee by id or email; unknown emails get a passwordless account (magic-link sign-in). */
  async resolveUser(input: { userId?: string; email?: string }) {
    if (input.userId) {
      const [user] = await db.select().from(users).where(eq(users.id, input.userId)).limit(1);
      if (!user) throw notFound("user");
      return user;
    }
    if (!input.email) throw badRequest("userId or email required");
    const email = normalizeEmail(input.email);
    const [existing] = await db.select().from(users).where(eq(users.email, email)).limit(1);
    if (existing) return existing;
    const [created] = await db.insert(users).values({ email, name: email.split("@")[0] }).returning();
    return created;
  }

  private assertCanAssign(actorRole: Role, role: Role) {
    if (role === "owner" && actorRole !== "owner") throw forbidden("only owners can grant the owner role");
  }

  private async ownerCount(workspaceId: string) {
    const [row] = await db
      .select({ n: count() })
      .from(memberships)
      .where(and(eq(memberships.workspaceId, workspaceId), eq(memberships.role, "owner")));
    return Number(row?.n ?? 0);
  }

  async invite(workspaceId: string, actorRole: Role, input: { userId?: string; email?: string; role?: string }) {
    const role: Role = input.role === undefined ? "editor" : isRole(input.role) ? input.role : (() => { throw badRequest("invalid role"); })();
    this.assertCanAssign(actorRole, role);
    const user = await this.resolveUser(input);
    const existing = await this.get(workspaceId, user.id);
    if (existing) throw conflict("user is already a member");
    const [inserted] = await db.insert(memberships).values({ workspaceId, userId: user.id, role }).returning();
    return { ...inserted, email: user.email, name: user.name };
  }

  async changeRole(workspaceId: string, actorRole: Role, userId: string, role: string) {
    if (!isRole(role)) throw badRequest("invalid role");
    const target = await this.get(workspaceId, userId);
    if (!target) throw notFound("member");
    if (target.role === "owner" && actorRole !== "owner") throw forbidden("only owners can change an owner's role");
    this.assertCanAssign(actorRole, role);
    if (target.role === "owner" && role !== "owner" && (await this.ownerCount(workspaceId)) <= 1) {
      throw conflict("a workspace needs at least one owner");
    }
    const [updated] = await db
      .update(memberships)
      .set({ role })
      .where(and(eq(memberships.workspaceId, workspaceId), eq(memberships.userId, userId)))
      .returning();
    return updated;
  }

  /** Admins remove others; anyone can leave. The last owner cannot leave. */
  async remove(workspaceId: string, actor: { userId: string; role: Role }, userId: string) {
    const target = await this.get(workspaceId, userId);
    if (!target) throw notFound("member");
    const self = actor.userId === userId;
    if (!self && !hasRole(actor.role, "admin")) throw forbidden("requires admin role");
    if (!self && target.role === "owner" && actor.role !== "owner") throw forbidden("only owners can remove owners");
    if (target.role === "owner" && (await this.ownerCount(workspaceId)) <= 1) throw conflict("a workspace needs at least one owner");
    const [deleted] = await db
      .delete(memberships)
      .where(and(eq(memberships.workspaceId, workspaceId), eq(memberships.userId, userId)))
      .returning();
    return deleted;
  }
}

export const membershipsService = new MembershipsService();
