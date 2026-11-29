import { sql } from "../../db";
import { logger } from "../../logger";

/** In-process domain events (TECHNICAL_SOURCE_OF_TRUTH.md §3 Event system). */
export interface DomainEvents {
  "page.changed": { pageId: string };
  "page.deleted": { pageId: string };
  "database.changed": { dbId: string };
  "database.deleted": { dbId: string };
  /** `created` distinguishes inserts; `changed` lists updated property ids ("title" included); `origin` tags automation writes. */
  "entry.changed": { entryId: string; dbId: string; created?: boolean; changed?: string[]; origin?: string };
  "entry.deleted": { entryId: string; dbId: string };
  "file.deleted": { fileId: string; storageKey: string };
}

type Listener<T> = (payload: T) => void | Promise<void>;

export class EventBus<E extends object = DomainEvents> {
  private listeners = new Map<keyof E, Array<Listener<never>>>();

  on<K extends keyof E>(event: K, listener: Listener<E[K]>) {
    const existing = this.listeners.get(event) ?? [];
    this.listeners.set(event, [...existing, listener as Listener<never>]);
    return () => {
      this.listeners.set(
        event,
        (this.listeners.get(event) ?? []).filter((l) => l !== (listener as Listener<never>))
      );
    };
  }

  emit<K extends keyof E>(event: K, payload: E[K]) {
    for (const listener of this.listeners.get(event) ?? []) {
      try {
        const result = (listener as Listener<E[K]>)(payload);
        if (result instanceof Promise) result.catch((err) => logger.error("event listener failed", { event: String(event), error: String(err) }));
      } catch (err) {
        logger.error("event listener failed", { event: String(event), error: String(err) });
      }
    }
  }
}

export const events = new EventBus<DomainEvents>();

/** Cross-process channel between the API and sync servers (Postgres LISTEN/NOTIFY). */
export const ROOM_CHANNEL = "leyra_rooms";

export interface RoomNotice {
  room: string;
  /** A persisted Yjs delta the sync server should load and broadcast. */
  seq?: number;
  /** Non-CRDT change (REST metadata / database entries) clients should refetch. */
  event?: "changed";
  reason?: string;
  entityId?: string;
  origin?: string;
}

export const notifyRoom = async (notice: RoomNotice) => {
  try {
    await sql.notify(ROOM_CHANNEL, JSON.stringify(notice));
  } catch (err) {
    logger.warn("room notify failed", { room: notice.room, error: String(err) });
  }
};
