/**
 * Test preload (bunfig.toml): test-safe environment, migrations for the optional integration DB,
 * and resolver shims so frontend modules (Svelte components, SvelteKit `$env`/`$lib`) load under `bun test`.
 */
import { plugin } from "bun";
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

const frontendLib = join(root, "apps/frontend/src/lib");

plugin({
  name: "leyra-test-shims",
  setup(build) {
    const env = `export const PUBLIC_API_BASE = ""; export const PUBLIC_SYNC_URL = ""; export const env = { PUBLIC_API_BASE: "", PUBLIC_SYNC_URL: "" };`;
    for (const specifier of ["$env/static/public", "$env/dynamic/public"]) {
      build.module(specifier, () => ({ contents: env, loader: "js" }));
    }
    const app = `export const browser = false; export const dev = true; export const goto = async () => {}; export const invalidateAll = async () => {}; export const page = { subscribe: (fn) => { fn({ url: new URL("http://localhost/"), params: {} }); return () => {}; } };`;
    for (const specifier of ["$app/environment", "$app/navigation", "$app/stores"]) {
      build.module(specifier, () => ({ contents: app, loader: "js" }));
    }
    build.onResolve({ filter: /^\$lib(\/.*)?$/ }, (args) => {
      const rest = args.path.slice(4);
      const target = join(frontendLib, rest);
      const candidates = [target, `${target}.ts`, `${target}.js`, join(target, "index.ts")];
      const found = candidates.find((c) => /\.(ts|js|svelte)$/.test(c) && Bun.file(c).size > 0) ?? `${target}.ts`;
      return { path: found };
    });
    build.onLoad({ filter: /\.svelte$/ }, async (args) => {
      const { compile } = await import("svelte/compiler");
      const source = await Bun.file(args.path).text();
      // Mirror vitePreprocess: transpile `lang="ts"` scripts, keeping value imports used only by the template.
      const ts = (await import("typescript")).default;
      const stripped = source.replace(/<script([^>]*)lang="ts"([^>]*)>([\s\S]*?)<\/script>/g, (_m, a, b, code) => {
        const out = ts.transpileModule(code, {
          compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext, verbatimModuleSyntax: true }
        });
        return `<script${a}${b}>${out.outputText}</script>`;
      });
      const result = compile(stripped, { filename: args.path, generate: "ssr", css: "injected" } as never);
      return { contents: result.js.code, loader: "js" };
    });
  }
});
