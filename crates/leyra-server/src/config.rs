//! Configuration from the environment (port of apps/backend/src/config.ts). Same variable names as
//! the Bun server, plus the SQLite/data-directory settings the Rust version adds:
//!
//! - `LEYRA_DATA_DIR` (default `./leyra-data`): database file and uploaded files.
//! - `LEYRA_DB` (default `<data dir>/leyra.db`, `:memory:` for tests).
//! - `STORAGE_DRIVER`: `disk` (files under `<data dir>/files`), `memory` or `s3`. The default is
//!   `disk`, or `s3` (the Bun server's default, MinIO) in a `bun-services` build.
//! - `DRIZZLE_DATABASE_URL` / `POSTGRES_URL`: when set (and built with the `postgres` feature), the
//!   Bun version's Postgres database instead of SQLite.
//! - `MEILI_HOST`, `MEILI_MASTER_KEY`: when `MEILI_HOST` is set (and built with the `meilisearch`
//!   feature), Meilisearch instead of SQLite FTS5.

use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct AuthConfig {
    pub jwt_secret: String,
    pub access_ttl_seconds: i64,
    pub refresh_ttl_seconds: i64,
    pub magic_link_ttl_seconds: i64,
    pub expose_dev_links: bool,
    pub secure_cookies: bool,
    pub min_password_length: usize,
    pub rate_limit_per_minute: u32,
    pub signup_disabled: bool,
}

#[derive(Debug, Clone)]
pub struct MailConfig {
    pub host: String,
    pub port: u16,
    pub secure: bool,
    pub user: String,
    pub pass: String,
    pub from: String,
}

#[derive(Debug, Clone)]
pub struct StorageConfig {
    /// "disk" | "memory" | "s3"
    pub driver: String,
    pub dir: PathBuf,
    pub endpoint: String,
    pub public_endpoint: String,
    pub access_key: String,
    pub secret_key: String,
    pub bucket: String,
    pub region: String,
    pub expires_in_seconds: i64,
    pub max_upload_bytes: i64,
    pub orphan_ttl_seconds: i64,
}

#[derive(Debug, Clone)]
pub struct SearchConfig {
    pub enabled: bool,
    pub debounce_ms: u64,
    pub meili_host: Option<String>,
    pub meili_key: String,
}

#[derive(Debug, Clone)]
pub struct SyncConfig {
    pub snapshot_every_updates: i64,
    pub snapshot_interval_ms: u64,
    pub snapshot_idle_ms: u64,
    pub delta_retention_days: i64,
    pub version_interval_ms: u64,
    pub room_idle_ms: u64,
}

#[derive(Debug, Clone)]
pub struct HubConfig {
    pub sso_secret: String,
    pub workspace_slug: String,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub is_production: bool,
    pub is_test: bool,
    pub host: String,
    pub api_port: u16,
    pub sync_port: u16,
    pub data_dir: PathBuf,
    pub db_path: String,
    /// The Bun version's Postgres database, when set.
    pub postgres_url: Option<String>,
    pub cors_origins: Vec<String>,
    pub app_url: String,
    pub auth: AuthConfig,
    pub mail: MailConfig,
    pub storage: StorageConfig,
    pub search: SearchConfig,
    pub sync: SyncConfig,
    pub log_requests: bool,
    pub hub: HubConfig,
    pub web_dir: String,
    pub sync_on_api: bool,
}

fn var(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.is_empty())
}

fn boolean(key: &str, fallback: bool) -> bool {
    match std::env::var(key) {
        Ok(v) => ["1", "true", "yes", "on"].contains(&v.to_lowercase().as_str()),
        Err(_) => fallback,
    }
}

fn num<T: std::str::FromStr>(key: &str, fallback: T) -> T {
    std::env::var(key).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(fallback)
}

fn string(key: &str, fallback: &str) -> String {
    var(key).unwrap_or_else(|| fallback.to_string())
}

