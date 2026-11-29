import { and, asc, eq, inArray, sql as dsql } from "drizzle-orm";
import {
  databases,
  dbEntries,
  dbEntryProperties,
  dbProperties,
  dbViewPreferences,
  dbViews,
  relations
} from "@leyra/db/src/schema";
import {
  applyView,
  coercePropertyValue,
  dbDocId,
  normalizePropertyType,
  VIEW_TYPES,
  workspaceDocId,
  type DbEntry,
  type DbProperty,
  type PropertyConfig,
  type SelectOption,
  type ViewConfig,
  type ViewType
} from "@leyra/shared";
import { db, type Tx } from "../../db";
import { badRequest, conflict, notFound } from "../../http";
import { events, notifyRoom } from "../events";

const isViewType = (value: unknown): value is ViewType => typeof value === "string" && (VIEW_TYPES as readonly string[]).includes(value);

type PropertyRow = typeof dbProperties.$inferSelect;

const toProperty = (row: PropertyRow): DbProperty => ({
  id: row.id,
  dbId: row.dbId,
  name: row.name,
  type: normalizePropertyType(row.type) ?? "text",
  config: (row.config ?? {}) as PropertyConfig,
  position: row.position
});

/** Gives every select option a stable id so renames don't orphan values. */
const normalizeConfig = (type: string, config: unknown): PropertyConfig => {
  const input = (config && typeof config === "object" ? config : {}) as PropertyConfig;
  const out: PropertyConfig = {};
  if (type === "select" || type === "multi_select") {
    const options = Array.isArray(input.options) ? input.options : [];
    const seen = new Set<string>();
    out.options = options
      .map((o: Partial<SelectOption> | string) => (typeof o === "string" ? { name: o } : o))
      .filter((o) => typeof o?.name === "string" && o.name.trim())
      .map((o) => ({ id: typeof o.id === "string" && o.id ? o.id : crypto.randomUUID(), name: String(o.name).trim().slice(0, 80), color: typeof o.color === "string" ? o.color : undefined }))
      .filter((o) => (seen.has(o.id) ? false : (seen.add(o.id), true)));
  }
  if (type === "relation" && typeof input.dbId === "string") out.dbId = input.dbId;
  if (type === "number" && typeof input.format === "string") out.format = input.format;
  return out;
};

const touch = async (dbId: string, entityId?: string, reason = "entries") => {
  await db.update(databases).set({ updatedAt: new Date() }).where(eq(databases.id, dbId));
  await notifyRoom({ room: dbDocId(dbId), event: "changed", reason, entityId });
};

export class DatabasesService {
  async get(id: string) {
    const [row] = await db.select().from(databases).where(eq(databases.id, id)).limit(1);
    return row ?? null;
  }

  async list(workspaceId: string) {
    return db.select().from(databases).where(eq(databases.workspaceId, workspaceId)).orderBy(asc(databases.createdAt));
  }

  async create(workspaceId: string, input: { name?: string; icon?: string | null } = {}) {
    const name = input.name?.trim() || "Untitled";
    if (name.length > 200) throw badRequest("name too long");
    const created = await db.transaction(async (tx) => {
      const [database] = await tx.insert(databases).values({ workspaceId, name, icon: input.icon ?? null }).returning();
      await tx.insert(dbViews).values({ dbId: database.id, name: "Table", type: "table", config: {}, position: "1" });
      return database;
    });
    events.emit("database.changed", { dbId: created.id });
    await notifyRoom({ room: workspaceDocId(workspaceId), event: "changed", reason: "database.created", entityId: created.id });
    return created;
  }

  async update(database: { id: string; workspaceId: string; version: number }, patch: { name?: string; icon?: string | null; version?: number }) {
    if (patch.version !== undefined && patch.version !== database.version) throw conflict("database was modified by someone else", { currentVersion: database.version });
    const set: Partial<typeof databases.$inferInsert> = {};
    if (patch.name !== undefined) set.name = patch.name.trim().slice(0, 200) || "Untitled";
    if (patch.icon !== undefined) set.icon = patch.icon ? patch.icon.slice(0, 16) : null;
    const [updated] = await db
      .update(databases)
      .set({ ...set, version: dsql`${databases.version} + 1`, updatedAt: new Date() })
      .where(eq(databases.id, database.id))
      .returning();
    await notifyRoom({ room: dbDocId(database.id), event: "changed", reason: "meta" });
    await notifyRoom({ room: workspaceDocId(database.workspaceId), event: "changed", reason: "database.updated", entityId: database.id });
    return updated;
  }

