//! Databases: properties, entries, views (port of modules/workspaces/databases.ts).
//!
//! Functions taking `&AppState` run their own `state.db` calls and emit the domain events /
//! room notices afterwards (never call them while holding the connection). Functions taking
//! `&Connection` are plain reads that compose inside a caller's `db.call`.

use leyra_shared::database::{
    DbEntry, DbProperty, PropertyConfig, PropertyType, SelectOption, ViewConfig, VIEW_TYPES, apply_view, coerce_property_value, is_view_type, js,
};
use crate::db::{Connection, params};
use serde_json::{Map, Value, json};

use crate::db::{self, json_col, optional, placeholders, to_json_text};
use crate::events::{DomainEvent, RoomNotice};
use crate::http::{ApiError, ApiResult, bad_request, conflict, not_found};
use crate::permissions::{DATABASE_COLUMNS, DatabaseRow};
use crate::state::AppState;

pub fn db_room(db_id: &str) -> String {
    format!("db:{db_id}")
}

pub fn workspace_room(workspace_id: &str) -> String {
    format!("workspace:{workspace_id}")
}

/// `err.code === "23505"` for SQLite.
pub fn is_unique_violation(err: &rusqlite::Error) -> bool {
    matches!(err, rusqlite::Error::SqliteFailure(e, _) if e.code == rusqlite::ErrorCode::ConstraintViolation)
}

/// `String(n)` for positions computed as numbers.
fn position_string(n: f64) -> String {
    js::number_to_string(n)
}

// ---------------------------------------------------------------------------------------------
// Databases
// ---------------------------------------------------------------------------------------------

