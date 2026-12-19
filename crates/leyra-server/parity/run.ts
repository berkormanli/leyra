/**
 * Runs the parity suite against the Rust server:
 *   bun crates/leyra-server/parity/run.ts [test files...]   (default: every *.test.ts here)
 * Builds leyra-server (debug), starts it with an in-memory database and test hooks on a free
 * port, runs `bun test`, stops it, exits with bun's exit code.
 */
import { join } from "node:path";

const root = join(import.meta.dir, "../../..");
const dir = import.meta.dir;
const exe = join(root, "target/debug", process.platform === "win32" ? "leyra-server.exe" : "leyra-server");

// LEYRA_PARITY_FEATURES=bun-services (with DRIZZLE_DATABASE_URL and MEILI_HOST set) runs the suite
// on the Bun deployment's Postgres and Meilisearch instead of SQLite.
const features = process.env.LEYRA_PARITY_FEATURES ? ["--features", process.env.LEYRA_PARITY_FEATURES] : [];
const build = Bun.spawnSync(["cargo", "build", "-q", "-p", "leyra-server", ...features], { cwd: root, stdout: "inherit", stderr: "inherit" });
if (build.exitCode !== 0) process.exit(build.exitCode ?? 1);

const port = 20000 + Math.floor(Math.random() * 20000);
const env: Record<string, string> = {
  ...(process.env as Record<string, string>),
  NODE_ENV: "test",
  LEYRA_DB: ":memory:",
  LEYRA_TEST_HOOKS: "1",
  LEYRA_DATA_DIR: join(root, "target/parity-data"),
  HOST: "127.0.0.1",
  API_PORT: String(port),
  SYNC_PORT: "0",
  STORAGE_DRIVER: "memory",
  JWT_SECRET: "parity-test-secret",
  LOG_REQUESTS: "0",
  APP_URL: "http://localhost:5173",
  CORS_ORIGINS: "http://localhost:5173",
  SEARCH_DEBOUNCE_MS: "50",
  LEYRA_PARITY_PORT: String(port)
};
// Bun loads the repo's .env (the Bun dev setup's Postgres and Meilisearch); the default run is on
// SQLite, so those only pass through when the services build was asked for.
if (!features.length) for (const k of ["DRIZZLE_DATABASE_URL", "POSTGRES_URL", "MEILI_HOST"]) delete env[k];
const server = Bun.spawn([exe], { cwd: root, env, stdout: "inherit", stderr: "inherit" });
const base = `http://127.0.0.1:${port}`;
let up = false;
for (let i = 0; i < 100 && !up; i++) {
  try {
    up = (await fetch(`${base}/health`)).ok;
  } catch {
    await Bun.sleep(100);
  }
}
if (!up) {
  server.kill();
  console.error("server did not start");
  process.exit(1);
}
const files = process.argv.slice(2);
const test = Bun.spawn(["bun", "test", "--timeout", "20000", ...(files.length ? files : [dir])], {
  cwd: root,
  env: { ...env, LEYRA_TEST_BASE_URL: base },
  stdout: "inherit",
  stderr: "inherit"
});
const code = await test.exited;
server.kill();
process.exit(code);
