import * as Y from "yjs";
import { and, desc, eq } from "drizzle-orm";
import { blocks as blocksTable, versions } from "@leyra/db/src/schema";
import type { DocSnapshot } from "@leyra/db/src/schema";
import {
  buildAppendUpdate,
  buildReplaceUpdate,
  fromBase64,
  plaintextFromBlocks,
  readBlocks,
  toBase64,
  type BlockNode
} from "@leyra/shared";
import { db, sql } from "../../db";
import { config } from "../../config";
import { events, notifyRoom } from "../events";
import { logger } from "../../logger";

export type PersistedKind = "page" | "db";

const TABLES = {
  page: { updates: "page_updates", fk: "page_id", parent: "pages", resource: "page" },
  db: { updates: "database_updates", fk: "db_id", parent: "databases", resource: "database" }
} as const;

export interface LoadedDoc {
  state: Uint8Array;
  /** Highest delta seq folded into `state`. */
  seq: number;
  snapshotSeq: number;
}

const UNIQUE_VIOLATION = "23505";
const MAX_SEQ_RETRIES = 8;

/**
 * Delta store + snapshots for Yjs documents (TECHNICAL_SOURCE_OF_TRUTH.md §5).
 * Binary updates go to `page_updates`/`database_updates` keyed by (doc id, seq); snapshots fold them
 * into `pages.snapshot`/`databases.snapshot`. Recovery = snapshot + deltas with seq > snapshot.seq.
 */
export class DocStore {
  async load(kind: PersistedKind, id: string): Promise<LoadedDoc> {
    const t = TABLES[kind];
    const [parent] = await sql`select snapshot from ${sql(t.parent)} where id = ${id}`;
    const snapshot = (parent?.snapshot ?? null) as DocSnapshot | null;
    const snapshotSeq = Number(snapshot?.seq ?? 0);
    const doc = new Y.Doc();
    if (snapshot?.state) Y.applyUpdate(doc, fromBase64(snapshot.state));
    const rows = await sql`select seq, update from ${sql(t.updates)} where ${sql(t.fk)} = ${id} and seq > ${snapshotSeq} order by seq asc`;
    let seq = snapshotSeq;
    for (const row of rows) {
      Y.applyUpdate(doc, new Uint8Array(row.update as Buffer));
      seq = Math.max(seq, Number(row.seq));
    }
    const state = Y.encodeStateAsUpdate(doc);
    doc.destroy();
    return { state, seq, snapshotSeq };
  }

  async loadDoc(kind: PersistedKind, id: string): Promise<{ doc: Y.Doc; seq: number }> {
    const loaded = await this.load(kind, id);
    const doc = new Y.Doc();
    Y.applyUpdate(doc, loaded.state);
    return { doc, seq: loaded.seq };
  }

  /** Appends a delta and returns its sequence number. Safe against concurrent writers. */
  async append(kind: PersistedKind, id: string, update: Uint8Array, clientId: string): Promise<number> {
    const t = TABLES[kind];
    const payload = Buffer.from(update);
    for (let attempt = 0; attempt < MAX_SEQ_RETRIES; attempt++) {
      try {
        const [row] = await sql`
          insert into ${sql(t.updates)} (${sql(t.fk)}, client_id, seq, update)
          values (
            ${id},
            ${clientId},
            greatest(
              coalesce((select max(seq) from ${sql(t.updates)} where ${sql(t.fk)} = ${id}), 0),
              coalesce((select (snapshot->>'seq')::bigint from ${sql(t.parent)} where id = ${id}), 0)
            ) + 1,
            ${payload}
          )
          returning seq`;
        return Number(row.seq);
      } catch (err) {
        if ((err as { code?: string }).code === UNIQUE_VIOLATION) continue;
        throw err;
      }
    }
    throw new Error("could not allocate delta sequence");
  }

  /** All deltas after `seq`, in order (used to close gaps before snapshotting). */
  async updatesAfter(kind: PersistedKind, id: string, seq: number): Promise<Array<{ seq: number; update: Uint8Array }>> {
    const t = TABLES[kind];
    const rows = await sql`select seq, update from ${sql(t.updates)} where ${sql(t.fk)} = ${id} and seq > ${seq} order by seq asc`;
    return rows.map((r) => ({ seq: Number(r.seq), update: new Uint8Array(r.update as Buffer) }));
  }

  async getUpdate(kind: PersistedKind, id: string, seq: number): Promise<Uint8Array | null> {
    const t = TABLES[kind];
    const [row] = await sql`select update from ${sql(t.updates)} where ${sql(t.fk)} = ${id} and seq = ${seq}`;
    return row ? new Uint8Array(row.update as Buffer) : null;
  }