  async remove(database: { id: string; workspaceId: string }) {
    await db.delete(databases).where(eq(databases.id, database.id));
    events.emit("database.deleted", { dbId: database.id });
    await notifyRoom({ room: dbDocId(database.id), event: "changed", reason: "deleted" });
    await notifyRoom({ room: workspaceDocId(database.workspaceId), event: "changed", reason: "database.deleted", entityId: database.id });
  }

  // ---- properties ----

  async listProperties(dbId: string): Promise<DbProperty[]> {
    const rows = await db.select().from(dbProperties).where(eq(dbProperties.dbId, dbId)).orderBy(dsql`${dbProperties.position}::numeric`, asc(dbProperties.name));
    return rows.map(toProperty);
  }

  async addProperty(dbId: string, input: { name: string; type: string; config?: unknown }) {
    const type = normalizePropertyType(input.type);
    if (!type) throw badRequest(`unsupported property type "${input.type}"`);
    const name = input.name.trim().slice(0, 100);
    if (!name || name.toLowerCase() === "title") throw badRequest("property name required (\"title\" is reserved)");
    const existing = await this.listProperties(dbId);
    if (existing.some((p) => p.name.toLowerCase() === name.toLowerCase())) throw conflict("a property with this name already exists");
    const position = String(existing.reduce((max, p) => Math.max(max, Number(p.position) || 0), 0) + 1);
    const [row] = await db.insert(dbProperties).values({ dbId, name, type, config: normalizeConfig(type, input.config), position }).returning();
    await touch(dbId, row.id, "properties");
    return toProperty(row);
  }

  async updateProperty(dbId: string, propertyId: string, patch: { name?: string; type?: string; config?: unknown; position?: string }) {
    const [row] = await db.select().from(dbProperties).where(and(eq(dbProperties.id, propertyId), eq(dbProperties.dbId, dbId))).limit(1);
    if (!row) throw notFound("property");
    const set: Partial<typeof dbProperties.$inferInsert> = {};
    if (patch.name !== undefined) {
      const name = patch.name.trim().slice(0, 100);
      if (!name || name.toLowerCase() === "title") throw badRequest("invalid property name");
      const clash = (await this.listProperties(dbId)).some((p) => p.id !== propertyId && p.name.toLowerCase() === name.toLowerCase());
      if (clash) throw conflict("a property with this name already exists");
      set.name = name;
    }
    const nextType = patch.type !== undefined ? normalizePropertyType(patch.type) : (normalizePropertyType(row.type) ?? "text");
    if (!nextType) throw badRequest(`unsupported property type "${patch.type}"`);
    if (patch.type !== undefined && nextType !== row.type) {
      set.type = nextType;
      // Values can't be reinterpreted across types; clear them.
      await db.delete(dbEntryProperties).where(eq(dbEntryProperties.propertyId, propertyId));
      await db.delete(relations).where(eq(relations.propertyId, propertyId));
    }
    if (patch.config !== undefined || set.type) set.config = normalizeConfig(nextType, patch.config ?? row.config);
    if (patch.position !== undefined) set.position = String(patch.position);
    const [updated] = Object.keys(set).length > 0 ? await db.update(dbProperties).set(set).where(eq(dbProperties.id, propertyId)).returning() : [row];
    await touch(dbId, propertyId, "properties");
    return toProperty(updated);
  }

  async removeProperty(dbId: string, propertyId: string) {
    const [row] = await db.delete(dbProperties).where(and(eq(dbProperties.id, propertyId), eq(dbProperties.dbId, dbId))).returning();
    if (!row) throw notFound("property");
    await touch(dbId, propertyId, "properties");
    return toProperty(row);
  }

  // ---- entries ----

  private async hydrate(rows: Array<typeof dbEntries.$inferSelect>): Promise<DbEntry[]> {
    if (rows.length === 0) return [];
    const values = await db
      .select({ entryId: dbEntryProperties.entryId, propertyId: dbEntryProperties.propertyId, value: dbEntryProperties.value })
      .from(dbEntryProperties)
      .where(inArray(dbEntryProperties.entryId, rows.map((r) => r.id)));
    const byEntry = new Map<string, Record<string, unknown>>();
    for (const v of values) {
      const bucket = byEntry.get(v.entryId) ?? {};
      bucket[v.propertyId] = v.value;
      byEntry.set(v.entryId, bucket);
    }
    return rows.map((r) => ({
      id: r.id,
      dbId: r.dbId,
      title: r.title,
      position: r.position,
      values: byEntry.get(r.id) ?? {},
      createdBy: r.createdBy,
      createdAt: r.createdAt,
      updatedAt: r.updatedAt
    }));
  }

