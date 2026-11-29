import { describe, it, expect } from "bun:test";
import { get } from "svelte/store";
import * as Y from "yjs";
import { createBlock, fromBase64, readBlocks, reconcileBlocks, toBase64, type ClientMessage, type ServerMessage } from "@leyra/shared";
import { createTransport, type Transport } from "../src/lib/editor/y-transport";
import { createCollab } from "../src/lib/editor/collab";
import { writable } from "svelte/store";

class FakeSocket {
  static instances: FakeSocket[] = [];
  readyState = 0;
  sent: string[] = [];
  onopen: (() => void) | null = null;
  onmessage: ((ev: { data: string }) => void) | null = null;
  onclose: ((ev: { code: number }) => void) | null = null;
  onerror: (() => void) | null = null;
  constructor(public url: string) {
    FakeSocket.instances.push(this);
  }
  send(data: string) {
    this.sent.push(data);
  }
  close() {
    this.readyState = 3;
    this.onclose?.({ code: 1000 });
  }
  open() {
    this.readyState = 1;
    this.onopen?.();
  }
  receive(msg: ServerMessage) {
    this.onmessage?.({ data: JSON.stringify(msg) });
  }
}

describe("sync transport", () => {
  it("connects with doc id + token, reports status and reconnects with backoff", async () => {
    FakeSocket.instances = [];
    const transport = createTransport({
      url: "ws://sync/sync",
      docId: "6f1c1c7e-58d7-4c41-9a39-0b9d3c2a8d10",
      getToken: () => "tok",
      WebSocketImpl: FakeSocket as unknown as typeof WebSocket,
      maxBackoffMs: 10
    });
    const received: ServerMessage[] = [];
    transport.connect((m) => received.push(m));
    await Bun.sleep(1);
    const ws = FakeSocket.instances[0];
    expect(ws.url).toBe("ws://sync/sync?docId=page%3A6f1c1c7e-58d7-4c41-9a39-0b9d3c2a8d10&token=tok");
    expect(get(transport.status)).toBe("connecting");
    expect(transport.send({ type: "ping" })).toBe(false);
    ws.open();
    expect(get(transport.status)).toBe("online");
    expect(transport.send({ type: "ping" })).toBe(true);
    ws.receive({ type: "pong", serverTime: 1 });
    expect(received).toEqual([{ type: "pong", serverTime: 1 }]);
    ws.onclose?.({ code: 1006 });
    expect(get(transport.status)).toBe("offline");
    await Bun.sleep(30);
    expect(FakeSocket.instances.length).toBe(2);
    transport.disconnect();
  });
});

/** In-memory transport pair wired through a fake "server" doc, mirroring the sync protocol. */
const fakeServer = () => {
  const serverDoc = new Y.Doc();
  const clients: Array<(m: ServerMessage) => void> = [];
  const makeTransport = (): Transport => {
    let handler: ((m: ServerMessage) => void) | null = null;
    const status = writable<"connecting" | "online" | "offline" | "denied">("connecting");
    return {
      url: "memory://",
      status,
      connect: (h) => {
        handler = h;
        clients.push(h);
        status.set("online");
        queueMicrotask(() => {
          h({ type: "ready", docId: "page:x", clientId: `c${clients.length}`, role: "editor", readOnly: false, persistent: true });
          h({ type: "sync", initial: true, payload: toBase64(Y.encodeStateAsUpdate(serverDoc)), stateVector: toBase64(Y.encodeStateVector(serverDoc)) });
        });
      },
      disconnect: () => status.set("offline"),
      send: (msg: ClientMessage) => {
        if (msg.type === "sync") {
          Y.applyUpdate(serverDoc, fromBase64(msg.payload));
          for (const c of clients) if (c !== handler) c({ type: "sync", payload: msg.payload });
        }
        return true;
      }
    };
  };
  return { serverDoc, makeTransport };
};

describe("collab binding", () => {
  it("syncs block edits between two clients and supports undo", async () => {
    const server = fakeServer();
    reconcileBlocks(server.serverDoc, [createBlock("paragraph", { text: "from server" })]);
    const a = await createCollab({ docId: "page:x", transport: server.makeTransport(), persist: false });
    const b = await createCollab({ docId: "page:x", transport: server.makeTransport(), persist: false });
    await Bun.sleep(5);
    expect(get(a.synced)).toBe(true);
    expect(get(a.blocks).map((x) => x.props.text)).toEqual(["from server"]);

    a.apply([...a.current(), createBlock("todo", { text: "from A", done: false })]);
    expect(get(b.blocks).map((x) => x.props.text)).toEqual(["from server", "from A"]);
    expect(readBlocks(server.serverDoc)).toHaveLength(2);

    a.undo();
    expect(get(a.blocks)).toHaveLength(1);
    expect(get(b.blocks)).toHaveLength(1);
    a.redo();
    expect(get(b.blocks)).toHaveLength(2);
    a.destroy();
    b.destroy();
  });
});