/// Databases of a workspace (sidebar), as row JSON (oldest first).
pub fn list(conn: &Connection, workspace_id: &str) -> ApiResult<Vec<Value>> {
    let mut stmt = conn.prepare(&format!("SELECT {DATABASE_COLUMNS} FROM databases WHERE workspace_id = ?1 ORDER BY created_at, rowid"))?;
    let rows = stmt.query_map([workspace_id], |r| DatabaseRow::from_row(r).map(|d| d.json()))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Creates a database with its default "Table" view.
pub fn create(state: &AppState, workspace_id: &str, name: Option<&str>, icon: Option<String>) -> ApiResult<Value> {
    let name = name.map(str::trim).filter(|n| !n.is_empty()).unwrap_or("Untitled").to_string();
    if js::len_utf16(&name) > 200 {
        return Err(bad_request("name too long"));
    }
    let created = state.db.tx(|tx| {
        let id = db::new_id();
        let now = db::now();
        tx.execute(
            "INSERT INTO databases (id, workspace_id, name, icon, updated_at, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
            params![id, workspace_id, name, icon, now],
        )?;
        tx.execute(
            "INSERT INTO db_views (id, db_id, name, type, config, position, created_at) VALUES (?1, ?2, 'Table', 'table', '{}', '1', ?3)",
            params![db::new_id(), id, now],
        )?;
        Ok(tx.query_row(&format!("SELECT {DATABASE_COLUMNS} FROM databases WHERE id = ?1"), [&id], DatabaseRow::from_row)?)
    })?;
    state.emit(DomainEvent::DatabaseChanged { db_id: created.id.clone() });
    state.notify_room(RoomNotice::changed(workspace_room(workspace_id), "database.created", Some(created.id.clone())));
    Ok(created.json())
}

/// `update` patch: `icon: Some(None)` clears the icon.
#[derive(Debug, Default, Clone)]
pub struct DatabasePatch {
    pub name: Option<String>,
    pub icon: Option<Option<String>>,
    pub version: Option<f64>,
}

pub fn update(state: &AppState, database: &DatabaseRow, patch: DatabasePatch) -> ApiResult<Value> {
    if let Some(version) = patch.version {
        if version != database.version as f64 {
            return Err(conflict("database was modified by someone else").with_details(json!({ "currentVersion": database.version })));
        }
    }
    let name = patch.name.map(|n| {
        let n = js::slice_utf16(n.trim(), 200);
        if n.is_empty() { "Untitled".to_string() } else { n }
    });
    let icon = patch.icon.map(|i| i.filter(|i| !i.is_empty()).map(|i| js::slice_utf16(&i, 16)));
    let updated = state.db.call(|c| {
        let mut sql = String::from("UPDATE databases SET version = version + 1, updated_at = ?1");
        let mut values: Vec<Box<dyn rusqlite::ToSql>> = vec![Box::new(db::now())];
        if let Some(name) = &name {
            values.push(Box::new(name.clone()));
            sql.push_str(&format!(", name = ?{}", values.len()));
        }
        if let Some(icon) = &icon {
            values.push(Box::new(icon.clone()));
            sql.push_str(&format!(", icon = ?{}", values.len()));
        }
        values.push(Box::new(database.id.clone()));
        sql.push_str(&format!(" WHERE id = ?{} RETURNING {DATABASE_COLUMNS}", values.len()));
        let refs: Vec<&dyn rusqlite::ToSql> = values.iter().map(|v| v.as_ref()).collect();
        Ok(c.query_row(&sql, refs.as_slice(), DatabaseRow::from_row)?)
    })?;
    state.notify_room(RoomNotice::changed(db_room(&database.id), "meta", None));
    state.notify_room(RoomNotice::changed(workspace_room(&database.workspace_id), "database.updated", Some(database.id.clone())));
    Ok(updated.json())
}

pub fn remove(state: &AppState, database: &DatabaseRow) -> ApiResult<()> {
    state.db.call(|c| Ok(c.execute("DELETE FROM databases WHERE id = ?1", [&database.id])?))?;
    state.emit(DomainEvent::DatabaseDeleted { db_id: database.id.clone() });
    state.notify_room(RoomNotice::changed(db_room(&database.id), "deleted", None));
    state.notify_room(RoomNotice::changed(workspace_room(&database.workspace_id), "database.deleted", Some(database.id.clone())));
    Ok(())
}

/// `touch` (db half): bumps `databases.updated_at`. Pair with [`notify_touch`] after the write.
fn touch_conn(conn: &Connection, db_id: &str) -> ApiResult<()> {
    conn.execute("UPDATE databases SET updated_at = ?1 WHERE id = ?2", params![db::now(), db_id])?;
    Ok(())
}

fn notify_touch(state: &AppState, db_id: &str, entity_id: Option<&str>, reason: &str) {
    state.notify_room(RoomNotice::changed(db_room(db_id), reason, entity_id.map(str::to_string)));
}

// ---------------------------------------------------------------------------------------------
// Properties
// ---------------------------------------------------------------------------------------------

const PROPERTY_COLUMNS: &str = "id, db_id, name, type, config, position";

fn property_from_row(r: &crate::db::Row) -> rusqlite::Result<DbProperty> {
    let kind: String = r.get("type")?;
    Ok(DbProperty {
        id: r.get("id")?,
        db_id: Some(r.get("db_id")?),
        name: r.get("name")?,
        kind: PropertyType::parse(&kind).unwrap_or(PropertyType::Text),
        config: PropertyConfig::from_value(&json_col(r.get("config")?)),
        position: Some(r.get("position")?),
    })
}

pub fn property_json(property: &DbProperty) -> Value {
    serde_json::to_value(property).unwrap_or(Value::Null)
}

pub fn list_properties(conn: &Connection, db_id: &str) -> ApiResult<Vec<DbProperty>> {
    let mut stmt = conn.prepare(&format!("SELECT {PROPERTY_COLUMNS} FROM db_properties WHERE db_id = ?1 ORDER BY CAST(position AS REAL), name"))?;
    let rows = stmt.query_map([db_id], property_from_row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// `normalizeConfig`: gives every select option a stable id so renames don't orphan values.
pub fn normalize_config(kind: PropertyType, config: Option<&Value>) -> PropertyConfig {
    let empty = Map::new();
    let input = config.and_then(Value::as_object).unwrap_or(&empty);
    let mut out = PropertyConfig::default();
    if matches!(kind, PropertyType::Select | PropertyType::MultiSelect) {
        let mut seen: Vec<String> = vec![];
        let mut options = vec![];
        for o in input.get("options").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) {
            let (id, name, color) = match o {
                Value::String(s) => (None, Some(s.as_str()), None),
                Value::Object(m) => (m.get("id").and_then(Value::as_str), m.get("name").and_then(Value::as_str), m.get("color").and_then(Value::as_str)),
                _ => (None, None, None),
            };
            let Some(name) = name.filter(|n| !n.trim().is_empty()) else { continue };
            let id = id.filter(|i| !i.is_empty()).map(str::to_string).unwrap_or_else(db::new_id);
            if seen.contains(&id) {
                continue;
            }
            seen.push(id.clone());
            options.push(SelectOption { id, name: js::slice_utf16(name.trim(), 80), color: color.map(str::to_string) });
        }
        out.options = Some(options);
    }
    if kind == PropertyType::Relation {
        if let Some(db_id) = input.get("dbId").and_then(Value::as_str) {
            out.db_id = Some(db_id.to_string());
        }
    }
    if kind == PropertyType::Number {
        if let Some(format) = input.get("format").filter(|f| f.is_string()) {
            out.extra.insert("format".into(), format.clone());
        }
    }
    out
}

pub fn add_property(state: &AppState, db_id: &str, name: &str, kind: &str, config: Option<&Value>) -> ApiResult<DbProperty> {
    let Some(kind_parsed) = PropertyType::parse(kind) else { return Err(bad_request(format!("unsupported property type \"{kind}\""))) };
    let name = js::slice_utf16(name.trim(), 100);
    if name.is_empty() || name.to_lowercase() == "title" {
        return Err(bad_request("property name required (\"title\" is reserved)"));
    }
    let config = normalize_config(kind_parsed, config);
    let property = state.db.tx(|tx| {
        let existing = list_properties(tx, db_id)?;
        if existing.iter().any(|p| p.name.to_lowercase() == name.to_lowercase()) {
            return Err(conflict("a property with this name already exists"));
        }
        let max = existing.iter().map(|p| js::string_to_number(p.position.as_deref().unwrap_or_default())).map(|n| if n.is_nan() { 0.0 } else { n }).fold(0.0, f64::max);
        let id = db::new_id();
        tx.execute(
            "INSERT INTO db_properties (id, db_id, name, type, config, position) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, db_id, name, kind_parsed.as_str(), to_json_text(&serde_json::to_value(&config)?), position_string(max + 1.0)],
        )?;
        touch_conn(tx, db_id)?;
        Ok(tx.query_row(&format!("SELECT {PROPERTY_COLUMNS} FROM db_properties WHERE id = ?1"), [&id], property_from_row)?)
    })?;
    notify_touch(state, db_id, Some(&property.id), "properties");
    Ok(property)
}

/// `updateProperty` patch. `config: Some(Value::Null)` keeps the stored config (TS `??`).
#[derive(Debug, Default, Clone)]
pub struct PropertyPatch {
    pub name: Option<String>,
    pub kind: Option<String>,
    pub config: Option<Value>,
    pub position: Option<String>,
}

pub fn update_property(state: &AppState, db_id: &str, property_id: &str, patch: PropertyPatch) -> ApiResult<DbProperty> {
    let updated = state.db.tx(|tx| {
        let row = optional(tx.query_row(&format!("SELECT {PROPERTY_COLUMNS} FROM db_properties WHERE id = ?1 AND db_id = ?2"), params![property_id, db_id], property_from_row))?
            .ok_or_else(|| not_found("property"))?;
        let mut name = None;
        if let Some(n) = &patch.name {
            let n = js::slice_utf16(n.trim(), 100);
            if n.is_empty() || n.to_lowercase() == "title" {
                return Err(bad_request("invalid property name"));
            }
            if list_properties(tx, db_id)?.iter().any(|p| p.id != property_id && p.name.to_lowercase() == n.to_lowercase()) {
                return Err(conflict("a property with this name already exists"));
            }
            name = Some(n);
        }
        let next_kind = match &patch.kind {
            Some(k) => PropertyType::parse(k).ok_or_else(|| bad_request(format!("unsupported property type \"{k}\"")))?,
            None => row.kind,
        };
        let mut new_kind = None;
        if patch.kind.is_some() && next_kind != row.kind {
            new_kind = Some(next_kind);
            // Values can't be reinterpreted across types; clear them.
            tx.execute("DELETE FROM db_entry_properties WHERE property_id = ?1", [property_id])?;
            tx.execute("DELETE FROM relations WHERE property_id = ?1", [property_id])?;
        }
        let mut config = None;
        if patch.config.is_some() || new_kind.is_some() {
            let stored = serde_json::to_value(&row.config)?;
            let source = patch.config.as_ref().filter(|c| !c.is_null()).unwrap_or(&stored);
            config = Some(normalize_config(next_kind, Some(source)));
        }
        let changed = name.is_some() || new_kind.is_some() || config.is_some() || patch.position.is_some();
        if changed {
            tx.execute(
                "UPDATE db_properties SET name = COALESCE(?1, name), type = COALESCE(?2, type), config = COALESCE(?3, config), position = COALESCE(?4, position) WHERE id = ?5",
                params![
                    name,
                    new_kind.map(PropertyType::as_str),
                    config.as_ref().map(|c| serde_json::to_value(c).map(|v| to_json_text(&v))).transpose()?,
                    patch.position,
                    property_id
                ],
            )?;
        }
        touch_conn(tx, db_id)?;
        Ok(tx.query_row(&format!("SELECT {PROPERTY_COLUMNS} FROM db_properties WHERE id = ?1"), [property_id], property_from_row)?)
    })?;
    notify_touch(state, db_id, Some(property_id), "properties");
    Ok(updated)
}

pub fn remove_property(state: &AppState, db_id: &str, property_id: &str) -> ApiResult<DbProperty> {
    let removed = state.db.tx(|tx| {
        let row = optional(tx.query_row(
            &format!("DELETE FROM db_properties WHERE id = ?1 AND db_id = ?2 RETURNING {PROPERTY_COLUMNS}"),
            params![property_id, db_id],
            property_from_row,
        ))?
        .ok_or_else(|| not_found("property"))?;
        touch_conn(tx, db_id)?;
        Ok(row)
    })?;
    notify_touch(state, db_id, Some(property_id), "properties");
    Ok(removed)
}

// ---------------------------------------------------------------------------------------------
// Entries
// ---------------------------------------------------------------------------------------------

const ENTRY_COLUMNS: &str = "id, db_id, title, position, created_by, created_at, updated_at";

fn entry_from_row(r: &crate::db::Row) -> rusqlite::Result<DbEntry> {
    let mut extra = Map::new();
    extra.insert("position".into(), Value::String(r.get("position")?));
    extra.insert("createdBy".into(), r.get::<_, Option<String>>("created_by")?.map(Value::String).unwrap_or(Value::Null));
    Ok(DbEntry {
        id: r.get("id")?,
        db_id: Some(r.get("db_id")?),
        title: r.get("title")?,
        values: Map::new(),
        created_at: Some(r.get("created_at")?),
        updated_at: Some(r.get("updated_at")?),
        extra,
    })
}

pub fn entry_json(entry: &DbEntry) -> Value {
    serde_json::to_value(entry).unwrap_or(Value::Null)
}

/// Loads the property values of `rows` (`hydrate`).
fn hydrate(conn: &Connection, mut rows: Vec<DbEntry>) -> ApiResult<Vec<DbEntry>> {
    if rows.is_empty() {
        return Ok(rows);
    }
    let mut by_entry: std::collections::HashMap<String, Map<String, Value>> = std::collections::HashMap::new();
    for chunk in rows.chunks(500) {
        let sql = format!("SELECT entry_id, property_id, value FROM db_entry_properties WHERE entry_id IN ({})", placeholders(chunk.len()));
        let mut stmt = conn.prepare(&sql)?;
        let ids: Vec<&dyn rusqlite::ToSql> = chunk.iter().map(|e| &e.id as &dyn rusqlite::ToSql).collect();
        let values = stmt.query_map(ids.as_slice(), |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, json_col(r.get(2)?))))?;
        for v in values {
            let (entry_id, property_id, value) = v?;
            by_entry.entry(entry_id).or_default().insert(property_id, value);
        }
    }
    for entry in &mut rows {
        entry.values = by_entry.remove(&entry.id).unwrap_or_default();
    }
    Ok(rows)
}

