import { integer, jsonb, pgEnum, pgTable, text, timestamp, uniqueIndex, uuid } from "drizzle-orm/pg-core";
import { workspaces } from "./workspaces";
import { users } from "./users";
import type { DocSnapshot } from "./pages";

export const viewTypeEnum = pgEnum("db_view_type", ["table", "board", "gallery"]);

export const databases = pgTable("databases", {
  id: uuid("id").defaultRandom().primaryKey(),
  workspaceId: uuid("workspace_id")
    .notNull()
    .references(() => workspaces.id, { onDelete: "cascade" }),
  name: text("name").notNull().default("Untitled"),
  icon: text("icon"),
  snapshot: jsonb("snapshot").$type<DocSnapshot | null>().default(null),
  version: integer("version").notNull().default(1),
  archivedAt: timestamp("archived_at", { withTimezone: true }),
  updatedAt: timestamp("updated_at", { withTimezone: true }).defaultNow().notNull(),
  createdAt: timestamp("created_at", { withTimezone: true }).defaultNow().notNull()
});

export const dbProperties = pgTable("db_properties", {
  id: uuid("id").defaultRandom().primaryKey(),
  dbId: uuid("db_id")
    .notNull()
    .references(() => databases.id, { onDelete: "cascade" }),
  name: text("name").notNull(),
  type: text("type").notNull(),
  config: jsonb("config").$type<Record<string, unknown>>().default({}).notNull(),
  position: text("position").notNull().default("0")
});

export const dbEntries = pgTable("db_entries", {
  id: uuid("id").defaultRandom().primaryKey(),
  dbId: uuid("db_id")
    .notNull()
    .references(() => databases.id, { onDelete: "cascade" }),
  title: text("title").notNull().default("Untitled"),
  position: text("position").notNull().default("0"),
  createdBy: uuid("created_by").references(() => users.id, { onDelete: "set null" }),
  createdAt: timestamp("created_at", { withTimezone: true }).defaultNow().notNull(),
  updatedAt: timestamp("updated_at", { withTimezone: true }).defaultNow().notNull()
});

export const dbEntryProperties = pgTable(
  "db_entry_properties",
  {
    id: uuid("id").defaultRandom().primaryKey(),
    entryId: uuid("entry_id")
      .notNull()
      .references(() => dbEntries.id, { onDelete: "cascade" }),
    propertyId: uuid("property_id")
      .notNull()
      .references(() => dbProperties.id, { onDelete: "cascade" }),
    value: jsonb("value").$type<unknown>().default(null)
  },
  (t) => [uniqueIndex("db_entry_properties_entry_property_idx").on(t.entryId, t.propertyId)]
);

export const relations = pgTable(
  "relations",
  {
    id: uuid("id").defaultRandom().primaryKey(),
    fromEntryId: uuid("from_entry_id")
      .notNull()
      .references(() => dbEntries.id, { onDelete: "cascade" }),
    toEntryId: uuid("to_entry_id")
      .notNull()
      .references(() => dbEntries.id, { onDelete: "cascade" }),
    propertyId: uuid("property_id")
      .notNull()
      .references(() => dbProperties.id, { onDelete: "cascade" })
  },
  (t) => [uniqueIndex("relations_from_to_property_idx").on(t.fromEntryId, t.toEntryId, t.propertyId)]
);

export const dbViews = pgTable(
  "db_views",
  {
    id: uuid("id").defaultRandom().primaryKey(),
    dbId: uuid("db_id")
      .notNull()
      .references(() => databases.id, { onDelete: "cascade" }),
    name: text("name").notNull().default("Default"),
    type: viewTypeEnum("type").notNull().default("table"),
    config: jsonb("config").$type<Record<string, unknown>>().default({}).notNull(),
    position: text("position").notNull().default("0"),
    createdAt: timestamp("created_at", { withTimezone: true }).defaultNow().notNull()
  },
  (t) => [uniqueIndex("db_views_db_name_idx").on(t.dbId, t.name)]
);

export const dbViewPreferences = pgTable(
  "db_view_preferences",
  {
    id: uuid("id").defaultRandom().primaryKey(),
    userId: uuid("user_id")
      .notNull()
      .references(() => users.id, { onDelete: "cascade" }),
    dbId: uuid("db_id")
      .notNull()
      .references(() => databases.id, { onDelete: "cascade" }),
    viewId: uuid("view_id")
      .notNull()
      .references(() => dbViews.id, { onDelete: "cascade" }),
    updatedAt: timestamp("updated_at", { withTimezone: true }).defaultNow().notNull()
  },
  (t) => [uniqueIndex("db_view_preferences_user_db_idx").on(t.userId, t.dbId)]
);
