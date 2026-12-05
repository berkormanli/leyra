/**
 * Test preload (bunfig.toml): test-safe environment and migrations for the optional integration DB.
 * (The web app and its unit tests live in pulsar-hub `products/leyra`.)
 */
import { join, resolve } from "node:path";

process.env.NODE_ENV = "test";
process.env.STORAGE_DRIVER ??= "memory";
process.env.SEARCH_ENABLED ??= "false";
process.env.SEARCH_DEBOUNCE_MS ??= "0";
process.env.LOG_REQUESTS ??= "false";
process.env.JWT_SECRET ??= "test-secret";
process.env.AUTH_RATE_LIMIT ??= "1000";

const root = resolve(import.meta.dir, "..");
const testDb = process.env.TEST_DATABASE_URL;
if (testDb) {
  if (!/test/i.test(new URL(testDb).pathname)) {
    throw new Error(`TEST_DATABASE_URL must point at a database whose name contains "test" (got ${testDb})`);
  }
  process.env.DRIZZLE_DATABASE_URL = testDb;
  const { runMigrations } = await import(join(root, "packages/db/src/migrate.ts"));
  await runMigrations(testDb, () => {});
}
