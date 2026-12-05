/**
 * Local development orchestrator: migrates the database, then runs the API + sync server (one Bun
 * process) with prefixed logs. Reads `.env` / `infra/.env` if present.
 *
 * The web app lives in pulsar-hub (`products/leyra`): `bun run build-web-hub` builds it into
 * apps/backend/web, which the API then serves on :3000 (LEYRA_WEB_DIR). For UI work run the Hub's
 * dev server instead (`pnpm --filter @pulsar/leyra dev` in pulsar-hub, :5180, proxies to :3000).
 *
 *   bun run dev            # migrate + start the API + sync server
 *   bun run dev --seed     # also load demo data (demo@leyra.dev / leyra-demo)
 */
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

const root = join(import.meta.dir, "..");

const loadEnvFile = (path: string) => {
  if (!existsSync(path)) return;
  for (const line of readFileSync(path, "utf8").split("\n")) {
    const m = line.match(/^\s*([A-Z0-9_]+)\s*=\s*(.*)\s*$/);
    if (m && process.env[m[1]] === undefined) process.env[m[1]] = m[2].replace(/^["']|["']$/g, "");
  }
};
loadEnvFile(join(root, ".env"));
loadEnvFile(join(root, "infra/.env"));

// infra/.env targets docker hostnames; rewrite them for host-side development.
for (const key of ["POSTGRES_URL", "DRIZZLE_DATABASE_URL", "MEILI_HOST", "MINIO_ENDPOINT"]) {
  const value = process.env[key];
  if (value) process.env[key] = value.replace("@postgres:", "@localhost:").replace("//meilisearch:", "//localhost:").replace("//minio:", "//localhost:");
}

const run = (name: string, color: string, cmd: string[], cwd: string) => {
  const proc = Bun.spawn(cmd, { cwd, env: process.env, stdout: "pipe", stderr: "pipe" });
  const prefix = `\x1b[${color}m[${name}]\x1b[0m `;
  const pump = async (stream: ReadableStream<Uint8Array>, out: NodeJS.WriteStream) => {
    const decoder = new TextDecoder();
    let buf = "";
    for await (const chunk of stream) {
      buf += decoder.decode(chunk, { stream: true });
      const lines = buf.split("\n");
      buf = lines.pop() ?? "";
      for (const line of lines) out.write(prefix + line + "\n");
    }
  };
  void pump(proc.stdout, process.stdout);
  void pump(proc.stderr, process.stderr);
  return proc;
};

const migrate = Bun.spawnSync(["bun", "src/migrate.ts"], { cwd: join(root, "packages/db"), env: process.env, stdout: "inherit", stderr: "inherit" });
if (migrate.exitCode !== 0) {
  console.error("migrations failed — is Postgres running and DRIZZLE_DATABASE_URL set?");
  process.exit(1);
}
if (process.argv.includes("--seed")) {
  Bun.spawnSync(["bun", "seeds/seed.ts"], { cwd: join(root, "packages/db"), env: process.env, stdout: "inherit", stderr: "inherit" });
}

const webDir = join(root, "apps/backend/web");
if (!process.env.LEYRA_WEB_DIR && existsSync(join(webDir, "index.html"))) process.env.LEYRA_WEB_DIR = webDir;
if (!process.env.LEYRA_WEB_DIR) {
  console.warn("no web app build: run `bun run build-web-hub` (pulsar-hub next to this repo) to serve it on :3000");
}

const procs = [run("api+sync", "36", ["bun", "--watch", "src/main.ts"], join(root, "apps/backend"))];

const stop = () => {
  for (const p of procs) p.kill();
  process.exit(0);
};
process.on("SIGINT", stop);
process.on("SIGTERM", stop);
await Promise.race(procs.map((p) => p.exited));
stop();
