//! Template gallery (port of modules/templates/service.ts): built-in templates plus templates
//! saved from workspace pages (`page_templates`).

use leyra_shared::blocks::{BlockNode, new_block_id, normalize_block};
use leyra_shared::templates::{BUILTIN_TEMPLATES, find_builtin_template};
use crate::db::{Connection, params};
use serde_json::{Value, json};

use crate::db::{self, optional};
use crate::docs::store;
use crate::http::{ApiResult, bad_request, not_found};
use crate::permissions::PageRow;
use crate::state::AppState;
use crate::workspaces::pages::js_slice;

const COLUMNS: &str = "id, workspace_id, name, description, icon, title, blocks, created_by, created_at";

fn row_json(r: &crate::db::Row) -> rusqlite::Result<Value> {
    Ok(json!({
        "id": r.get::<_, String>("id")?,
        "workspaceId": r.get::<_, String>("workspace_id")?,
        "name": r.get::<_, String>("name")?,
        "description": r.get::<_, String>("description")?,
        "icon": r.get::<_, Option<String>>("icon")?,
        "title": r.get::<_, String>("title")?,
        "blocks": db::json_col(r.get::<_, Option<String>>("blocks")?),
        "createdBy": r.get::<_, Option<String>>("created_by")?,
        "createdAt": r.get::<_, String>("created_at")?,
    }))
}

/// Built-in + workspace templates (`TemplateSummary[]`: id, name, description, icon, title,
/// builtin, blockCount).
pub fn list(conn: &Connection, workspace_id: &str) -> ApiResult<Vec<Value>> {
    let mut out: Vec<Value> = BUILTIN_TEMPLATES
        .iter()
        .map(|t| {
            json!({ "id": t.id, "name": t.name, "description": t.description, "icon": t.icon, "title": t.title, "builtin": true, "blockCount": t.blocks().len() })
        })
        .collect();
    let mut stmt = conn.prepare(&format!("SELECT {COLUMNS} FROM page_templates WHERE workspace_id = ?1 ORDER BY created_at DESC"))?;
    let rows = stmt.query_map([workspace_id], row_json)?;
    for row in rows {
        let t = row?;
        out.push(json!({
            "id": t["id"],
            "name": t["name"],
            "description": t["description"],
            "icon": t["icon"],
            "title": t["title"],
            "builtin": false,
            "blockCount": t["blocks"].as_array().map_or(0, Vec::len),
        }));
    }
    Ok(out)
}

/// A resolved template: title, icon and a fresh copy of its blocks (new ids).
#[derive(Debug, Clone)]
pub struct ResolvedTemplate {
    pub title: String,
    pub icon: Option<String>,
    pub blocks: Vec<BlockNode>,
}

/// `resolve`: 404 "template not found" for unknown ids.
pub fn resolve(conn: &Connection, workspace_id: &str, template_id: &str) -> ApiResult<ResolvedTemplate> {
    if let Some(t) = find_builtin_template(template_id) {
        return Ok(ResolvedTemplate { title: t.title.into(), icon: Some(t.icon.into()), blocks: t.blocks() });
    }
    let row = optional(conn.query_row(
        &format!("SELECT {COLUMNS} FROM page_templates WHERE id = ?1 AND workspace_id = ?2 LIMIT 1"),
        params![template_id, workspace_id],
        row_json,
    ))?
    .ok_or_else(|| not_found("template"))?;
    let blocks = row["blocks"]
        .as_array()
        .map(|list| {
            list.iter()
                .map(|b| {
                    let mut node = normalize_block(b);
                    node.id = new_block_id();
                    node
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(ResolvedTemplate { title: row["title"].as_str().unwrap_or("Untitled").into(), icon: row["icon"].as_str().map(str::to_string), blocks })
}

/// `createFromPage`: saves the page's current blocks as a workspace template; returns the row.
pub fn create_from_page(state: &AppState, workspace_id: &str, page: &PageRow, name: Option<String>, description: Option<String>, user_id: &str) -> ApiResult<Value> {
    state.db.call(|c| {
        let blocks = store::read_page_blocks(c, &page.id)?;
        let name = js_slice(name.as_deref().unwrap_or(&page.title).trim(), 100);
        if name.is_empty() {
            return Err(bad_request("name required"));
        }
        let description = js_slice(&description.unwrap_or_default(), 500);
        let stored: Vec<Value> = blocks.iter().map(|b| json!({ "id": b.id, "type": b.block_type, "props": b.props })).collect();
        Ok(c.query_row(
            &format!(
                "INSERT INTO page_templates (id, workspace_id, name, description, icon, title, blocks, created_by, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) RETURNING {COLUMNS}"
            ),
            params![db::new_id(), workspace_id, name, description, page.icon, page.title, Value::Array(stored).to_string(), user_id, db::now()],
            row_json,
        )?)
    })
}

/// Deletes a workspace template; returns the deleted row (404 "template not found").
pub fn remove(conn: &Connection, workspace_id: &str, template_id: &str) -> ApiResult<Value> {
    optional(conn.query_row(
        &format!("DELETE FROM page_templates WHERE id = ?1 AND workspace_id = ?2 RETURNING {COLUMNS}"),
        params![template_id, workspace_id],
        row_json,
    ))?
    .ok_or_else(|| not_found("template"))
}
