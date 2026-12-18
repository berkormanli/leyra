//! Databases (port of modules/workspaces/databases.ts). PLACEHOLDER: to be ported (owner: databases area).

use rusqlite::Connection;
use serde_json::Value;

use crate::http::ApiResult;

/// Databases of a workspace (sidebar), as row JSON.
pub fn list(_conn: &Connection, _workspace_id: &str) -> ApiResult<Vec<Value>> {
    Ok(vec![])
}
