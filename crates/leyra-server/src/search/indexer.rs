//! Debounced, event-driven indexer (port of modules/search/indexer.ts): each document is
//! re-indexed at most once per debounce window (`SEARCH_DEBOUNCE_MS`, default 2s) after its last
//! change. Index failures are logged, never raised (`safeSearchCall`).

use leyra_shared::database::{DbProperty, PropertyConfig, PropertyType, format_value, normalize_property_type};
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use crate::db::{Connection, params};
use serde_json::{Map, Value, json};

use crate::db::{self, optional};
use crate::events::DomainEvent;
use crate::http::ApiResult;
use crate::state::AppState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobKind {
    Page,
    Entry,
    PageDelete,
    EntryDelete,
    DbDelete,
}

impl JobKind {
    fn as_str(self) -> &'static str {
        match self {
            JobKind::Page => "page",
            JobKind::Entry => "entry",
            JobKind::PageDelete => "page-delete",
            JobKind::EntryDelete => "entry-delete",
            JobKind::DbDelete => "db-delete",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Job {
    pub kind: JobKind,
    pub id: String,
}

pub struct Indexer {
    debounce: Duration,
    /// `kind:id` → (job, generation): the latest schedule wins.
    pending: Mutex<HashMap<String, (Job, u64)>>,
    generation: AtomicU64,
    inflight: AtomicUsize,
}

impl Indexer {
    pub fn new(debounce_ms: u64) -> Self {
        Indexer { debounce: Duration::from_millis(debounce_ms), pending: Mutex::new(HashMap::new()), generation: AtomicU64::new(0), inflight: AtomicUsize::new(0) }
    }
}

/// (Re)starts the debounce timer for `job`.
pub fn schedule(state: &AppState, job: Job) {
    let ix = &state.search.indexer;
    let key = format!("{}:{}", job.kind.as_str(), job.id);
    let generation = ix.generation.fetch_add(1, Ordering::Relaxed) + 1;
    ix.pending.lock().unwrap_or_else(|p| p.into_inner()).insert(key.clone(), (job, generation));
    let state = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(state.search.indexer.debounce).await;
        let ix = &state.search.indexer;
        let job = {
            let mut pending = ix.pending.lock().unwrap_or_else(|p| p.into_inner());
            match pending.get(&key) {
                Some((_, g)) if *g == generation => {
                    ix.inflight.fetch_add(1, Ordering::AcqRel);
                    pending.remove(&key).map(|(job, _)| job)
                }
                _ => None,
            }
        };
        if let Some(job) = job {
            run(&state, &job);
            ix.inflight.fetch_sub(1, Ordering::AcqRel);
        }
    });
}

