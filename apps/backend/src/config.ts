const env = process.env;
const bool = (value: string | undefined, fallback: boolean) =>
  value === undefined ? fallback : ["1", "true", "yes", "on"].includes(value.toLowerCase());
const num = (value: string | undefined, fallback: number) => {
  const parsed = Number(value);
  return value !== undefined && Number.isFinite(parsed) ? parsed : fallback;
};

const isProduction = env.NODE_ENV === "production";

export const config = {
  isProduction,
  isTest: env.NODE_ENV === "test",
  apiPort: num(env.API_PORT, 3000),
  syncPort: num(env.SYNC_PORT, 3001),
  databaseUrl: env.DRIZZLE_DATABASE_URL || env.POSTGRES_URL || "postgres://postgres:postgres@localhost:5432/leyra",
  /** Comma-separated list of allowed browser origins for CORS. */
  corsOrigins: (env.CORS_ORIGINS || "http://localhost:5173,http://127.0.0.1:5173")
    .split(",")
    .map((o) => o.trim())
    .filter(Boolean),
  appUrl: env.APP_URL || "http://localhost:5173",
  auth: {
    jwtSecret: env.JWT_SECRET || "changeme",
    accessTtlSeconds: num(env.ACCESS_TOKEN_TTL, 15 * 60),
    refreshTtlSeconds: num(env.REFRESH_TOKEN_TTL, 7 * 24 * 60 * 60),
    magicLinkTtlSeconds: num(env.MAGIC_LINK_TTL, 15 * 60),
    /** Return magic-link URLs in the API response (development convenience only). */
    exposeDevLinks: bool(env.MAGIC_LINK_DEV_EXPOSE, !isProduction),
    secureCookies: bool(env.SECURE_COOKIES, isProduction),
    minPasswordLength: 8,
    rateLimitPerMinute: num(env.AUTH_RATE_LIMIT, 20),
    /** Turn off self-registration (password and magic link). Leave off to create the first admin. */
    signupDisabled: bool(env.DISABLE_SIGNUP, false)
  },
  mail: {
    host: env.SMTP_HOST || "",
    port: num(env.SMTP_PORT, 1025),
    /** Implicit TLS (port 465). */
    secure: bool(env.SMTP_SECURE, false),
    user: env.SMTP_USER || "",
    pass: env.SMTP_PASS || "",
    from: env.MAIL_FROM || "Leyra <no-reply@leyra.local>"
  },
  storage: {
    driver: (env.STORAGE_DRIVER || "s3") as "s3" | "memory",
    endpoint: env.MINIO_ENDPOINT || "http://localhost:9000",
    /** Endpoint browsers use for signed URLs (differs from `endpoint` inside docker). */
    publicEndpoint: env.MINIO_PUBLIC_ENDPOINT || env.MINIO_ENDPOINT || "http://localhost:9000",
    accessKey: env.MINIO_ACCESS_KEY || "minio",
    secretKey: env.MINIO_SECRET_KEY || "minio123",
    bucket: env.MINIO_BUCKET || "files",
    region: env.MINIO_REGION || "us-east-1",
    expiresInSeconds: num(env.MINIO_EXPIRES, 600),
    maxUploadBytes: num(env.MAX_UPLOAD_BYTES, 25 * 1024 * 1024),
    orphanTtlSeconds: num(env.ORPHAN_TTL, 24 * 60 * 60)
  },
  search: {
    host: env.MEILI_HOST || "http://localhost:7700",
    apiKey: env.MEILI_MASTER_KEY || "devkey",
    enabled: bool(env.SEARCH_ENABLED, true),
    debounceMs: num(env.SEARCH_DEBOUNCE_MS, 2000)
  },
  sync: {
    snapshotEveryUpdates: num(env.SYNC_SNAPSHOT_EVERY, 50),
    snapshotIntervalMs: num(env.SYNC_SNAPSHOT_INTERVAL_MS, 30_000),
    snapshotIdleMs: num(env.SYNC_SNAPSHOT_IDLE_MS, 3_000),
    deltaRetentionDays: num(env.SYNC_DELTA_RETENTION_DAYS, 7),
    versionIntervalMs: num(env.SYNC_VERSION_INTERVAL_MS, 10 * 60_000),
    roomIdleMs: num(env.SYNC_ROOM_IDLE_MS, 60_000)
  },
  logRequests: bool(env.LOG_REQUESTS, !(env.NODE_ENV === "test")),
  /** Pulsar Hub integration (README "Pulsar Hub"). */
  hub: {
    /** Shared with the Hub (its HUB_SSO_SECRET). Unset: POST /api/v1/auth/hub answers 404. */
    ssoSecret: env.LEYRA_HUB_SSO_SECRET || "",
    /** Workspace Hub users join (created on first sign-in when missing). Unset: the only workspace, or a new "Pulsar". */
    workspaceSlug: env.LEYRA_HUB_WORKSPACE_SLUG || ""
  },
  /** Directory of the built SPA (pulsar-hub products/leyra/dist); the API serves it with an index.html fallback. */
  webDir: env.LEYRA_WEB_DIR || "",
  /** `bun src/app.ts` also serves the sync WebSocket on the API port (/sync). main.ts always does. */
  syncOnApi: bool(env.SYNC_ON_API, false)
};

export type AppConfig = typeof config;
