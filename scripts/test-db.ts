/**
 * Runs the full test suite (unit + Postgres integration) against a throwaway local database.
 * Usage: bun run test:db  (override with TEST_DATABASE_URL=postgres://.../leyra_test)
 */
import { $ } from "bun";

const url = process.env.TEST_DATABASE_URL || "postgres://localhost:5432/leyra_test";
const name = new URL(url).pathname.slice(1);
if (!/test/i.test(name)) throw new Error(`refusing to use non-test database "${name}"`);

const admin = new URL(url);
admin.pathname = "/postgres";
await $`psql ${admin.toString()} -tAc ${`select 1 from pg_database where datname = '${name}'`}`
  .quiet()
  .then(async (res) => {
    if (res.stdout.toString().trim() !== "1") await $`psql ${admin.toString()} -c ${`create database "${name}"`}`.quiet();
  })
  .catch(() => console.warn("could not verify/create test database; assuming it exists"));

const args = process.argv.slice(2);
const proc = Bun.spawn(["bun", "test", ...args], { stdout: "inherit", stderr: "inherit", env: { ...process.env, TEST_DATABASE_URL: url } });
process.exit(await proc.exited);
