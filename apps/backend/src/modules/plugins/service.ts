import { createHash } from "node:crypto";
import { and, desc, eq } from "drizzle-orm";
import { databases, dbEntries, memberships, pluginRuns, plugins, users } from "@leyra/db/src/schema";
import {
  inspectPluginModule,
  markdownToBlocks,
  parsePluginAction,
  PLUGIN_ACTION_PERMISSION,
  validateManifest,
  type PluginAction,
  type PluginEvent,
  type PluginManifest
} from "@leyra/shared";
import { db } from "../../db";
import { badRequest, conflict, notFound } from "../../http";
import { logger } from "../../logger";
import { events, type DomainEvents } from "../events";
import { databasesService } from "../workspaces/databases";
import { pagesService } from "../workspaces/pages";
import { sendMail } from "../mail/mailer";
import { runInSandbox } from "./sandbox";

export const PLUGIN_ORIGIN = "plugin";

type PluginRow = typeof plugins.$inferSelect;

export interface RunResult {
  status: "success" | "error" | "timeout";
  durationMs: number;
  logs: string[];
  actions: Array<{ action: PluginAction | null; raw: string; outcome: "applied" | "denied" | "invalid" | "failed" | "dry-run"; error?: string }>;
  error?: string;
}

const publicPlugin = (row: PluginRow) => {
  const { wasm, ...rest } = row;
  return { ...rest, size: wasm.length };
};

/** Replaces {{entry.id}}, {{entry.title}}, {{event}} placeholders in string fields of an action. */
const interpolateAction = (action: PluginAction, vars: Record<string, string>): PluginAction => {
  const fill = (s: string) => s.replace(/\{\{\s*([\w.]+)\s*\}\}/g, (_m, k: string) => vars[k] ?? "");
  return JSON.parse(JSON.stringify(action), (_k, v) => (typeof v === "string" ? fill(v) : v)) as PluginAction;
};

/**
 * Phase 8 plugin runtime. Plugins run in the WebAssembly sandbox (`sandbox.ts`) on entry events
 * or manually; emitted actions are executed by the host only when the manifest grants the matching
 * permission and the target lies inside the plugin's workspace/database scope. Plugin writes are
 * tagged `origin: "plugin"` and never trigger plugins or automations again.
 */
export class PluginsService {
  private pending = new Set<Promise<unknown>>();

  async list(workspaceId: string) {
    const rows = await db.select().from(plugins).where(eq(plugins.workspaceId, workspaceId)).orderBy(plugins.createdAt);
    return rows.map(publicPlugin);
  }

  async get(id: string) {
    const [row] = await db.select().from(plugins).where(eq(plugins.id, id)).limit(1);
    if (!row) throw notFound("plugin");
    return row;
  }

  private async checkScope(workspaceId: string, manifest: PluginManifest) {
    for (const dbId of manifest.databases ?? []) {
      const [row] = await db.select({ id: databases.id }).from(databases).where(and(eq(databases.id, dbId), eq(databases.workspaceId, workspaceId))).limit(1);
      if (!row) throw badRequest(`database ${dbId} is not in this workspace`);
    }
  }

  async install(workspaceId: string, input: { manifest: unknown; wasm: Uint8Array; userId: string }) {
    const checked = validateManifest(input.manifest);
    if (!checked.ok) throw badRequest("invalid manifest", checked.errors);
    const inspection = inspectPluginModule(input.wasm);
    if (!inspection.ok || !WebAssembly.validate(input.wasm)) throw badRequest("invalid plugin module", inspection.errors.length ? inspection.errors : ["module failed WebAssembly validation"]);
    await this.checkScope(workspaceId, checked.manifest);
    const sha256 = createHash("sha256").update(input.wasm).digest("hex");
    try {
      const [row] = await db
        .insert(plugins)
        .values({
          workspaceId,
          name: checked.manifest.name,
          version: checked.manifest.version,
          manifest: checked.manifest as unknown as Record<string, unknown>,
          wasm: input.wasm,
          sha256,
          createdBy: input.userId
        })
        .returning();
      return publicPlugin(row);
    } catch (err) {
      if ((err as { code?: string }).code === "23505") throw conflict("a plugin with this name is already installed");
      throw err;
    }
  }

