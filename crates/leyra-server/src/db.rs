//! Storage: SQLite by default (one file, nothing else to run), or with the `postgres` feature and
//! `DRIZZLE_DATABASE_URL` / `POSTGRES_URL` set, the Bun version's Postgres database ([`pg`]). One
//! connection behind a mutex: Leyra is mostly a single-user app, SQLite serializes writes anyway,
//! and it keeps memory use tiny. The services use [`Connection`], which is the same on both.
//!
//! Conventions:
//! - ids are lowercase uuid strings, timestamps ISO-8601 UTC with milliseconds (`now()`), which is
//!   what `JSON.stringify(Date)` produced in the Bun API, so JSON output is identical and sortable.
//! - jsonb columns are TEXT holding JSON; booleans are INTEGER 0/1; bytea is BLOB.
//! - Only route handlers (and background tasks) call [`Db::call`] / [`Db::tx`]; service functions
//!   take `&Connection` so they compose inside one transaction. Never call `Db::call` while already
//!   inside one: the mutex is not re-entrant.
//! - Don't emit events or await while holding the connection.

use std::sync::Mutex;

use rusqlite::OptionalExtension as _;
use serde_json::Value;

use crate::http::{ApiError, ApiResult};

mod conn;
#[cfg(feature = "postgres")]
mod pg;

pub use conn::{Connection, Params, Row, Statement, params_from_iter};
pub use rusqlite::params;

pub struct Db {
    conn: Mutex<Connection>,
}

impl Db {
    pub fn open(path: &str) -> anyhow::Result<Db> {
        if path != ":memory:" {
            if let Some(parent) = std::path::Path::new(path).parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent)?;
                }
            }
        }
        let conn = rusqlite::Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;
             PRAGMA cache_size = -4000;",
        )?;
        conn.set_prepared_statement_cache_capacity(128);
        migrate(&conn)?;
        Ok(Db { conn: Mutex::new(Connection::Lite(conn)) })
    }

    /// The Bun version's Postgres database at `url` (migrated like packages/db's `runMigrations`).
    #[cfg(feature = "postgres")]
    pub fn connect_postgres(url: &str) -> anyhow::Result<Db> {
        Ok(Db { conn: Mutex::new(Connection::Pg(pg::PgConn::connect(url)?)) })
    }

    /// SQLite at `path`, or Postgres when `postgres_url` is given.
    pub fn open_configured(path: &str, postgres_url: Option<&str>) -> anyhow::Result<Db> {
        match postgres_url {
            None => Db::open(path),
            #[cfg(feature = "postgres")]
            Some(url) => Db::connect_postgres(url),
            #[cfg(not(feature = "postgres"))]
            Some(_) => anyhow::bail!("a Postgres URL is set, but this build has no Postgres support (build with --features postgres)"),
        }
    }

    pub fn is_postgres(&self) -> bool {
        self.conn.lock().unwrap_or_else(|p| p.into_inner()).is_postgres()
    }

    /// Run `f` with the connection (outside a transaction).
    pub fn call<T>(&self, f: impl FnOnce(&Connection) -> ApiResult<T>) -> ApiResult<T> {
        let conn = self.conn.lock().unwrap_or_else(|p| p.into_inner());
        f(&conn)
    }

    /// Run `f` in a transaction; rolled back when `f` returns an error (or panics).
    pub fn tx<T>(&self, f: impl FnOnce(&Connection) -> ApiResult<T>) -> ApiResult<T> {
        struct Guard<'a>(&'a Connection, bool);
        impl Drop for Guard<'_> {
            fn drop(&mut self) {
                if !self.1 {
                    let _ = self.0.execute_batch("ROLLBACK");
                }
            }
        }
        let conn = self.conn.lock().unwrap_or_else(|p| p.into_inner());
        conn.execute_batch("BEGIN")?;
        let mut guard = Guard(&conn, false);
        let out = f(&conn)?;
        conn.execute_batch("COMMIT")?;
        guard.1 = true;
        Ok(out)
    }

    pub fn ping(&self) -> bool {
        self.call(|c| Ok(c.query_row("select 1", [], |r| r.get::<_, i64>(0))?)).is_ok()
    }
}

/// Current time as `2026-12-18T20:31:41.123Z`.
pub fn now() -> String {
    iso(chrono::Utc::now())
}

