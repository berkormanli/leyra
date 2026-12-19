//! Pages (port of modules/workspaces/pages.ts): the page tree, trash, versions. Page content lives
//! in the Yjs document (`docs::store`).

use leyra_shared::blocks::{BlockNode, BlockProps, BlockType, create_block, normalize_block};
use leyra_shared::markdown::markdown_to_blocks;
use leyra_shared::protocol::{page_doc_id, workspace_doc_id};
use rusqlite::types::ToSql;
use crate::db::{Connection, params};
use serde_json::{Value, json};

use crate::db::{self, placeholders};
use crate::docs::store::{self, Kind};
use crate::events::{DomainEvent, RoomNotice};
use crate::http::{ApiResult, bad_request, conflict, utf16_len};
use crate::permissions::{PAGE_COLUMNS, PageRow, get_page};
use crate::state::AppState;

const MAX_BLOCKS: usize = 2000;
const MAX_TREE_DEPTH: i64 = 64;

/// JS `s.slice(0, n)` (UTF-16 code units; never splits a character).
pub fn js_slice(s: &str, n: usize) -> String {
    let mut units = 0;
    let mut end = 0;
    for (i, c) in s.char_indices() {
        units += c.len_utf16();
        if units > n {
            break;
        }
        end = i + c.len_utf8();
    }
    s[..end].to_string()
}

/// Port of `CreatePageInput`. `blocks` are BlockNode-ish JSON values (normalized here); when
/// absent, `markdown` and then `template_id` provide the content (and the template the title/icon).
#[derive(Debug, Default, Clone)]
pub struct CreatePage {
    pub workspace_id: String,
    pub title: Option<String>,
    pub icon: Option<String>,
    pub parent_id: Option<String>,
    /// Creator; empty = none.
    pub user_id: String,
    pub template_id: Option<String>,
    pub blocks: Option<Vec<Value>>,
    pub markdown: Option<String>,
}

/// Port of `UpdatePageInput`. `Some(None)` clears a nullable field.
#[derive(Debug, Default, Clone)]
pub struct UpdatePage {
    pub title: Option<String>,
    pub icon: Option<Option<String>>,
    pub parent_id: Option<Option<String>>,
    pub position: Option<String>,
    /// Optimistic concurrency: when given it must match the stored version.
    pub version: Option<f64>,
}

/// `normalizeBlocks`: 400 unless an array of at most 2000 entries; every entry normalized.
pub fn normalize_blocks(input: Option<&Value>) -> ApiResult<Vec<BlockNode>> {
    let Some(Value::Array(list)) = input else { return Err(bad_request("blocks must be an array")) };
    if list.len() > MAX_BLOCKS {
        return Err(bad_request(format!("at most {MAX_BLOCKS} blocks")));
    }
    Ok(list.iter().map(normalize_block).collect())
}

pub fn get(conn: &Connection, id: &str) -> ApiResult<Option<PageRow>> {
    get_page(conn, id)
}