  async update(row: PluginRow, patch: { enabled?: boolean; manifest?: unknown; wasm?: Uint8Array }) {
    const set: Partial<typeof plugins.$inferInsert> = { updatedAt: new Date() };
    if (patch.enabled !== undefined) set.enabled = patch.enabled;
    if (patch.manifest !== undefined) {
      const checked = validateManifest(patch.manifest);
      if (!checked.ok) throw badRequest("invalid manifest", checked.errors);
      if (checked.manifest.name !== row.name) throw badRequest("plugin name cannot change");
      await this.checkScope(row.workspaceId, checked.manifest);
      set.manifest = checked.manifest as unknown as Record<string, unknown>;
      set.version = checked.manifest.version;
    }
    if (patch.wasm !== undefined) {
      const inspection = inspectPluginModule(patch.wasm);
      if (!inspection.ok || !WebAssembly.validate(patch.wasm)) throw badRequest("invalid plugin module", inspection.errors);
      set.wasm = patch.wasm;
      set.sha256 = createHash("sha256").update(patch.wasm).digest("hex");
    }
    const [updated] = await db.update(plugins).set(set).where(eq(plugins.id, row.id)).returning();
    return publicPlugin(updated);
  }

  async remove(id: string) {
    const [row] = await db.delete(plugins).where(eq(plugins.id, id)).returning();
    return row ? publicPlugin(row) : null;
  }

  async runs(pluginId: string) {
    return db.select().from(pluginRuns).where(eq(pluginRuns.pluginId, pluginId)).orderBy(desc(pluginRuns.createdAt)).limit(50);
  }

  async idle() {
    while (this.pending.size > 0) await Promise.all(Array.from(this.pending));
  }

  /** Domain hook: entry events fan out to enabled plugins that subscribed to them. */
  handleEntryEvent(event: DomainEvents["entry.changed"]) {
    if (event.origin === PLUGIN_ORIGIN || event.origin === "automation") return;
    const job = this.dispatchEntryEvent(event).catch((err) => logger.error("plugin dispatch failed", { error: String(err) }));
    this.pending.add(job);
    void job.finally(() => this.pending.delete(job));
  }

  private async dispatchEntryEvent(event: DomainEvents["entry.changed"]) {
    const [database] = await db.select({ workspaceId: databases.workspaceId }).from(databases).where(eq(databases.id, event.dbId)).limit(1);
    if (!database) return;
    const kind: PluginEvent = event.created ? "entry.created" : "entry.updated";
    const installed = await db.select().from(plugins).where(and(eq(plugins.workspaceId, database.workspaceId), eq(plugins.enabled, true)));
    for (const plugin of installed) {
      const manifest = plugin.manifest as unknown as PluginManifest;
      if (!manifest.events.includes(kind)) continue;
      if (manifest.databases?.length && !manifest.databases.includes(event.dbId)) continue;
      await this.execute(plugin, kind, { dbId: event.dbId, entryId: event.entryId, changed: event.changed ?? [] });
    }
  }

  /** Builds the plugin input; entry contents are only included with `entries:read`. */
  private async buildInput(plugin: PluginRow, kind: PluginEvent, ctx: { dbId?: string; entryId?: string; changed?: string[]; payload?: unknown }) {
    const manifest = plugin.manifest as unknown as PluginManifest;
    const input: Record<string, unknown> = { event: kind, workspaceId: plugin.workspaceId, plugin: { name: manifest.name, version: manifest.version }, config: manifest.config ?? {} };
    if (ctx.payload !== undefined) input.payload = ctx.payload;
    if (ctx.dbId && ctx.entryId) {
      input.dbId = ctx.dbId;
      input.entryId = ctx.entryId;
      input.changed = ctx.changed ?? [];
      if (manifest.permissions.includes("entries:read")) {
        const [entry, properties] = await Promise.all([databasesService.getEntry(ctx.dbId, ctx.entryId).catch(() => null), databasesService.listProperties(ctx.dbId)]);
        if (entry) input.entry = { id: entry.id, title: entry.title, values: entry.values };
        input.properties = properties.map((p) => ({ id: p.id, name: p.name, type: p.type, options: p.config.options }));
      }
    }
    return input;
  }

