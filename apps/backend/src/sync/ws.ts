import type { Server, ServerWebSocket, WebSocketHandler } from "bun";
import * as Y from "yjs";
import {
  canEdit,
  colorForUser,
  fromBase64,
  parseClientMessage,
  parseDocId,
  toBase64,
  type AwarenessState,
  type DocKind,
  type ParsedDocId,
  type Role,
  type ServerMessage
} from "@leyra/shared";
import { config } from "../config";
import { sql } from "../db";
import { HttpError, parseCookies } from "../http";
import { logger } from "../logger";
import { ACCESS_COOKIE, authenticateToken, type AuthContext } from "../modules/auth/middleware";
import { permissionsService } from "../modules/permissions/service";
import { docStore, type DocStore, type PersistedKind } from "../modules/docs/store";
import { ROOM_CHANNEL, type RoomNotice } from "../modules/events";

export interface ConnData {
  connId: string;
  room: string;
  kind: DocKind;
  id: string;
  userId: string;
  name: string;
  role: Role;
  readOnly: boolean;
  lastAwarenessAt: number;
}

type Conn = ServerWebSocket<ConnData>;

interface Room {
  key: string;
  kind: DocKind;
  id: string;
  persistent: boolean;
  doc: Y.Doc | null;
  ready: Promise<void>;
  conns: Set<Conn>;
  awareness: Map<string, AwarenessState>;
  /** Highest delta seq applied to `doc`. */
  seq: number;
  /** Seq folded into the last committed snapshot. */
  snapshotSeq: number;
  updatesSinceSnapshot: number;
  dirty: boolean;
  lastActorId: string | null;
  persistQueue: Promise<unknown>;
  snapshotTimer: ReturnType<typeof setInterval> | null;
  quietTimer: ReturnType<typeof setTimeout> | null;
  idleTimer: ReturnType<typeof setTimeout> | null;
  lastViewSelect: string | null;
}

export type AccessResolver = (doc: ParsedDocId, auth: AuthContext) => Promise<{ role: Role }>;

/** Default access rules: page → page role, db/view → database role, workspace → membership. */
export const defaultAccess: AccessResolver = async (doc, auth) => {
  switch (doc.kind) {
    case "page":
      return { role: (await permissionsService.requirePage(doc.id, auth.userId, "viewer")).role };
    case "db":
    case "view":
      return { role: (await permissionsService.requireDatabase(doc.id, auth.userId, "viewer")).role };
    case "workspace":
      return { role: await permissionsService.requireWorkspaceRole(doc.id, auth.userId, "viewer") };
  }
};

export interface SyncServerOptions {
  port?: number;
  store?: DocStore;
  access?: AccessResolver;
  /** Subscribe to Postgres NOTIFY for API-originated changes (default true). */
  listen?: boolean;
  snapshotEveryUpdates?: number;
  snapshotIntervalMs?: number;
  /** Snapshot once edits pause for this long (keeps search fresh). */
  snapshotIdleMs?: number;
  roomIdleMs?: number;
}

const EMPTY_UPDATE_BYTES = 2;
const MIN_AWARENESS_INTERVAL_MS = 100;
const MAX_PAYLOAD = 8 * 1024 * 1024;

const send = (ws: Conn, message: ServerMessage) => {
  try {
    ws.send(JSON.stringify(message));
  } catch {
    // socket already closed
  }
};

/**
 * Sync WebSocket handlers (TECHNICAL_SOURCE_OF_TRUTH.md §5):
 * - `ws://host:3001/sync?docId=page:<id>&token=<access>` (token may also come from the access cookie)
 * - persists every Yjs update as a delta, snapshots every N updates or T ms, recovers snapshot + deltas on join
 * - relays awareness (presence/cursors) and view selection; viewers/commenters are read-only
 */
