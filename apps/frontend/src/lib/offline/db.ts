import { openDB, type IDBPDatabase } from "idb";
import * as Y from "yjs";

const DB_NAME = "leyra-offline";
const DB_VERSION = 2;
const STORE_DOCS = "docs";
const STORE_CACHE = "cache";
const STORE_VIEWS = "views";

let dbPromise: Promise<IDBPDatabase> | null = null;

const available = () => typeof indexedDB !== "undefined";

const getDb = () => {
  dbPromise ??= openDB(DB_NAME, DB_VERSION, {
    upgrade(db) {
      if (!db.objectStoreNames.contains(STORE_DOCS)) db.createObjectStore(STORE_DOCS);
      if (!db.objectStoreNames.contains(STORE_CACHE)) db.createObjectStore(STORE_CACHE);
      if (!db.objectStoreNames.contains(STORE_VIEWS)) db.createObjectStore(STORE_VIEWS);
    }
  });
  return dbPromise;
};

/** Persists the full Yjs state for a document (offline-first, §2 Offline-first). */
export const saveDoc = async (docId: string, doc: Y.Doc) => {
  if (!available()) return;
  const db = await getDb();
  await db.put(STORE_DOCS, Y.encodeStateAsUpdate(doc), docId);
};

export const loadDoc = async (docId: string): Promise<Uint8Array | null> => {
  if (!available()) return null;
  const db = await getDb();
  const data = await db.get(STORE_DOCS, docId);
  return data ? new Uint8Array(data) : null;
};

export const clearDoc = async (docId: string) => {
  if (!available()) return;
  await (await getDb()).delete(STORE_DOCS, docId);
};

/** Read-through cache for API responses used as fallback rendering when offline. */
export const cacheSet = async (key: string, value: unknown) => {
  if (!available()) return;
  await (await getDb()).put(STORE_CACHE, { value, at: Date.now() }, key);
};

export const cacheGet = async <T>(key: string): Promise<{ value: T; at: number } | null> => {
  if (!available()) return null;
  return ((await (await getDb()).get(STORE_CACHE, key)) as { value: T; at: number } | undefined) ?? null;
};

/** Network first; falls back to the cached copy when the request fails (offline / server down). */
export const withOfflineCache = async <T>(key: string, fetcher: () => Promise<T>): Promise<T & { _offline?: boolean }> => {
  try {
    const value = await fetcher();
    void cacheSet(key, value).catch(() => undefined);
    return value as T & { _offline?: boolean };
  } catch (err) {
    const status = (err as { status?: number }).status;
    if (status && status < 500) throw err;
    const cached = await cacheGet<T>(key).catch(() => null);
    if (!cached) throw err;
    return Object.assign(Array.isArray(cached.value) ? [...(cached.value as unknown[])] : { ...(cached.value as object) }, { _offline: true }) as T & { _offline?: boolean };
  }
};

/** Per-database local view state (selected view, unsaved tweaks), synced to the server via REST. */
export const saveViewState = async (dbId: string, state: Record<string, unknown>) => {
  if (!available()) return;
  await (await getDb()).put(STORE_VIEWS, state, dbId);
};

export const loadViewState = async <T = Record<string, unknown>>(dbId: string): Promise<T | null> => {
  if (!available()) return null;
  return ((await (await getDb()).get(STORE_VIEWS, dbId)) as T | undefined) ?? null;
};