  async getEntry(dbId: string, entryId: string) {
    const rows = await db.select().from(dbEntries).where(and(eq(dbEntries.id, entryId), eq(dbEntries.dbId, dbId))).limit(1);
    const [entry] = await this.hydrate(rows);
    if (!entry) throw notFound("entry");
    return entry;
  }

  async listEntries(dbId: string, opts: { viewId?: string; config?: ViewConfig } = {}) {
    const rows = await db.select().from(dbEntries).where(eq(dbEntries.dbId, dbId)).orderBy(dsql`${dbEntries.position}::numeric`, asc(dbEntries.createdAt));
    const entries = await this.hydrate(rows);
    let config = opts.config;
    if (!config && opts.viewId) {
      const [view] = await db.select().from(dbViews).where(and(eq(dbViews.id, opts.viewId), eq(dbViews.dbId, dbId))).limit(1);
      config = (view?.config as ViewConfig | undefined) ?? undefined;
    }
    if (!config) return entries;
    return applyView(entries, await this.listProperties(dbId), config);
  }

  /** Accepts values keyed by property id or (legacy) property name; validates per property type. */
  private async resolveValues(dbId: string, values: Record<string, unknown> | undefined) {
    if (!values) return [];
    if (typeof values !== "object" || Array.isArray(values)) throw badRequest("values must be an object");
    const props = await this.listProperties(dbId);
    const byKey = new Map<string, DbProperty>();
    for (const p of props) {
      byKey.set(p.id, p);
      byKey.set(p.name, p);
    }
    const resolved: Array<{ property: DbProperty; value: unknown }> = [];
    const errors: string[] = [];
    for (const [key, raw] of Object.entries(values)) {
      const property = byKey.get(key);
      if (!property) {
        errors.push(`unknown property "${key}"`);
        continue;
      }
      const result = coercePropertyValue(property, raw);
      if (!result.ok) errors.push(result.error);
      else resolved.push({ property, value: result.value });
    }
    if (errors.length > 0) throw badRequest("invalid values", errors);
    return resolved;
  }

  private async writeValues(tx: Tx, entryId: string, resolved: Array<{ property: DbProperty; value: unknown }>) {
    for (const { property, value } of resolved) {
      await tx
        .insert(dbEntryProperties)
        .values({ entryId, propertyId: property.id, value: value as never })
        .onConflictDoUpdate({ target: [dbEntryProperties.entryId, dbEntryProperties.propertyId], set: { value: value as never } });
      if (property.type === "relation") {
        const targets = (value as string[]) ?? [];
        await tx.delete(relations).where(and(eq(relations.fromEntryId, entryId), eq(relations.propertyId, property.id)));
        if (targets.length > 0) {
          const existing = await tx.select({ id: dbEntries.id }).from(dbEntries).where(inArray(dbEntries.id, targets));
          const valid = existing.map((e) => e.id);
          if (valid.length !== targets.length) throw badRequest(`${property.name}: unknown related entries`);
          await tx.insert(relations).values(valid.map((toEntryId) => ({ fromEntryId: entryId, toEntryId, propertyId: property.id }))).onConflictDoNothing();
        }
      }
    }
  }

  async addEntry(dbId: string, input: { title?: string; values?: Record<string, unknown>; userId?: string; origin?: string }) {
    const resolved = await this.resolveValues(dbId, input.values);
    const title = (input.title ?? "").trim().slice(0, 500) || "Untitled";
    const entryId = await db.transaction(async (tx) => {
      const [{ next }] = await tx
        .select({ next: dsql<number>`coalesce(max(${dbEntries.position}::numeric), 0) + 1` })
        .from(dbEntries)
        .where(eq(dbEntries.dbId, dbId));
      const [entry] = await tx.insert(dbEntries).values({ dbId, title, position: String(next ?? 1), createdBy: input.userId ?? null }).returning();
      await this.writeValues(tx, entry.id, resolved);
      return entry.id;
    });
    events.emit("entry.changed", { entryId, dbId, created: true, changed: ["title", ...resolved.map((r) => r.property.id)], origin: input.origin });
    await touch(dbId, entryId);
    return this.getEntry(dbId, entryId);
  }

  async updateEntry(dbId: string, entryId: string, patch: { title?: string; values?: Record<string, unknown>; position?: string }, origin?: string) {
    await this.getEntry(dbId, entryId);
    const resolved = await this.resolveValues(dbId, patch.values);
    await db.transaction(async (tx) => {
      const set: Partial<typeof dbEntries.$inferInsert> = { updatedAt: new Date() };
      if (patch.title !== undefined) set.title = patch.title.trim().slice(0, 500) || "Untitled";
      if (patch.position !== undefined) set.position = String(patch.position);
      await tx.update(dbEntries).set(set).where(eq(dbEntries.id, entryId));
      await this.writeValues(tx, entryId, resolved);
    });
    const changed = [...(patch.title !== undefined ? ["title"] : []), ...resolved.map((r) => r.property.id)];
    events.emit("entry.changed", { entryId, dbId, created: false, changed, origin });
    await touch(dbId, entryId);
    return this.getEntry(dbId, entryId);
  }

