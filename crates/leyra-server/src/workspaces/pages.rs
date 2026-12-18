//! Pages (port of modules/workspaces/pages.ts). PLACEHOLDER: to be ported (owner: pages/sync area).

use rusqlite::{Connection, params};
use serde_json::Value;

use crate::db;
use crate::http::ApiResult;
use crate::permissions::{PAGE_COLUMNS, PageRow};
use crate::state::AppState;

/// Port of `CreatePageInput`. `blocks` are BlockNode JSON values (normalized by `create`).
#[derive(Debug, Default, Clone)]
pub struct CreatePage {
    pub workspace_id: String,
    pub title: Option<String>,
    pub icon: Option<String>,
    pub parent_id: Option<String>,
    pub user_id: String,
    pub template_id: Option<String>,
    pub blocks: Option<Vec<Value>>,
    pub markdown: Option<String>,
}

/// Creates a page (and its Yjs document); returns the page row JSON (`PageRow::json`).
pub fn create(state: &AppState, input: CreatePage) -> ApiResult<Value> {
    let id = db::new_id();
    let now = db::now();
    state.db.call(|c| {
        c.execute(
            "INSERT INTO pages (id, workspace_id, parent_id, title, icon, created_by, updated_at, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
            params![id, input.workspace_id, input.parent_id, input.title.unwrap_or_else(|| "Untitled".into()), input.icon, input.user_id, now],
        )?;
        Ok(c.query_row(&format!("SELECT {PAGE_COLUMNS} FROM pages WHERE id = ?1"), [&id], PageRow::from_row)?.json())
    })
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