pub fn get_entry(conn: &Connection, db_id: &str, entry_id: &str) -> ApiResult<DbEntry> {
    let row = optional(conn.query_row(&format!("SELECT {ENTRY_COLUMNS} FROM db_entries WHERE id = ?1 AND db_id = ?2"), params![entry_id, db_id], entry_from_row))?;
    hydrate(conn, row.into_iter().collect())?.pop().ok_or_else(|| not_found("entry"))
}

/// Entries in position order, filtered/sorted by `config` or the stored config of `view_id`.
pub fn list_entries(conn: &Connection, db_id: &str, view_id: Option<&str>, config: Option<ViewConfig>) -> ApiResult<Vec<DbEntry>> {
    let mut stmt = conn.prepare(&format!("SELECT {ENTRY_COLUMNS} FROM db_entries WHERE db_id = ?1 ORDER BY CAST(position AS REAL), created_at, rowid"))?;
    let rows = stmt.query_map([db_id], entry_from_row)?.collect::<Result<Vec<_>, _>>()?;
    let entries = hydrate(conn, rows)?;
    let mut config = config;
    if config.is_none() {
        if let Some(view_id) = view_id {
            let stored: Option<Option<String>> = optional(conn.query_row("SELECT config FROM db_views WHERE id = ?1 AND db_id = ?2", params![view_id, db_id], |r| r.get(0)))?;
            config = stored.map(|c| ViewConfig::from_value(&json_col(c)));
        }
    }
    let Some(config) = config else { return Ok(entries) };
    Ok(apply_view(&entries, &list_properties(conn, db_id)?, &config))
}

