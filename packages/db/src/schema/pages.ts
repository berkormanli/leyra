import { integer, jsonb, pgTable, text, timestamp, uuid, type AnyPgColumn } from "drizzle-orm/pg-core";
import { workspaces } from "./workspaces";
import { users } from "./users";

/** Snapshot of the page's Yjs document (base64 state + seq of the last folded delta + plaintext projection). */
export interface DocSnapshot {
  state: string;
  seq: number;
  plaintext?: string;
  updatedAt?: string;
}

export const pages = pgTable("pages", {
  id: uuid("id").defaultRandom().primaryKey(),
  workspaceId: uuid("workspace_id")
    .notNull()
    .references(() => workspaces.id, { onDelete: "cascade" }),
  parentId: uuid("parent_id").references((): AnyPgColumn => pages.id, { onDelete: "cascade" }),
  title: text("title").notNull().default("Untitled"),
  icon: text("icon"),
  position: text("position").notNull().default("0"),
  snapshot: jsonb("snapshot").$type<DocSnapshot | null>().default(null),
  version: integer("version").notNull().default(1),
  createdBy: uuid("created_by").references(() => users.id),
  archivedAt: timestamp("archived_at", { withTimezone: true }),
  updatedAt: timestamp("updated_at", { withTimezone: true }).defaultNow().notNull(),
  createdAt: timestamp("created_at", { withTimezone: true }).defaultNow().notNull()
});
