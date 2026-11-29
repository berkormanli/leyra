import { jsonb, pgTable, text, timestamp, uniqueIndex, uuid } from "drizzle-orm/pg-core";
import { workspaces } from "./workspaces";
import { users } from "./users";

/** Resource-level grants that extend workspace membership (e.g. page-only guests). */
export const permissions = pgTable(
  "permissions",
  {
    id: uuid("id").defaultRandom().primaryKey(),
    workspaceId: uuid("workspace_id")
      .notNull()
      .references(() => workspaces.id, { onDelete: "cascade" }),
    userId: uuid("user_id")
      .notNull()
      .references(() => users.id, { onDelete: "cascade" }),
    resourceType: text("resource_type").notNull(), // page|database
    resourceId: uuid("resource_id"),
    role: text("role").notNull(), // owner|admin|editor|commenter|viewer
    createdAt: timestamp("created_at", { withTimezone: true }).defaultNow().notNull()
  },
  (t) => [uniqueIndex("permissions_user_resource_idx").on(t.userId, t.resourceType, t.resourceId)]
);

/** Point-in-time document versions (page history). */
export const versions = pgTable("versions", {
  id: uuid("id").defaultRandom().primaryKey(),
  resourceType: text("resource_type").notNull(), // page|database
  resourceId: uuid("resource_id").notNull(),
  revision: text("revision").notNull(),
  data: jsonb("data").$type<Record<string, unknown> | null>().default(null),
  createdBy: uuid("created_by").references(() => users.id, { onDelete: "set null" }),
  createdAt: timestamp("created_at", { withTimezone: true }).defaultNow().notNull()
});
