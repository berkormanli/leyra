import { and, desc, eq, lt } from "drizzle-orm";
import { files } from "@leyra/db/src/schema";
import { db } from "../../db";
import { config } from "../../config";
import { badRequest, conflict, HttpError, notFound } from "../../http";
import { logger } from "../../logger";
import { events } from "../events";
import { storage } from "./storage";

export interface SignUploadInput {
  workspaceId: string;
  filename: string;
  mime: string;
  size: number;
  userId: string;
}

const MIME_RE = /^[a-z0-9][a-z0-9!#$&^_.+-]*\/[a-z0-9][a-z0-9!#$&^_.+-]*$/i;
/** Types browsers would execute when served inline from the storage origin. */
const BLOCKED_MIME = new Set(["text/html", "application/xhtml+xml", "image/svg+xml", "application/javascript", "text/javascript"]);

export const sanitizeFilename = (name: string) => {
  const base = name.split(/[\\/]/).pop() ?? "file";
  const cleaned = base.normalize("NFKC").replace(/[^\w.\- ]+/g, "_").replace(/\s+/g, " ").trim().slice(0, 120);
  return cleaned.replace(/^\.+/, "") || "file";
};

/**
 * Signed-URL upload flow (TECHNICAL_SOURCE_OF_TRUTH.md §8): sign → client PUTs to MinIO → finalize.
 * Signing records a `pending` row so abandoned uploads can be cleaned up after 24h.
 */
export class FilesService {
  async signUpload(input: SignUploadInput) {
    if (!MIME_RE.test(input.mime)) throw badRequest("invalid mime type");
    if (!Number.isInteger(input.size) || input.size <= 0) throw badRequest("size must be a positive integer");
    if (input.size > config.storage.maxUploadBytes) {
      throw new HttpError(413, "too_large", `files are limited to ${config.storage.maxUploadBytes} bytes`);
    }
    const mime = input.mime.toLowerCase();
    const name = sanitizeFilename(input.filename);
    const key = `${input.workspaceId}/${crypto.randomUUID()}/${name}`;
    const storedMime = BLOCKED_MIME.has(mime) ? "application/octet-stream" : mime;
    const [record] = await db
      .insert(files)
      .values({ workspaceId: input.workspaceId, name, mime: storedMime, size: input.size, storageKey: key, status: "pending", uploadedBy: input.userId })
      .returning();
    const expiresIn = config.storage.expiresInSeconds;
    return {
      fileId: record.id,
      key,
      url: storage().presign(key, { method: "PUT", expiresIn, contentType: storedMime }),
      method: "PUT" as const,
      headers: { "content-type": storedMime },
      expiresAt: Math.floor(Date.now() / 1000) + expiresIn
    };
  }

  /** Marks an upload as complete after confirming the object landed in storage. */
  async finalize(workspaceId: string, key: string, patch: { name?: string }) {
    const [record] = await db.select().from(files).where(and(eq(files.storageKey, key), eq(files.workspaceId, workspaceId))).limit(1);
    if (!record) throw notFound("upload");
    if (record.status === "ready") return record;
    let exists = false;
    try {
      exists = await storage().exists(key);
    } catch (err) {
      logger.error("storage exists check failed", { key, error: String(err) });
      throw new HttpError(502, "storage_unavailable", "object storage is unavailable");
    }
    if (!exists) throw conflict("upload not found in storage; PUT the file to the signed URL first");
    const [updated] = await db
      .update(files)
      .set({ status: "ready", ...(patch.name ? { name: sanitizeFilename(patch.name) } : {}) })
      .where(eq(files.id, record.id))
      .returning();
    return updated;
  }

  async list(workspaceId: string) {
    return db
      .select()
      .from(files)
      .where(and(eq(files.workspaceId, workspaceId), eq(files.status, "ready")))
      .orderBy(desc(files.createdAt));
  }

  async get(id: string) {
    const [record] = await db.select().from(files).where(eq(files.id, id)).limit(1);
    return record ?? null;
  }

  async getByKey(workspaceId: string, key: string) {
    const [record] = await db.select().from(files).where(and(eq(files.storageKey, key), eq(files.workspaceId, workspaceId))).limit(1);
    return record ?? null;
  }

  signDownload(record: { storageKey: string }) {
    const expiresIn = config.storage.expiresInSeconds;
    return {
      url: storage().presign(record.storageKey, { method: "GET", expiresIn }),
      key: record.storageKey,
      expiresAt: Math.floor(Date.now() / 1000) + expiresIn
    };
  }

  async remove(id: string) {
    const [record] = await db.delete(files).where(eq(files.id, id)).returning();
    if (!record) return null;
    await storage()
      .delete(record.storageKey)
      .catch((err) => logger.warn("storage delete failed", { key: record.storageKey, error: String(err) }));
    events.emit("file.deleted", { fileId: record.id, storageKey: record.storageKey });
    return record;
  }

  /** Cleanup job: removes uploads that were signed but never finalised within the orphan TTL. */
  async cleanupOrphans(now = Date.now()) {
    const cutoff = new Date(now - config.storage.orphanTtlSeconds * 1000);
    const stale = await db.select().from(files).where(and(eq(files.status, "pending"), lt(files.createdAt, cutoff)));
    for (const record of stale) {
      await storage()
        .delete(record.storageKey)
        .catch(() => undefined);
      await db.delete(files).where(eq(files.id, record.id));
    }
    return stale.length;
  }
}

export const filesService = new FilesService();