/// Pages of a workspace (archived or not), as row JSON, ordered like the TS `list`.
pub fn list(conn: &Connection, workspace_id: &str, archived: bool) -> ApiResult<Vec<Value>> {
    let sql = format!(
        "SELECT {PAGE_COLUMNS} FROM pages WHERE workspace_id = ?1 AND archived_at IS {} NULL ORDER BY position, created_at",
        if archived { "NOT" } else { "" }
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([workspace_id], |r| PageRow::from_row(r).map(|p| p.json()))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// JS number formatting for the numeric `position` (`String(numeric)`).
fn format_position(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 { format!("{}", n as i64) } else { format!("{n}") }
}

/// Creates a page and its Yjs document; returns the page row JSON (`PageRow::json`).
pub fn create(state: &AppState, input: CreatePage) -> ApiResult<Value> {
    if input.title.as_deref().is_some_and(|t| utf16_len(t) > 200) {
        return Err(bad_request("title too long"));
    }
    let page = state.db.tx(|tx| {
        let mut title = input.title.clone();
        let mut icon = input.icon.clone();
        let mut blocks: Option<Vec<BlockNode>> = match (&input.blocks, &input.markdown) {
            (Some(list), _) => Some(list.iter().map(normalize_block).collect()),
            (None, Some(md)) => Some(markdown_to_blocks(md)),
            _ => None,
        };
        if let Some(template_id) = input.template_id.as_deref() {
            let template = crate::templates::resolve(tx, &input.workspace_id, template_id)?;
            title = title.or(Some(template.title));
            icon = icon.or(template.icon);
            blocks = blocks.or(Some(template.blocks));
        }
        if let Some(parent_id) = &input.parent_id {
            let parent = get_page(tx, parent_id)?;
            if parent.is_none_or(|p| p.workspace_id != input.workspace_id) {
                return Err(bad_request("parent page must be in the same workspace"));
            }
        }
        let next: f64 = tx.query_row(
            "SELECT coalesce(max(CAST(position AS REAL)), 0) + 1 FROM pages WHERE workspace_id = ?1 AND parent_id IS ?2",
            params![input.workspace_id, input.parent_id],
            |r| r.get(0),
        )?;
        let id = db::new_id();
        let now = db::now();
        let title = title.as_deref().map(str::trim).filter(|t| !t.is_empty()).unwrap_or("Untitled").to_string();
        let created_by = Some(input.user_id.as_str()).filter(|u| !u.is_empty());
        tx.execute(
            "INSERT INTO pages (id, workspace_id, parent_id, title, icon, position, created_by, updated_at, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
            params![id, input.workspace_id, input.parent_id, title, icon, format_position(next), created_by, now],
        )?;
        let blocks = blocks.filter(|b| !b.is_empty()).unwrap_or_else(|| vec![create_block(BlockType::Paragraph, BlockProps::new())]);
        let seeded = store::seed_page(tx, &state.config.sync, &id, &blocks)?;
        let page = get_page(tx, &id)?.ok_or_else(|| crate::http::ApiError::internal("page vanished"))?;
        Ok((page, seeded))
    })?;
    let (page, seeded) = page;
    if seeded {
        state.emit(store::snapshot_event(Kind::Page, &page.id));
    }
    state.emit(DomainEvent::PageChanged { page_id: page.id.clone() });
    state.notify_room(RoomNotice::changed(workspace_doc_id(&input.workspace_id), "page.created", Some(page.id.clone())));
    Ok(page.json())
}

fn is_descendant(conn: &Connection, candidate_id: &str, ancestor_id: &str) -> ApiResult<bool> {
    let found: Option<i64> = db::optional(conn.query_row(
        "WITH RECURSIVE chain(id, parent_id, depth) AS (
           SELECT id, parent_id, 1 FROM pages WHERE id = ?1
           UNION ALL
           SELECT p.id, p.parent_id, c.depth + 1 FROM pages p JOIN chain c ON p.id = c.parent_id WHERE c.depth < ?3
         )
         SELECT 1 FROM chain WHERE id = ?2 LIMIT 1",
        params![candidate_id, ancestor_id, MAX_TREE_DEPTH],
        |r| r.get(0),
    ))?;
    Ok(found.is_some())
}

/// The page and its descendants.
pub fn subtree_ids(conn: &Connection, page_id: &str) -> ApiResult<Vec<String>> {
    let mut stmt = conn.prepare(
        "WITH RECURSIVE tree(id, depth) AS (
           SELECT id, 1 FROM pages WHERE id = ?1
           UNION ALL
           SELECT p.id, t.depth + 1 FROM pages p JOIN tree t ON p.parent_id = t.id WHERE t.depth < ?2
         )
         SELECT id FROM tree",
    )?;
    let rows = stmt.query_map(params![page_id, MAX_TREE_DEPTH], |r| r.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Applies a metadata patch; returns the updated row JSON.
pub fn update(state: &AppState, page: &PageRow, patch: UpdatePage) -> ApiResult<Value> {
    if let Some(v) = patch.version {
        if v != page.version as f64 {
            return Err(conflict("page was modified by someone else").with_details(json!({ "currentVersion": page.version })));
        }
    }
    let updated = state.db.call(|c| {
        let mut sets: Vec<(&str, Box<dyn ToSql>)> = vec![];
        if let Some(title) = &patch.title {
            if utf16_len(title) > 200 {
                return Err(bad_request("title too long"));
            }
            let t = title.trim();
            sets.push(("title", Box::new(if t.is_empty() { "Untitled".to_string() } else { t.to_string() })));
        }
        if let Some(icon) = &patch.icon {
            sets.push(("icon", Box::new(icon.as_deref().filter(|i| !i.is_empty()).map(|i| js_slice(i, 16)))));
        }
        if let Some(position) = &patch.position {
            sets.push(("position", Box::new(position.clone())));
        }
        if let Some(parent_id) = &patch.parent_id {
            if parent_id.as_deref() == Some(page.id.as_str()) {
                return Err(bad_request("a page cannot be its own parent"));
            }
            if let Some(pid) = parent_id.as_deref().filter(|p| !p.is_empty()) {
                let parent = get_page(c, pid)?;
                if parent.is_none_or(|p| p.workspace_id != page.workspace_id) {
                    return Err(bad_request("parent page must be in the same workspace"));
                }
                if is_descendant(c, pid, &page.id)? {
                    return Err(bad_request("cannot move a page under its own descendant"));
                }
            }
            sets.push(("parent_id", Box::new(parent_id.clone())));
        }
        if sets.is_empty() {
            return Ok(None);
        }
        let assignments: Vec<String> = sets.iter().enumerate().map(|(i, (col, _))| format!("{col} = ?{}", i + 1)).collect();
        let mut values: Vec<&dyn ToSql> = sets.iter().map(|(_, v)| v.as_ref()).collect();
        let now = db::now();
        values.push(&now);
        values.push(&page.id);
        let n = values.len();
        let version_cond = if patch.version.is_some() { format!(" AND version = ?{}", n + 1) } else { String::new() };
        if patch.version.is_some() {
            values.push(&page.version);
        }
        let sql = format!(
            "UPDATE pages SET {}, version = version + 1, updated_at = ?{} WHERE id = ?{n}{version_cond} RETURNING {PAGE_COLUMNS}",
            assignments.join(", "),
            n - 1
        );
        let row = db::optional(c.query_row(&sql, values.as_slice(), PageRow::from_row))?;
        row.map(Some).ok_or_else(|| conflict("page was modified by someone else"))
    })?;
    let Some(updated) = updated else {
        return state.db.call(|c| Ok(get_page(c, &page.id)?.map(|p| p.json()).unwrap_or(Value::Null)));
    };
    state.emit(DomainEvent::PageChanged { page_id: page.id.clone() });
    state.notify_room(RoomNotice::changed(page_doc_id(&page.id), "meta", None));
    state.notify_room(RoomNotice::changed(workspace_doc_id(&page.workspace_id), "page.updated", Some(page.id.clone())));
    Ok(updated.json())
}

fn in_list(ids: &[String]) -> (String, Vec<&dyn ToSql>) {
    (placeholders(ids.len()), ids.iter().map(|id| id as &dyn ToSql).collect())
}

/// Moves a page and its descendants to the trash: `{ archived: n }`.
pub fn archive(state: &AppState, page: &PageRow) -> ApiResult<Value> {
    let ids = state.db.tx(|tx| {
        let ids = subtree_ids(tx, &page.id)?;
        let (ph, mut values) = in_list(&ids);
        let now = db::now();
        values.insert(0, &now);
        let sql = format!("UPDATE pages SET archived_at = ?, version = version + 1 WHERE id IN ({ph}) AND archived_at IS NULL");
        tx.execute(&sql, values.as_slice())?;
        Ok(ids)
    })?;
    for id in &ids {
        state.emit(DomainEvent::PageDeleted { page_id: id.clone() });
    }
    state.notify_room(RoomNotice::changed(workspace_doc_id(&page.workspace_id), "page.archived", Some(page.id.clone())));
    Ok(json!({ "archived": ids.len() }))
}

/// Restores a page and its descendants from the trash: `{ restored: n }`. A page whose parent is
/// still in the trash (or gone) moves to the top level.
pub fn restore(state: &AppState, page: &PageRow) -> ApiResult<Value> {
    let ids = state.db.tx(|tx| {
        let ids = subtree_ids(tx, &page.id)?;
        let (ph, values) = in_list(&ids);
        tx.execute(&format!("UPDATE pages SET archived_at = NULL, version = version + 1 WHERE id IN ({ph})"), values.as_slice())?;
        if let Some(parent_id) = &page.parent_id {
            let parent = get_page(tx, parent_id)?;
            if parent.is_none_or(|p| p.archived_at.is_some()) {
                tx.execute("UPDATE pages SET parent_id = NULL WHERE id = ?1", [&page.id])?;
            }
        }
        Ok(ids)
    })?;
    for id in &ids {
        state.emit(DomainEvent::PageChanged { page_id: id.clone() });
    }
    state.notify_room(RoomNotice::changed(workspace_doc_id(&page.workspace_id), "page.restored", Some(page.id.clone())));
    Ok(json!({ "restored": ids.len() }))
}

/// Deletes a page and its subpages for good (with their deltas and versions): `{ deleted: n }`.
pub fn destroy(state: &AppState, page: &PageRow) -> ApiResult<Value> {
    let ids = state.db.tx(|tx| {
        let ids = subtree_ids(tx, &page.id)?;
        tx.execute("DELETE FROM pages WHERE id = ?1", [&page.id])?;
        let (ph, mut values) = in_list(&ids);
        let resource = "page";
        values.insert(0, &resource);
        tx.execute(&format!("DELETE FROM versions WHERE resource_type = ? AND resource_id IN ({ph})"), values.as_slice())?;
        Ok(ids)
    })?;
    for id in &ids {
        state.emit(DomainEvent::PageDeleted { page_id: id.clone() });
    }
    state.notify_room(RoomNotice::changed(workspace_doc_id(&page.workspace_id), "page.deleted", Some(page.id.clone())));
    Ok(json!({ "deleted": ids.len() }))
}

/// Versions of a page, newest first (at most 100): `{ id, revision, createdAt, createdBy }`.
pub fn list_versions(conn: &Connection, page_id: &str) -> ApiResult<Vec<Value>> {
    let mut stmt = conn.prepare(
        "SELECT id, revision, created_at, created_by FROM versions WHERE resource_type = 'page' AND resource_id = ?1
         ORDER BY created_at DESC LIMIT 100",
    )?;
    let rows = stmt.query_map([page_id], |r| {
        Ok(json!({
            "id": r.get::<_, String>(0)?,
            "revision": r.get::<_, String>(1)?,
            "createdAt": r.get::<_, String>(2)?,
            "createdBy": r.get::<_, Option<String>>(3)?,
        }))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// A version row of the page (404 "version not found").
pub fn get_version(conn: &Connection, page_id: &str, version_id: &str) -> ApiResult<Value> {
    store::get_version(conn, "page", page_id, version_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slices_like_js() {
        assert_eq!(js_slice("abc", 2), "ab");
        assert_eq!(js_slice("a😀b", 2), "a");
        assert_eq!(js_slice("a😀b", 3), "a😀");
        assert_eq!(format_position(2.0), "2");
        assert_eq!(format_position(2.5), "2.5");
    }

    #[test]
    fn normalizes_block_lists() {
        assert_eq!(normalize_blocks(None).unwrap_err().message, "blocks must be an array");
        assert_eq!(normalize_blocks(Some(&json!({}))).unwrap_err().message, "blocks must be an array");
        let list = normalize_blocks(Some(&json!([{ "type": "todo", "props": { "text": "t", "done": true } }, null]))).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[1].block_type, BlockType::Paragraph);
    }
}
