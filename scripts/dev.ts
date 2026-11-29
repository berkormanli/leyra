/**
 * Local development orchestrator: migrates the database, then runs the API + sync server (one Bun
 * process) and the SvelteKit dev server with prefixed logs. Reads `.env` / `infra/.env` if present.
 *
 *   bun run dev            # migrate + start everything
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

const procs = [
  run("api+sync", "36", ["bun", "--watch", "src/main.ts"], join(root, "apps/backend")),
  run("web", "35", ["bunx", "vite", "dev", "--port", "5173", "--strictPort"], join(root, "apps/frontend"))
];

const stop = () => {
  for (const p of procs) p.kill();
  process.exit(0);
};
process.on("SIGINT", stop);
process.on("SIGTERM", stop);
await Promise.race(procs.map((p) => p.exited));
stop();
