import { S3Client } from "bun";
import { config } from "../../config";

export interface PresignOptions {
  method: "PUT" | "GET";
  expiresIn: number;
  contentType?: string;
}

/** Object storage abstraction (MinIO / S3 in production, memory in tests). */
export interface StorageDriver {
  presign(key: string, opts: PresignOptions): string;
  exists(key: string): Promise<boolean>;
  delete(key: string): Promise<void>;
  healthy(): Promise<boolean>;
}

export class S3StorageDriver implements StorageDriver {
  private internal: S3Client;
  private publicClient: S3Client;

  constructor() {
    const base = {
      accessKeyId: config.storage.accessKey,
      secretAccessKey: config.storage.secretKey,
      bucket: config.storage.bucket,
      region: config.storage.region
    };
    this.internal = new S3Client({ ...base, endpoint: config.storage.endpoint });
    // Signed URLs must be signed for the host the browser will call.
    this.publicClient = new S3Client({ ...base, endpoint: config.storage.publicEndpoint });
  }

  presign(key: string, opts: PresignOptions) {
    return this.publicClient.presign(key, {
      method: opts.method,
      expiresIn: opts.expiresIn,
      ...(opts.contentType ? { type: opts.contentType } : {})
    });
  }

  exists(key: string) {
    return this.internal.exists(key);
  }

  async delete(key: string) {
    await this.internal.delete(key);
  }

  async healthy() {
    try {
      const res = await fetch(`${config.storage.endpoint}/minio/health/live`, { signal: AbortSignal.timeout(2000) });
      return res.ok;
    } catch {
      return false;
    }
  }
}

export class MemoryStorageDriver implements StorageDriver {
  objects = new Set<string>();
  presign(key: string, opts: PresignOptions) {
    const params = new URLSearchParams({ method: opts.method, expires: String(opts.expiresIn) });
    if (opts.contentType) params.set("type", opts.contentType);
    return `memory://${config.storage.bucket}/${encodeURI(key)}?${params}`;
  }
  async exists(key: string) {
    return this.objects.has(key);
  }
  async delete(key: string) {
    this.objects.delete(key);
  }
  async healthy() {
    return true;
  }
}

let active: StorageDriver = config.storage.driver === "memory" ? new MemoryStorageDriver() : new S3StorageDriver();
export const storage = () => active;
export const setStorageDriver = (driver: StorageDriver) => {
  active = driver;
};
