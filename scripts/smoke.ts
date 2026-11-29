/**
 * Smoke test for a running stack (compose or `bun run dev`):
 * health checks for api/sync/meili/minio, then sign-up → workspace → page → sync socket → search.
 *
 *   bun run stack:smoke   (API_URL / SYNC_URL / MEILI_URL / MINIO_URL override defaults)
 */
const API = process.env.API_URL ?? "http://localhost:3000";
const SYNC = process.env.SYNC_URL ?? "ws://localhost:3001";
const MEILI = process.env.MEILI_URL ?? "http://localhost:7700";
const MINIO = process.env.MINIO_URL ?? "http://localhost:9000";
const optional = new Set((process.env.SMOKE_OPTIONAL ?? "").split(",").filter(Boolean));

let failures = 0;
const check = async (name: string, fn: () => Promise<unknown>, soft = false) => {
  const started = performance.now();
  try {
    const detail = await fn();
    console.log(`✔ ${name} (${Math.round(performance.now() - started)}ms)${detail ? ` — ${typeof detail === "string" ? detail : JSON.stringify(detail)}` : ""}`);
  } catch (err) {
    const mark = soft || optional.has(name) ? "⚠" : "✘";
    console.log(`${mark} ${name}: ${(err as Error).message}`);
    if (mark === "✘") failures++;
  }
};

const ok = async (res: Response) => {
  if (!res.ok) throw new Error(`${res.status} ${await res.text()}`);
  return res;
};

await check("api /health", async () => (await (await ok(await fetch(`${API}/health`))).json()).checks);
await check("sync /health", async () => (await (await ok(await fetch(`${SYNC.replace(/^ws/, "http")}/health`))).json()).status);
await check("meilisearch /health", async () => (await (await ok(await fetch(`${MEILI}/health`))).json()).status, true);
await check("minio live", async () => (await ok(await fetch(`${MINIO}/minio/health/live`))).status, true);

const email = `smoke-${Date.now()}@test.leyra`;
let token = "";
let workspaceId = "";
let pageId = "";

await check("register", async () => {
  const res = await ok(await fetch(`${API}/api/v1/auth/register`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ email, password: "smoke-password-1" }) }));
  token = (await res.json()).token;
});
const auth = () => ({ authorization: `Bearer ${token}`, "content-type": "application/json" });

await check("create workspace", async () => {
  const res = await ok(await fetch(`${API}/api/v1/workspaces`, { method: "POST", headers: auth(), body: JSON.stringify({ name: "Smoke" }) }));
  workspaceId = (await res.json()).id;
});

await check("create page", async () => {
  const res = await ok(await fetch(`${API}/api/v1/pages`, { method: "POST", headers: auth(), body: JSON.stringify({ workspaceId, title: "Smoke page", markdown: "smoketest-keyword" }) }));
  pageId = (await res.json()).id;
});

await check("sync websocket", () =>
  new Promise((resolve, reject) => {
    const ws = new WebSocket(`${SYNC}/sync?docId=page:${pageId}&token=${token}`);
    const timer = setTimeout(() => reject(new Error("no initial sync within 5s")), 5000);
    ws.onmessage = (ev) => {
      const msg = JSON.parse(String(ev.data));
      if (msg.type === "sync" && msg.initial) {
        clearTimeout(timer);
        ws.close();
        resolve(`initial state ${msg.payload.length} b64 chars`);
      }
    };
    ws.onerror = () => reject(new Error("websocket error"));
  })
);

await check(
  "search",
  async () => {
    for (let i = 0; i < 10; i++) {
      const res = await ok(await fetch(`${API}/api/v1/search?q=smoketest-keyword&workspaceId=${workspaceId}`, { headers: auth() }));
      const body = await res.json();
      if (body.hits?.length) return `${body.hits.length} hit(s)`;
      await Bun.sleep(1000);
    }
    throw new Error("page not indexed within 10s");
  },
  true
);

await check(
  "file signing",
  async () => {
    const res = await ok(await fetch(`${API}/api/v1/files/sign`, { method: "POST", headers: auth(), body: JSON.stringify({ workspaceId, filename: "smoke.txt", mime: "text/plain", size: 5 }) }));
    const signed = await res.json();
    const put = await fetch(signed.url, { method: "PUT", headers: signed.headers, body: "hello" });
    if (!put.ok) throw new Error(`upload to storage failed: ${put.status}`);
    await ok(await fetch(`${API}/api/v1/files/metadata`, { method: "POST", headers: auth(), body: JSON.stringify({ workspaceId, key: signed.key }) }));
    return "upload + finalize";
  },
  true
);

console.log(failures === 0 ? "\nsmoke: OK" : `\nsmoke: ${failures} failure(s)`);
process.exit(failures === 0 ? 0 : 1);
