import { and, asc, desc, eq, isNotNull, isNull, sql as dsql } from "drizzle-orm";
import { pages, versions } from "@leyra/db/src/schema";
import { createBlock, normalizeBlock, workspaceDocId, pageDocId, type BlockNode, type BlockInput } from "@leyra/shared";
import { db, sql } from "../../db";
import { badRequest, conflict, notFound } from "../../http";
import { docStore } from "../docs/store";
import { events, notifyRoom } from "../events";

export interface CreatePageInput {
  workspaceId: string;
  title?: string;
  icon?: string | null;
  parentId?: string | null;
  userId?: string;
  blocks?: BlockNode[];
}

export interface UpdatePageInput {
  title?: string;
  icon?: string | null;
  parentId?: string | null;
  position?: string;
  /** Optimistic concurrency: when provided it must match the stored version. */
  version?: number;
}

const MAX_BLOCKS = 2000;

export const normalizeBlocks = (input: unknown): BlockNode[] => {
  if (!Array.isArray(input)) throw badRequest("blocks must be an array");
  if (input.length > MAX_BLOCKS) throw badRequest(`at most ${MAX_BLOCKS} blocks`);
  return input.map((b) => normalizeBlock((b ?? {}) as BlockInput));
};

const summaryColumns = {
  id: pages.id,
  workspaceId: pages.workspaceId,
  parentId: pages.parentId,
  title: pages.title,
  icon: pages.icon,
  position: pages.position,
  version: pages.version,
  archivedAt: pages.archivedAt,
  updatedAt: pages.updatedAt,
  createdAt: pages.createdAt,
  createdBy: pages.createdBy
};

export class PagesService {
  async get(id: string) {
    const [row] = await db.select(summaryColumns).from(pages).where(eq(pages.id, id)).limit(1);
    return row ?? null;
  }

  async list(workspaceId: string, opts: { archived?: boolean } = {}) {
    return db
      .select(summaryColumns)
      .from(pages)
      .where(and(eq(pages.workspaceId, workspaceId), opts.archived ? isNotNull(pages.archivedAt) : isNull(pages.archivedAt)))
      .orderBy(asc(pages.position), asc(pages.createdAt));
  }

  async create(input: CreatePageInput) {
    if (input.title !== undefined && input.title.length > 200) throw badRequest("title too long");
    if (input.parentId) {
      const parent = await this.get(input.parentId);
      if (!parent || parent.workspaceId !== input.workspaceId) throw badRequest("parent page must be in the same workspace");
    }
    const [{ next }] = await db
      .select({ next: dsql<number>`coalesce(max(${pages.position}::numeric), 0) + 1` })
      .from(pages)
      .where(and(eq(pages.workspaceId, input.workspaceId), input.parentId ? eq(pages.parentId, input.parentId) : isNull(pages.parentId)));
    const [inserted] = await db
      .insert(pages)
      .values({
        workspaceId: input.workspaceId,
        parentId: input.parentId ?? null,
        title: input.title?.trim() || "Untitled",
        icon: input.icon ?? null,
        position: String(next ?? 1),
        createdBy: input.userId
      })
      .returning(summaryColumns);
    await docStore.seedPage(inserted.id, input.blocks?.length ? input.blocks : [createBlock("paragraph")]);
    events.emit("page.changed", { pageId: inserted.id });
    await notifyRoom({ room: workspaceDocId(input.workspaceId), event: "changed", reason: "page.created", entityId: inserted.id });
    return inserted;
  }

