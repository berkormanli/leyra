/** Serves site/ for local preview: `bun site/_src/serve.ts` (PORT defaults to 4321). */
import { join, normalize } from "node:path";

const root = join(import.meta.dir, "..");
const port = Number(process.env.SITE_PORT || 4321);

Bun.serve({
  port,
  async fetch(req) {
    const url = new URL(req.url);
    let path = decodeURIComponent(url.pathname);
    if (path.endsWith("/")) path += "index.html";
    const file = normalize(join(root, path));
    if (!file.startsWith(root) || file.includes(`${root}/_src`)) return new Response("Not found", { status: 404 });
    const f = Bun.file(file);
    if (await f.exists()) return new Response(f);
    return new Response("Not found", { status: 404 });
  }
});

console.log(`site: http://localhost:${port}`);
