import { jsonb, pgTable, text, timestamp, uuid, type AnyPgColumn } from "drizzle-orm/pg-core";
import { pages } from "./pages";

/** Materialised projection of a page's Yjs block tree, refreshed on every snapshot commit. */
export const blocks = pgTable("blocks", {
  id: uuid("id").defaultRandom().primaryKey(),
  pageId: uuid("page_id")
    .notNull()
    .references(() => pages.id, { onDelete: "cascade" }),
  parentId: uuid("parent_id").references((): AnyPgColumn => blocks.id, { onDelete: "cascade" }),
  type: text("type").notNull(),
  props: jsonb("props").$type<Record<string, unknown>>().default({}).notNull(),
  position: text("position").notNull().default("0"),
  createdAt: timestamp("created_at", { withTimezone: true }).defaultNow().notNull()
});