/// Runs pending jobs immediately and waits for running ones (tests / shutdown).
pub async fn flush(state: &AppState) {
    let ix = &state.search.indexer;
    let jobs: Vec<Job> = {
        let mut pending = ix.pending.lock().unwrap_or_else(|p| p.into_inner());
        pending.drain().map(|(_, (job, _))| job).collect()
    };
    for job in &jobs {
        run(state, job);
    }
    let started = std::time::Instant::now();
    while ix.inflight.load(Ordering::Acquire) > 0 && started.elapsed() < Duration::from_secs(10) {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

fn safe(label: &str, result: ApiResult<()>) {
    if let Err(err) = result {
        crate::logger::warn(&format!("search {label} failed"), json!({ "error": err.to_string() }));
    }
}

pub fn run(state: &AppState, job: &Job) {
    #[cfg(feature = "meilisearch")]
    if let Some(m) = &state.search.meili {
        return safe(label(job.kind), run_meili(state, m, job));
    }
    if !state.search.fts {
        return;
    }
    let result = state.db.call(|c| {
        state.search.ensure(c)?;
        match job.kind {
            JobKind::Page => index_page(c, &job.id),
            JobKind::Entry => index_entry(c, &job.id),
            JobKind::PageDelete => Ok(c.execute("DELETE FROM search_pages WHERE id = ?1", [&job.id]).map(drop)?),
            JobKind::EntryDelete => Ok(c.execute("DELETE FROM search_entries WHERE id = ?1", [&job.id]).map(drop)?),
            JobKind::DbDelete => Ok(c.execute("DELETE FROM search_entries WHERE db_id = ?1", [&job.id]).map(drop)?),
        }
    });
    safe(label(job.kind), result);
}

fn label(kind: JobKind) -> &'static str {
    match kind {
        JobKind::Page => "index page",
        JobKind::Entry => "index entry",
        JobKind::PageDelete => "delete page",
        JobKind::EntryDelete => "delete entry",
        JobKind::DbDelete => "delete db entries",
    }
}

/// The job on Meilisearch, with the documents the Bun indexer sent.
#[cfg(feature = "meilisearch")]
fn run_meili(state: &AppState, m: &super::meili::Meili, job: &Job) -> ApiResult<()> {
    use super::meili::{ENTRIES_INDEX, PAGES_INDEX};
    let (index, doc) = match job.kind {
        JobKind::Page => (PAGES_INDEX, state.db.call(|c| page_doc(c, &job.id))?),
        JobKind::Entry => (ENTRIES_INDEX, state.db.call(|c| entry_doc(c, &job.id))?),
        JobKind::PageDelete => (PAGES_INDEX, Doc::Delete),
        JobKind::EntryDelete => (ENTRIES_INDEX, Doc::Delete),
        JobKind::DbDelete => return Ok(m.remove_by_filter(ENTRIES_INDEX, &format!("dbId = \"{}\"", job.id))?),
    };
    match doc {
        Doc::Upsert(d) => m.upsert(index, vec![d])?,
        Doc::Delete => m.remove(index, &[job.id.as_str()])?,
        Doc::Skip => {}
    }
    Ok(())
}

/// What to do with a document in the index.
pub enum Doc {
    Upsert(Value),
    Delete,
    Skip,
}

fn millis(iso: &str) -> i64 {
    db::parse_time(iso).map(|t| t.timestamp_millis()).unwrap_or(0)
}

/// A page's document (the Bun indexer's): title + the snapshot's `plaintext`; archived or missing
/// pages are removed.
pub fn page_doc(c: &Connection, page_id: &str) -> ApiResult<Doc> {
    type Row = (String, Option<String>, String, Option<String>, Option<String>, Option<String>, String);
    let page: Option<Row> = optional(c.query_row(
        "SELECT workspace_id, parent_id, title, icon, archived_at, snapshot, updated_at FROM pages WHERE id = ?1",
        [page_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
    ))?;
    let Some((workspace_id, parent_id, title, icon, None, snapshot, updated_at)) = page else { return Ok(Doc::Delete) };
    let plaintext = db::json_col(snapshot).get("plaintext").and_then(Value::as_str).unwrap_or_default().to_string();
    Ok(Doc::Upsert(json!({
        "id": page_id,
        "kind": "page",
        "workspaceId": workspace_id,
        "parentId": parent_id,
        "title": title,
        "icon": icon,
        "plaintext": plaintext,
        "updatedAt": millis(&updated_at),
    })))
}

/// Indexes a page in FTS5.
pub fn index_page(c: &Connection, page_id: &str) -> ApiResult<()> {
    let Doc::Upsert(d) = page_doc(c, page_id)? else {
        c.execute("DELETE FROM search_pages WHERE id = ?1", [page_id])?;
        return Ok(());
    };
    let s = |k: &str| d[k].as_str().map(str::to_string);
    c.execute(
        "INSERT INTO search_pages (id, workspace_id, parent_id, icon, title, plaintext, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT (id) DO UPDATE SET workspace_id = excluded.workspace_id, parent_id = excluded.parent_id, icon = excluded.icon,
           title = excluded.title, plaintext = excluded.plaintext, updated_at = excluded.updated_at",
        params![page_id, s("workspaceId"), s("parentId"), s("icon"), s("title"), s("plaintext"), d["updatedAt"].as_i64()],
    )?;
    Ok(())
}

/// A database entry's document (the Bun indexer's): title + its property values formatted as text.
pub fn entry_doc(c: &Connection, entry_id: &str) -> ApiResult<Doc> {
    let entry: Option<(String, String, String)> =
        optional(c.query_row("SELECT db_id, title, updated_at FROM db_entries WHERE id = ?1", [entry_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))))?;
    let Some((db_id, title, updated_at)) = entry else { return Ok(Doc::Delete) };
    let database: Option<(String, String)> = optional(c.query_row("SELECT workspace_id, name FROM databases WHERE id = ?1", [&db_id], |r| Ok((r.get(0)?, r.get(1)?))))?;
    let Some((workspace_id, db_name)) = database else { return Ok(Doc::Skip) };
    let mut props: HashMap<String, DbProperty> = HashMap::new();
    {
        let mut stmt = c.prepare("SELECT id, name, type, config FROM db_properties WHERE db_id = ?1")?;
        let rows = stmt.query_map([&db_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?)))?;
        for row in rows {
            let (id, name, kind, config) = row?;
            let kind = normalize_property_type(&Value::String(kind)).unwrap_or(PropertyType::Text);
            let config = PropertyConfig::from_value(&db::json_col(config));
            props.insert(id.clone(), DbProperty { id, db_id: None, name, kind, config, position: None });
        }
    }
    let mut properties = Map::new();
    {
        let mut stmt = c.prepare("SELECT property_id, value FROM db_entry_properties WHERE entry_id = ?1")?;
        let rows = stmt.query_map([entry_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))?;
        for row in rows {
            let (property_id, value) = row?;
            if let Some(property) = props.get(&property_id) {
                properties.insert(property.name.clone(), Value::String(format_value(Some(property), Some(&db::json_col(value)))));
            }
        }
    }
    let text = properties.values().filter_map(Value::as_str).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
    Ok(Doc::Upsert(json!({
        "id": entry_id,
        "kind": "entry",
        "workspaceId": workspace_id,
        "dbId": db_id,
        "dbName": db_name,
        "title": title,
        "properties": properties,
        "text": text,
        "updatedAt": millis(&updated_at),
    })))
}

