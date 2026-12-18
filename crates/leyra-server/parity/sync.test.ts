import { it, expect, beforeAll, afterAll } from "bun:test";
import * as Y from "yjs";
import { createBlock, fromBase64, readBlocks, reconcileBlocks, toBase64, type ServerMessage } from "@leyra/shared";
import { addMember, BASE_URL, call, createWorkspace, describeDb, registerUser, WS_URL, type TestUser } from "./helpers";

// parity: the Bun suite started its own sync server and reached into docStore/sql; here the sync
// endpoint is served on the API port and the internals are test hooks (routes/pages.rs).
const sync = {
  /** createSyncServer({ snapshotEveryUpdates, snapshotIntervalMs, roomIdleMs }) */
  configure: (options: Record<string, number>) => call("POST", "/__test/sync/options", { body: options }),
  flush: () => call("POST", "/__test/sync/flush"),
  stop: () => call("POST", "/__test/sync/flush")
};
const pageDoc = async (pageId: string) =>
  (await call("GET", `/__test/pages/${pageId}/doc`)).data as {
    state: string;
    seq: number;
    blocks: any[];
    snapshot: any;
    updates: number;
  };
const docStore = {
  load: async (_kind: "page", pageId: string) => ({ state: fromBase64((await pageDoc(pageId)).state) }),
  readPageBlocks: async (pageId: string) => (await pageDoc(pageId)).blocks,
  append: async (_kind: "page", pageId: string, update: Uint8Array, clientId: string): Promise<number> =>
    (await call("POST", `/__test/pages/${pageId}/append`, { body: { update: toBase64(update), clientId } })).data.seq,
  commitSnapshot: async (_kind: "page", pageId: string, doc: Y.Doc, seq: number) =>
    (await call("POST", `/__test/pages/${pageId}/commit`, { body: { state: toBase64(Y.encodeStateAsUpdate(doc)), seq } })).data.committed
};
const countUpdates = async (pageId: string) => (await pageDoc(pageId)).updates;
const deleteUpdates = (pageId: string) => call("DELETE", `/__test/pages/${pageId}/updates`);

interface Client {
  ws: WebSocket;
  doc: Y.Doc;
  messages: ServerMessage[];
  waitFor: (pred: (m: ServerMessage) => boolean, timeoutMs?: number) => Promise<ServerMessage>;
  close: () => void;
}

const connect = (docId: string, token: string | null): Promise<Client> =>
  new Promise((resolve, reject) => {
    const qs = new URLSearchParams({ docId, ...(token ? { token } : {}) });
    const ws = new WebSocket(`${WS_URL}/sync?${qs}`);
    const doc = new Y.Doc();
    const messages: ServerMessage[] = [];
    const waiters: Array<{ pred: (m: ServerMessage) => boolean; resolve: (m: ServerMessage) => void }> = [];
    doc.on("update", (update: Uint8Array, origin: unknown) => {
      if (origin === "remote") return;
      if (ws.readyState === WebSocket.OPEN) ws.send(JSON.stringify({ type: "sync", payload: toBase64(update) }));
    });
    ws.onmessage = (ev) => {
      const msg = JSON.parse(String(ev.data)) as ServerMessage;
      messages.push(msg);
      if (msg.type === "sync") Y.applyUpdate(doc, fromBase64(msg.payload), "remote");
      for (const w of [...waiters]) {
        if (w.pred(msg)) {
          waiters.splice(waiters.indexOf(w), 1);
          w.resolve(msg);
        }
      }
    };
    const client: Client = {
      ws,
      doc,
      messages,
      waitFor: (pred, timeoutMs = 3000) => {
        const existing = messages.find(pred);
        if (existing) return Promise.resolve(existing);
        return new Promise((res, rej) => {
          const timer = setTimeout(() => rej(new Error("timed out waiting for message")), timeoutMs);
          waiters.push({ pred, resolve: (m) => (clearTimeout(timer), res(m)) });
        });
      },
      close: () => ws.close()
    };
    ws.onopen = () => resolve(client);
    ws.onerror = () => reject(new Error("websocket error"));
    ws.onclose = (ev) => {
      if (messages.length === 0) reject(new Error(`closed ${ev.code}`));
    };
  });

const waitUntil = async (fn: () => boolean | Promise<boolean>, timeoutMs = 3000) => {
  const start = Date.now();
  while (!(await fn())) {
    if (Date.now() - start > timeoutMs) throw new Error("condition not met in time");
    await Bun.sleep(20);
  }
};

