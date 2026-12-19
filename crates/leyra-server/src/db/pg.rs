//! Postgres with the Bun version's schema (packages/db/migrations, applied and tracked the way
//! packages/db/src/migrate.ts does), so the Rust server runs on a database the Bun server made.
//!
//! The services' SQL is written for SQLite; [`translate`] rewrites the few SQLite idioms they use.
//! Values cross as rusqlite values: a parameter is converted to the type Postgres inferred for it
//! (uuid, timestamptz, jsonb, boolean, enum, ...), and a column is read back as SQLite would hold it
//! (uuid and timestamptz as text, jsonb as JSON text, boolean as 0/1).
//!
//! The synchronous `postgres` client must not run on a tokio thread, so one worker thread owns the
//! connection and the callers (already serialized by `Db`'s mutex) hand it each statement.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, SyncSender, channel, sync_channel};
use std::sync::{Arc, LazyLock};

use postgres::types::{IsNull, Kind, ToSql, Type, to_sql_checked};
use postgres::{Client, NoTls};
use regex::Regex;
use rusqlite::types::Value;
use rusqlite::{Error, Result};

use super::conn::Row;

const MIGRATIONS: &[(&str, &str)] = &[
    ("000_initial.sql", include_str!("../../../../packages/db/migrations/000_initial.sql")),
    ("001_add_db_views.sql", include_str!("../../../../packages/db/migrations/001_add_db_views.sql")),
    ("002_complete_schema.sql", include_str!("../../../../packages/db/migrations/002_complete_schema.sql")),
    ("003_automations.sql", include_str!("../../../../packages/db/migrations/003_automations.sql")),
    ("004_plugins.sql", include_str!("../../../../packages/db/migrations/004_plugins.sql")),
];
const TRACKING_TABLE: &str = "_leyra_migrations";

enum Request {
    Query { sql: String, params: Vec<Value>, reply: SyncSender<Result<Vec<Row>>> },
    Execute { sql: String, params: Vec<Value>, reply: SyncSender<Result<usize>> },
    Batch { sql: String, reply: SyncSender<Result<()>> },
}

pub struct PgConn {
    requests: Sender<Request>,
}

impl PgConn {
    /// Connects, applies the Bun migrations not yet applied, and starts the worker.
    pub fn connect(url: &str) -> anyhow::Result<PgConn> {
        let url = url.to_string();
        let (ready_tx, ready_rx) = sync_channel::<anyhow::Result<()>>(1);
        let (requests, rx) = channel::<Request>();
        std::thread::Builder::new().name("leyra-postgres".into()).spawn(move || {
            let mut client = match Client::connect(&url, NoTls).map_err(anyhow::Error::from).and_then(|mut c| migrate(&mut c).map(|_| c)) {
                Ok(c) => c,
                Err(err) => {
                    let _ = ready_tx.send(Err(err));
                    return;
                }
            };
            let _ = ready_tx.send(Ok(()));
            serve(&mut client, rx);
        })?;
        ready_rx.recv().map_err(|_| anyhow::anyhow!("postgres worker stopped"))??;
        Ok(PgConn { requests })
    }

    fn ask<T>(&self, make: impl FnOnce(SyncSender<Result<T>>) -> Request) -> Result<T> {
        let (tx, rx) = sync_channel(1);
        self.requests.send(make(tx)).map_err(|_| failure("postgres connection closed"))?;
        rx.recv().map_err(|_| failure("postgres connection closed"))?
    }

    pub fn query(&self, sql: &str, params: Vec<Value>) -> Result<Vec<Row>> {
        self.ask(|reply| Request::Query { sql: sql.to_string(), params, reply })
    }

    pub fn execute(&self, sql: &str, params: Vec<Value>) -> Result<usize> {
        self.ask(|reply| Request::Execute { sql: sql.to_string(), params, reply })
    }

    pub fn batch(&self, sql: &str) -> Result<()> {
        self.ask(|reply| Request::Batch { sql: sql.to_string(), reply })
    }
}

