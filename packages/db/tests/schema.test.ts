import { describe, it, expect } from "bun:test";
import { getTableConfig } from "drizzle-orm/pg-core";
import * as schema from "../src/schema";
import { readdirSync } from "node:fs";
import { MIGRATIONS_DIR } from "../src/migrate";

const tables = [
  schema.workspaces,
  schema.users,
  schema.memberships,
  schema.pages,
  schema.blocks,
  schema.databases,
  schema.dbProperties,
  schema.dbEntries,
  schema.dbEntryProperties,
  schema.relations,
  schema.dbViews,
  schema.dbViewPreferences,
  schema.files,
  schema.permissions,
  schema.versions,
  schema.pageUpdates,
  schema.databaseUpdates,
  schema.refreshTokens,
  schema.magicLinks,
  schema.auditLogs,
  schema.pageTemplates
];

describe("schema", () => {
  it("defines every table from the spec", () => {
    const names = tables.map((t) => getTableConfig(t).name);
    for (const required of [
      "workspaces",
      "users",
      "memberships",
      "pages",
      "blocks",
      "databases",
      "db_properties",
      "db_entries",
      "db_entry_properties",
      "relations",
      "files",
      "permissions",
      "page_updates",
      "database_updates",
      "versions"
    ]) {
      expect(names).toContain(required);
    }
  });

  it("declares the unique indexes upserts rely on", () => {
    const indexNames = (t: (typeof tables)[number]) => getTableConfig(t).indexes.map((i) => i.config.name);
    expect(indexNames(schema.memberships)).toContain("memberships_workspace_user_idx");
    expect(indexNames(schema.dbViews)).toContain("db_views_db_name_idx");
    expect(indexNames(schema.dbViewPreferences)).toContain("db_view_preferences_user_db_idx");
    expect(indexNames(schema.dbEntryProperties)).toContain("db_entry_properties_entry_property_idx");
    expect(indexNames(schema.pageUpdates)).toContain("page_updates_page_seq_idx");
  });

  it("cascades block children and page deletes", () => {
    const fks = getTableConfig(schema.blocks).foreignKeys.map((fk) => fk.onDelete);
    expect(fks.every((d) => d === "cascade")).toBe(true);
  });

  it("ships ordered SQL migrations", () => {
    const files = readdirSync(MIGRATIONS_DIR).filter((f) => f.endsWith(".sql"));
    expect(files.every((f) => /^\d{3}_[a-z0-9_]+\.sql$/.test(f))).toBe(true);
    expect(files.length).toBeGreaterThanOrEqual(3);
  });
});
