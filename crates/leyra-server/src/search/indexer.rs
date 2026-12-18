//! Debounced, event-driven indexer (port of modules/search/indexer.ts): each document is
//! re-indexed at most once per debounce window (`SEARCH_DEBOUNCE_MS`, default 2s) after its last
//! change. Index failures are logged, never raised (`safeSearchCall`).

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use rusqlite::{Connection, params};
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
    let label = match job.kind {
        JobKind::Page => "index page",
        JobKind::Entry => "index entry",
        JobKind::PageDelete => "delete page",
        JobKind::EntryDelete => "delete entry",
        JobKind::DbDelete => "delete db entries",
    };
    safe(label, result);
}

fn millis(iso: &str) -> i64 {
    db::parse_time(iso).map(|t| t.timestamp_millis()).unwrap_or(0)
}

/// Indexes a page (title + the snapshot's `plaintext`); archived or missing pages are removed.
pub fn index_page(c: &Connection, page_id: &str) -> ApiResult<()> {
    type Row = (String, Option<String>, String, Option<String>, Option<String>, Option<String>, String);
    let page: Option<Row> = optional(c.query_row(
        "SELECT workspace_id, parent_id, title, icon, archived_at, snapshot, updated_at FROM pages WHERE id = ?1",
        [page_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
    ))?;
    let Some((workspace_id, parent_id, title, icon, None, snapshot, updated_at)) = page else {
        c.execute("DELETE FROM search_pages WHERE id = ?1", [page_id])?;
        return Ok(());
    };
    let plaintext = db::json_col(snapshot).get("plaintext").and_then(Value::as_str).unwrap_or_default().to_string();
    c.execute(
        "INSERT INTO search_pages (id, workspace_id, parent_id, icon, title, plaintext, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT (id) DO UPDATE SET workspace_id = excluded.workspace_id, parent_id = excluded.parent_id, icon = excluded.icon,
           title = excluded.title, plaintext = excluded.plaintext, updated_at = excluded.updated_at",
        params![page_id, workspace_id, parent_id, icon, title, plaintext, millis(&updated_at)],
    )?;
    Ok(())
}

/// Indexes a database entry: title + its property values formatted as text.
pub fn index_entry(c: &Connection, entry_id: &str) -> ApiResult<()> {
    let entry: Option<(String, String, String)> =
        optional(c.query_row("SELECT db_id, title, updated_at FROM db_entries WHERE id = ?1", [entry_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))))?;
    let Some((db_id, title, updated_at)) = entry else {
        c.execute("DELETE FROM search_entries WHERE id = ?1", [entry_id])?;
        return Ok(());
    };
    let database: Option<(String, String)> = optional(c.query_row("SELECT workspace_id, name FROM databases WHERE id = ?1", [&db_id], |r| Ok((r.get(0)?, r.get(1)?))))?;
    let Some((workspace_id, db_name)) = database else { return Ok(()) };
    let mut props: HashMap<String, (String, String, Value)> = HashMap::new();
    {
        let mut stmt = c.prepare("SELECT id, name, type, config FROM db_properties WHERE db_id = ?1")?;
        let rows = stmt.query_map([&db_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?)))?;
        for row in rows {
            let (id, name, kind, config) = row?;
            props.insert(id, (name, normalize_property_type(&kind).unwrap_or("text").to_string(), db::json_col(config)));
        }
    }
    let mut properties = Map::new();
    {
        let mut stmt = c.prepare("SELECT property_id, value FROM db_entry_properties WHERE entry_id = ?1")?;
        let rows = stmt.query_map([entry_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))?;
        for row in rows {
            let (property_id, value) = row?;
            if let Some((name, kind, config)) = props.get(&property_id) {
                properties.insert(name.clone(), Value::String(format_value(Some((kind, config)), &db::json_col(value))));
            }
        }
    }
    let text = properties.values().filter_map(Value::as_str).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
    c.execute(
        "INSERT INTO search_entries (id, workspace_id, db_id, db_name, title, text, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT (id) DO UPDATE SET workspace_id = excluded.workspace_id, db_id = excluded.db_id, db_name = excluded.db_name,
           title = excluded.title, text = excluded.text, updated_at = excluded.updated_at",
        params![entry_id, workspace_id, db_id, db_name, title, text, millis(&updated_at)],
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

// ---------------------------------------------------------------------------------------------
// Minimal copy of packages/shared/src/database.ts (formatValue, normalizePropertyType).
// TODO(merge): use leyra_shared::database::format_value / normalize_property_type.
// ---------------------------------------------------------------------------------------------

const PROPERTY_TYPES: [&str; 10] = ["text", "number", "select", "multi_select", "relation", "date", "checkbox", "url", "user", "file"];

fn normalize_property_type(value: &str) -> Option<&'static str> {
    let normalized = value.replacen('-', "_", 1);
    PROPERTY_TYPES.iter().copied().find(|t| *t == normalized)
}

