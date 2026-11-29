import { and, eq, inArray, isNull, or } from "drizzle-orm";
import { databases, memberships, pages, permissions, users } from "@leyra/db/src/schema";
import { hasRole, isRole, maxRole, type Role } from "@leyra/shared";
import { db } from "../../db";
import { forbidden, notFound } from "../../http";

export type { Role };

const MAX_PAGE_DEPTH = 32;

/**
 * Workspace RBAC with resource-level grants (TECHNICAL_SOURCE_OF_TRUTH.md §3 Permissions model).
 * Effective role on a page = max(workspace membership role, grants on the page or any ancestor).
 * Callers with no access at all get 404 (existence is not leaked); insufficient roles get 403.
 */
export class PermissionsService {
  async workspaceRole(workspaceId: string, userId: string): Promise<Role | null> {
    const [row] = await db
      .select({ role: memberships.role })
      .from(memberships)
      .where(and(eq(memberships.workspaceId, workspaceId), eq(memberships.userId, userId)))
      .limit(1);
    return row && isRole(row.role) ? row.role : null;
  }

  async requireWorkspaceRole(workspaceId: string, userId: string, min: Role = "viewer"): Promise<Role> {
    const role = await this.workspaceRole(workspaceId, userId);
    if (!role) throw notFound("workspace");
    if (!hasRole(role, min)) throw forbidden(`requires ${min} role`);
    return role;
  }

  private async grantsFor(userId: string, resourceType: "page" | "database", ids: string[]): Promise<Role | null> {
    if (ids.length === 0) return null;
    const rows = await db
      .select({ role: permissions.role })
      .from(permissions)
      .where(and(eq(permissions.userId, userId), eq(permissions.resourceType, resourceType), inArray(permissions.resourceId, ids)));
    return rows.reduce<Role | null>((acc, row) => (isRole(row.role) ? maxRole(acc, row.role) : acc), null);
  }

  async pageRole(page: { id: string; workspaceId: string; parentId: string | null }, userId: string): Promise<Role | null> {
    const membership = await this.workspaceRole(page.workspaceId, userId);
    if (membership === "owner") return membership;
    const chain = [page.id];
    let parentId = page.parentId;
    while (parentId && chain.length < MAX_PAGE_DEPTH) {
      chain.push(parentId);
      const [parent] = await db.select({ parentId: pages.parentId }).from(pages).where(eq(pages.id, parentId)).limit(1);
      parentId = parent?.parentId ?? null;
    }
    return maxRole(membership, await this.grantsFor(userId, "page", chain));
  }

  async requirePage(pageId: string, userId: string, min: Role = "viewer") {
    const [page] = await db.select().from(pages).where(eq(pages.id, pageId)).limit(1);
    if (!page) throw notFound("page");
    const role = await this.pageRole(page, userId);
    if (!role) throw notFound("page");
    if (!hasRole(role, min)) throw forbidden(`requires ${min} role`);
    return { page, role };
  }

  async databaseRole(database: { id: string; workspaceId: string }, userId: string): Promise<Role | null> {
    const membership = await this.workspaceRole(database.workspaceId, userId);
    return maxRole(membership, await this.grantsFor(userId, "database", [database.id]));
  }

  async requireDatabase(dbId: string, userId: string, min: Role = "viewer") {
    const [database] = await db.select().from(databases).where(eq(databases.id, dbId)).limit(1);
    if (!database) throw notFound("database");
    const role = await this.databaseRole(database, userId);
    if (!role) throw notFound("database");
    if (!hasRole(role, min)) throw forbidden(`requires ${min} role`);
    return { database, role };
  }

  /** Workspaces the user belongs to (search/permission filtering). */
  async workspaceIds(userId: string): Promise<string[]> {
    const rows = await db.select({ id: memberships.workspaceId }).from(memberships).where(eq(memberships.userId, userId));
    return rows.map((r) => r.id);
  }

  /** Resources shared directly with the user (guests outside the workspace). */
  async grantedResourceIds(userId: string) {
    const rows = await db
      .select({ type: permissions.resourceType, id: permissions.resourceId })
      .from(permissions)
      .where(and(eq(permissions.userId, userId), or(eq(permissions.resourceType, "page"), eq(permissions.resourceType, "database"))));
    return {
      pageIds: rows.filter((r) => r.type === "page" && r.id).map((r) => r.id as string),
      dbIds: rows.filter((r) => r.type === "database" && r.id).map((r) => r.id as string)
    };
  }

  async listGrants(resourceType: "page" | "database", resourceId: string) {
    return db
      .select({
        id: permissions.id,
        userId: permissions.userId,
        role: permissions.role,
        email: users.email,
        name: users.name,
        createdAt: permissions.createdAt
      })
      .from(permissions)
      .innerJoin(users, eq(users.id, permissions.userId))
      .where(and(eq(permissions.resourceType, resourceType), eq(permissions.resourceId, resourceId)));
  }

  async grant(workspaceId: string, resourceType: "page" | "database", resourceId: string, userId: string, role: Role) {
    const [row] = await db
      .insert(permissions)
      .values({ workspaceId, resourceType, resourceId, userId, role })
      .onConflictDoUpdate({ target: [permissions.userId, permissions.resourceType, permissions.resourceId], set: { role } })
      .returning();
    return row;
  }

  async revoke(resourceType: "page" | "database", resourceId: string, userId: string) {
    const [row] = await db
      .delete(permissions)
      .where(and(eq(permissions.resourceType, resourceType), eq(permissions.resourceId, resourceId), eq(permissions.userId, userId)))
      .returning();
    return row ?? null;
  }
}

export const permissionsService = new PermissionsService();
export const notArchived = isNull(pages.archivedAt);