  async removeEntry(dbId: string, entryId: string) {
    const [row] = await db.delete(dbEntries).where(and(eq(dbEntries.id, entryId), eq(dbEntries.dbId, dbId))).returning();
    if (!row) throw notFound("entry");
    events.emit("entry.deleted", { entryId, dbId });
    await touch(dbId, entryId);
    return { id: row.id };
  }

  // ---- views ----

  async listViews(dbId: string) {
    return db.select().from(dbViews).where(eq(dbViews.dbId, dbId)).orderBy(dsql`${dbViews.position}::numeric`, asc(dbViews.createdAt));
  }

  async getView(dbId: string, viewId: string) {
    const [view] = await db.select().from(dbViews).where(and(eq(dbViews.id, viewId), eq(dbViews.dbId, dbId))).limit(1);
    if (!view) throw notFound("view");
    return view;
  }

  async upsertView(dbId: string, input: { name: string; type: string; config?: Record<string, unknown> }) {
    if (!isViewType(input.type)) throw badRequest(`view type must be one of ${VIEW_TYPES.join(", ")}`);
    const name = input.name.trim().slice(0, 100);
    if (!name) throw badRequest("name required");
    const views = await this.listViews(dbId);
    const position = String(views.reduce((m, v) => Math.max(m, Number(v.position) || 0), 0) + 1);
    const [view] = await db
      .insert(dbViews)
      .values({ dbId, name, type: input.type, config: input.config ?? {}, position })
      .onConflictDoUpdate({ target: [dbViews.dbId, dbViews.name], set: { type: input.type, config: input.config ?? {} } })
      .returning();
    await touch(dbId, view.id, "views");
    return view;
  }

  async updateView(dbId: string, viewId: string, patch: { name?: string; type?: string; config?: Record<string, unknown> }) {
    await this.getView(dbId, viewId);
    const set: Partial<typeof dbViews.$inferInsert> = {};
    if (patch.name !== undefined) {
      const name = patch.name.trim().slice(0, 100);
      if (!name) throw badRequest("name required");
      set.name = name;
    }
    if (patch.type !== undefined) {
      if (!isViewType(patch.type)) throw badRequest(`view type must be one of ${VIEW_TYPES.join(", ")}`);
      set.type = patch.type;
    }
    if (patch.config !== undefined) {
      if (typeof patch.config !== "object" || patch.config === null || Array.isArray(patch.config)) throw badRequest("config must be an object");
      set.config = patch.config;
    }
    try {
      const [updated] = await db.update(dbViews).set(set).where(eq(dbViews.id, viewId)).returning();
      await touch(dbId, viewId, "views");
      return updated;
    } catch (err) {
      if ((err as { code?: string }).code === "23505") throw conflict("a view with this name already exists");
      throw err;
    }
  }

  async removeView(dbId: string, viewId: string) {
    const views = await this.listViews(dbId);
    if (views.length <= 1) throw conflict("a database needs at least one view");
    const [row] = await db.delete(dbViews).where(and(eq(dbViews.id, viewId), eq(dbViews.dbId, dbId))).returning();
    if (!row) throw notFound("view");
    await touch(dbId, viewId, "views");
    return row;
  }

  async setUserPreferredView(userId: string, dbId: string, viewId: string) {
    await this.getView(dbId, viewId);
    const [pref] = await db
      .insert(dbViewPreferences)
      .values({ userId, dbId, viewId })
      .onConflictDoUpdate({ target: [dbViewPreferences.userId, dbViewPreferences.dbId], set: { viewId, updatedAt: new Date() } })
      .returning();
    return pref;
  }

  async getUserPreferredView(userId: string, dbId: string) {
    const [pref] = await db
      .select()
      .from(dbViewPreferences)
      .where(and(eq(dbViewPreferences.userId, userId), eq(dbViewPreferences.dbId, dbId)))
      .limit(1);
    return pref ?? null;
  }

  async listViewsWithPreference(userId: string, dbId: string) {
    const [views, pref] = await Promise.all([this.listViews(dbId), this.getUserPreferredView(userId, dbId)]);
    return { views, preferredViewId: pref?.viewId };
  }
}

export const databasesService = new DatabasesService();