  /**
   * Folds the document into a snapshot, refreshes the block projection and plaintext (search),
   * records a version at most every `versionIntervalMs`, and compacts deltas past the retention window.
   */
  async commitSnapshot(kind: PersistedKind, id: string, doc: Y.Doc, seq: number, actorId?: string | null) {
    const t = TABLES[kind];
    const blockList = kind === "page" ? readBlocks(doc) : [];
    const snapshot: DocSnapshot = {
      state: toBase64(Y.encodeStateAsUpdate(doc)),
      seq,
      plaintext: kind === "page" ? plaintextFromBlocks(blockList) : undefined,
      updatedAt: new Date().toISOString()
    };
    const updated = await sql`
      update ${sql(t.parent)} set snapshot = ${JSON.stringify(snapshot)}::jsonb, updated_at = now()
      where id = ${id} and coalesce((snapshot->>'seq')::bigint, 0) <= ${seq}
      returning id`;
    if (updated.length === 0) return false;

    if (kind === "page") {
      await this.materializeBlocks(id, blockList);
      events.emit("page.changed", { pageId: id });
    } else {
      events.emit("database.changed", { dbId: id });
    }
    await this.maybeRecordVersion(t.resource, id, snapshot, actorId);
    await sql`
      delete from ${sql(t.updates)}
      where ${sql(t.fk)} = ${id} and seq <= ${seq}
        and created_at < now() - make_interval(days => ${config.sync.deltaRetentionDays})`;
    return true;
  }

  private async materializeBlocks(pageId: string, list: BlockNode[]) {
    await db.transaction(async (tx) => {
      await tx.delete(blocksTable).where(eq(blocksTable.pageId, pageId));
      if (list.length === 0) return;
      await tx.insert(blocksTable).values(
        list.map((b, index) => ({
          pageId,
          type: b.type,
          props: { ...b.props, blockId: b.id },
          position: String(index).padStart(6, "0")
        }))
      );
    });
  }

  private async maybeRecordVersion(resourceType: string, resourceId: string, snapshot: DocSnapshot, actorId?: string | null, force = false) {
    if (!force) {
      const [last] = await db
        .select({ createdAt: versions.createdAt })
        .from(versions)
        .where(and(eq(versions.resourceType, resourceType), eq(versions.resourceId, resourceId)))
        .orderBy(desc(versions.createdAt))
        .limit(1);
      if (last && Date.now() - last.createdAt.getTime() < config.sync.versionIntervalMs) return null;
    }
    const [row] = await db
      .insert(versions)
      .values({
        resourceType,
        resourceId,
        revision: String(snapshot.seq),
        data: { state: snapshot.state, plaintext: snapshot.plaintext ?? "" },
        createdBy: actorId ?? null
      })
      .returning();
    return row;
  }

  /** Explicit save point (POST /pages/:id/versions). */
  async createVersion(pageId: string, actorId: string, label?: string) {
    const loaded = await this.load("page", pageId);
    const doc = new Y.Doc();
    Y.applyUpdate(doc, loaded.state);
    const blocks = readBlocks(doc);
    doc.destroy();
    const [row] = await db
      .insert(versions)
      .values({
        resourceType: "page",
        resourceId: pageId,
        revision: label?.slice(0, 120) || String(loaded.seq),
        data: { state: toBase64(loaded.state), plaintext: plaintextFromBlocks(blocks) },
        createdBy: actorId
      })
      .returning();
    return row;
  }

  async readPageBlocks(pageId: string): Promise<BlockNode[]> {
    const { doc } = await this.loadDoc("page", pageId);
    const list = readBlocks(doc);
    doc.destroy();
    return list;
  }

  /**
   * Applies a server-originated change (REST block writes, template seeding, version restore):
   * the update is computed against the persisted state, stored as a delta, and announced so the
   * sync server merges and rebroadcasts it to live clients.
   */
  async applyPageBlocks(pageId: string, list: BlockNode[], mode: "append" | "replace", actorId: string) {
    const loaded = await this.load("page", pageId);
    const update = mode === "append" ? buildAppendUpdate(loaded.state, list) : buildReplaceUpdate(loaded.state, list);
    const seq = await this.append("page", pageId, update, `server:${actorId}`);
    await notifyRoom({ room: `page:${pageId}`, seq, origin: "api" });
    // Keep snapshot/search fresh even when no sync room is open. Reload so the snapshot includes
    // any delta another writer persisted between our load and append.
    const fresh = await this.loadDoc("page", pageId);
    await this.commitSnapshot("page", pageId, fresh.doc, fresh.seq, actorId).catch((err) =>
      logger.warn("snapshot after REST write failed", { pageId, error: String(err) })
    );
    const result = readBlocks(fresh.doc);
    fresh.doc.destroy();
    return { seq, blocks: result };
  }

  /** Initial content for a brand-new page (no deltas yet). */
  async seedPage(pageId: string, list: BlockNode[]) {
    const doc = new Y.Doc();
    const update = buildAppendUpdate(null, list);
    Y.applyUpdate(doc, update);
    await this.commitSnapshot("page", pageId, doc, 0);
    doc.destroy();
  }

  async restoreVersion(pageId: string, state: string, actorId: string) {
    const doc = new Y.Doc();
    Y.applyUpdate(doc, fromBase64(state));
    const list = readBlocks(doc);
    doc.destroy();
    return this.applyPageBlocks(pageId, list, "replace", actorId);
  }

  /** Periodic compaction for documents that were never re-snapshotted. */
  async compactAll() {
    for (const kind of ["page", "db"] as const) {
      const t = TABLES[kind];
      await sql`
        delete from ${sql(t.updates)} u using ${sql(t.parent)} p
        where u.${sql(t.fk)} = p.id
          and u.seq <= coalesce((p.snapshot->>'seq')::bigint, 0)
          and u.created_at < now() - make_interval(days => ${config.sync.deltaRetentionDays})`;
    }
  }
}

export const docStore = new DocStore();