impl Config {
    pub fn from_env() -> Self {
        let is_production = std::env::var("NODE_ENV").map(|v| v == "production").unwrap_or(false);
        let is_test = std::env::var("NODE_ENV").map(|v| v == "test").unwrap_or(false);
        let data_dir = PathBuf::from(string("LEYRA_DATA_DIR", "leyra-data"));
        let db_path = var("LEYRA_DB").unwrap_or_else(|| data_dir.join("leyra.db").to_string_lossy().into_owned());
        let endpoint = string("MINIO_ENDPOINT", "http://localhost:9000");
        Config {
            is_production,
            is_test,
            host: string("HOST", "0.0.0.0"),
            api_port: num("API_PORT", 3000),
            sync_port: num("SYNC_PORT", 3001),
            db_path,
            postgres_url: var("DRIZZLE_DATABASE_URL").or_else(|| var("POSTGRES_URL")),
            cors_origins: string("CORS_ORIGINS", "http://localhost:5173,http://127.0.0.1:5173")
                .split(',')
                .map(|o| o.trim().to_string())
                .filter(|o| !o.is_empty())
                .collect(),
            app_url: string("APP_URL", "http://localhost:5173"),
            auth: AuthConfig {
                jwt_secret: string("JWT_SECRET", "changeme"),
                access_ttl_seconds: num("ACCESS_TOKEN_TTL", 15 * 60),
                refresh_ttl_seconds: num("REFRESH_TOKEN_TTL", 7 * 24 * 60 * 60),
                magic_link_ttl_seconds: num("MAGIC_LINK_TTL", 15 * 60),
                expose_dev_links: boolean("MAGIC_LINK_DEV_EXPOSE", !is_production),
                secure_cookies: boolean("SECURE_COOKIES", is_production),
                min_password_length: 8,
                rate_limit_per_minute: num("AUTH_RATE_LIMIT", 20),
                signup_disabled: boolean("DISABLE_SIGNUP", false),
            },
            mail: MailConfig {
                host: string("SMTP_HOST", ""),
                port: num("SMTP_PORT", 1025),
                secure: boolean("SMTP_SECURE", false),
                user: string("SMTP_USER", ""),
                pass: string("SMTP_PASS", ""),
                from: string("MAIL_FROM", "Leyra <no-reply@leyra.local>"),
            },
            storage: StorageConfig {
                driver: string("STORAGE_DRIVER", if cfg!(feature = "bun-services") { "s3" } else { "disk" }),
                dir: var("LEYRA_FILES_DIR").map(PathBuf::from).unwrap_or_else(|| data_dir.join("files")),
                public_endpoint: var("MINIO_PUBLIC_ENDPOINT").unwrap_or_else(|| endpoint.clone()),
                endpoint,
                access_key: string("MINIO_ACCESS_KEY", "minio"),
                secret_key: string("MINIO_SECRET_KEY", "minio123"),
                bucket: string("MINIO_BUCKET", "files"),
                region: string("MINIO_REGION", "us-east-1"),
                expires_in_seconds: num("MINIO_EXPIRES", 600),
                max_upload_bytes: num("MAX_UPLOAD_BYTES", 25 * 1024 * 1024),
                orphan_ttl_seconds: num("ORPHAN_TTL", 24 * 60 * 60),
            },
            search: SearchConfig {
                enabled: boolean("SEARCH_ENABLED", true),
                debounce_ms: num("SEARCH_DEBOUNCE_MS", 2000),
                meili_host: var("MEILI_HOST"),
                meili_key: string("MEILI_MASTER_KEY", "devkey"),
            },
            sync: SyncConfig {
                snapshot_every_updates: num("SYNC_SNAPSHOT_EVERY", 50),
                snapshot_interval_ms: num("SYNC_SNAPSHOT_INTERVAL_MS", 30_000),
                snapshot_idle_ms: num("SYNC_SNAPSHOT_IDLE_MS", 3_000),
                delta_retention_days: num("SYNC_DELTA_RETENTION_DAYS", 7),
                version_interval_ms: num("SYNC_VERSION_INTERVAL_MS", 10 * 60_000),
                room_idle_ms: num("SYNC_ROOM_IDLE_MS", 60_000),
            },
            log_requests: boolean("LOG_REQUESTS", !is_test),
            hub: HubConfig { sso_secret: string("LEYRA_HUB_SSO_SECRET", ""), workspace_slug: string("LEYRA_HUB_WORKSPACE_SLUG", "") },
            web_dir: string("LEYRA_WEB_DIR", ""),
            sync_on_api: boolean("SYNC_ON_API", false),
            data_dir,
        }
    }

    /// A local, single-user configuration for the desktop app (no remote server).
    pub fn local(data_dir: PathBuf) -> Self {
        let mut c = Config::from_env();
        c.host = "127.0.0.1".into();
        c.api_port = 0;
        c.db_path = data_dir.join("leyra.db").to_string_lossy().into_owned();
        // Local data stays in this computer's SQLite file, whatever the environment says.
        c.postgres_url = None;
        c.search.meili_host = None;
        c.storage.driver = "disk".into();
        c.storage.dir = data_dir.join("files");
        c.data_dir = data_dir;
        c.log_requests = false;
        c
    }
}
