import postgres from "postgres";
import { readdir, readFile } from "node:fs/promises";
import { join } from "node:path";

export const MIGRATIONS_DIR = join(import.meta.dir, "..", "migrations");
const TRACKING_TABLE = "_leyra_migrations";

export const resolveDatabaseUrl = () =>
  process.env.DRIZZLE_DATABASE_URL || process.env.POSTGRES_URL || "postgres://postgres:postgres@localhost:5432/leyra";

/**
 * Applies `migrations/*.sql` in lexical order, each inside its own transaction,
 * recording applied files in `_leyra_migrations`. Safe to run repeatedly.
 */
export const runMigrations = async (url = resolveDatabaseUrl(), log: (msg: string) => void = console.log) => {
  const sql = postgres(url, { max: 1, onnotice: () => {} });
  try {
    await sql.unsafe(
      `CREATE TABLE IF NOT EXISTS "${TRACKING_TABLE}" ("name" text PRIMARY KEY, "applied_at" timestamptz NOT NULL DEFAULT now())`
    );
    const applied = new Set((await sql.unsafe(`SELECT name FROM "${TRACKING_TABLE}"`)).map((r) => String(r.name)));
    const files = (await readdir(MIGRATIONS_DIR)).filter((f) => f.endsWith(".sql")).sort();
    const ran: string[] = [];
    for (const file of files) {
      if (applied.has(file)) continue;
      const body = await readFile(join(MIGRATIONS_DIR, file), "utf8");
      await sql.begin(async (tx) => {
        await tx.unsafe(body);
        await tx.unsafe(`INSERT INTO "${TRACKING_TABLE}" (name) VALUES ($1)`, [file]);
      });
      ran.push(file);
      log(`applied ${file}`);
    }
    if (ran.length === 0) log("database is up to date");
    return ran;
  } finally {
    await sql.end();
  }
};

if (import.meta.main) {
  runMigrations().catch((err) => {
    console.error(err);
    process.exit(1);
  });
}