pub fn iso(t: chrono::DateTime<chrono::Utc>) -> String {
    t.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

/// `now() + seconds`
pub fn from_now(seconds: i64) -> String {
    iso(chrono::Utc::now() + chrono::Duration::seconds(seconds))
}

/// Parses an ISO date the way `new Date(string)` would accept the common forms.
pub fn parse_time(s: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    if let Ok(t) = chrono::DateTime::parse_from_rfc3339(s) {
        return Some(t.with_timezone(&chrono::Utc));
    }
    if let Ok(d) = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return Some(d.and_hms_opt(0, 0, 0)?.and_utc());
    }
    for fmt in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M"] {
        if let Ok(t) = chrono::NaiveDateTime::parse_from_str(s, fmt) {
            return Some(t.and_utc());
        }
    }
    None
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Parses a JSON TEXT column; NULL or invalid becomes `Value::Null`.
pub fn json_col(text: Option<String>) -> Value {
    text.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

pub fn to_json_text(value: &Value) -> String {
    value.to_string()
}

/// `query_row(...).optional()` mapped into the API error type.
pub fn optional<T>(result: rusqlite::Result<T>) -> ApiResult<Option<T>> {
    result.optional().map_err(ApiError::from)
}

/// Builds `?, ?, ?` for an `IN (...)` list.
pub fn placeholders(n: usize) -> String {
    vec!["?"; n].join(", ")
}

// ---------------------------------------------------------------------------------------------
// Schema: packages/db/migrations 000-004 translated to SQLite.
// ---------------------------------------------------------------------------------------------

const SCHEMA_VERSION: i64 = 1;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS workspaces (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  slug TEXT NOT NULL UNIQUE,
  created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS users (
  id TEXT PRIMARY KEY,
  email TEXT NOT NULL UNIQUE,
  name TEXT,
  password_hash TEXT,
  created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS memberships (
  id TEXT PRIMARY KEY,
  workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
  user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  role TEXT NOT NULL DEFAULT 'editor',
  created_at TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS memberships_workspace_user_idx ON memberships (workspace_id, user_id);
CREATE INDEX IF NOT EXISTS memberships_user_idx ON memberships (user_id);

CREATE TABLE IF NOT EXISTS pages (
  id TEXT PRIMARY KEY,
  workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
  parent_id TEXT REFERENCES pages(id) ON DELETE CASCADE,
  title TEXT NOT NULL DEFAULT 'Untitled',
  icon TEXT,
  position TEXT NOT NULL DEFAULT '0',
  version INTEGER NOT NULL DEFAULT 1,
  archived_at TEXT,
  -- JSON {state: base64 Yjs update, seq, plaintext, updatedAt} (DocSnapshot)
  snapshot TEXT,
  created_by TEXT REFERENCES users(id),
  updated_at TEXT NOT NULL,
  created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS pages_workspace_idx ON pages (workspace_id);
CREATE INDEX IF NOT EXISTS pages_parent_idx ON pages (parent_id);

CREATE TABLE IF NOT EXISTS blocks (
  id TEXT PRIMARY KEY,
  page_id TEXT NOT NULL REFERENCES pages(id) ON DELETE CASCADE,
  parent_id TEXT REFERENCES blocks(id) ON DELETE CASCADE,
  type TEXT NOT NULL,
  props TEXT NOT NULL DEFAULT '{}',
  position TEXT NOT NULL DEFAULT '0',
  created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS blocks_page_idx ON blocks (page_id);

CREATE TABLE IF NOT EXISTS databases (
  id TEXT PRIMARY KEY,
  workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
  name TEXT NOT NULL DEFAULT 'Untitled',
  icon TEXT,
  version INTEGER NOT NULL DEFAULT 1,
  archived_at TEXT,
  snapshot TEXT,
  updated_at TEXT NOT NULL,
  created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS databases_workspace_idx ON databases (workspace_id);

CREATE TABLE IF NOT EXISTS db_properties (
  id TEXT PRIMARY KEY,
  db_id TEXT NOT NULL REFERENCES databases(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  type TEXT NOT NULL,
  config TEXT NOT NULL DEFAULT '{}',
  position TEXT NOT NULL DEFAULT '0'
);
CREATE INDEX IF NOT EXISTS db_properties_db_idx ON db_properties (db_id);

CREATE TABLE IF NOT EXISTS db_entries (
  id TEXT PRIMARY KEY,
  db_id TEXT NOT NULL REFERENCES databases(id) ON DELETE CASCADE,
  title TEXT NOT NULL DEFAULT 'Untitled',
  position TEXT NOT NULL DEFAULT '0',
  created_by TEXT REFERENCES users(id) ON DELETE SET NULL,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS db_entries_db_idx ON db_entries (db_id);

CREATE TABLE IF NOT EXISTS db_entry_properties (
  id TEXT PRIMARY KEY,
  entry_id TEXT NOT NULL REFERENCES db_entries(id) ON DELETE CASCADE,
  property_id TEXT NOT NULL REFERENCES db_properties(id) ON DELETE CASCADE,
  value TEXT
);
CREATE UNIQUE INDEX IF NOT EXISTS db_entry_properties_entry_property_idx ON db_entry_properties (entry_id, property_id);
CREATE INDEX IF NOT EXISTS db_entry_properties_property_idx ON db_entry_properties (property_id);

CREATE TABLE IF NOT EXISTS relations (
  id TEXT PRIMARY KEY,
  from_entry_id TEXT NOT NULL REFERENCES db_entries(id) ON DELETE CASCADE,
  to_entry_id TEXT NOT NULL REFERENCES db_entries(id) ON DELETE CASCADE,
  property_id TEXT NOT NULL REFERENCES db_properties(id) ON DELETE CASCADE
);
CREATE UNIQUE INDEX IF NOT EXISTS relations_from_to_property_idx ON relations (from_entry_id, to_entry_id, property_id);

CREATE TABLE IF NOT EXISTS db_views (
  id TEXT PRIMARY KEY,
  db_id TEXT NOT NULL REFERENCES databases(id) ON DELETE CASCADE,
  name TEXT NOT NULL DEFAULT 'Default',
  type TEXT NOT NULL DEFAULT 'table' CHECK (type IN ('table', 'board', 'gallery')),
  config TEXT NOT NULL DEFAULT '{}',
  position TEXT NOT NULL DEFAULT '0',
  created_at TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS db_views_db_name_idx ON db_views (db_id, name);

CREATE TABLE IF NOT EXISTS db_view_preferences (
  id TEXT PRIMARY KEY,
  user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  db_id TEXT NOT NULL REFERENCES databases(id) ON DELETE CASCADE,
  view_id TEXT NOT NULL REFERENCES db_views(id) ON DELETE CASCADE,
  updated_at TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS db_view_preferences_user_db_idx ON db_view_preferences (user_id, db_id);

CREATE TABLE IF NOT EXISTS files (
  id TEXT PRIMARY KEY,
  workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  mime TEXT NOT NULL,
  size INTEGER NOT NULL,
  storage_key TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'ready',
  thumbnail_key TEXT,
  uploaded_by TEXT REFERENCES users(id),
  created_at TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS files_storage_key_idx ON files (storage_key);
CREATE INDEX IF NOT EXISTS files_workspace_idx ON files (workspace_id);

CREATE TABLE IF NOT EXISTS permissions (
  id TEXT PRIMARY KEY,
  workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
  user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  resource_type TEXT NOT NULL,
  resource_id TEXT,
  role TEXT NOT NULL,
  created_at TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS permissions_user_resource_idx ON permissions (user_id, resource_type, resource_id);

CREATE TABLE IF NOT EXISTS versions (
  id TEXT PRIMARY KEY,
  resource_type TEXT NOT NULL,
  resource_id TEXT NOT NULL,
  revision TEXT NOT NULL,
  data TEXT,
  created_by TEXT REFERENCES users(id) ON DELETE SET NULL,
  created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS versions_resource_idx ON versions (resource_type, resource_id, created_at);

CREATE TABLE IF NOT EXISTS page_updates (
  id TEXT PRIMARY KEY,
  page_id TEXT NOT NULL REFERENCES pages(id) ON DELETE CASCADE,
  client_id TEXT NOT NULL,
  seq INTEGER NOT NULL,
  "update" BLOB NOT NULL,
  created_at TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS page_updates_page_seq_idx ON page_updates (page_id, seq);

CREATE TABLE IF NOT EXISTS database_updates (
  id TEXT PRIMARY KEY,
  db_id TEXT NOT NULL REFERENCES databases(id) ON DELETE CASCADE,
  client_id TEXT NOT NULL,
  seq INTEGER NOT NULL,
  "update" BLOB NOT NULL,
  created_at TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS database_updates_db_seq_idx ON database_updates (db_id, seq);

CREATE TABLE IF NOT EXISTS refresh_tokens (
  id TEXT PRIMARY KEY,
  user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  token_hash TEXT NOT NULL UNIQUE,
  family_id TEXT NOT NULL,
  expires_at TEXT NOT NULL,
  revoked_at TEXT,
  replaced_by TEXT,
  user_agent TEXT,
  created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS refresh_tokens_family_idx ON refresh_tokens (family_id);

CREATE TABLE IF NOT EXISTS magic_links (
  id TEXT PRIMARY KEY,
  user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  token_hash TEXT NOT NULL UNIQUE,
  expires_at TEXT NOT NULL,
  used_at TEXT,
  created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS audit_logs (
  id TEXT PRIMARY KEY,
  workspace_id TEXT REFERENCES workspaces(id) ON DELETE CASCADE,
  actor_id TEXT REFERENCES users(id) ON DELETE SET NULL,
  action TEXT NOT NULL,
  resource_type TEXT NOT NULL,
  resource_id TEXT,
  metadata TEXT NOT NULL DEFAULT '{}',
  ip TEXT,
  created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS audit_logs_workspace_created_idx ON audit_logs (workspace_id, created_at);

CREATE TABLE IF NOT EXISTS page_templates (
  id TEXT PRIMARY KEY,
  workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  description TEXT NOT NULL DEFAULT '',
  icon TEXT,
  title TEXT NOT NULL DEFAULT 'Untitled',
  blocks TEXT NOT NULL DEFAULT '[]',
  created_by TEXT REFERENCES users(id) ON DELETE SET NULL,
  created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS automations (
  id TEXT PRIMARY KEY,
  workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
  db_id TEXT NOT NULL REFERENCES databases(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  enabled INTEGER NOT NULL DEFAULT 1,
  "trigger" TEXT NOT NULL,
  actions TEXT NOT NULL DEFAULT '[]',
  created_by TEXT REFERENCES users(id) ON DELETE SET NULL,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS automations_db_idx ON automations (db_id);

CREATE TABLE IF NOT EXISTS automation_runs (
  id TEXT PRIMARY KEY,
  automation_id TEXT NOT NULL REFERENCES automations(id) ON DELETE CASCADE,
  entry_id TEXT,
  status TEXT NOT NULL,
  error TEXT,
  created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS automation_runs_automation_idx ON automation_runs (automation_id, created_at);

CREATE TABLE IF NOT EXISTS plugins (
  id TEXT PRIMARY KEY,
  workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  version TEXT NOT NULL,
  manifest TEXT NOT NULL,
  wasm BLOB NOT NULL,
  sha256 TEXT NOT NULL,
  enabled INTEGER NOT NULL DEFAULT 1,
  created_by TEXT REFERENCES users(id) ON DELETE SET NULL,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS plugins_workspace_name_idx ON plugins (workspace_id, name);

CREATE TABLE IF NOT EXISTS plugin_runs (
  id TEXT PRIMARY KEY,
  plugin_id TEXT NOT NULL REFERENCES plugins(id) ON DELETE CASCADE,
  event TEXT NOT NULL,
  status TEXT NOT NULL,
  duration_ms INTEGER NOT NULL DEFAULT 0,
  logs TEXT NOT NULL DEFAULT '[]',
  actions TEXT NOT NULL DEFAULT '[]',
  error TEXT,
  created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS plugin_runs_plugin_idx ON plugin_runs (plugin_id, created_at);
"#;

fn migrate(conn: &rusqlite::Connection) -> anyhow::Result<()> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version < SCHEMA_VERSION {
        conn.execute_batch(SCHEMA)?;
        conn.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn schema_applies() {
        let db = super::Db::open(":memory:").unwrap();
        assert!(db.ping());
    }

    fn names(db: &super::Db, kind: &str, table: Option<&str>) -> Vec<String> {
        let conn = db.conn.lock().unwrap();
        let sql = match table {
            Some(_) => "SELECT name FROM sqlite_master WHERE type = ?1 AND tbl_name = ?2",
            None => "SELECT name FROM sqlite_master WHERE type = ?1 AND ?2 IS NULL",
        };
        let mut stmt = conn.prepare(sql).unwrap();
        stmt.query_map(rusqlite::params![kind, table], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
    }

    // packages/db/tests/schema.test.ts: "defines every table from the spec"
    #[test]
    fn defines_every_table_from_the_spec() {
        let db = super::Db::open(":memory:").unwrap();
        let tables = names(&db, "table", None);
        for required in [
            "workspaces", "users", "memberships", "pages", "blocks", "databases", "db_properties", "db_entries", "db_entry_properties",
            "relations", "files", "permissions", "page_updates", "database_updates", "versions",
            // the rest of packages/db's schema
            "db_views", "db_view_preferences", "refresh_tokens", "magic_links", "audit_logs", "page_templates",
        ] {
            assert!(tables.iter().any(|t| t == required), "missing table {required}");
        }
    }

    // "declares the unique indexes upserts rely on"
    #[test]
    fn declares_the_unique_indexes_upserts_rely_on() {
        let db = super::Db::open(":memory:").unwrap();
        for (table, index) in [
            ("memberships", "memberships_workspace_user_idx"),
            ("db_views", "db_views_db_name_idx"),
            ("db_view_preferences", "db_view_preferences_user_db_idx"),
            ("db_entry_properties", "db_entry_properties_entry_property_idx"),
            ("page_updates", "page_updates_page_seq_idx"),
        ] {
            assert!(names(&db, "index", Some(table)).iter().any(|i| i == index), "missing index {index}");
            let conn = db.conn.lock().unwrap();
            let sql: String = conn.query_row("SELECT sql FROM sqlite_master WHERE name = ?1", [index], |r| r.get(0)).unwrap();
            assert!(sql.starts_with("CREATE UNIQUE INDEX"), "{index} is not unique");
        }
    }

    // packages/db's "ships ordered SQL migrations" checks the Postgres migration files that
    // `runMigrations` applies in order, once each, "safe to run repeatedly". Here the schema is one
    // script versioned by `PRAGMA user_version`: the same guarantees, checked on a database file.
    #[test]
    fn migrates_once_and_safely_again() {
        let dir = std::env::temp_dir().join(format!("leyra-migrate-{}", super::new_id()));
        let path = dir.join("leyra.db");
        let path = path.to_str().unwrap();
        {
            let db = super::Db::open(path).unwrap();
            let conn = db.conn.lock().unwrap();
            let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
            assert_eq!(version, super::SCHEMA_VERSION);
            conn.execute("INSERT INTO workspaces (id, name, slug, created_at) VALUES ('w1', 'Kept', 'kept', '2026-01-01T00:00:00.000Z')", []).unwrap();
        }
        // Reopened: nothing re-applied, the data stays.
        {
            let db = super::Db::open(path).unwrap();
            let conn = db.conn.lock().unwrap();
            let name: String = conn.query_row("SELECT name FROM workspaces WHERE id = 'w1'", [], |r| r.get(0)).unwrap();
            assert_eq!(name, "Kept");
            // An older file (version 0) is brought up to date without touching its rows.
            conn.execute_batch("PRAGMA user_version = 0").unwrap();
        }
        {
            let db = super::Db::open(path).unwrap();
            let conn = db.conn.lock().unwrap();
            let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
            assert_eq!(version, super::SCHEMA_VERSION);
            let n: i64 = conn.query_row("SELECT COUNT(*) FROM workspaces", [], |r| r.get(0)).unwrap();
            assert_eq!(n, 1);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    // "cascades block children and page deletes"
    #[test]
    fn cascades_block_children_and_page_deletes() {
        let db = super::Db::open(":memory:").unwrap();
        let conn = db.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT on_delete FROM pragma_foreign_key_list('blocks')").unwrap();
        let actions: Vec<String> = stmt.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        assert!(!actions.is_empty());
        assert!(actions.iter().all(|a| a == "CASCADE"), "{actions:?}");
        let on: i64 = conn.query_row("PRAGMA foreign_keys", [], |r| r.get(0)).unwrap();
        assert_eq!(on, 1, "foreign keys must be enforced for the cascades");
    }
}
