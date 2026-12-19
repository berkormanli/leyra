//! Audit trail (port of modules/audit/service.ts). Writes never fail the calling request.

use crate::db::{Connection, params};
use serde_json::{Value, json};

use crate::db;
use crate::http::ApiResult;
use crate::state::AppState;

#[derive(Debug, Default, Clone)]
pub struct AuditEntry {
    pub workspace_id: Option<String>,
    pub actor_id: Option<String>,
    pub action: String,
    pub resource_type: String,
    pub resource_id: Option<String>,
    pub metadata: Option<Value>,
    pub ip: Option<String>,
}

impl AuditEntry {
    pub fn new(action: &str, resource_type: &str) -> Self {
        AuditEntry { action: action.into(), resource_type: resource_type.into(), ..Default::default() }
    }
    pub fn workspace(mut self, id: impl Into<String>) -> Self {
        self.workspace_id = Some(id.into());
        self
    }
    pub fn actor(mut self, id: impl Into<String>) -> Self {
        self.actor_id = Some(id.into());
        self
    }
    pub fn resource(mut self, id: impl Into<String>) -> Self {
        self.resource_id = Some(id.into());
        self
    }
    pub fn metadata(mut self, metadata: Value) -> Self {
        self.metadata = Some(metadata);
        self
    }
    pub fn ip(mut self, ip: Option<String>) -> Self {
        self.ip = ip;
        self
    }
}

pub fn record_with(conn: &Connection, entry: &AuditEntry) {
    let result = conn.execute(
        "INSERT INTO audit_logs (id, workspace_id, actor_id, action, resource_type, resource_id, metadata, ip, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            db::new_id(),
            entry.workspace_id,
            entry.actor_id,
            entry.action,
            entry.resource_type,
            entry.resource_id,
            entry.metadata.clone().unwrap_or_else(|| json!({})).to_string(),
            entry.ip,
            db::now()
        ],
    );
    if let Err(err) = result {
        crate::logger::error("audit write failed", json!({ "action": entry.action, "error": err.to_string() }));
    }
}

/// Records an audit entry (takes the db connection itself; never fails).
pub fn record(state: &AppState, entry: AuditEntry) {
    let _ = state.db.call(|c| {
        record_with(c, &entry);
        Ok(())
    });
}

pub fn list(conn: &Connection, workspace_id: &str, limit: Option<i64>, before: Option<String>) -> ApiResult<Vec<Value>> {
    let limit = limit.unwrap_or(50).min(200);
    let mut stmt = conn.prepare(
        "SELECT a.id, a.action, a.resource_type, a.resource_id, a.metadata, a.actor_id, u.email, u.name, a.ip, a.created_at
         FROM audit_logs a LEFT JOIN users u ON u.id = a.actor_id
         WHERE a.workspace_id = ?1 AND (a.created_at < ?2 OR ?2 IS NULL)
         ORDER BY a.created_at DESC LIMIT ?3",
    )?;
    let rows = stmt.query_map(params![workspace_id, before, limit], |r| {
        Ok(json!({
            "id": r.get::<_, String>(0)?,
            "action": r.get::<_, String>(1)?,
            "resourceType": r.get::<_, String>(2)?,
            "resourceId": r.get::<_, Option<String>>(3)?,
            "metadata": db::json_col(r.get(4)?),
            "actorId": r.get::<_, Option<String>>(5)?,
            "actorEmail": r.get::<_, Option<String>>(6)?,
            "actorName": r.get::<_, Option<String>>(7)?,
            "ip": r.get::<_, Option<String>>(8)?,
            "createdAt": r.get::<_, String>(9)?,
        }))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}