/// Indexes a database entry in FTS5.
pub fn index_entry(c: &Connection, entry_id: &str) -> ApiResult<()> {
    let d = match entry_doc(c, entry_id)? {
        Doc::Upsert(d) => d,
        Doc::Delete => {
            c.execute("DELETE FROM search_entries WHERE id = ?1", [entry_id])?;
            return Ok(());
        }
        Doc::Skip => return Ok(()),
    };
    let s = |k: &str| d[k].as_str().map(str::to_string);
    c.execute(
        "INSERT INTO search_entries (id, workspace_id, db_id, db_name, title, text, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT (id) DO UPDATE SET workspace_id = excluded.workspace_id, db_id = excluded.db_id, db_name = excluded.db_name,
           title = excluded.title, text = excluded.text, updated_at = excluded.updated_at",
        params![entry_id, s("workspaceId"), s("dbId"), s("dbName"), s("title"), s("text"), d["updatedAt"].as_i64()],
    )?;
    Ok(())
}

/// Wires domain events to the indexer (search indexing hooks). Listeners only schedule; the work
/// runs on a tokio task after the debounce window.
pub fn register_hooks(state: &AppState) {
    state.events.on(|state, event| {
        let job = match event {
            DomainEvent::PageChanged { page_id } => Job { kind: JobKind::Page, id: page_id.clone() },
            DomainEvent::PageDeleted { page_id } => Job { kind: JobKind::PageDelete, id: page_id.clone() },
            DomainEvent::EntryChanged { entry_id, .. } => Job { kind: JobKind::Entry, id: entry_id.clone() },
            DomainEvent::EntryDeleted { entry_id, .. } => Job { kind: JobKind::EntryDelete, id: entry_id.clone() },
            DomainEvent::DatabaseDeleted { db_id } => Job { kind: JobKind::DbDelete, id: db_id.clone() },
            _ => return,
        };
        schedule(state, job);
    });
}
