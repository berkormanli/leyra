import { defineConfig } from "drizzle-kit";

/**
 * drizzle-kit is used to draft SQL from schema changes (`bun run generate` writes to ./drizzle).
 * Reviewed SQL is then committed to ./migrations/NNN_name.sql and applied by `bun run migrate`.
 */
export default defineConfig({
  schema: "./src/schema/index.ts",
  out: "./drizzle",
  dialect: "postgresql",
  dbCredentials: {
    url: process.env.DRIZZLE_DATABASE_URL || process.env.POSTGRES_URL || "postgres://postgres:postgres@localhost:5432/leyra"
  }
});
