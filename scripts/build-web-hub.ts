/**
 * Builds the React web app from the pulsar-hub repository (`products/leyra`, package @pulsar/leyra)
 * and copies its static build to apps/backend/web, which the API serves with LEYRA_WEB_DIR.
 *
 *   bun run build-web-hub                     # pulsar-hub next to this repo (../pulsar-hub)
 *   HUB_REPO=/path/to/pulsar-hub bun run build-web-hub
 */
import { $ } from "bun";
import { cp, mkdir, rm } from "node:fs/promises";
import { existsSync } from "node:fs";
import { join, resolve } from "node:path";

const root = resolve(import.meta.dir, "..");
const hub = resolve(root, process.env.HUB_REPO ?? "../pulsar-hub");
const dist = join(hub, "products/leyra/dist");
const target = join(root, "apps/backend/web");

if (!existsSync(join(hub, "products/leyra/package.json"))) {
  console.error(`no products/leyra in ${hub}; set HUB_REPO to the pulsar-hub checkout`);
  process.exit(1);
}

// Run pnpm inside the hub checkout: from here it would read this repo's packageManager (bun).
const pnpm = (args: string[]) => $`pnpm ${args}`.cwd(hub);
if ((await pnpm(["install", "--frozen-lockfile"]).nothrow()).exitCode !== 0) await pnpm(["install"]);
await pnpm(["--filter", "@pulsar/leyra", "typecheck"]);
await pnpm(["--filter", "@pulsar/leyra", "build"]);

await rm(target, { recursive: true, force: true });
await mkdir(target, { recursive: true });
await cp(dist, target, { recursive: true });
console.log(`copied ${dist} -> ${target}\nrun the API with LEYRA_WEB_DIR=${target}`);