describeDb("sync server", () => {
  let owner: TestUser;
  let viewer: TestUser;
  let outsider: TestUser;
  let pageId: string;

  beforeAll(async () => {
    await sync.configure({ snapshotEveryUpdates: 3, snapshotIntervalMs: 60_000, roomIdleMs: 50 });
    owner = await registerUser("syncowner");
    viewer = await registerUser("syncviewer");
    outsider = await registerUser("syncoutsider");
    const ws = await createWorkspace(owner);
    await addMember(owner, ws.id, viewer, "viewer");
    pageId = (await call("POST", "/api/v1/pages", { token: owner.token, body: { workspaceId: ws.id, title: "Live", markdown: "hello" } })).data.id;
    await Bun.sleep(100); // let LISTEN subscribe (parity: kept; notices are in-process)
  });

  afterAll(async () => {
    await sync.stop();
  });

  it("rejects unauthenticated and unauthorised connections", async () => {
    const noToken = await fetch(`${BASE_URL}/sync?docId=page:${pageId}`, { headers: { upgrade: "websocket" } });
    expect(noToken.status).toBe(401);
    const stranger = await fetch(`${BASE_URL}/sync?docId=page:${pageId}&token=${outsider.token}`, { headers: { upgrade: "websocket" } });
    expect(stranger.status).toBe(404);
    const bad = await fetch(`${BASE_URL}/sync?docId=nope`);
    expect(bad.status).toBe(400);
    const health = await (await fetch(`${BASE_URL}/health`)).json();
    expect(health.status).toBe("ok");
  });

  it("recovers stored content, relays edits between clients and persists deltas", async () => {
    const a = await connect(`page:${pageId}`, owner.token);
    const b = await connect(`page:${pageId}`, owner.token);
    await a.waitFor((m) => m.type === "sync" && Boolean(m.initial));
    await b.waitFor((m) => m.type === "sync" && Boolean(m.initial));
    expect(readBlocks(a.doc).map((x) => x.props.text)).toEqual(["hello"]);

    const blocks = readBlocks(a.doc);
    reconcileBlocks(a.doc, [{ ...blocks[0], props: { text: "hello world" } }, createBlock("todo", { text: "ship it", done: false })]);
    await waitUntil(() => readBlocks(b.doc).length === 2);
    expect(readBlocks(b.doc).map((x) => x.props.text)).toEqual(["hello world", "ship it"]);

    await waitUntil(async () => (await countUpdates(pageId)) >= 1);
    a.close();
    b.close();
    await sync.flush();
    const stored = await docStore.readPageBlocks(pageId);
    expect(stored.map((x) => x.props.text)).toEqual(["hello world", "ship it"]);
    const page = await pageDoc(pageId);
    expect(page.snapshot.plaintext).toBe("hello world\nship it");
  });

  it("merges offline edits sent after reconnect", async () => {
    const offline = new Y.Doc();
    Y.applyUpdate(offline, (await docStore.load("page", pageId)).state);
    reconcileBlocks(offline, [...readBlocks(offline), createBlock("paragraph", { text: "written offline" })]);
    const c = await connect(`page:${pageId}`, owner.token);
    const initial = (await c.waitFor((m) => m.type === "sync" && Boolean(m.initial))) as Extract<ServerMessage, { type: "sync" }>;
    const diff = Y.encodeStateAsUpdate(offline, fromBase64(initial.stateVector!));
    const watcher = await connect(`page:${pageId}`, owner.token);
    await watcher.waitFor((m) => m.type === "sync" && Boolean(m.initial));
    c.ws.send(JSON.stringify({ type: "sync", payload: toBase64(diff) }));
    // Other clients receive the merged offline edit, and it is persisted.
    await waitUntil(() => readBlocks(watcher.doc).some((x) => x.props.text === "written offline"));
    await waitUntil(async () => (await docStore.readPageBlocks(pageId)).some((x) => x.props.text === "written offline"));
    c.close();
    watcher.close();
  });

  it("keeps viewers read-only and stamps awareness with the authenticated identity", async () => {
    const editor = await connect(`page:${pageId}`, owner.token);
    const reader = await connect(`page:${pageId}`, viewer.token);
    const ready = (await reader.waitFor((m) => m.type === "ready")) as Extract<ServerMessage, { type: "ready" }>;
    expect(ready.readOnly).toBe(true);
    await reader.waitFor((m) => m.type === "sync" && Boolean(m.initial));
    reconcileBlocks(reader.doc, [createBlock("paragraph", { text: "vandalism" })]);
    await reader.waitFor((m) => m.type === "error");

    reader.ws.send(JSON.stringify({ type: "awareness", payload: { clientId: "spoofed", user: { id: owner.id, name: "Owner", color: "#000" }, blockId: "b1" } }));
    const aw = (await editor.waitFor((m) => m.type === "awareness" && m.states.length > 0)) as Extract<ServerMessage, { type: "awareness" }>;
    expect(aw.states[0].user.id).toBe(viewer.id);
    expect(aw.states[0].clientId).toBe(ready.clientId);
    expect(aw.states[0].blockId).toBe("b1");

    reader.close();
    const removed = (await editor.waitFor((m) => m.type === "awareness" && (m.removed?.length ?? 0) > 0)) as Extract<ServerMessage, { type: "awareness" }>;
    expect(removed.removed).toEqual([ready.clientId]);
    expect((await docStore.readPageBlocks(pageId)).some((x) => x.props.text === "vandalism")).toBe(false);
    editor.close();
  });

  it("pushes REST block writes and metadata changes to live clients", async () => {
    const live = await connect(`page:${pageId}`, owner.token);
    await live.waitFor((m) => m.type === "sync" && Boolean(m.initial));
    await call("POST", `/api/v1/pages/${pageId}/blocks`, { token: owner.token, body: { blocks: [{ type: "quote", props: { text: "from REST" } }] } });
    await waitUntil(() => readBlocks(live.doc).some((x) => x.props.text === "from REST"), 4000);
    await call("PATCH", `/api/v1/pages/${pageId}`, { token: owner.token, body: { title: "Renamed live" } });
    const changed = await live.waitFor((m) => m.type === "doc_changed", 4000);
    expect(changed.type).toBe("doc_changed");
    live.close();
  });

  it("relays view selection with the actor in database rooms", async () => {
    const ws = await createWorkspace(owner, "Views");
    const database = (await call("POST", "/api/v1/databases", { token: owner.token, body: { workspaceId: ws.id, name: "D" } })).data;
    const one = await connect(`db:${database.id}`, owner.token);
    const two = await connect(`db:${database.id}`, owner.token);
    await one.waitFor((m) => m.type === "ready");
    await two.waitFor((m) => m.type === "ready");
    one.ws.send(JSON.stringify({ type: "view_select", viewId: "v-1" }));
    const msg = (await two.waitFor((m) => m.type === "view_select")) as Extract<ServerMessage, { type: "view_select" }>;
    expect(msg.actorId).toBe(owner.id);
    expect(msg.serverTime).toBeNumber();
    await call("POST", `/api/v1/databases/${database.id}/entries`, { token: owner.token, body: { title: "row" } });
    const changed = (await two.waitFor((m) => m.type === "doc_changed", 4000)) as Extract<ServerMessage, { type: "doc_changed" }>;
    expect(changed.reason).toBe("entries");
    one.ws.send(JSON.stringify({ type: "ping" }));
    await one.waitFor((m) => m.type === "pong");
    one.close();
    two.close();
  });
});

describeDb("doc store", () => {
  it("allocates monotonically increasing seqs even after compaction", async () => {
    const owner = await registerUser("seq");
    const ws = await createWorkspace(owner);
    const page = (await call("POST", "/api/v1/pages", { token: owner.token, body: { workspaceId: ws.id } })).data;
    const doc = new Y.Doc();
    Y.applyUpdate(doc, (await docStore.load("page", page.id)).state);
    const seqs: number[] = [];
    doc.on("update", async (u: Uint8Array) => seqs.push(await docStore.append("page", page.id, u, "test")));
    reconcileBlocks(doc, [createBlock("paragraph", { text: "a" })]);
    reconcileBlocks(doc, [createBlock("paragraph", { text: "b" })]);
    await waitUntil(() => seqs.length === 2);
    await docStore.commitSnapshot("page", page.id, doc, Math.max(...seqs));
    await deleteUpdates(page.id);
    const next = await docStore.append("page", page.id, Y.encodeStateAsUpdate(doc), "test");
    expect(next).toBeGreaterThan(Math.max(...seqs));
  });
});
