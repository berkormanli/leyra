/**
 * Phase 0 / part B load client: real Yjs clients over the existing sync protocol, so the Rust
 * spike server and the current Bun backend are driven the same way.
 *
 *   bun spike/core-footprint/load.ts --target rust [--base http://127.0.0.1:3100]
 *   bun spike/core-footprint/load.ts --target bun  [--base http://localhost:3000]
 *        [--pages 10] [--clients 2] [--seconds 60] [--rate 10]
 *
 * Per page: client 0 fills an empty page with the 200-block fixture, the other clients join,
 * then they type `rate` keystrokes per second (alternating clients) for `seconds`.
 * At the end every client must hold identical blocks (and match the server where readable).
 * Prints one JSON line with throughput, relay latency and convergence.
 */
import * as Y from "yjs";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fromBase64, getBlocksArray, readBlocks, toBase64 } from "../../packages/shared/src/index";

const args = process.argv.slice(2);
const opt = (name: string, dflt: string) => {
  const i = args.indexOf(`--${name}`);
  return i >= 0 ? args[i + 1] : dflt;
};
const target = opt("target", "rust");
const base = opt("base", target === "rust" ? "http://127.0.0.1:3100" : "http://localhost:3000");
const pages = Number(opt("pages", "10"));
const clientsPerPage = Number(opt("clients", "2"));
const seconds = Number(opt("seconds", "60"));
const rate = Number(opt("rate", "10"));
const wsBase = base.replace(/^http/, "ws");

const fixture = JSON.parse(readFileSync(join(import.meta.dir, "..", "fixtures", "large.json"), "utf8")) as { updates: string[] };
const seedDoc = new Y.Doc();
for (const u of fixture.updates) Y.applyUpdate(seedDoc, fromBase64(u));
const seedState = Y.encodeStateAsUpdate(seedDoc);

/** Key-order-insensitive JSON (serde_json sorts object keys). */
const canonical = (v: unknown): string => {
  const sort = (x: unknown): unknown =>
    Array.isArray(x)
      ? x.map(sort)
      : x && typeof x === "object"
        ? Object.fromEntries(Object.keys(x as object).sort().map((k) => [k, sort((x as Record<string, unknown>)[k])]))
        : x;
  return JSON.stringify(sort(v));
};

// ---- auth + page creation for the current backend ------------------------------------------
let token = "";
const headers = () => ({ "content-type": "application/json", "x-leyra-client": "spike", ...(token ? { authorization: `Bearer ${token}` } : {}) });
const api = async (path: string, init: RequestInit = {}) => {
  const res = await fetch(`${base}/api/v1${path}`, { ...init, headers: { ...headers(), ...(init.headers ?? {}) } });
  if (!res.ok) throw new Error(`${init.method ?? "GET"} ${path} -> ${res.status} ${await res.text()}`);
  return res.json() as Promise<any>;
};

const createPages = async (): Promise<string[]> => {
  if (target === "rust") return Array.from({ length: pages }, () => crypto.randomUUID());
  const login = await api("/auth/login", { method: "POST", body: JSON.stringify({ email: "demo@leyra.dev", password: "leyra-demo" }) });
  token = login.accessToken ?? login.token ?? login.access_token;
  const ws = await api("/workspaces");
  const workspaceId = (ws.workspaces ?? ws)[0].id;
  const ids: string[] = [];
  for (let i = 0; i < pages; i++) {
    const page = await api("/pages", { method: "POST", body: JSON.stringify({ workspaceId, title: `Spike load ${i + 1}` }) });
    ids.push((page.page ?? page).id);
  }
  return ids;
};

// ---- clients ---------------------------------------------------------------------------------
interface Client {
  doc: Y.Doc;
  ws: WebSocket;
  ready: Promise<void>;
  received: number;
}

const latencies: number[] = [];
let sent = 0;
let errors = 0;