fn is_empty_value(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::String(s) => s.is_empty(),
        Value::Array(a) => a.is_empty(),
        _ => false,
    }
}

/// JS `String(value)`.
fn js_string(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => {
            if n.is_i64() || n.is_u64() {
                n.to_string()
            } else {
                let f = n.as_f64().unwrap_or(0.0);
                if f.fract() == 0.0 && f.abs() < 1e21 { format!("{f:.0}") } else { f.to_string() }
            }
        }
        Value::String(s) => s.clone(),
        Value::Array(a) => js_join(a, ","),
        Value::Object(_) => "[object Object]".into(),
    }
}

/// JS `array.join(sep)` (null elements become "").
fn js_join(a: &[Value], sep: &str) -> String {
    a.iter().map(|v| if v.is_null() { String::new() } else { js_string(v) }).collect::<Vec<_>>().join(sep)
}

/// `formatValue(property, value)` with the property as (normalized type, config).
fn format_value(property: Option<(&str, &Value)>, value: &Value) -> String {
    if is_empty_value(value) {
        return String::new();
    }
    let Some((kind, config)) = property else {
        return match value {
            Value::Array(a) => js_join(a, ", "),
            v => js_string(v),
        };
    };
    let option_name = |id: &Value| {
        config
            .get("options")
            .and_then(Value::as_array)
            .and_then(|opts| opts.iter().find(|o| o.get("id") == Some(id)))
            .and_then(|o| o.get("name"))
            .map(js_string)
            .unwrap_or_else(|| js_string(id))
    };
    match kind {
        "select" => option_name(value),
        "multi_select" => match value {
            Value::Array(a) => a.iter().map(&option_name).collect::<Vec<_>>().join(", "),
            v => option_name(v),
        },
        "checkbox" => {
            let truthy = match value {
                Value::Bool(b) => *b,
                Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
                _ => true,
            };
            if truthy { "✓".into() } else { String::new() }
        }
        "relation" => match value {
            Value::Array(a) => format!("{} linked", a.len()),
            v => js_string(v),
        },
        _ => match value {
            Value::Array(a) => js_join(a, ", "),
            v => js_string(v),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_values_like_shared() {
        let opts = json!({ "options": [{ "id": "a", "name": "Alpha" }, { "id": "b", "name": "Beta" }] });
        assert_eq!(format_value(Some(("select", &opts)), &json!("a")), "Alpha");
        assert_eq!(format_value(Some(("select", &opts)), &json!("zz")), "zz");
        assert_eq!(format_value(Some(("multi_select", &opts)), &json!(["a", "b"])), "Alpha, Beta");
        assert_eq!(format_value(Some(("checkbox", &json!({}))), &json!(true)), "✓");
        assert_eq!(format_value(Some(("checkbox", &json!({}))), &json!(false)), "");
        assert_eq!(format_value(Some(("relation", &json!({}))), &json!(["x", "y"])), "2 linked");
        assert_eq!(format_value(Some(("number", &json!({}))), &json!(3.0)), "3");
        assert_eq!(format_value(Some(("number", &json!({}))), &json!(2.5)), "2.5");
        assert_eq!(format_value(Some(("text", &json!({}))), &json!("")), "");
        assert_eq!(format_value(None, &json!(["a", null, 1])), "a, , 1");
        assert_eq!(normalize_property_type("multi-select"), Some("multi_select"));
        assert_eq!(normalize_property_type("weird"), None);
    }
}
