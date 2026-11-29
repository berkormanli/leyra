import { eq, inArray } from "drizzle-orm";
import { databases, dbEntries, dbEntryProperties, dbProperties, pages } from "@leyra/db/src/schema";
import { formatValue, normalizePropertyType, type DbProperty } from "@leyra/shared";
import { db } from "../../db";
import { config } from "../../config";
import { events } from "../events";
import { ENTRIES_INDEX, PAGES_INDEX, safeSearchCall, searchClient } from "./client";

type Job = { kind: "page" | "entry" | "page-delete" | "entry-delete" | "db-delete"; id: string; dbId?: string };

/**
 * Debounced indexer (TECHNICAL_SOURCE_OF_TRUTH.md §7): each document is re-indexed at most once per
 * debounce window (default 2s) after its last change.
 */
export class SearchIndexer {
  private timers = new Map<string, ReturnType<typeof setTimeout>>();
  private inflight = new Set<Promise<unknown>>();

  constructor(private debounceMs = config.search.debounceMs) {}

  schedule(job: Job) {
    const key = `${job.kind}:${job.id}`;
    const existing = this.timers.get(key);
    if (existing) clearTimeout(existing);
    this.timers.set(
      key,
      setTimeout(() => {
        this.timers.delete(key);
        const p = this.run(job).finally(() => this.inflight.delete(p));
        this.inflight.add(p);
      }, this.debounceMs)
    );
  }

  /** Runs pending jobs immediately (tests / shutdown). */
  async flush() {
    const pending = Array.from(this.timers.entries());
    for (const [key, timer] of pending) {
      clearTimeout(timer);
      this.timers.delete(key);
      const [kind, ...rest] = key.split(":");
      await this.run({ kind: kind as Job["kind"], id: rest.join(":") });
    }
    await Promise.all(Array.from(this.inflight));
  }

  async run(job: Job) {
    switch (job.kind) {
      case "page":
        return this.indexPage(job.id);
      case "entry":
        return this.indexEntry(job.id);
      case "page-delete":
        return safeSearchCall("delete page", () => searchClient().remove(PAGES_INDEX, [job.id]));
      case "entry-delete":
        return safeSearchCall("delete entry", () => searchClient().remove(ENTRIES_INDEX, [job.id]));
      case "db-delete":
        return safeSearchCall("delete db entries", () => searchClient().removeByFilter(ENTRIES_INDEX, `dbId = "${job.id}"`));
    }
  }

  async indexPage(pageId: string) {
    const [page] = await db.select().from(pages).where(eq(pages.id, pageId)).limit(1);
    if (!page || page.archivedAt) {
      return safeSearchCall("delete page", () => searchClient().remove(PAGES_INDEX, [pageId]));
    }
    return safeSearchCall("index page", () =>
      searchClient().upsert(PAGES_INDEX, [
        {
          id: page.id,
          kind: "page",
          workspaceId: page.workspaceId,
          parentId: page.parentId,
          title: page.title,
          icon: page.icon,
          plaintext: page.snapshot?.plaintext ?? "",
          updatedAt: page.updatedAt.getTime()
        }
      ])
    );
  }

  async indexEntry(entryId: string) {
    const [entry] = await db.select().from(dbEntries).where(eq(dbEntries.id, entryId)).limit(1);
    if (!entry) return safeSearchCall("delete entry", () => searchClient().remove(ENTRIES_INDEX, [entryId]));
    const [database] = await db.select().from(databases).where(eq(databases.id, entry.dbId)).limit(1);
    if (!database) return;
    const props = await db.select().from(dbProperties).where(eq(dbProperties.dbId, entry.dbId));
    const values = await db.select().from(dbEntryProperties).where(inArray(dbEntryProperties.entryId, [entryId]));
    const byId = new Map(props.map((p) => [p.id, { ...p, type: normalizePropertyType(p.type) ?? "text" } as DbProperty]));
    const properties: Record<string, string> = {};
    for (const v of values) {
      const prop = byId.get(v.propertyId);
      if (prop) properties[prop.name] = formatValue(prop, v.value);
    }
    return safeSearchCall("index entry", () =>
      searchClient().upsert(ENTRIES_INDEX, [
        {
          id: entry.id,
          kind: "entry",
          workspaceId: database.workspaceId,
          dbId: entry.dbId,
          dbName: database.name,
          title: entry.title,
          properties,
          text: Object.values(properties).filter(Boolean).join(" "),
          updatedAt: entry.updatedAt.getTime()
        }
      ])
    );
  }
}

export const indexer = new SearchIndexer();

/** Wires domain events to the indexer (search indexing hooks). */
export const registerSearchHooks = (target = indexer) => {
  const off = [
    events.on("page.changed", ({ pageId }) => target.schedule({ kind: "page", id: pageId })),
    events.on("page.deleted", ({ pageId }) => target.schedule({ kind: "page-delete", id: pageId })),
    events.on("entry.changed", ({ entryId }) => target.schedule({ kind: "entry", id: entryId })),
    events.on("entry.deleted", ({ entryId }) => target.schedule({ kind: "entry-delete", id: entryId })),
    events.on("database.deleted", ({ dbId }) => target.schedule({ kind: "db-delete", id: dbId }))
  ];
  return () => off.forEach((fn) => fn());
};
