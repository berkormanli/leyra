import { boolean, index, integer, jsonb, pgTable, text, timestamp, uniqueIndex, uuid } from "drizzle-orm/pg-core";
import { workspaces } from "./workspaces";
import { users } from "./users";
import { bytea } from "./sync";

/** Phase 8: sandboxed WebAssembly plugins (manifest + module) installed per workspace. */
export const plugins = pgTable(
  "plugins",
  {
    id: uuid("id").defaultRandom().primaryKey(),
    workspaceId: uuid("workspace_id")
      .notNull()
      .references(() => workspaces.id, { onDelete: "cascade" }),
    name: text("name").notNull(),
    version: text("version").notNull(),
    manifest: jsonb("manifest").$type<Record<string, unknown>>().notNull(),
    wasm: bytea("wasm").notNull(),
    sha256: text("sha256").notNull(),
    enabled: boolean("enabled").notNull().default(true),
    createdBy: uuid("created_by").references(() => users.id, { onDelete: "set null" }),
    createdAt: timestamp("created_at", { withTimezone: true }).defaultNow().notNull(),
    updatedAt: timestamp("updated_at", { withTimezone: true }).defaultNow().notNull()
  },
  (t) => [uniqueIndex("plugins_workspace_name_idx").on(t.workspaceId, t.name)]
);

export const pluginRuns = pgTable(
  "plugin_runs",
  {
    id: uuid("id").defaultRandom().primaryKey(),
    pluginId: uuid("plugin_id")
      .notNull()
      .references(() => plugins.id, { onDelete: "cascade" }),
    event: text("event").notNull(),
    status: text("status").notNull(), // success | error | timeout | rejected
    durationMs: integer("duration_ms").notNull().default(0),
    logs: jsonb("logs").$type<string[]>().notNull().default([]),
    actions: jsonb("actions").$type<Array<Record<string, unknown>>>().notNull().default([]),
    error: text("error"),
    createdAt: timestamp("created_at", { withTimezone: true }).defaultNow().notNull()
  },
  (t) => [index("plugin_runs_plugin_idx").on(t.pluginId, t.createdAt)]
);
