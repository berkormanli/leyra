import { and, eq } from "drizzle-orm";
import { memberships, users, workspaces } from "@leyra/db/src/schema";
import type { Role } from "@leyra/shared";
import { db, sql } from "../../db";
import { config } from "../../config";
import { workspacesService } from "../workspaces/workspaces";
import { normalizeEmail } from "./service";
import type { Assertion } from "./hubsso";

/** Advisory lock key ("leyr"): serialises Hub provisioning so two first sign-ins create one workspace. */
const LOCK_KEY = 0x6c657972;
const DEFAULT_WORKSPACE = "Pulsar";

export interface HubProvisioned {
  user: { id: string; email: string; name: string | null };
  workspaceId: string | null;
  role: Role | null;
  createdWorkspace: boolean;
}

const withLock = async <T>(fn: () => Promise<T>): Promise<T> => {
  const conn = await sql.reserve();
  try {
    await conn`select pg_advisory_lock(${LOCK_KEY})`;
    try {
      return await fn();
    } finally {
      await conn`select pg_advisory_unlock(${LOCK_KEY})`;
    }
  } finally {
    conn.release();
  }
};

/**
 * Finds or creates the person the Hub vouches for and their workspace membership.
 *
 * - The user is matched by (lowercased) email; a new user gets no password (sign-in only through
 *   the Hub or a magic link), like invited accounts.
 * - Workspace: LEYRA_HUB_WORKSPACE_SLUG (created with that slug when missing), else the only
 *   workspace, else, when there is none yet, a new "Pulsar" workspace. With several workspaces and
 *   no slug configured nobody is added anywhere; members invite them as usual.
 * - Whoever creates the workspace is its owner. Existing members keep their role; new members are
 *   admins when the Hub says so (Hub admin group), editors otherwise.
 * - Leyra has no suspended or disabled accounts, so there is no "membership suspended" refusal.
 */
export const provisionHubUser = (a: Assertion): Promise<HubProvisioned> =>
  withLock(async () => {
    const email = normalizeEmail(a.email);
    let [user] = await db.select().from(users).where(eq(users.email, email)).limit(1);
    if (!user) {
      [user] = await db
        .insert(users)
        .values({ email, name: a.name.trim().slice(0, 120) || email.split("@")[0] })
        .returning();
    }
    const publicUser = { id: user.id, email: user.email, name: user.name };

    let workspaceId: string | null = null;
    const slug = config.hub.workspaceSlug.trim().toLowerCase();
    if (slug) {
      workspaceId = (await workspacesService.getBySlug(slug))?.id ?? null;
      if (!workspaceId) {
        const created = await workspacesService.create(DEFAULT_WORKSPACE, user.id, slug);
        return { user: publicUser, workspaceId: created.id, role: "owner", createdWorkspace: true };
      }
    } else {
      const all = await db.select({ id: workspaces.id }).from(workspaces).limit(2);
      if (all.length === 0) {
        const created = await workspacesService.create(DEFAULT_WORKSPACE, user.id);
        return { user: publicUser, workspaceId: created.id, role: "owner", createdWorkspace: true };
      }
      if (all.length === 1) workspaceId = all[0].id;
    }
    if (!workspaceId) return { user: publicUser, workspaceId: null, role: null, createdWorkspace: false };

    const [existing] = await db
      .select({ role: memberships.role })
      .from(memberships)
      .where(and(eq(memberships.workspaceId, workspaceId), eq(memberships.userId, user.id)))
      .limit(1);
    if (existing) return { user: publicUser, workspaceId, role: existing.role as Role, createdWorkspace: false };
    const role: Role = a.role === "admin" ? "admin" : "editor";
    await db.insert(memberships).values({ workspaceId, userId: user.id, role }).onConflictDoNothing();
    return { user: publicUser, workspaceId, role, createdWorkspace: false };
  });