export const createSyncHandlers = (options: SyncServerOptions = {}) => {
  const store = options.store ?? docStore;
  const access = options.access ?? defaultAccess;
  const snapshotEvery = options.snapshotEveryUpdates ?? config.sync.snapshotEveryUpdates;
  const snapshotInterval = options.snapshotIntervalMs ?? config.sync.snapshotIntervalMs;
  const roomIdleMs = options.roomIdleMs ?? config.sync.roomIdleMs;
  const snapshotIdleMs = options.snapshotIdleMs ?? config.sync.snapshotIdleMs;
  const rooms = new Map<string, Room>();

  const broadcast = (room: Room, message: ServerMessage, except?: Conn) => {
    const data = JSON.stringify(message);
    for (const peer of room.conns) {
      if (peer === except) continue;
      try {
        peer.send(data);
      } catch {
        // ignore
      }
    }
  };

  const loadRoom = (room: Room) => {
    if (!room.persistent) return Promise.resolve();
    return store.load(room.kind as PersistedKind, room.id).then((loaded) => {
      const doc = new Y.Doc();
      Y.applyUpdate(doc, loaded.state);
      room.doc = doc;
      room.seq = loaded.seq;
      room.snapshotSeq = loaded.seq;
    });
  };

  const getRoom = (parsed: ParsedDocId): Room => {
    let room = rooms.get(parsed.room);
    if (room) {
      if (room.idleTimer) {
        clearTimeout(room.idleTimer);
        room.idleTimer = null;
      }
      return room;
    }
    room = {
      key: parsed.room,
      kind: parsed.kind,
      id: parsed.id,
      persistent: parsed.kind === "page" || parsed.kind === "db",
      doc: null,
      ready: Promise.resolve(),
      conns: new Set(),
      awareness: new Map(),
      seq: 0,
      snapshotSeq: 0,
      updatesSinceSnapshot: 0,
      dirty: false,
      lastActorId: null,
      persistQueue: Promise.resolve(),
      snapshotTimer: null,
      quietTimer: null,
      idleTimer: null,
      lastViewSelect: null
    };
    const created = room;
    created.ready = loadRoom(created).catch((err) => {
      rooms.delete(created.key);
      throw err;
    });
    if (created.persistent) {
      created.snapshotTimer = setInterval(() => {
        if (created.dirty) void snapshot(created);
      }, snapshotInterval);
    }
    rooms.set(parsed.room, created);
    return created;
  };

  /** Applies deltas persisted elsewhere (API writes) that the room hasn't seen; broadcasts the difference. */
  const catchUp = async (room: Room) => {
    if (!room.doc) return;
    const missing = await store.updatesAfter(room.kind as PersistedKind, room.id, room.snapshotSeq);
    if (missing.length === 0) return;
    const before = Y.encodeStateVector(room.doc);
    for (const { seq, update } of missing) {
      Y.applyUpdate(room.doc, update, "store");
      room.seq = Math.max(room.seq, seq);
    }
    const diff = Y.encodeStateAsUpdate(room.doc, before);
    if (diff.length > EMPTY_UPDATE_BYTES) broadcast(room, { type: "sync", payload: toBase64(diff) });
  };

  const snapshot = (room: Room) => {
    if (!room.doc) return Promise.resolve();
    const job = room.persistQueue.then(async () => {
      if (!room.doc || !room.dirty) return;
      room.dirty = false;
      room.updatesSinceSnapshot = 0;
      try {
        await catchUp(room);
        const committed = await store.commitSnapshot(room.kind as PersistedKind, room.id, room.doc, room.seq, room.lastActorId);
        if (committed) room.snapshotSeq = room.seq;
      } catch (err) {
        room.dirty = true;
        logger.error("snapshot failed", { room: room.key, error: String(err) });
      }
    });
    room.persistQueue = job.catch(() => undefined);
    return job;
  };

  const disposeRoom = (room: Room) => {
    if (room.conns.size > 0) return;
    if (room.snapshotTimer) clearInterval(room.snapshotTimer);
    if (room.quietTimer) clearTimeout(room.quietTimer);
    room.doc?.destroy();
    rooms.delete(room.key);
  };

  const handleSync = (ws: Conn, room: Room, payload: string) => {
    if (ws.data.readOnly) {
      send(ws, { type: "error", message: "read-only access: updates are not accepted" });
      return;
    }
    if (!room.doc) return;
    let update: Uint8Array;
    try {
      update = fromBase64(payload);
      if (update.length <= EMPTY_UPDATE_BYTES) return;
      Y.applyUpdate(room.doc, update, ws);
    } catch (err) {
      send(ws, { type: "error", message: "invalid update" });
      logger.warn("invalid sync update", { room: room.key, error: String(err) });
      return;
    }
    broadcast(room, { type: "sync", payload }, ws);
    room.dirty = true;
    room.lastActorId = ws.data.userId;
    room.updatesSinceSnapshot += 1;
    room.persistQueue = room.persistQueue
      .then(async () => {
        const seq = await store.append(room.kind as PersistedKind, room.id, update, ws.data.connId);
        room.seq = Math.max(room.seq, seq);
      })
      .catch((err) => logger.error("delta persist failed", { room: room.key, error: String(err) }));
    if (room.updatesSinceSnapshot >= snapshotEvery) void snapshot(room);
    if (room.quietTimer) clearTimeout(room.quietTimer);
    room.quietTimer = setTimeout(() => {
      room.quietTimer = null;
      if (room.dirty) void snapshot(room);
    }, snapshotIdleMs);
  };

  const handleAwareness = (ws: Conn, room: Room, state: AwarenessState) => {
    const now = Date.now();
    if (now - ws.data.lastAwarenessAt < MIN_AWARENESS_INTERVAL_MS) return;
    ws.data.lastAwarenessAt = now;
    // Identity always comes from the authenticated connection, never from the client.
    const trusted: AwarenessState = {
      clientId: ws.data.connId,
      user: { id: ws.data.userId, name: ws.data.name, color: colorForUser(ws.data.userId) },
      blockId: typeof state.blockId === "string" ? state.blockId.slice(0, 64) : null,
      offset: typeof state.offset === "number" ? state.offset : null,
      tool: typeof state.tool === "string" ? state.tool.slice(0, 32) : null,
      viewId: typeof state.viewId === "string" ? state.viewId.slice(0, 64) : null,
      updatedAt: now
    };
    room.awareness.set(ws.data.connId, trusted);
    broadcast(room, { type: "awareness", states: [trusted] }, ws);
  };

  const handleNotice = async (notice: RoomNotice) => {
    const room = rooms.get(notice.room);
    if (!room) return;
    await room.ready.catch(() => undefined);
    if (notice.event === "changed") {
      broadcast(room, { type: "doc_changed", reason: notice.reason, entityId: notice.entityId });
      return;
    }
    if (notice.seq !== undefined && room.doc) {
      const update = await store.getUpdate(room.kind as PersistedKind, room.id, notice.seq);
      if (!update) return;
      const before = Y.encodeStateVector(room.doc);
      Y.applyUpdate(room.doc, update, "store");
      room.seq = Math.max(room.seq, notice.seq);
      const diff = Y.encodeStateAsUpdate(room.doc, before);
      if (diff.length > EMPTY_UPDATE_BYTES) broadcast(room, { type: "sync", payload: toBase64(diff) });
    }
  };

  let unlisten: (() => Promise<void>) | null = null;
  if (options.listen !== false) {
    sql
      .listen(ROOM_CHANNEL, (payload) => {
        try {
          void handleNotice(JSON.parse(payload) as RoomNotice).catch((err) => logger.warn("notice failed", { error: String(err) }));
        } catch {
          // ignore malformed notices
        }
      })
      .then((sub) => {
        unlisten = sub.unlisten;
      })
      .catch((err) => logger.error("LISTEN failed; API-originated changes won't be pushed", { error: String(err) }));
  }

  const authenticate = async (req: Request) => {
    const url = new URL(req.url);
    const token = url.searchParams.get("token") || parseCookies(req.headers.get("cookie"))[ACCESS_COOKIE];
    if (!token) throw new HttpError(401, "unauthorized", "token required");
    return authenticateToken(token, url.searchParams.get("token") ? "query" : "cookie");
  };

  /** Bun.serve fetch: answers /health and upgrades /sync?docId=… after authenticating. */
  const fetch = async (req: Request, srv: Server<ConnData>): Promise<Response | undefined> => {
    const url = new URL(req.url);
    if (url.pathname === "/health") {
      return Response.json({ status: "ok", service: "sync", rooms: rooms.size, connections: Array.from(rooms.values()).reduce((n, r) => n + r.conns.size, 0) });
    }
    if (url.pathname !== "/sync") return new Response("Not Found", { status: 404 });
    const parsed = parseDocId(url.searchParams.get("docId") ?? "");
    if (!parsed) return new Response("invalid docId", { status: 400 });
    let auth: AuthContext;
    let role: Role;
    try {
      auth = await authenticate(req);
      ({ role } = await access(parsed, auth));
    } catch (err) {
      const status = err instanceof HttpError ? err.status : 500;
      if (status === 500) logger.error("sync auth failed", { error: String(err) });
      return new Response(err instanceof HttpError ? err.message : "error", { status });
    }
    const data: ConnData = {
      connId: crypto.randomUUID(),
      room: parsed.room,
      kind: parsed.kind,
      id: parsed.id,
      userId: auth.userId,
      name: auth.name || auth.email,
      role,
      readOnly: !canEdit(role),
      lastAwarenessAt: 0
    };
    if (srv.upgrade(req, { data })) return undefined;
    return new Response("Upgrade failed", { status: 400 });
  };

  const websocket: WebSocketHandler<ConnData> = {
    maxPayloadLength: MAX_PAYLOAD,
    idleTimeout: 120,
    async open(ws) {
      const parsed: ParsedDocId = { kind: ws.data.kind, id: ws.data.id, room: ws.data.room };
      const room = getRoom(parsed);
      room.conns.add(ws);
      try {
        await room.ready;
      } catch (err) {
        logger.error("room load failed", { room: room.key, error: String(err) });
        send(ws, { type: "error", message: "failed to load document" });
        ws.close(1011, "load failed");
        return;
      }
      send(ws, { type: "ready", docId: room.key, clientId: ws.data.connId, role: ws.data.role, readOnly: ws.data.readOnly, persistent: room.persistent });
      if (room.doc) {
        send(ws, {
          type: "sync",
          initial: true,
          payload: toBase64(Y.encodeStateAsUpdate(room.doc)),
          stateVector: toBase64(Y.encodeStateVector(room.doc))
        });
      }
      if (room.awareness.size > 0) send(ws, { type: "awareness", states: Array.from(room.awareness.values()) });
      if (room.lastViewSelect) ws.send(room.lastViewSelect);
    },
    async message(ws, raw) {
      const room = rooms.get(ws.data.room);
      if (!room) return;
      await room.ready.catch(() => undefined);
      if (typeof raw !== "string") {
        // Binary frames are treated as raw Yjs updates (compact alternative to the JSON envelope).
        handleSync(ws, room, toBase64(new Uint8Array(raw)));
        return;
      }
      const message = parseClientMessage(raw);
      if (!message) {
        send(ws, { type: "error", message: "unrecognised message" });
        return;
      }
      switch (message.type) {
        case "sync":
          handleSync(ws, room, message.payload);
          break;
        case "awareness":
          handleAwareness(ws, room, message.payload);
          break;
        case "ping":
          send(ws, { type: "pong", serverTime: Date.now() });
          break;
        case "view_select": {
          const enriched: ServerMessage = {
            type: "view_select",
            viewId: message.viewId.slice(0, 64),
            actorId: ws.data.userId,
            actorName: ws.data.name,
            server: true,
            serverTime: Date.now()
          };
          room.lastViewSelect = JSON.stringify(enriched);
          broadcast(room, enriched, ws);
          break;
        }
      }
    },
    close(ws) {
      const room = rooms.get(ws.data.room);
      if (!room) return;
      room.conns.delete(ws);
      if (room.awareness.delete(ws.data.connId)) {
        broadcast(room, { type: "awareness", states: [], removed: [ws.data.connId] });
      }
      if (room.conns.size === 0) {
        void snapshot(room).finally(() => {
          if (room.conns.size > 0) return;
          room.idleTimer = setTimeout(() => disposeRoom(room), roomIdleMs);
        });
      }
    }
  };

  return {
    fetch,
    websocket,
    rooms,
    /** Snapshots every dirty room (tests / graceful shutdown). */
    async flush() {
      await Promise.all(Array.from(rooms.values()).map((room) => snapshot(room)));
    },
    async stop() {
      await this.flush();
      for (const room of rooms.values()) {
        if (room.snapshotTimer) clearInterval(room.snapshotTimer);
        if (room.quietTimer) clearTimeout(room.quietTimer);
        if (room.idleTimer) clearTimeout(room.idleTimer);
        room.doc?.destroy();
      }
      rooms.clear();
      if (unlisten) await unlisten().catch(() => undefined);
    }
  };
};

export type SyncHandlers = ReturnType<typeof createSyncHandlers>;

/**
 * Dedicated sync WebSocket server (compose service `sync`, port 3001). The API process can serve the
 * same handlers on its own port as well (startApi's `sync` option), so one upstream carries both.
 */
export const createSyncServer = (options: SyncServerOptions = {}, handlers: SyncHandlers = createSyncHandlers(options)) => {
  const server: Server<ConnData> = Bun.serve<ConnData>({
    port: options.port ?? config.syncPort,
    fetch: handlers.fetch,
    websocket: handlers.websocket
  });
  logger.info("sync listening", { url: `ws://${server.hostname}:${server.port}/sync?docId=<page:id>` });
  return {
    server,
    port: server.port,
    rooms: handlers.rooms,
    handlers,
    /** Snapshots every dirty room (tests / graceful shutdown). */
    flush: () => handlers.flush(),
    async stop() {
      await handlers.stop();
      server.stop(true);
    }
  };
};

export type SyncServer = ReturnType<typeof createSyncServer>;

/** Back-compat entry used by earlier bootstrap code. */
export const registerSyncHandler = (options?: SyncServerOptions) => createSyncServer(options);
