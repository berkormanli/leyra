import * as Y from "yjs";
import { derived, writable, type Readable } from "svelte/store";
import {
  AWARENESS_THROTTLE_MS,
  fromBase64,
  pageDocId,
  readBlocks,
  reconcileBlocks,
  toBase64,
  type AwarenessState,
  type BlockNode,
  type ServerMessage
} from "@leyra/shared";
import { loadDoc, saveDoc } from "../offline/db";
import { createTransport, type ConnectionStatus, type Transport } from "./y-transport";

/** Origin tag for local edits; only these are tracked by undo/redo and sent upstream. */
export const LOCAL_ORIGIN = Symbol("leyra-local");
const REMOTE_ORIGIN = "remote";
const OFFLINE_ORIGIN = "offline";
const EMPTY_UPDATE_BYTES = 2;
const SAVE_DEBOUNCE_MS = 300;
const UNDO_CAPTURE_MS = 600;

export interface CollabConfig {
  /** Page id (or a full `page:<id>` doc id). */
  docId: string;
  transport?: Transport;
  /** Disable IndexedDB persistence (tests). */
  persist?: boolean;
  onMetaChanged?: (reason?: string) => void;
}

export interface Presence {
  blockId?: string | null;
  offset?: number | null;
  tool?: string | null;
}

export interface CollabHandles {
  doc: Y.Doc;
  blocks: Readable<BlockNode[]>;
  status: Readable<ConnectionStatus>;
  /** True once the server state was merged (or we gave up waiting and are working offline). */
  synced: Readable<boolean>;
  readOnly: Readable<boolean>;
  peers: Readable<AwarenessState[]>;
  apply: (next: BlockNode[]) => void;
  current: () => BlockNode[];
  undo: () => void;
  redo: () => void;
  setPresence: (presence: Presence) => void;
  destroy: () => void;
}

/**
 * Binds a page's Yjs document to IndexedDB (offline-first) and the sync server, exposing the block
 * list as a Svelte store. Yjs awareness/presence is bridged through the server's awareness relay.
 */
export const createCollab = async (config: CollabConfig): Promise<CollabHandles> => {
  const docId = config.docId.includes(":") ? config.docId : pageDocId(config.docId);
  const doc = new Y.Doc();
  const blocks = writable<BlockNode[]>([]);
  const synced = writable(false);
  const readOnly = writable(false);
  const peerMap = writable(new Map<string, AwarenessState>());
  const transport = config.transport ?? createTransport({ docId });
  const persist = config.persist ?? true;
  let ownClientId: string | null = null;
  let destroyed = false;

  if (persist) {
    const offline = await loadDoc(docId).catch(() => null);
    if (offline) Y.applyUpdate(doc, offline, OFFLINE_ORIGIN);
  }
  blocks.set(readBlocks(doc));

  const undoManager = new Y.UndoManager(doc.getArray("blocks"), {
    trackedOrigins: new Set([LOCAL_ORIGIN]),
    captureTimeout: UNDO_CAPTURE_MS
  });

  let saveTimer: ReturnType<typeof setTimeout> | null = null;
  const scheduleSave = () => {
    if (!persist) return;
    if (saveTimer) clearTimeout(saveTimer);
    saveTimer = setTimeout(() => void saveDoc(docId, doc).catch(() => undefined), SAVE_DEBOUNCE_MS);
  };

  const onUpdate = (update: Uint8Array, origin: unknown) => {
    blocks.set(readBlocks(doc));
    scheduleSave();
    if (origin === REMOTE_ORIGIN || origin === OFFLINE_ORIGIN) return;
    transport.send({ type: "sync", payload: toBase64(update) });
  };
  doc.on("update", onUpdate);

  const handleMessage = (message: ServerMessage) => {
    switch (message.type) {
      case "ready":
        ownClientId = message.clientId;
        readOnly.set(message.readOnly);
        break;
      case "sync": {
        Y.applyUpdate(doc, fromBase64(message.payload), REMOTE_ORIGIN);
        if (message.initial) {
          // Send back only what the server is missing (offline edits).
          const diff = message.stateVector ? Y.encodeStateAsUpdate(doc, fromBase64(message.stateVector)) : Y.encodeStateAsUpdate(doc);
          if (diff.length > EMPTY_UPDATE_BYTES) transport.send({ type: "sync", payload: toBase64(diff) });
          synced.set(true);
          if (lastPresence) sendPresence();
        }
        break;
      }
      case "awareness":
        peerMap.update((map) => {
          const next = new Map(map);
          for (const state of message.states) if (state.clientId !== ownClientId) next.set(state.clientId, state);
          for (const id of message.removed ?? []) next.delete(id);
          return next;
        });
        break;
      case "doc_changed":
        config.onMetaChanged?.(message.reason);
        break;
      default:
        break;
    }
  };

  transport.connect(handleMessage);
  // Work offline if the server doesn't answer quickly.
  const offlineTimer = setTimeout(() => synced.set(true), 2500);

  let lastPresence: Presence | null = null;
  let presenceTimer: ReturnType<typeof setTimeout> | null = null;
  let lastPresenceSent = 0;
  const sendPresence = () => {
    presenceTimer = null;
    lastPresenceSent = Date.now();
    transport.send({
      type: "awareness",
      payload: { clientId: ownClientId ?? "pending", user: { id: "", name: "", color: "" }, ...lastPresence }
    });
  };

  const unsubStatus = transport.status.subscribe((s) => {
    if (s !== "online") peerMap.set(new Map());
  });

  return {
    doc,
    blocks: { subscribe: blocks.subscribe },
    status: transport.status,
    synced: { subscribe: synced.subscribe },
    readOnly: { subscribe: readOnly.subscribe },
    peers: derived(peerMap, (map) => Array.from(map.values())),
    apply: (next) => {
      if (destroyed) return;
      reconcileBlocks(doc, next, LOCAL_ORIGIN);
    },
    current: () => readBlocks(doc),
    undo: () => undoManager.undo(),
    redo: () => undoManager.redo(),
    setPresence: (presence) => {
      lastPresence = presence;
      if (presenceTimer) return;
      const wait = Math.max(0, AWARENESS_THROTTLE_MS - (Date.now() - lastPresenceSent));
      presenceTimer = setTimeout(sendPresence, wait);
    },
    destroy: () => {
      destroyed = true;
      clearTimeout(offlineTimer);
      if (presenceTimer) clearTimeout(presenceTimer);
      if (saveTimer) {
        clearTimeout(saveTimer);
        if (persist) void saveDoc(docId, doc).catch(() => undefined);
      }
      unsubStatus();
      transport.disconnect();
      undoManager.destroy();
      doc.off("update", onUpdate);
      doc.destroy();
    }
  };
};