fn migrate(client: &mut Client) -> anyhow::Result<()> {
    // One server migrates at a time (two starting together would race to create the schema).
    client.batch_execute("SELECT pg_advisory_lock(7461721)")?;
    let out = migrate_locked(client);
    client.batch_execute("SELECT pg_advisory_unlock(7461721)")?;
    out
}

fn migrate_locked(client: &mut Client) -> anyhow::Result<()> {
    client.batch_execute(&format!(
        "SET client_min_messages = warning; CREATE TABLE IF NOT EXISTS \"{TRACKING_TABLE}\" (\"name\" text PRIMARY KEY, \"applied_at\" timestamptz NOT NULL DEFAULT now())"
    ))?;
    let applied: Vec<String> = client.query(&format!("SELECT name FROM \"{TRACKING_TABLE}\""), &[])?.iter().map(|r| r.get(0)).collect();
    for (name, body) in MIGRATIONS {
        if applied.iter().any(|a| a == name) {
            continue;
        }
        let mut tx = client.transaction()?;
        tx.batch_execute(body)?;
        tx.execute(&format!("INSERT INTO \"{TRACKING_TABLE}\" (name) VALUES ($1)"), &[name])?;
        tx.commit()?;
        crate::logger::info(&format!("applied {name}"), serde_json::json!({}));
    }
    Ok(())
}

fn serve(client: &mut Client, rx: Receiver<Request>) {
    let mut cache: HashMap<String, postgres::Statement> = HashMap::new();
    let mut in_tx = false;
    for request in rx {
        match request {
            Request::Query { sql, params, reply } => {
                let _ = reply.send(guarded(client, in_tx, |c| run_query(c, &mut cache, &sql, &params)));
            }
            Request::Execute { sql, params, reply } => {
                let _ = reply.send(guarded(client, in_tx, |c| {
                    let stmt = prepare(c, &mut cache, &sql)?;
                    let args = bind(&stmt, &params);
                    c.execute(&stmt, &refs(&args)).map(|n| n as usize).map_err(convert)
                }));
            }
            Request::Batch { sql, reply } => {
                let verb = sql.trim().trim_end_matches(';').to_ascii_uppercase();
                let result = client.batch_execute(&sql).map_err(convert);
                if result.is_ok() {
                    match verb.as_str() {
                        "BEGIN" | "BEGIN TRANSACTION" => in_tx = true,
                        "COMMIT" | "ROLLBACK" | "END" => in_tx = false,
                        _ => {}
                    }
                }
                let _ = reply.send(result);
            }
        }
    }
}

/// In a transaction a failed statement would abort the whole transaction in Postgres, while
/// SQLite carries on (and the services rely on that, e.g. trying a name and taking the next one
/// on a unique violation). A savepoint around each statement gives SQLite's behaviour.
fn guarded<T>(client: &mut Client, in_tx: bool, f: impl FnOnce(&mut Client) -> Result<T>) -> Result<T> {
    if !in_tx {
        return f(client);
    }
    client.batch_execute("SAVEPOINT leyra_stmt").map_err(convert)?;
    let out = f(client);
    let end = if out.is_ok() { "RELEASE SAVEPOINT leyra_stmt" } else { "ROLLBACK TO SAVEPOINT leyra_stmt; RELEASE SAVEPOINT leyra_stmt" };
    client.batch_execute(end).map_err(convert)?;
    out
}

fn prepare(client: &mut Client, cache: &mut HashMap<String, postgres::Statement>, sql: &str) -> Result<postgres::Statement> {
    if let Some(s) = cache.get(sql) {
        return Ok(s.clone());
    }
    let stmt = client.prepare(&translate(sql)).map_err(convert)?;
    if cache.len() > 512 {
        cache.clear();
    }
    cache.insert(sql.to_string(), stmt.clone());
    Ok(stmt)
}

