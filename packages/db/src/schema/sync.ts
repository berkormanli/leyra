import { bigint, customType, pgTable, text, timestamp, uniqueIndex, uuid } from "drizzle-orm/pg-core";
import { pages } from "./pages";
import { databases } from "./databases";

export const bytea = customType<{ data: Uint8Array; driverData: Buffer }>({
  dataType: () => "bytea",
  toDriver: (value) => Buffer.from(value),
  fromDriver: (value) => new Uint8Array(value)
});

export const pageUpdates = pgTable(
  "page_updates",
  {
    id: uuid("id").defaultRandom().primaryKey(),
    pageId: uuid("page_id")
      .notNull()
      .references(() => pages.id, { onDelete: "cascade" }),
    clientId: text("client_id").notNull(),
    seq: bigint("seq", { mode: "number" }).notNull(),
    update: bytea("update").notNull(),
    createdAt: timestamp("created_at", { withTimezone: true }).defaultNow().notNull()
  },
  (t) => [uniqueIndex("page_updates_page_seq_idx").on(t.pageId, t.seq)]
);

export const databaseUpdates = pgTable(
  "database_updates",
  {
    id: uuid("id").defaultRandom().primaryKey(),
    dbId: uuid("db_id")
      .notNull()
      .references(() => databases.id, { onDelete: "cascade" }),
    clientId: text("client_id").notNull(),
    seq: bigint("seq", { mode: "number" }).notNull(),
    update: bytea("update").notNull(),
    createdAt: timestamp("created_at", { withTimezone: true }).defaultNow().notNull()
  },
  (t) => [uniqueIndex("database_updates_db_seq_idx").on(t.dbId, t.seq)]
);