/// `resolveValues`: accepts values keyed by property id or (legacy) name; validates per type.
fn resolve_values(conn: &Connection, db_id: &str, values: Option<&Map<String, Value>>) -> ApiResult<Vec<(DbProperty, Value)>> {
    let Some(values) = values else { return Ok(vec![]) };
    let props = list_properties(conn, db_id)?;
    let mut resolved = vec![];
    let mut errors: Vec<String> = vec![];
    for (key, raw) in values {
        // byKey: a Map filled with (id, p) then (name, p) for each property; later sets win.
        let property = props.iter().filter(|p| &p.id == key || &p.name == key).last();
        let Some(property) = property else {
            errors.push(format!("unknown property \"{key}\""));
            continue;
        };
        match coerce_property_value(property.kind, &property.config, &property.name, raw) {
            Ok(value) => resolved.push((property.clone(), value)),
            Err(e) => errors.push(e),
        }
    }
    if !errors.is_empty() {
        return Err(bad_request("invalid values").with_details(json!(errors)));
    }
    Ok(resolved)
}

fn write_values(conn: &Connection, entry_id: &str, resolved: &[(DbProperty, Value)]) -> ApiResult<()> {
    for (property, value) in resolved {
        let text = if value.is_null() { None } else { Some(to_json_text(value)) };
        conn.execute(
            "INSERT INTO db_entry_properties (id, entry_id, property_id, value) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (entry_id, property_id) DO UPDATE SET value = excluded.value",
            params![db::new_id(), entry_id, property.id, text],
        )?;
        if property.kind == PropertyType::Relation {
            let targets: Vec<String> = value.as_array().map(|l| l.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
            conn.execute("DELETE FROM relations WHERE from_entry_id = ?1 AND property_id = ?2", params![entry_id, property.id])?;
            if !targets.is_empty() {
                let sql = format!("SELECT id FROM db_entries WHERE id IN ({})", placeholders(targets.len()));
                let mut stmt = conn.prepare(&sql)?;
                let ids: Vec<&dyn rusqlite::ToSql> = targets.iter().map(|t| t as &dyn rusqlite::ToSql).collect();
                let valid = stmt.query_map(ids.as_slice(), |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
                if valid.len() != targets.len() {
                    return Err(bad_request(format!("{}: unknown related entries", property.name)));
                }
                for to in valid {
                    conn.execute(
                        "INSERT INTO relations (id, from_entry_id, to_entry_id, property_id) VALUES (?1, ?2, ?3, ?4) ON CONFLICT DO NOTHING",
                        params![db::new_id(), entry_id, to, property.id],
                    )?;
                }
            }
        }
    }
    Ok(())
}

/// `addEntry` input.
#[derive(Debug, Default, Clone)]
pub struct NewEntry {
    pub title: Option<String>,
    pub values: Option<Map<String, Value>>,
    pub user_id: Option<String>,
    /// Tags automation/plugin writes (they never re-trigger automations or plugins).
    pub origin: Option<String>,
}

pub fn add_entry(state: &AppState, db_id: &str, input: NewEntry) -> ApiResult<DbEntry> {
    let title = input.title.as_deref().map(|t| js::slice_utf16(t.trim(), 500)).filter(|t| !t.is_empty()).unwrap_or_else(|| "Untitled".into());
    let (entry, changed) = state.db.tx(|tx| {
        let resolved = resolve_values(tx, db_id, input.values.as_ref())?;
        let next: f64 = tx.query_row("SELECT coalesce(max(CAST(position AS REAL)), 0) + 1 FROM db_entries WHERE db_id = ?1", [db_id], |r| r.get(0))?;
        let id = db::new_id();
        let now = db::now();
        tx.execute(
            "INSERT INTO db_entries (id, db_id, title, position, created_by, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
            params![id, db_id, title, position_string(next), input.user_id, now],
        )?;
        write_values(tx, &id, &resolved)?;
        touch_conn(tx, db_id)?;
        let changed: Vec<String> = std::iter::once("title".to_string()).chain(resolved.iter().map(|(p, _)| p.id.clone())).collect();
        Ok((get_entry(tx, db_id, &id)?, changed))
    })?;
    state.emit(DomainEvent::EntryChanged { entry_id: entry.id.clone(), db_id: db_id.into(), created: true, changed: Some(changed), origin: input.origin });
    notify_touch(state, db_id, Some(&entry.id), "entries");
    Ok(entry)
}

/// `updateEntry` patch.
#[derive(Debug, Default, Clone)]
pub struct EntryPatch {
    pub title: Option<String>,
    pub values: Option<Map<String, Value>>,
    pub position: Option<String>,
}

pub fn update_entry(state: &AppState, db_id: &str, entry_id: &str, patch: EntryPatch, origin: Option<&str>) -> ApiResult<DbEntry> {
    let (entry, changed) = state.db.tx(|tx| {
        get_entry(tx, db_id, entry_id)?;
        let resolved = resolve_values(tx, db_id, patch.values.as_ref())?;
        let title = patch.title.as_deref().map(|t| {
            let t = js::slice_utf16(t.trim(), 500);
            if t.is_empty() { "Untitled".to_string() } else { t }
        });
        tx.execute(
            "UPDATE db_entries SET updated_at = ?1, title = COALESCE(?2, title), position = COALESCE(?3, position) WHERE id = ?4",
            params![db::now(), title, patch.position, entry_id],
        )?;
        write_values(tx, entry_id, &resolved)?;
        touch_conn(tx, db_id)?;
        let changed: Vec<String> = patch.title.iter().map(|_| "title".to_string()).chain(resolved.iter().map(|(p, _)| p.id.clone())).collect();
        Ok((get_entry(tx, db_id, entry_id)?, changed))
    })?;
    state.emit(DomainEvent::EntryChanged { entry_id: entry_id.into(), db_id: db_id.into(), created: false, changed: Some(changed), origin: origin.map(str::to_string) });
    notify_touch(state, db_id, Some(entry_id), "entries");
    Ok(entry)
}

pub fn remove_entry(state: &AppState, db_id: &str, entry_id: &str) -> ApiResult<Value> {
    let id = state.db.tx(|tx| {
        let id: String = optional(tx.query_row("DELETE FROM db_entries WHERE id = ?1 AND db_id = ?2 RETURNING id", params![entry_id, db_id], |r| r.get(0)))?
            .ok_or_else(|| not_found("entry"))?;
        touch_conn(tx, db_id)?;
        Ok(id)
    })?;
    state.emit(DomainEvent::EntryDeleted { entry_id: id.clone(), db_id: db_id.into() });
    notify_touch(state, db_id, Some(&id), "entries");
    Ok(json!({ "id": id }))
}

/// The database an entry belongs to.
pub fn db_of_entry(conn: &Connection, entry_id: &str) -> ApiResult<Option<String>> {
    optional(conn.query_row("SELECT db_id FROM db_entries WHERE id = ?1", [entry_id], |r| r.get(0)))
}

// ---------------------------------------------------------------------------------------------
// Views
// ---------------------------------------------------------------------------------------------

const VIEW_COLUMNS: &str = "id, db_id, name, type, config, position, created_at";

fn view_json(r: &crate::db::Row) -> rusqlite::Result<Value> {
    Ok(json!({
        "id": r.get::<_, String>("id")?,
        "dbId": r.get::<_, String>("db_id")?,
        "name": r.get::<_, String>("name")?,
        "type": r.get::<_, String>("type")?,
        "config": json_col(r.get("config")?),
        "position": r.get::<_, String>("position")?,
        "createdAt": r.get::<_, String>("created_at")?,
    }))
}

pub fn list_views(conn: &Connection, db_id: &str) -> ApiResult<Vec<Value>> {
    let mut stmt = conn.prepare(&format!("SELECT {VIEW_COLUMNS} FROM db_views WHERE db_id = ?1 ORDER BY CAST(position AS REAL), created_at, rowid"))?;
    let rows = stmt.query_map([db_id], view_json)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn get_view(conn: &Connection, db_id: &str, view_id: &str) -> ApiResult<Value> {
    optional(conn.query_row(&format!("SELECT {VIEW_COLUMNS} FROM db_views WHERE id = ?1 AND db_id = ?2"), params![view_id, db_id], view_json))?.ok_or_else(|| not_found("view"))
}

fn view_type_error() -> ApiError {
    bad_request(format!("view type must be one of {}", VIEW_TYPES.join(", ")))
}

/// `upsertView`: creates the view, or replaces type/config of the view with the same name.
pub fn upsert_view(state: &AppState, db_id: &str, name: &str, kind: &str, config: Option<Value>) -> ApiResult<Value> {
    if !is_view_type(kind) {
        return Err(view_type_error());
    }
    let name = js::slice_utf16(name.trim(), 100);
    if name.is_empty() {
        return Err(bad_request("name required"));
    }
    let config = to_json_text(&config.unwrap_or_else(|| json!({})));
    let view = state.db.tx(|tx| {
        let views = list_views(tx, db_id)?;
        let max = views.iter().map(|v| js::string_to_number(v["position"].as_str().unwrap_or_default())).map(|n| if n.is_nan() { 0.0 } else { n }).fold(0.0, f64::max);
        let view = tx.query_row(
            &format!(
                "INSERT INTO db_views (id, db_id, name, type, config, position, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT (db_id, name) DO UPDATE SET type = excluded.type, config = excluded.config RETURNING {VIEW_COLUMNS}"
            ),
            params![db::new_id(), db_id, name, kind, config, position_string(max + 1.0), db::now()],
            view_json,
        )?;
        touch_conn(tx, db_id)?;
        Ok(view)
    })?;
    notify_touch(state, db_id, view["id"].as_str(), "views");
    Ok(view)
}

#[derive(Debug, Default, Clone)]
pub struct ViewPatch {
    pub name: Option<String>,
    pub kind: Option<String>,
    pub config: Option<Value>,
}

pub fn update_view(state: &AppState, db_id: &str, view_id: &str, patch: ViewPatch) -> ApiResult<Value> {
    let updated = state.db.tx(|tx| {
        get_view(tx, db_id, view_id)?;
        let name = match &patch.name {
            Some(n) => {
                let n = js::slice_utf16(n.trim(), 100);
                if n.is_empty() {
                    return Err(bad_request("name required"));
                }
                Some(n)
            }
            None => None,
        };
        if let Some(kind) = &patch.kind {
            if !is_view_type(kind) {
                return Err(view_type_error());
            }
        }
        if let Some(config) = &patch.config {
            if !config.is_object() {
                return Err(bad_request("config must be an object"));
            }
        }
        let result = tx.query_row(
            &format!("UPDATE db_views SET name = COALESCE(?1, name), type = COALESCE(?2, type), config = COALESCE(?3, config) WHERE id = ?4 RETURNING {VIEW_COLUMNS}"),
            params![name, patch.kind, patch.config.as_ref().map(to_json_text), view_id],
            view_json,
        );
        let view = match result {
            Ok(v) => v,
            Err(e) if is_unique_violation(&e) => return Err(conflict("a view with this name already exists")),
            Err(e) => return Err(e.into()),
        };
        touch_conn(tx, db_id)?;
        Ok(view)
    })?;
    notify_touch(state, db_id, Some(view_id), "views");
    Ok(updated)
}

pub fn remove_view(state: &AppState, db_id: &str, view_id: &str) -> ApiResult<Value> {
    let removed = state.db.tx(|tx| {
        if list_views(tx, db_id)?.len() <= 1 {
            return Err(conflict("a database needs at least one view"));
        }
        let row = optional(tx.query_row(&format!("DELETE FROM db_views WHERE id = ?1 AND db_id = ?2 RETURNING {VIEW_COLUMNS}"), params![view_id, db_id], view_json))?
            .ok_or_else(|| not_found("view"))?;
        touch_conn(tx, db_id)?;
        Ok(row)
    })?;
    notify_touch(state, db_id, Some(view_id), "views");
    Ok(removed)
}

fn preference_json(r: &crate::db::Row) -> rusqlite::Result<Value> {
    Ok(json!({
        "id": r.get::<_, String>("id")?,
        "userId": r.get::<_, String>("user_id")?,
        "dbId": r.get::<_, String>("db_id")?,
        "viewId": r.get::<_, String>("view_id")?,
        "updatedAt": r.get::<_, String>("updated_at")?,
    }))
}

pub fn set_user_preferred_view(conn: &Connection, user_id: &str, db_id: &str, view_id: &str) -> ApiResult<Value> {
    get_view(conn, db_id, view_id)?;
    Ok(conn.query_row(
        "INSERT INTO db_view_preferences (id, user_id, db_id, view_id, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (user_id, db_id) DO UPDATE SET view_id = excluded.view_id, updated_at = excluded.updated_at
         RETURNING id, user_id, db_id, view_id, updated_at",
        params![db::new_id(), user_id, db_id, view_id, db::now()],
        preference_json,
    )?)
}

pub fn get_user_preferred_view(conn: &Connection, user_id: &str, db_id: &str) -> ApiResult<Option<Value>> {
    optional(conn.query_row(
        "SELECT id, user_id, db_id, view_id, updated_at FROM db_view_preferences WHERE user_id = ?1 AND db_id = ?2",
        params![user_id, db_id],
        preference_json,
    ))
}

/// `{ views, preferredViewId? }`
pub fn list_views_with_preference(conn: &Connection, user_id: &str, db_id: &str) -> ApiResult<Value> {
    let views = list_views(conn, db_id)?;
    let mut out = json!({ "views": views });
    if let Some(pref) = get_user_preferred_view(conn, user_id, db_id)? {
        out["preferredViewId"] = pref["viewId"].clone();
    }
    Ok(out)
}
