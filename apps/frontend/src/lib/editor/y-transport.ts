import { writable, type Readable } from "svelte/store";
import { parseDocId, type ClientMessage, type ServerMessage } from "@leyra/shared";
import { syncBase } from "../config";
import { getAccessToken } from "../stores/session";

export type ConnectionStatus = "connecting" | "online" | "offline" | "denied";

export interface TransportConfig {
  docId: string;
  url?: string;
  /** Provides the access token for the connection (defaults to the in-memory session token). */
  getToken?: () => string | null | Promise<string | null>;
  WebSocketImpl?: typeof WebSocket;
  maxBackoffMs?: number;
  pingIntervalMs?: number;
}

export interface Transport {
  connect: (handler: (message: ServerMessage) => void) => void;
  disconnect: () => void;
  send: (message: ClientMessage) => boolean;
  status: Readable<ConnectionStatus>;
  readonly url: string;
}

const BASE_BACKOFF_MS = 500;

/**
 * WebSocket transport for the sync server (§5 message envelope) with exponential-backoff reconnects,
 * keep-alive pings and online/offline awareness. Messages sent while disconnected are dropped:
 * Yjs state is re-exchanged on every (re)connect, so nothing is lost.
 */
export const createTransport = (config: TransportConfig): Transport => {
  const WS = config.WebSocketImpl ?? (typeof WebSocket !== "undefined" ? WebSocket : undefined);
  const parsed = parseDocId(config.docId);
  const docParam = parsed ? parsed.room : config.docId;
  const baseUrl = config.url ?? `${syncBase()}/sync`;
  const url = `${baseUrl}${baseUrl.includes("?") ? "&" : "?"}docId=${encodeURIComponent(docParam)}`;
  const status = writable<ConnectionStatus>("connecting");
  const maxBackoff = config.maxBackoffMs ?? 15_000;
  const pingInterval = config.pingIntervalMs ?? 25_000;

  let socket: WebSocket | null = null;
  let handler: ((message: ServerMessage) => void) | null = null;
  let attempts = 0;
  let stopped = false;
  let reconnectTimer: ReturnType<typeof setTimeout> | null = null;
  let pingTimer: ReturnType<typeof setInterval> | null = null;

  const clearTimers = () => {
    if (reconnectTimer) clearTimeout(reconnectTimer);
    if (pingTimer) clearInterval(pingTimer);
    reconnectTimer = null;
    pingTimer = null;
  };

  const scheduleReconnect = () => {
    if (stopped) return;
    const delay = Math.min(maxBackoff, BASE_BACKOFF_MS * 2 ** attempts) * (0.75 + Math.random() * 0.5);
    attempts += 1;
    reconnectTimer = setTimeout(open, delay);
  };

  const open = async () => {
    if (stopped || !WS) return;
    status.set("connecting");
    const token = await Promise.resolve()
      .then(() => (config.getToken ?? getAccessToken)())
      .catch(() => null);
    const full = token ? `${url}&token=${encodeURIComponent(token)}` : url;
    let ws: WebSocket;
    try {
      ws = new WS(full);
    } catch {
      status.set("offline");
      scheduleReconnect();
      return;
    }
    socket = ws;
    ws.onopen = () => {
      attempts = 0;
      status.set("online");
      pingTimer = setInterval(() => send({ type: "ping" }), pingInterval);
    };
    ws.onmessage = (ev) => {
      if (typeof ev.data !== "string") return;
      try {
        handler?.(JSON.parse(ev.data) as ServerMessage);
      } catch {
        // ignore malformed frames
      }
    };
    ws.onclose = (ev) => {
      if (socket === ws) socket = null;
      clearTimers();
      if (stopped) return;
      // 1008/4xxx-style refusals happen before upgrade and surface as 1006; retry with backoff either way.
      status.set(ev.code === 1008 ? "denied" : "offline");
      scheduleReconnect();
    };
    ws.onerror = () => {
      // onclose follows and handles reconnect
    };
  };

  const send = (message: ClientMessage) => {
    if (!socket || socket.readyState !== 1) return false;
    socket.send(JSON.stringify(message));
    return true;
  };

  const onOnline = () => {
    if (!socket && !stopped) {
      clearTimers();
      attempts = 0;
      void open();
    }
  };

  return {
    url,
    status,
    connect: (h) => {
      handler = h;
      stopped = false;
      if (typeof window !== "undefined") window.addEventListener("online", onOnline);
      void open();
    },
    disconnect: () => {
      stopped = true;
      clearTimers();
      if (typeof window !== "undefined") window.removeEventListener("online", onOnline);
      socket?.close();
      socket = null;
      status.set("offline");
    },
    send
  };
};
