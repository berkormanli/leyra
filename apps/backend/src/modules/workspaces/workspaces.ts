import { and, eq, sql as dsql } from "drizzle-orm";
import { memberships, workspaces } from "@leyra/db/src/schema";
import { createBlock } from "@leyra/shared";
import { db } from "../../db";
import { conflict, badRequest, notFound, slugify } from "../../http";
import { pagesService } from "./pages";

const SLUG_RE = /^[a-z0-9](?:[a-z0-9-]{0,46}[a-z0-9])?$/;

export class WorkspacesService {
  /**
   * Workspace provisioning (TECHNICAL_SOURCE_OF_TRUTH.md §3): creates the workspace, the owner
   * membership and a default "Getting started" page. An explicit slug that is taken returns 409.
   */
  async create(name: string, ownerId: string, requestedSlug?: string) {
    const trimmed = name.trim();
    if (!trimmed || trimmed.length > 80) throw badRequest("name must be 1-80 characters");
    let slug: string;
    if (requestedSlug) {
      slug = requestedSlug.toLowerCase();
      if (!SLUG_RE.test(slug)) throw badRequest("slug may contain lowercase letters, digits and dashes");
      if (await this.getBySlug(slug)) throw conflict("slug already taken");
    } else {
      slug = await this.uniqueSlug(slugify(trimmed));
    }
    const workspace = await db.transaction(async (tx) => {
      const [created] = await tx.insert(workspaces).values({ name: trimmed, slug }).onConflictDoNothing({ target: workspaces.slug }).returning();
      if (!created) throw conflict("slug already taken");
      await tx.insert(memberships).values({ workspaceId: created.id, userId: ownerId, role: "owner" });
      return created;
    });
    const page = await pagesService.create({
      workspaceId: workspace.id,
      title: "Getting started",
      icon: "👋",
      userId: ownerId,
      blocks: [
        createBlock("heading", { text: `Welcome to ${trimmed}`, level: 1 }),
        createBlock("paragraph", { text: "Type / for commands, or start writing." }),
        createBlock("todo", { text: "Create your first page", done: false }),
        createBlock("todo", { text: "Invite a teammate", done: false })
      ]
    });
    return { ...workspace, role: "owner" as const, defaultPageId: page.id };
  }

  private async uniqueSlug(base: string) {
    for (let i = 0; i < 20; i++) {
      const candidate = i === 0 ? base : `${base.slice(0, 40)}-${Math.random().toString(36).slice(2, 7)}`;
      if (!(await this.getBySlug(candidate))) return candidate;
    }
    return `${base.slice(0, 30)}-${crypto.randomUUID().slice(0, 8)}`;
  }

  async getBySlug(slug: string) {
    const rows = await db.select().from(workspaces).where(eq(workspaces.slug, slug)).limit(1);
    return rows[0] ?? null;
  }

  async get(id: string) {
    const rows = await db.select().from(workspaces).where(eq(workspaces.id, id)).limit(1);
    return rows[0] ?? null;
  }

  async listForUser(userId: string) {
    return db
      .select({
        id: workspaces.id,
        name: workspaces.name,
        slug: workspaces.slug,
        createdAt: workspaces.createdAt,
        role: memberships.role,
        memberCount: dsql<number>`(select count(*)::int from memberships m where m.workspace_id = ${workspaces.id})`
      })
      .from(memberships)
      .innerJoin(workspaces, eq(workspaces.id, memberships.workspaceId))
      .where(eq(memberships.userId, userId))
      .orderBy(workspaces.createdAt);
  }

  async update(id: string, patch: { name?: string }) {
    if (patch.name !== undefined && (!patch.name.trim() || patch.name.length > 80)) throw badRequest("name must be 1-80 characters");
    const [updated] = await db
      .update(workspaces)
      .set({ ...(patch.name ? { name: patch.name.trim() } : {}) })
      .where(eq(workspaces.id, id))
      .returning();
    if (!updated) throw notFound("workspace");
    return updated;
  }

  async remove(id: string) {
    const [deleted] = await db.delete(workspaces).where(and(eq(workspaces.id, id))).returning();
    return deleted ?? null;
  }
}

export const workspacesService = new WorkspacesService();