  async update(page: { id: string; workspaceId: string; version: number }, patch: UpdatePageInput) {
    if (patch.version !== undefined && patch.version !== page.version) {
      throw conflict("page was modified by someone else", { currentVersion: page.version });
    }
    const set: Partial<typeof pages.$inferInsert> = {};
    if (patch.title !== undefined) {
      if (patch.title.length > 200) throw badRequest("title too long");
      set.title = patch.title.trim() || "Untitled";
    }
    if (patch.icon !== undefined) set.icon = patch.icon ? patch.icon.slice(0, 16) : null;
    if (patch.position !== undefined) set.position = patch.position;
    if (patch.parentId !== undefined) {
      if (patch.parentId === page.id) throw badRequest("a page cannot be its own parent");
      if (patch.parentId) {
        const parent = await this.get(patch.parentId);
        if (!parent || parent.workspaceId !== page.workspaceId) throw badRequest("parent page must be in the same workspace");
        if (await this.isDescendant(patch.parentId, page.id)) throw badRequest("cannot move a page under its own descendant");
      }
      set.parentId = patch.parentId;
    }
    if (Object.keys(set).length === 0) return this.get(page.id);
    const [updated] = await db
      .update(pages)
      .set({ ...set, version: dsql`${pages.version} + 1`, updatedAt: new Date() })
      .where(patch.version !== undefined ? and(eq(pages.id, page.id), eq(pages.version, patch.version)) : eq(pages.id, page.id))
      .returning(summaryColumns);
    if (!updated) throw conflict("page was modified by someone else");
    events.emit("page.changed", { pageId: page.id });
    await notifyRoom({ room: pageDocId(page.id), event: "changed", reason: "meta" });
    await notifyRoom({ room: workspaceDocId(page.workspaceId), event: "changed", reason: "page.updated", entityId: page.id });
    return updated;
  }

  private async isDescendant(candidateId: string, ancestorId: string) {
    const rows = await sql`
      with recursive chain as (
        select id, parent_id, 1 as depth from pages where id = ${candidateId}
        union all
        select p.id, p.parent_id, c.depth + 1 from pages p join chain c on p.id = c.parent_id where c.depth < 64
      )
      select 1 from chain where id = ${ancestorId} limit 1`;
    return rows.length > 0;
  }

  private async subtreeIds(pageId: string): Promise<string[]> {
    const rows = await sql`
      with recursive tree as (
        select id, 1 as depth from pages where id = ${pageId}
        union all
        select p.id, t.depth + 1 from pages p join tree t on p.parent_id = t.id where t.depth < 64
      )
      select id from tree`;
    return rows.map((r) => String(r.id));
  }

  /** Moves a page and its descendants to the trash. */
  async archive(page: { id: string; workspaceId: string }) {
    const ids = await this.subtreeIds(page.id);
    await sql`update pages set archived_at = now(), version = version + 1 where id in ${sql(ids)} and archived_at is null`;
    for (const id of ids) events.emit("page.deleted", { pageId: id });
    await notifyRoom({ room: workspaceDocId(page.workspaceId), event: "changed", reason: "page.archived", entityId: page.id });
    return { archived: ids.length };
  }

  async restore(page: { id: string; workspaceId: string; parentId: string | null }) {
    const ids = await this.subtreeIds(page.id);
    await sql`update pages set archived_at = null, version = version + 1 where id in ${sql(ids)}`;
    // A restored page whose parent is still in the trash is moved to the top level.
    if (page.parentId) {
      const [parent] = await db.select({ archivedAt: pages.archivedAt }).from(pages).where(eq(pages.id, page.parentId));
      if (!parent || parent.archivedAt) await db.update(pages).set({ parentId: null }).where(eq(pages.id, page.id));
    }
    for (const id of ids) events.emit("page.changed", { pageId: id });
    await notifyRoom({ room: workspaceDocId(page.workspaceId), event: "changed", reason: "page.restored", entityId: page.id });
    return { restored: ids.length };
  }

  async destroy(page: { id: string; workspaceId: string }) {
    const ids = await this.subtreeIds(page.id);
    await db.delete(pages).where(eq(pages.id, page.id));
    await sql`delete from versions where resource_type = 'page' and resource_id in ${sql(ids)}`;
    for (const id of ids) events.emit("page.deleted", { pageId: id });
    await notifyRoom({ room: workspaceDocId(page.workspaceId), event: "changed", reason: "page.deleted", entityId: page.id });
    return { deleted: ids.length };
  }

  async listVersions(pageId: string) {
    return db
      .select({ id: versions.id, revision: versions.revision, createdAt: versions.createdAt, createdBy: versions.createdBy })
      .from(versions)
      .where(and(eq(versions.resourceType, "page"), eq(versions.resourceId, pageId)))
      .orderBy(desc(versions.createdAt))
      .limit(100);
  }

  async getVersion(pageId: string, versionId: string) {
    const [row] = await db
      .select()
      .from(versions)
      .where(and(eq(versions.id, versionId), eq(versions.resourceType, "page"), eq(versions.resourceId, pageId)))
      .limit(1);
    if (!row) throw notFound("version");
    return row;
  }
}

export const pagesService = new PagesService();