const connect = (pageId: string, index: number, pending: number[][]): Client => {
  const doc = new Y.Doc();
  const url = `${wsBase}/sync?docId=page:${pageId}${token ? `&token=${encodeURIComponent(token)}` : ""}`;
  const ws = new WebSocket(url);
  const client: Client = { doc, ws, ready: Promise.resolve(), received: 0 };
  client.ready = new Promise((resolve, reject) => {
    ws.onerror = () => reject(new Error(`ws error ${url}`));
    ws.onmessage = (ev) => {
      const msg = JSON.parse(String(ev.data));
      if (msg.type === "sync") {
        Y.applyUpdate(doc, fromBase64(msg.payload), "remote");
        if (msg.initial) resolve();
        else {
          client.received++;
          // relay latency: the oldest pending send from another client on this page
          for (let other = 0; other < pending.length; other++) {
            if (other !== index && pending[other].length) {
              latencies.push(performance.now() - pending[other].shift()!);
              break;
            }
          }
        }
      } else if (msg.type === "error") {
        errors++;
        console.error(`server error on ${pageId}: ${msg.message}`);
      }
    };
  });
  doc.on("update", (update: Uint8Array, origin: unknown) => {
    if (origin === "remote") return;
    ws.send(JSON.stringify({ type: "sync", payload: toBase64(update) }));
    sent++;
    if (clientsPerPage > 1) pending[index].push(performance.now());
  });
  return client;
};

const main = async () => {
  const ids = await createPages();
  const rooms: { id: string; clients: Client[]; pending: number[][] }[] = [];
  for (const id of ids) {
    const pending = Array.from({ length: clientsPerPage }, () => [] as number[]);
    const first = connect(id, 0, pending);
    await first.ready;
    if (getBlocksArray(first.doc).length < 200) {
      // fill the page; the seed update itself is not a keystroke, keep it out of latency stats
      Y.applyUpdate(first.doc, seedState);
      pending[0].length = 0;
      latencies.length = 0;
    }
    const clients = [first];
    for (let c = 1; c < clientsPerPage; c++) {
      const cl = connect(id, c, pending);
      await cl.ready;
      clients.push(cl);
    }
    rooms.push({ id, clients, pending });
  }
  await Bun.sleep(1000);
  latencies.length = 0;
  sent = 0;

  const started = performance.now();
  let tick = 0;
  const typed = "typing in leyra ";
  await new Promise<void>((resolve) => {
    const timer = setInterval(() => {
      for (const room of rooms) {
        const c = room.clients[tick % room.clients.length];
        c.doc.transact(() => {
          const blocks = getBlocksArray(c.doc);
          const t = blocks.get((tick * 37) % blocks.length).get("text") as Y.Text;
          t.insert(t.length, typed[tick % typed.length]);
        });
      }
      tick++;
      if (performance.now() - started >= seconds * 1000) {
        clearInterval(timer);
        resolve();
      }
    }, 1000 / rate);
  });
  await Bun.sleep(2000);

  let converged = 0;
  let serverMatches = 0;
  let serverChecked = 0;
  const finalViews: string[] = [];
  for (const room of rooms) {
    const views = room.clients.map((c) => canonical(readBlocks(c.doc)));
    if (views.every((v) => v === views[0])) converged++;
    finalViews.push(views[0]);
    for (const c of room.clients) c.ws.close();
  }
  if (target === "rust") {
    // every client has left: the server snapshotted and unloaded each room, so this reads SQLite
    await Bun.sleep(1000);
    for (let i = 0; i < rooms.length; i++) {
      const res = await fetch(`${base}/api/v1/pages/${rooms[i].id}/blocks`);
      const body = (await res.json()) as { blocks: unknown; open: boolean };
      serverChecked++;
      if (!body.open && canonical(body.blocks) === finalViews[i]) serverMatches++;
    }
  }
  latencies.sort((a, b) => a - b);
  const pct = (p: number) => (latencies.length ? Number(latencies[Math.min(latencies.length - 1, Math.floor(latencies.length * p))].toFixed(2)) : null);
  console.log(
    JSON.stringify({
      target,
      pages,
      clientsPerPage,
      seconds,
      updatesSent: sent,
      updatesPerSecond: Number((sent / seconds).toFixed(1)),
      relayLatencyMs: { p50: pct(0.5), p95: pct(0.95), p99: pct(0.99), max: pct(1) },
      converged: `${converged}/${rooms.length}`,
      serverMatches: target === "rust" ? `${serverMatches}/${serverChecked}` : "n/a",
      errors
    })
  );
  await Bun.sleep(500);
  process.exit(converged === rooms.length && errors === 0 ? 0 : 1);
};

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