  async execute(plugin: PluginRow, kind: PluginEvent, ctx: { dbId?: string; entryId?: string; changed?: string[]; payload?: unknown }, opts: { dryRun?: boolean } = {}): Promise<RunResult> {
    const manifest = plugin.manifest as unknown as PluginManifest;
    const started = performance.now();
    const input = await this.buildInput(plugin, kind, ctx);
    const outcome = await runInSandbox(plugin.wasm, input);
    const vars: Record<string, string> = { event: kind, "entry.id": ctx.entryId ?? "" };
    if (ctx.dbId && ctx.entryId) {
      const entry = await databasesService.getEntry(ctx.dbId, ctx.entryId).catch(() => null);
      if (entry && manifest.permissions.includes("entries:read")) vars["entry.title"] = entry.title;
    }
    const result: RunResult = { status: outcome.status, durationMs: 0, logs: outcome.logs, actions: [], error: outcome.error };
    if (outcome.status === "success") {
      for (const raw of outcome.emitted) {
        const parsed = parsePluginAction(raw);
        if (!parsed) {
          result.actions.push({ action: null, raw, outcome: "invalid" });
          continue;
        }
        const action = interpolateAction(parsed, vars);
        if (!manifest.permissions.includes(PLUGIN_ACTION_PERMISSION[action.type])) {
          result.actions.push({ action, raw, outcome: "denied", error: `requires ${PLUGIN_ACTION_PERMISSION[action.type]}` });
          continue;
        }
        if (opts.dryRun) {
          result.actions.push({ action, raw, outcome: "dry-run" });
          continue;
        }
        try {
          await this.apply(plugin, manifest, action, ctx);
          result.actions.push({ action, raw, outcome: "applied" });
        } catch (err) {
          result.actions.push({ action, raw, outcome: "failed", error: (err as Error).message });
        }
      }
      if (outcome.rejected > 0) result.logs.push(`[host] ${outcome.rejected} action(s) rejected by limits`);
    }
    result.durationMs = Math.round(performance.now() - started);
    await db.insert(pluginRuns).values({
      pluginId: plugin.id,
      event: opts.dryRun ? `${kind} (dry run)` : kind,
      status: result.status,
      durationMs: result.durationMs,
      logs: result.logs,
      actions: result.actions as unknown as Array<Record<string, unknown>>,
      error: result.error ?? null
    });
    return result;
  }

  private async apply(plugin: PluginRow, manifest: PluginManifest, action: PluginAction, ctx: { dbId?: string; entryId?: string }) {
    switch (action.type) {
      case "set_property": {
        const entryId = action.entryId || ctx.entryId;
        if (!entryId) throw new Error("no target entry");
        const targetDbId = ctx.entryId === entryId && ctx.dbId ? ctx.dbId : await this.dbOfEntry(entryId);
        const [target] = await db
          .select({ dbId: databases.id, workspaceId: databases.workspaceId })
          .from(databases)
          .where(eq(databases.id, targetDbId))
          .limit(1);
        if (!target || target.workspaceId !== plugin.workspaceId) throw new Error("entry is outside the plugin's workspace");
        if (manifest.databases?.length && !manifest.databases.includes(target.dbId)) throw new Error("entry is outside the plugin's databases");
        await databasesService.updateEntry(target.dbId, entryId, { values: { [action.propertyId]: action.value } }, PLUGIN_ORIGIN);
        return;
      }
      case "create_page": {
        if (action.parentId) {
          const parent = await pagesService.get(action.parentId);
          if (!parent || parent.workspaceId !== plugin.workspaceId) throw new Error("parent page is outside the plugin's workspace");
        }
        await pagesService.create({
          workspaceId: plugin.workspaceId,
          parentId: action.parentId ?? null,
          title: action.title.slice(0, 200) || "Untitled",
          userId: plugin.createdBy ?? undefined,
          blocks: action.markdown ? markdownToBlocks(action.markdown.slice(0, 50_000)) : undefined
        });
        return;
      }
      case "send_email": {
        const [member] = await db
          .select({ email: users.email })
          .from(memberships)
          .innerJoin(users, eq(users.id, memberships.userId))
          .where(and(eq(memberships.workspaceId, plugin.workspaceId), eq(memberships.userId, action.userId)))
          .limit(1);
        if (!member) throw new Error("recipient is not a workspace member");
        await sendMail({ to: member.email, subject: `[${manifest.name}] ${action.subject.slice(0, 200)}`, text: (action.body ?? "").slice(0, 10_000) });
        return;
      }
    }
  }

  private async dbOfEntry(entryId: string): Promise<string> {
    const [row] = await db.select({ dbId: dbEntries.dbId }).from(dbEntries).where(eq(dbEntries.id, entryId)).limit(1);
    if (!row) throw new Error("entry not found");
    return row.dbId;
  }
}

export const pluginsService = new PluginsService();

export const registerPluginHooks = (service = pluginsService) => events.on("entry.changed", (e) => service.handleEntryEvent(e));
