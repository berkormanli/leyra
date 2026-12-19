//! Delta store + snapshots for Yjs documents (port of modules/docs/store.ts).
//!
//! Binary updates go to `page_updates` / `database_updates`, keyed by (doc id, seq); snapshots fold
//! them into `pages.snapshot` / `databases.snapshot` (TEXT JSON `{state, seq, plaintext, updatedAt}`,
//! `state` = base64 v1 update). Recovery = snapshot + deltas with seq > snapshot.seq.
//!
//! The functions taking a `&Connection` never emit events (run them inside `state.db.call`); the
//! ones taking `&AppState` lock the db themselves and emit afterwards.

use leyra_shared::blocks::BlockNode;
use leyra_shared::protocol::{from_base64, to_base64};
use leyra_shared::ydoc::{self, yrs::Doc};
use crate::db::{Connection, params};
use serde_json::{Value, json};

use crate::config::SyncConfig;
use crate::db::{self, optional};
use crate::events::{DomainEvent, RoomNotice};
use crate::http::{ApiError, ApiResult, not_found};
use crate::state::AppState;

/// Persisted document kinds (TS `PersistedKind`: "page" | "db").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Page,
    Database,
}

impl Kind {
    fn updates_table(self) -> &'static str {
        match self {
            Kind::Page => "page_updates",
            Kind::Database => "database_updates",
        }
    }
    fn fk(self) -> &'static str {
        match self {
            Kind::Page => "page_id",
            Kind::Database => "db_id",
        }
    }
    fn parent_table(self) -> &'static str {
        match self {
            Kind::Page => "pages",
            Kind::Database => "databases",
        }
    }
    /// `versions.resource_type`
    pub fn resource(self) -> &'static str {
        match self {
            Kind::Page => "page",
            Kind::Database => "database",
        }
    }
    /// Sync room key prefix.
    pub fn room(self, id: &str) -> String {
        match self {
            Kind::Page => format!("page:{id}"),
            Kind::Database => format!("db:{id}"),
        }
    }
    /// The persisted kind of a sync document kind (`page`, `db`), if any.
    pub fn of(kind: leyra_shared::protocol::DocKind) -> Option<Kind> {
        match kind {
            leyra_shared::protocol::DocKind::Page => Some(Kind::Page),
            leyra_shared::protocol::DocKind::Db => Some(Kind::Database),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct LoadedDoc {
    /// Full document state (v1 update).
    pub state: Vec<u8>,
    /// Highest delta seq folded into `state`.
    pub seq: i64,
    pub snapshot_seq: i64,
}

fn y_err(err: impl std::fmt::Display) -> ApiError {
    ApiError::internal(format!("yjs: {err}"))
}

fn snapshot_of(conn: &Connection, kind: Kind, id: &str) -> ApiResult<Value> {
    let text: Option<Option<String>> = optional(conn.query_row(&format!("SELECT snapshot FROM {} WHERE id = ?1", kind.parent_table()), [id], |r| r.get(0)))?;
    Ok(db::json_col(text.flatten()))
}

/// The stored snapshot JSON (`{state, seq, plaintext, updatedAt}`), `null` when none.
pub fn snapshot(conn: &Connection, kind: Kind, id: &str) -> ApiResult<Value> {
    snapshot_of(conn, kind, id)
}

/// Snapshot + newer deltas, as one state.
pub fn load(conn: &Connection, kind: Kind, id: &str) -> ApiResult<LoadedDoc> {
    let (doc, seq, snapshot_seq) = load_parts(conn, kind, id)?;
    Ok(LoadedDoc { state: ydoc::encode_state(&doc), seq, snapshot_seq })
}

/// [`load`] as a document: `(doc, seq)`.
pub fn load_doc(conn: &Connection, kind: Kind, id: &str) -> ApiResult<(Doc, i64)> {
    let (doc, seq, _) = load_parts(conn, kind, id)?;
    Ok((doc, seq))
}

fn load_parts(conn: &Connection, kind: Kind, id: &str) -> ApiResult<(Doc, i64, i64)> {
    let snapshot = snapshot_of(conn, kind, id)?;
    let snapshot_seq = snapshot.get("seq").and_then(Value::as_i64).unwrap_or(0);
    let doc = ydoc::new_doc();
    if let Some(state) = snapshot.get("state").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        ydoc::apply_update(&doc, &from_base64(state)).map_err(y_err)?;
    }
    let mut seq = snapshot_seq;
    for (s, update) in updates_after(conn, kind, id, snapshot_seq)? {
        ydoc::apply_update(&doc, &update).map_err(y_err)?;
        seq = seq.max(s);
    }
    Ok((doc, seq, snapshot_seq))
}

/// Appends a delta and returns its sequence number (above every stored delta and the snapshot).
pub fn append(conn: &Connection, kind: Kind, id: &str, update: &[u8], client_id: &str) -> ApiResult<i64> {
    let (table, fk, parent) = (kind.updates_table(), kind.fk(), kind.parent_table());
    let sql = format!(
        "INSERT INTO {table} (id, {fk}, client_id, seq, \"update\", created_at)
         VALUES (?1, ?2, ?3,
           max(coalesce((SELECT max(seq) FROM {table} WHERE {fk} = ?2), 0),
               coalesce((SELECT CAST(json_extract(snapshot, '$.seq') AS INTEGER) FROM {parent} WHERE id = ?2), 0)) + 1,
           ?4, ?5)
         RETURNING seq"
    );
    Ok(conn.query_row(&sql, params![db::new_id(), id, client_id, update, db::now()], |r| r.get(0))?)
}

/// All deltas after `seq`, in order.
pub fn updates_after(conn: &Connection, kind: Kind, id: &str, seq: i64) -> ApiResult<Vec<(i64, Vec<u8>)>> {
    let sql = format!("SELECT seq, \"update\" FROM {} WHERE {} = ?1 AND seq > ?2 ORDER BY seq ASC", kind.updates_table(), kind.fk());
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![id, seq], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn get_update(conn: &Connection, kind: Kind, id: &str, seq: i64) -> ApiResult<Option<Vec<u8>>> {
    let sql = format!("SELECT \"update\" FROM {} WHERE {} = ?1 AND seq = ?2", kind.updates_table(), kind.fk());
    optional(conn.query_row(&sql, params![id, seq], |r| r.get(0)))
}

/// Number of stored deltas of a document.
pub fn update_count(conn: &Connection, kind: Kind, id: &str) -> ApiResult<i64> {
    Ok(conn.query_row(&format!("SELECT count(*) FROM {} WHERE {} = ?1", kind.updates_table(), kind.fk()), [id], |r| r.get(0))?)
}

fn retention_cutoff(config: &SyncConfig) -> String {
    db::iso(chrono::Utc::now() - chrono::Duration::days(config.delta_retention_days))
}

/// The db side of `commitSnapshot`: folds `doc` into the snapshot (unless a newer one is stored),
/// refreshes the block projection (pages), records a version at most every `versionIntervalMs`
/// and compacts deltas past the retention window. Returns whether the snapshot was written; the
/// caller emits [`snapshot_event`] when it was.
pub fn write_snapshot(conn: &Connection, config: &SyncConfig, kind: Kind, id: &str, doc: &Doc, seq: i64, actor_id: Option<&str>) -> ApiResult<bool> {
    let block_list = if kind == Kind::Page { ydoc::read_blocks(doc) } else { vec![] };
    let state = to_base64(&ydoc::encode_state(doc));
    let mut snapshot = json!({ "state": state, "seq": seq, "updatedAt": db::now() });
    if kind == Kind::Page {
        snapshot["plaintext"] = json!(ydoc::plaintext_from_blocks(&block_list));
    }
    let updated = conn.execute(
        &format!(
            "UPDATE {} SET snapshot = ?1, updated_at = ?2
             WHERE id = ?3 AND coalesce(CAST(json_extract(snapshot, '$.seq') AS INTEGER), 0) <= ?4",
            kind.parent_table()
        ),
        params![snapshot.to_string(), db::now(), id, seq],
    )?;
    if updated == 0 {
        return Ok(false);
    }
    if kind == Kind::Page {
        materialize_blocks(conn, id, &block_list)?;
    }
    maybe_record_version(conn, config, kind.resource(), id, &snapshot, actor_id)?;
    conn.execute(
        &format!("DELETE FROM {} WHERE {} = ?1 AND seq <= ?2 AND created_at < ?3", kind.updates_table(), kind.fk()),
        params![id, seq, retention_cutoff(config)],
    )?;
    Ok(true)
}

/// The event `commitSnapshot` emits: `page.changed` / `database.changed`.
pub fn snapshot_event(kind: Kind, id: &str) -> DomainEvent {
    match kind {
        Kind::Page => DomainEvent::PageChanged { page_id: id.to_string() },
        Kind::Database => DomainEvent::DatabaseChanged { db_id: id.to_string() },
    }
}

/// `commitSnapshot`: [`write_snapshot`] + its event.
pub fn commit_snapshot(state: &AppState, kind: Kind, id: &str, doc: &Doc, seq: i64, actor_id: Option<&str>) -> ApiResult<bool> {
    let committed = state.db.call(|c| write_snapshot(c, &state.config.sync, kind, id, doc, seq, actor_id))?;
    if committed {
        state.emit(snapshot_event(kind, id));
    }
    Ok(committed)
}

/// The `blocks` table: a relational projection of the page document.
fn materialize_blocks(conn: &Connection, page_id: &str, list: &[BlockNode]) -> ApiResult<()> {
    conn.execute("DELETE FROM blocks WHERE page_id = ?1", [page_id])?;
    let now = db::now();
    let mut stmt = conn.prepare("INSERT INTO blocks (id, page_id, type, props, position, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)")?;
    for (index, b) in list.iter().enumerate() {
        let mut props = b.props.clone();
        props.insert("blockId".into(), json!(b.id));
        stmt.execute(params![db::new_id(), page_id, b.block_type.as_str(), Value::Object(props).to_string(), format!("{index:06}"), now])?;
    }
    Ok(())
}

/// A `versions` row as drizzle returned it.
pub fn version_json(r: &crate::db::Row) -> rusqlite::Result<Value> {
    Ok(json!({
        "id": r.get::<_, String>("id")?,
        "resourceType": r.get::<_, String>("resource_type")?,
        "resourceId": r.get::<_, String>("resource_id")?,
        "revision": r.get::<_, String>("revision")?,
        "data": db::json_col(r.get::<_, Option<String>>("data")?),
        "createdBy": r.get::<_, Option<String>>("created_by")?,
        "createdAt": r.get::<_, String>("created_at")?,
    }))
}

const VERSION_COLUMNS: &str = "id, resource_type, resource_id, revision, data, created_by, created_at";

fn insert_version(conn: &Connection, resource_type: &str, resource_id: &str, revision: &str, data: &Value, actor_id: Option<&str>) -> ApiResult<Value> {
    Ok(conn.query_row(
        &format!(
            "INSERT INTO versions (id, resource_type, resource_id, revision, data, created_by, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             RETURNING {VERSION_COLUMNS}"
        ),
        params![db::new_id(), resource_type, resource_id, revision, data.to_string(), actor_id, db::now()],
        version_json,
    )?)
}

fn maybe_record_version(conn: &Connection, config: &SyncConfig, resource_type: &str, resource_id: &str, snapshot: &Value, actor_id: Option<&str>) -> ApiResult<Option<Value>> {
    let last: Option<String> = optional(conn.query_row(
        "SELECT created_at FROM versions WHERE resource_type = ?1 AND resource_id = ?2 ORDER BY created_at DESC LIMIT 1",
        params![resource_type, resource_id],
        |r| r.get(0),
    ))?;
    if let Some(t) = last.as_deref().and_then(db::parse_time) {
        if (chrono::Utc::now() - t).num_milliseconds() < config.version_interval_ms as i64 {
            return Ok(None);
        }
    }
    let data = json!({ "state": snapshot["state"], "plaintext": snapshot.get("plaintext").and_then(Value::as_str).unwrap_or("") });
    let revision = snapshot["seq"].as_i64().unwrap_or(0).to_string();
    insert_version(conn, resource_type, resource_id, &revision, &data, actor_id).map(Some)
}

/// Explicit save point (`POST /pages/:id/versions`); returns the version row.
pub fn create_version(conn: &Connection, page_id: &str, actor_id: &str, label: Option<&str>) -> ApiResult<Value> {
    let (doc, seq) = load_doc(conn, Kind::Page, page_id)?;
    let blocks = ydoc::read_blocks(&doc);
    let revision = match label.map(|l| crate::workspaces::pages::js_slice(l, 120)) {
        Some(l) if !l.is_empty() => l,
        _ => seq.to_string(),
    };
    let data = json!({ "state": to_base64(&ydoc::encode_state(&doc)), "plaintext": ydoc::plaintext_from_blocks(&blocks) });
    insert_version(conn, "page", page_id, &revision, &data, Some(actor_id))
}

/// The page's current blocks (snapshot + deltas).
pub fn read_page_blocks(conn: &Connection, page_id: &str) -> ApiResult<Vec<BlockNode>> {
    let (doc, _) = load_doc(conn, Kind::Page, page_id)?;
    Ok(ydoc::read_blocks(&doc))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyMode {
    Append,
    Replace,
}

impl ApplyMode {
    pub fn as_str(self) -> &'static str {
        match self {
            ApplyMode::Append => "append",
            ApplyMode::Replace => "replace",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Applied {
    pub seq: i64,
    pub blocks: Vec<BlockNode>,
}

/// `applyPageBlocks`: a server-originated change (REST block writes, version restores). The update
/// is computed against the persisted state, stored as a delta and announced to the sync hub
/// (which merges it into a live room); the snapshot is refreshed so search stays current even
/// when no room is open.
pub fn apply_page_blocks(state: &AppState, page_id: &str, list: &[BlockNode], mode: ApplyMode, actor_id: &str) -> ApiResult<Applied> {
    let seq = state.db.call(|c| {
        let loaded = load(c, Kind::Page, page_id)?;
        let update = match mode {
            ApplyMode::Append => ydoc::build_append_update(Some(&loaded.state), list),
            ApplyMode::Replace => ydoc::build_replace_update(Some(&loaded.state), list),
        }
        .map_err(y_err)?;
        append(c, Kind::Page, page_id, &update, &format!("server:{actor_id}"))
    })?;
    state.notify_room(RoomNotice { room: Kind::Page.room(page_id), seq: Some(seq), origin: Some("api".into()), ..Default::default() });
    // Reload so the snapshot includes any delta another writer persisted in between.
    let (blocks, committed) = state.db.call(|c| {
        let (doc, fresh_seq) = load_doc(c, Kind::Page, page_id)?;
        let committed = match write_snapshot(c, &state.config.sync, Kind::Page, page_id, &doc, fresh_seq, Some(actor_id)) {
            Ok(done) => done,
            Err(err) => {
                crate::logger::warn("snapshot after REST write failed", json!({ "pageId": page_id, "error": err.to_string() }));
                false
            }
        };
        Ok((ydoc::read_blocks(&doc), committed))
    })?;
    if committed {
        state.emit(snapshot_event(Kind::Page, page_id));
    }
    Ok(Applied { seq, blocks })
}

/// `seedPage`: initial content of a brand-new page (no deltas yet), inside the caller's
/// connection/transaction. Emit [`snapshot_event`] afterwards when it returns true.
pub fn seed_page(conn: &Connection, config: &SyncConfig, page_id: &str, list: &[BlockNode]) -> ApiResult<bool> {
    let update = ydoc::build_append_update(None, list).map_err(y_err)?;
    let doc = ydoc::doc_from_state(&update).map_err(y_err)?;
    write_snapshot(conn, config, Kind::Page, page_id, &doc, 0, None)
}

/// `restoreVersion`: replaces the page content with a stored version's state (base64).
pub fn restore_version(state: &AppState, page_id: &str, version_state: &str, actor_id: &str) -> ApiResult<Applied> {
    let doc = ydoc::doc_from_state(&from_base64(version_state)).map_err(y_err)?;
    let list = ydoc::read_blocks(&doc);
    apply_page_blocks(state, page_id, &list, ApplyMode::Replace, actor_id)
}

/// `compactAll`: drops deltas already folded into a snapshot and older than the retention window.
pub fn compact_all(conn: &Connection, config: &SyncConfig) -> ApiResult<usize> {
    let cutoff = retention_cutoff(config);
    let mut removed = 0;
    for kind in [Kind::Page, Kind::Database] {
        let (table, fk, parent) = (kind.updates_table(), kind.fk(), kind.parent_table());
        removed += conn.execute(
            &format!(
                "DELETE FROM {table} WHERE created_at < ?1 AND seq <= coalesce(
                   (SELECT CAST(json_extract(p.snapshot, '$.seq') AS INTEGER) FROM {parent} p WHERE p.id = {table}.{fk}), 0)"
            ),
            [&cutoff],
        )?;
    }
    Ok(removed)
}

/// A version row of a page (404 "version not found").
pub fn get_version(conn: &Connection, resource_type: &str, resource_id: &str, version_id: &str) -> ApiResult<Value> {
    optional(conn.query_row(
        &format!("SELECT {VERSION_COLUMNS} FROM versions WHERE id = ?1 AND resource_type = ?2 AND resource_id = ?3 LIMIT 1"),
        params![version_id, resource_type, resource_id],
        version_json,
    ))?
    .ok_or_else(|| not_found("version"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use leyra_shared::blocks::{BlockType, create_block, props};

    fn setup() -> (crate::db::Db, SyncConfig, String) {
        let db = crate::db::Db::open(":memory:").unwrap();
        let page_id = db::new_id();
        db.call(|c| {
            let now = db::now();
            let ws = db::new_id();
            c.execute("INSERT INTO workspaces (id, name, slug, created_at) VALUES (?1, 'W', ?1, ?2)", params![ws, now])?;
            c.execute("INSERT INTO pages (id, workspace_id, updated_at, created_at) VALUES (?1, ?2, ?3, ?3)", params![page_id, ws, now])?;
            c.execute("INSERT INTO users (id, email, created_at) VALUES ('u', 'u@test', ?1)", [&now])?;
            Ok(())
        })
        .unwrap();
        let config = SyncConfig { snapshot_every_updates: 50, snapshot_interval_ms: 30_000, snapshot_idle_ms: 3_000, delta_retention_days: 7, version_interval_ms: 600_000, room_idle_ms: 60_000 };
        (db, config, page_id)
    }

    fn para(text: &str) -> BlockNode {
        create_block(BlockType::Paragraph, props(&[("text", json!(text))]))
    }

    #[test]
    fn seeds_appends_and_snapshots() {
        let (db, config, page) = setup();
        db.call(|c| {
            assert!(seed_page(c, &config, &page, &[para("hello")])?);
            assert_eq!(snapshot(c, Kind::Page, &page)?["plaintext"], "hello");
            let blocks: i64 = c.query_row("SELECT count(*) FROM blocks WHERE page_id = ?1", [&page], |r| r.get(0))?;
            assert_eq!(blocks, 1);
            let loaded = load(c, Kind::Page, &page)?;
            let update = ydoc::build_append_update(Some(&loaded.state), &[para("more")]).unwrap();
            let s1 = append(c, Kind::Page, &page, &update, "t")?;
            assert_eq!(s1, 1);
            assert_eq!(read_page_blocks(c, &page)?.iter().map(|b| b.text().to_string()).collect::<Vec<_>>(), vec!["hello", "more"]);
            // after a snapshot at seq 1 and losing the deltas, seqs keep increasing
            let (doc, seq) = load_doc(c, Kind::Page, &page)?;
            assert!(write_snapshot(c, &config, Kind::Page, &page, &doc, seq, None)?);
            // an older snapshot is refused
            assert!(!write_snapshot(c, &config, Kind::Page, &page, &doc, 0, None)?);
            c.execute("DELETE FROM page_updates", [])?;
            assert_eq!(append(c, Kind::Page, &page, &[0, 0], "t")?, 2);
            assert_eq!(updates_after(c, Kind::Page, &page, 1)?.len(), 1);
            // seed recorded a version, the later snapshot was within the interval
            let versions: i64 = c.query_row("SELECT count(*) FROM versions", [], |r| r.get(0))?;
            assert_eq!(versions, 1);
            let v = create_version(c, &page, "u", Some("v1"))?;
            assert_eq!(v["revision"], "v1");
            assert_eq!(v["data"]["plaintext"], "hello\nmore");
            assert_eq!(compact_all(c, &config)?, 0);
            Ok(())
        })
        .unwrap();
    }
}