fn run_query(client: &mut Client, cache: &mut HashMap<String, postgres::Statement>, sql: &str, params: &[Value]) -> Result<Vec<Row>> {
    let stmt = prepare(client, cache, sql)?;
    let args = bind(&stmt, params);
    let rows = client.query(&stmt, &refs(&args)).map_err(convert)?;
    let names: Arc<[String]> = stmt.columns().iter().map(|c| c.name().to_string()).collect();
    rows.iter()
        .map(|r| {
            let values = (0..names.len()).map(|i| read(r, i)).collect::<Result<Vec<_>>>()?;
            Ok(Row::new(names.clone(), values))
        })
        .collect()
}

// ---- SQL ----------------------------------------------------------------------------------------

static JSON_EXTRACT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)json_extract\(\s*([\w.]+)\s*,\s*'\$\.(\w+)'\s*\)").unwrap());
static ROWID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\browid\b").unwrap());
static AS_REAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bAS\s+REAL\b").unwrap());
static IS_PARAM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bIS\s+(NOT\s+)?\?").unwrap());

/// SQLite's scalar `max(a, b, ..)` / `min(..)` (more than one argument) → `GREATEST` / `LEAST`;
/// the one-argument aggregates stay.
fn scalar_min_max(sql: &str) -> String {
    let bytes = sql.as_bytes();
    let mut out = String::with_capacity(sql.len() + 16);
    let mut i = 0;
    while i < sql.len() {
        let word_start = i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
        let name = sql.get(i..i + 4).map(str::to_ascii_lowercase);
        if word_start && matches!(name.as_deref(), Some("max(") | Some("min(")) {
            // Find the matching parenthesis and count the top-level commas.
            let (mut depth, mut commas, mut j) = (0i32, 0, i + 3);
            while j < sql.len() {
                match bytes[j] {
                    b'(' => depth += 1,
                    b')' => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    b',' if depth == 1 => commas += 1,
                    _ => {}
                }
                j += 1;
            }
            if commas > 0 {
                out.push_str(if name.as_deref() == Some("max(") { "GREATEST(" } else { "LEAST(" });
                i += 4;
                continue;
            }
        }
        let ch = sql[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// SQLite SQL as the services write it → Postgres: `?`/`?N` → `$N` (SQLite's numbering), null-safe
/// `IS ?` → `IS NOT DISTINCT FROM`, scalar `max`/`min` → `GREATEST`/`LEAST`, `json_extract(c,
/// '$.k')` → `(c->>'k')`, `rowid` (insertion order tie-breaks) → `ctid`, `REAL` → `double precision`.
pub fn translate(sql: &str) -> String {
    let sql = scalar_min_max(sql);
    let sql = JSON_EXTRACT.replace_all(&sql, "($1->>'$2')");
    let sql = ROWID.replace_all(&sql, "ctid");
    let sql = AS_REAL.replace_all(&sql, "AS double precision");
    let sql = IS_PARAM.replace_all(&sql, |c: &regex::Captures| if c.get(1).is_some() { "IS DISTINCT FROM ?" } else { "IS NOT DISTINCT FROM ?" }.to_string());
    let mut out = String::with_capacity(sql.len() + 8);
    let (mut quote, mut max) = (None::<char>, 0usize);
    let mut chars = sql.chars().peekable();
    while let Some(ch) = chars.next() {
        match quote {
            Some(q) => {
                out.push(ch);
                if ch == q {
                    quote = None;
                }
            }
            None if ch == '\'' || ch == '"' => {
                quote = Some(ch);
                out.push(ch);
            }
            None if ch == '?' => {
                let mut digits = String::new();
                while let Some(d) = chars.peek().filter(|d| d.is_ascii_digit()) {
                    digits.push(*d);
                    chars.next();
                }
                let n = digits.parse().unwrap_or(max + 1);
                max = max.max(n);
                out.push('$');
                out.push_str(&n.to_string());
            }
            None => out.push(ch),
        }
    }
    out
}

// ---- values -------------------------------------------------------------------------------------

/// A parameter converted, when bound, to the type Postgres inferred for it.
#[derive(Debug)]
struct Param(Value);

type BoxError = Box<dyn std::error::Error + Sync + Send>;

impl ToSql for Param {
    fn to_sql(&self, ty: &Type, out: &mut bytes::BytesMut) -> std::result::Result<IsNull, BoxError> {
        if let Kind::Enum(_) = ty.kind() {
            return match &self.0 {
                Value::Null => Ok(IsNull::Yes),
                Value::Text(s) => {
                    out.extend_from_slice(s.as_bytes());
                    Ok(IsNull::No)
                }
                other => Err(format!("{other:?} for an enum").into()),
            };
        }
        match &self.0 {
            Value::Null => Ok(IsNull::Yes),
            Value::Integer(i) => match *ty {
                Type::BOOL => (*i != 0).to_sql(ty, out),
                Type::INT2 => i16::try_from(*i)?.to_sql(ty, out),
                Type::INT4 => i32::try_from(*i)?.to_sql(ty, out),
                Type::FLOAT4 => (*i as f32).to_sql(ty, out),
                Type::FLOAT8 => (*i as f64).to_sql(ty, out),
                Type::JSON | Type::JSONB => serde_json::Value::from(*i).to_sql(ty, out),
                Type::TEXT | Type::VARCHAR | Type::BPCHAR | Type::NAME | Type::UNKNOWN => i.to_string().to_sql(ty, out),
                _ => i.to_sql(ty, out),
            },
            Value::Real(f) => match *ty {
                Type::FLOAT4 => (*f as f32).to_sql(ty, out),
                Type::INT2 | Type::INT4 | Type::INT8 if f.fract() == 0.0 => Param(Value::Integer(*f as i64)).to_sql(ty, out),
                Type::JSON | Type::JSONB => serde_json::json!(f).to_sql(ty, out),
                Type::TEXT | Type::VARCHAR | Type::BPCHAR | Type::NAME | Type::UNKNOWN => f.to_string().to_sql(ty, out),
                _ => f.to_sql(ty, out),
            },
            Value::Text(s) => match *ty {
                // Not an id at all: matches nothing, as the same text would in SQLite.
                Type::UUID => uuid::Uuid::parse_str(s).unwrap_or(uuid::Uuid::nil()).to_sql(ty, out),
                Type::TIMESTAMPTZ => crate::db::parse_time(s).ok_or_else(|| format!("not a time: {s}"))?.to_sql(ty, out),
                Type::TIMESTAMP => crate::db::parse_time(s).ok_or_else(|| format!("not a time: {s}"))?.naive_utc().to_sql(ty, out),
                Type::JSON | Type::JSONB => serde_json::from_str::<serde_json::Value>(s)?.to_sql(ty, out),
                Type::BOOL => matches!(s.as_str(), "1" | "true").to_sql(ty, out),
                Type::INT2 | Type::INT4 | Type::INT8 => Param(Value::Integer(s.parse()?)).to_sql(ty, out),
                Type::FLOAT4 | Type::FLOAT8 => Param(Value::Real(s.parse()?)).to_sql(ty, out),
                Type::BYTEA => s.as_bytes().to_sql(ty, out),
                _ => s.as_str().to_sql(ty, out),
            },
            Value::Blob(b) => b.as_slice().to_sql(ty, out),
        }
    }

    fn accepts(_: &Type) -> bool {
        true
    }

    to_sql_checked!();
}

fn bind(stmt: &postgres::Statement, params: &[Value]) -> Vec<Param> {
    // SQLite binds missing parameters as NULL.
    (0..stmt.params().len()).map(|i| Param(params.get(i).cloned().unwrap_or(Value::Null))).collect()
}

fn refs(args: &[Param]) -> Vec<&(dyn ToSql + Sync)> {
    args.iter().map(|a| a as &(dyn ToSql + Sync)).collect()
}

/// Any column's text form (enum labels, and anything else sent as text).
struct Raw(String);

impl<'a> postgres::types::FromSql<'a> for Raw {
    fn from_sql(_: &Type, raw: &'a [u8]) -> std::result::Result<Self, BoxError> {
        Ok(Raw(String::from_utf8(raw.to_vec())?))
    }

    fn accepts(_: &Type) -> bool {
        true
    }
}

/// A column as SQLite would hold it.
fn read(row: &postgres::Row, i: usize) -> Result<Value> {
    let ty = row.columns()[i].type_().clone();
    let err = |e: postgres::Error| Error::FromSqlConversionFailure(i, rusqlite::types::Type::Null, Box::new(e));
    macro_rules! get {
        ($t:ty) => {
            row.try_get::<_, Option<$t>>(i).map_err(err)?
        };
    }
    Ok(match ty {
        Type::BOOL => get!(bool).map_or(Value::Null, |b| Value::Integer(b as i64)),
        Type::INT2 => get!(i16).map_or(Value::Null, |n| Value::Integer(n.into())),
        Type::INT4 => get!(i32).map_or(Value::Null, |n| Value::Integer(n.into())),
        Type::INT8 => get!(i64).map_or(Value::Null, Value::Integer),
        Type::OID => get!(u32).map_or(Value::Null, |n| Value::Integer(n.into())),
        Type::FLOAT4 => get!(f32).map_or(Value::Null, |n| Value::Real(n.into())),
        Type::FLOAT8 => get!(f64).map_or(Value::Null, Value::Real),
        Type::UUID => get!(uuid::Uuid).map_or(Value::Null, |u| Value::Text(u.to_string())),
        Type::TIMESTAMPTZ => get!(chrono::DateTime<chrono::Utc>).map_or(Value::Null, |t| Value::Text(crate::db::iso(t))),
        Type::TIMESTAMP => get!(chrono::NaiveDateTime).map_or(Value::Null, |t| Value::Text(crate::db::iso(t.and_utc()))),
        Type::JSON | Type::JSONB => get!(serde_json::Value).map_or(Value::Null, |j| Value::Text(j.to_string())),
        Type::BYTEA => get!(Vec<u8>).map_or(Value::Null, Value::Blob),
        Type::NUMERIC => return Err(Error::FromSqlConversionFailure(i, rusqlite::types::Type::Null, "numeric column: cast it in the query".into())),
        _ => get!(Raw).map_or(Value::Null, |r| Value::Text(r.0)),
    })
}

// ---- errors -------------------------------------------------------------------------------------

fn failure(message: &str) -> Error {
    Error::SqliteFailure(rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_ERROR), Some(message.to_string()))
}

/// A Postgres error as the SQLite error the services check for (constraint violations).
fn convert(err: postgres::Error) -> Error {
    use postgres::error::SqlState;
    let Some(db) = err.as_db_error() else {
        return match std::error::Error::source(&err) {
            Some(source) => Error::ToSqlConversionFailure(source.to_string().into()),
            None => failure(&err.to_string()),
        };
    };
    let code = match db.code() {
        c if *c == SqlState::UNIQUE_VIOLATION => rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE,
        c if *c == SqlState::FOREIGN_KEY_VIOLATION => rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY,
        c if *c == SqlState::NOT_NULL_VIOLATION => rusqlite::ffi::SQLITE_CONSTRAINT_NOTNULL,
        c if *c == SqlState::CHECK_VIOLATION => rusqlite::ffi::SQLITE_CONSTRAINT_CHECK,
        _ => rusqlite::ffi::SQLITE_ERROR,
    };
    Error::SqliteFailure(rusqlite::ffi::Error::new(code), Some(format!("{} ({})", db.message(), db.code().code())))
}

#[cfg(test)]
mod tests {
    use super::translate;
    use crate::db::{Db, new_id, now, params};

    /// Against a real Postgres (CI's `bun-services` job sets `LEYRA_TEST_POSTGRES_URL`): the Bun
    /// schema, every column type round-tripping as SQLite holds it, errors as SQLite reports them,
    /// and SQLite's carry-on-after-an-error inside a transaction.
    #[test]
    fn works_on_the_bun_postgres_schema() {
        let Ok(url) = std::env::var("LEYRA_TEST_POSTGRES_URL") else { return };
        let db = Db::connect_postgres(&url).unwrap();
        // A second start applies nothing again.
        let again = Db::connect_postgres(&url).unwrap();
        let applied: i64 = again.call(|c| Ok(c.query_row("SELECT count(*) FROM _leyra_migrations", [], |r| r.get(0))?)).unwrap();
        assert_eq!(applied, super::MIGRATIONS.len() as i64);
        drop(again);

        let (ws, slug, at) = (new_id(), format!("pg-{}", new_id()), now());
        db.call(|c| {
            c.execute("INSERT INTO workspaces (id, name, slug, created_at) VALUES (?1, ?2, ?3, ?4)", params![ws, "Pg", slug, at])?;
            // uuid and timestamptz come back as the text SQLite holds.
            let (id, created): (String, String) = c.query_row("SELECT id, created_at FROM workspaces WHERE id = ?1", [&ws], |r| Ok((r.get(0)?, r.get(1)?)))?;
            assert_eq!((id.as_str(), created.as_str()), (ws.as_str(), at.as_str()));
            // Not an id: no rows (as in SQLite), not an error.
            assert!(matches!(c.query_row("SELECT id FROM workspaces WHERE id = ?1", ["nope"], |r| r.get::<_, String>(0)), Err(rusqlite::Error::QueryReturnedNoRows)));
            // A unique violation is SQLite's constraint violation.
            let dup = c.execute("INSERT INTO workspaces (id, name, slug, created_at) VALUES (?1, ?2, ?3, ?4)", params![new_id(), "Dup", slug, now()]).unwrap_err();
            assert!(matches!(&dup, rusqlite::Error::SqliteFailure(e, _) if e.code == rusqlite::ErrorCode::ConstraintViolation), "{dup}");
            // jsonb, bytea, boolean.
            let plugin = new_id();
            c.execute(
                "INSERT INTO plugins (id, workspace_id, name, version, manifest, wasm, sha256, enabled, created_at, updated_at) VALUES (?1, ?2, 'p', '1.0.0', ?3, ?4, 'x', ?5, ?6, ?6)",
                params![plugin, ws, r#"{"name":"p","events":["manual"]}"#, vec![0u8, 97, 115, 109], false, now()],
            )?;
            let (manifest, wasm, enabled): (serde_json::Value, Vec<u8>, bool) =
                c.query_row("SELECT manifest, wasm, enabled FROM plugins WHERE id = ?1", [&plugin], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            assert_eq!((manifest, wasm, enabled), (serde_json::json!({ "name": "p", "events": ["manual"] }), vec![0, 97, 115, 109], false));
            let flipped = c.execute("UPDATE plugins SET enabled = ?1 WHERE id = ?2", params![true, plugin])?;
            assert_eq!(flipped, 1);
            // An enum column (db_views.type), a null-safe `IS ?`, `rowid` order and `json_extract`.
            let dbid = new_id();
            c.execute("INSERT INTO databases (id, workspace_id, name, updated_at, created_at) VALUES (?1, ?2, 'D', ?3, ?3)", params![dbid, ws, now()])?;
            c.execute("INSERT INTO db_views (id, db_id, name, type, config, position, created_at) VALUES (?1, ?2, 'Board', ?3, '{}', '1', ?4)", params![new_id(), dbid, "board", now()])?;
            let kinds: Vec<String> = c.prepare("SELECT type FROM db_views WHERE db_id = ?1 ORDER BY CAST(position AS REAL), created_at, rowid")?.query_map([&dbid], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            assert_eq!(kinds, ["board"]);
            let page = new_id();
            c.execute("INSERT INTO pages (id, workspace_id, title, snapshot, updated_at, created_at) VALUES (?1, ?2, 'P', ?3, ?4, ?4)", params![page, ws, r#"{"seq":7}"#, now()])?;
            let found: i64 = c.query_row("SELECT count(*) FROM pages WHERE workspace_id = ?1 AND parent_id IS ?2 AND CAST(json_extract(snapshot, '$.seq') AS INTEGER) = ?3", params![ws, None::<String>, 7], |r| r.get(0))?;
            assert_eq!(found, 1);
            Ok(())
        })
        .unwrap();
        // In a transaction, a failed statement doesn't undo the ones before it (as in SQLite).
        let kept = new_id();
        db.tx(|c| {
            c.execute("INSERT INTO workspaces (id, name, slug, created_at) VALUES (?1, 'Kept', ?2, ?3)", params![kept, format!("kept-{kept}"), now()])?;
            assert!(c.execute("INSERT INTO workspaces (id, name, slug, created_at) VALUES (?1, 'Dup', ?2, ?3)", params![new_id(), slug, now()]).is_err());
            c.execute("UPDATE workspaces SET name = 'Kept 2' WHERE id = ?1", [&kept])?;
            Ok(())
        })
        .unwrap();
        let name: String = db.call(|c| Ok(c.query_row("SELECT name FROM workspaces WHERE id = ?1", [&kept], |r| r.get(0))?)).unwrap();
        assert_eq!(name, "Kept 2");
        // An error returned from the transaction rolls it back.
        let gone = new_id();
        let _ = db.tx(|c| -> crate::http::ApiResult<()> {
            c.execute("INSERT INTO workspaces (id, name, slug, created_at) VALUES (?1, 'Gone', ?2, ?3)", params![gone, format!("gone-{gone}"), now()])?;
            Err(crate::http::ApiError::internal("stop"))
        });
        let n: i64 = db.call(|c| Ok(c.query_row("SELECT count(*) FROM workspaces WHERE id = ?1", [&gone], |r| r.get(0))?)).unwrap();
        assert_eq!(n, 0);
        db.call(|c| Ok(c.execute("DELETE FROM workspaces WHERE id IN (?1, ?2)", params![ws, kept])?)).unwrap();
    }

    #[test]
    fn translates_sqlite_sql() {
        assert_eq!(translate("SELECT a FROM t WHERE id = ?1 AND b = ?2"), "SELECT a FROM t WHERE id = $1 AND b = $2");
        assert_eq!(translate("INSERT INTO t VALUES (?, ?, ?)"), "INSERT INTO t VALUES ($1, $2, $3)");
        assert_eq!(translate("WHERE a = ?3 AND b IN (?, ?)"), "WHERE a = $3 AND b IN ($4, $5)");
        assert_eq!(translate("WHERE note = 'why?' AND id = ?1"), "WHERE note = 'why?' AND id = $1");
        assert_eq!(translate("WHERE parent_id IS ?2"), "WHERE parent_id IS NOT DISTINCT FROM $2");
        assert_eq!(translate("WHERE parent_id IS NOT ?2 OR x IS NULL"), "WHERE parent_id IS DISTINCT FROM $2 OR x IS NULL");
        assert_eq!(translate("coalesce(CAST(json_extract(p.snapshot, '$.seq') AS INTEGER), 0)"), "coalesce(CAST((p.snapshot->>'seq') AS INTEGER), 0)");
        assert_eq!(translate("ORDER BY CAST(position AS REAL), created_at, rowid"), "ORDER BY CAST(position AS double precision), created_at, ctid");
        assert_eq!(
            translate("max(coalesce((SELECT max(seq) FROM t WHERE f = ?2), 0), coalesce((SELECT 1), 0)) + 1"),
            "GREATEST(coalesce((SELECT max(seq) FROM t WHERE f = $2), 0), coalesce((SELECT 1), 0)) + 1"
        );
        assert_eq!(translate("SELECT min(a, b), coalesce(max(x), 0), Max(1,2)"), "SELECT LEAST(a, b), coalesce(max(x), 0), GREATEST(1,2)");
    }
}
