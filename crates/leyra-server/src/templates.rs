//! Page templates (port of modules/templates/service.ts). PLACEHOLDER: to be ported (owner: pages area).

use rusqlite::Connection;
use serde_json::Value;

use crate::http::{ApiResult, not_found};
use crate::permissions::PageRow;
use crate::state::AppState;

/// Built-in + workspace templates (`TemplateSummary[]`).
pub fn list(_conn: &Connection, _workspace_id: &str) -> ApiResult<Vec<Value>> {
    Ok(vec![])
}

pub fn create_from_page(_state: &AppState, _workspace_id: &str, _page: &PageRow, _name: Option<String>, _description: Option<String>, _user_id: &str) -> ApiResult<Value> {
    Err(not_found("template"))
}

pub fn remove(_conn: &Connection, _workspace_id: &str, _template_id: &str) -> ApiResult<Value> {
    Err(not_found("template"))
}
