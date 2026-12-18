/**
 * Phase 0 / part D data: the same content the GPUI prototype shows, in the current backend.
 *   - a page with the 200-block fixture
 *   - a database with 5,000 entries (status, priority, estimate, owner, due, done)
 *
 *   bun spike/tauri-baseline/seed.ts [--base http://localhost:3000]
 * Prints the page and database URLs of the restored SvelteKit app.
 */
import * as Y from "yjs";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fromBase64, readBlocks } from "../../packages/shared/src/index";

const args = process.argv.slice(2);
const base = args.includes("--base") ? args[args.indexOf("--base") + 1] : "http://localhost:3000";
let token = "";
const api = async (path: string, init: RequestInit = {}) => {
  const res = await fetch(`${base}/api/v1${path}`, {
    ...init,
    headers: { "content-type": "application/json", "x-leyra-client": "spike", ...(token ? { authorization: `Bearer ${token}` } : {}) }
  });
  if (!res.ok) throw new Error(`${init.method ?? "GET"} ${path} -> ${res.status} ${await res.text()}`);
  return res.json() as Promise<any>;
};

const login = await api("/auth/login", { method: "POST", body: JSON.stringify({ email: "demo@leyra.dev", password: "leyra-demo" }) });
token = login.accessToken ?? login.token;
const workspaces = await api("/workspaces");
const workspaceId = (workspaces.workspaces ?? workspaces)[0].id;

const fixture = JSON.parse(readFileSync(join(import.meta.dir, "..", "fixtures", "large.json"), "utf8")) as { updates: string[] };
const doc = new Y.Doc();
for (const u of fixture.updates) Y.applyUpdate(doc, fromBase64(u));
const blocks = readBlocks(doc).map((b) => ({ ...b, id: crypto.randomUUID() }));
const page = await api("/pages", { method: "POST", body: JSON.stringify({ workspaceId, title: "Spike page (200 blocks)", blocks }) });
const pageId = (page.page ?? page).id;

const db = await api("/databases", { method: "POST", body: JSON.stringify({ workspaceId, name: "Spike database (5,000 entries)" }) });
const dbId = (db.database ?? db).id;
const statuses = ["Backlog", "Todo", "In progress", "Review", "Done"];
const owners = ["Berk", "Ada", "Linus", "Grace", "Ken", "Barbara"];
const prop = async (name: string, type: string, config: unknown = {}) =>
  (await api(`/databases/${dbId}/properties`, { method: "POST", body: JSON.stringify({ name, type, config }) })).property ?? null;
await prop("Status", "select", { options: statuses.map((s) => ({ id: s, name: s })) });
await prop("Priority", "number");
await prop("Estimate (h)", "number");
await prop("Owner", "text");
await prop("Due", "date");
await prop("Done", "checkbox");

let seed = 0x5eedn;
const next = () => {
  seed ^= (seed << 13n) & 0xffffffffffffffffn;
  seed ^= seed >> 7n;
  seed ^= (seed << 17n) & 0xffffffffffffffffn;
  return seed;
};
const started = performance.now();
const queue = Array.from({ length: 5000 }, (_, i) => i);
const worker = async () => {
  for (let i = queue.shift(); i !== undefined; i = queue.shift()) {
    const r = next();
    const n = (shift: bigint, mod: bigint) => Number((r >> shift) % mod);
    await api(`/databases/${dbId}/entries`, {
      method: "POST",
      body: JSON.stringify({
        title: `Entry ${i + 1} — ${["sync", "offline", "search", "files", "views", "mcp"][n(0n, 6n)]}`,
        values: {
          Status: statuses[n(8n, 5n)],
          Priority: n(16n, 5n) + 1,
          "Estimate (h)": n(24n, 400n) / 10,
          Owner: owners[n(32n, 6n)],
          Due: `2027-${String(n(40n, 12n) + 1).padStart(2, "0")}-${String(n(48n, 28n) + 1).padStart(2, "0")}`,
          Done: n(56n, 3n) === 0
        }
      })
    });
  }
};
await Promise.all(Array.from({ length: 8 }, worker));
console.log(JSON.stringify({ workspaceId, pageId, dbId, entriesSeconds: Number(((performance.now() - started) / 1000).toFixed(1)) }));
