/**
 * WebSocket message envelope (TECHNICAL_SOURCE_OF_TRUTH.md §5):
 *   { type: "sync" | "awareness" | "ping" | ..., payload }
 * Sync payloads are base64-encoded binary Yjs updates; awareness payloads are JSON.
 */

export interface AwarenessUser {
  id: string;
  name: string;
  color: string;
}

export interface AwarenessState {
  clientId: string;
  user: AwarenessUser;
  blockId?: string | null;
  offset?: number | null;
  tool?: string | null;
  viewId?: string | null;
  updatedAt?: number;
}

export type ClientMessage =
  | { type: "sync"; payload: string }
  | { type: "awareness"; payload: AwarenessState }
  | { type: "ping" }
  | { type: "view_select"; viewId: string; actorId?: string };

export type ServerMessage =
  | { type: "ready"; docId: string; clientId: string; role: string; readOnly: boolean; persistent: boolean }
  /** `initial` messages carry the full server state plus its state vector so the client can send back only what the server lacks. */
  | { type: "sync"; payload: string; initial?: boolean; stateVector?: string }
  | { type: "awareness"; states: AwarenessState[]; removed?: string[] }
  | { type: "pong"; serverTime: number }
  | {
      type: "view_select";
      viewId: string;
      actorId?: string;
      actorName?: string;
      server: true;
      serverTime: number;
    }
  | { type: "doc_changed"; reason?: string; entityId?: string }
  | { type: "error"; message: string };

export const AWARENESS_THROTTLE_MS = 500;

export type DocKind = "page" | "db" | "view" | "workspace";

export interface ParsedDocId {
  kind: DocKind;
  id: string;
  room: string;
}

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

export const isUuid = (value: unknown): value is string => typeof value === "string" && UUID.test(value);

/** Parses `page:<id>`, `db:<id>`, `view:<dbId>` (legacy `view-<dbId>`), `workspace:<id>` or a bare page uuid. */
export const parseDocId = (raw: string): ParsedDocId | null => {
  let kind: DocKind = "page";
  let id = raw;
  if (raw.startsWith("page:")) id = raw.slice(5);
  else if (raw.startsWith("db:")) {
    kind = "db";
    id = raw.slice(3);
  } else if (raw.startsWith("view:")) {
    kind = "view";
    id = raw.slice(5);
  } else if (raw.startsWith("workspace:")) {
    kind = "workspace";
    id = raw.slice(10);
  } else if (raw.startsWith("view-")) {
    kind = "view";
    id = raw.slice(5);
  }
  if (!isUuid(id)) return null;
  return { kind, id, room: `${kind}:${id}` };
};

export const pageDocId = (pageId: string) => `page:${pageId}`;
export const dbDocId = (dbId: string) => `db:${dbId}`;
export const viewDocId = (dbId: string) => `view:${dbId}`;
export const workspaceDocId = (workspaceId: string) => `workspace:${workspaceId}`;

const B64 = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const B64_LOOKUP = (() => {
  const table = new Int16Array(128).fill(-1);
  for (let i = 0; i < B64.length; i++) table[B64.charCodeAt(i)] = i;
  return table;
})();

export const toBase64 = (bytes: Uint8Array): string => {
  let out = "";
  let i = 0;
  for (; i + 2 < bytes.length; i += 3) {
    const n = (bytes[i] << 16) | (bytes[i + 1] << 8) | bytes[i + 2];
    out += B64[(n >> 18) & 63] + B64[(n >> 12) & 63] + B64[(n >> 6) & 63] + B64[n & 63];
  }
  const rest = bytes.length - i;
  if (rest === 1) {
    const n = bytes[i] << 16;
    out += B64[(n >> 18) & 63] + B64[(n >> 12) & 63] + "==";
  } else if (rest === 2) {
    const n = (bytes[i] << 16) | (bytes[i + 1] << 8);
    out += B64[(n >> 18) & 63] + B64[(n >> 12) & 63] + B64[(n >> 6) & 63] + "=";
  }
  return out;
};

export const fromBase64 = (input: string): Uint8Array => {
  const clean = input.replace(/[^A-Za-z0-9+/]/g, "");
  const out = new Uint8Array(Math.floor((clean.length * 3) / 4));
  let buffer = 0;
  let bits = 0;
  let idx = 0;
  for (let i = 0; i < clean.length; i++) {
    const value = B64_LOOKUP[clean.charCodeAt(i)];
    if (value < 0) continue;
    buffer = (buffer << 6) | value;
    bits += 6;
    if (bits >= 8) {
      bits -= 8;
      out[idx++] = (buffer >> bits) & 0xff;
    }
  }
  return out.subarray(0, idx);
};

export const parseClientMessage = (raw: string): ClientMessage | null => {
  try {
    const data = JSON.parse(raw) as Record<string, unknown>;
    if (!data || typeof data !== "object") return null;
    switch (data.type) {
      case "sync":
        return typeof data.payload === "string" ? { type: "sync", payload: data.payload } : null;
      case "awareness": {
        const payload = data.payload as AwarenessState | undefined;
        return payload && typeof payload === "object" && typeof payload.clientId === "string"
          ? { type: "awareness", payload }
          : null;
      }
      case "ping":
        return { type: "ping" };
      case "view_select":
        return typeof data.viewId === "string"
          ? { type: "view_select", viewId: data.viewId, actorId: typeof data.actorId === "string" ? data.actorId : undefined }
          : null;
      default:
        return null;
    }
  } catch {
    return null;
  }
};

const PRESENCE_COLORS = ["#e11d48", "#2563eb", "#16a34a", "#d97706", "#7c3aed", "#0891b2", "#db2777", "#4d7c0f"];

export const colorForUser = (userId: string): string => {
  let hash = 0;
  for (let i = 0; i < userId.length; i++) hash = (hash * 31 + userId.charCodeAt(i)) >>> 0;
  return PRESENCE_COLORS[hash % PRESENCE_COLORS.length];
};
