//! Typed REST client (port of apps/frontend/src/lib/api/index.ts). Same calls, same paths, same
//! bodies. Every function blocks; run them off the UI thread (`crate::ui::spawn_api`).

pub mod client;
pub mod types;
#[cfg(test)]
mod contract;

use leyra_shared::automations::{AutomationAction, AutomationTrigger};
use leyra_shared::database::{DbEntry, DbProperty, ViewConfig};
use serde_json::{Map, Value, json};

pub use client::{ApiError, ApiResult, Client, NO_REFRESH, Refresh};
pub use types::*;

/// `q({...})`: query string from the non-empty values.
pub fn q(params: &[(&str, Option<&str>)]) -> String {
    let parts: Vec<String> = params.iter().filter_map(|(k, v)| v.filter(|v| !v.is_empty()).map(|v| format!("{k}={}", encode(v)))).collect();
    if parts.is_empty() { String::new() } else { format!("?{}", parts.join("&")) }
}

/// `encodeURIComponent`-style percent encoding for query values.
pub fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn opt(v: &Option<String>) -> Value {
    v.as_ref().map(|s| Value::String(s.clone())).unwrap_or(Value::Null)
}

// ---- auth ----------------------------------------------------------------------------------

pub fn register(c: &Client, email: &str, password: &str, name: Option<&str>) -> ApiResult<TokenResponse> {
    let mut body = json!({ "email": email, "password": password });
    if let Some(n) = name.filter(|n| !n.is_empty()) {
        body["name"] = json!(n);
    }
    c.typed("POST", "/api/v1/auth/register", Some(body), NO_REFRESH)
}
pub fn login(c: &Client, email: &str, password: &str) -> ApiResult<TokenResponse> {
    c.typed("POST", "/api/v1/auth/login", Some(json!({ "email": email, "password": password })), NO_REFRESH)
}
pub fn magic(c: &Client, email: &str) -> ApiResult<MagicResponse> {
    c.typed("POST", "/api/v1/auth/magic", Some(json!({ "email": email })), NO_REFRESH)
}
pub fn verify_magic(c: &Client, token: &str) -> ApiResult<TokenResponse> {
    c.typed("POST", "/api/v1/auth/magic/verify", Some(json!({ "token": token })), NO_REFRESH)
}
/// Sends the stored refresh token so the server revokes that session.
pub fn logout(c: &Client, refresh: Option<String>) -> ApiResult<Value> {
    let body = match refresh {
        Some(r) => json!({ "refresh": r }),
        None => json!({}),
    };
    c.request("POST", "/api/v1/auth/logout", Some(body), NO_REFRESH)
}
pub fn me(c: &Client) -> ApiResult<User> {
    c.get("/api/v1/auth/me")
}
pub fn update_me(c: &Client, name: Option<String>, passwords: Option<(String, String)>) -> ApiResult<User> {
    let mut body = json!({});
    if let Some(n) = name {
        body["name"] = json!(n);
    }
    if let Some((current, new)) = passwords {
        body["currentPassword"] = json!(current);
        body["newPassword"] = json!(new);
    }
    c.patch("/api/v1/auth/me", body)
}

// ---- workspaces ----------------------------------------------------------------------------

pub fn workspaces(c: &Client) -> ApiResult<Vec<Workspace>> {
    c.get("/api/v1/workspaces")
}
pub fn create_workspace(c: &Client, name: &str) -> ApiResult<Workspace> {
    c.post("/api/v1/workspaces", json!({ "name": name }))
}
pub fn workspace(c: &Client, id: &str) -> ApiResult<Workspace> {
    c.get(&format!("/api/v1/workspaces/{id}"))
}
pub fn tree(c: &Client, id: &str) -> ApiResult<Tree> {
    c.get(&format!("/api/v1/workspaces/{id}/tree"))
}
/// The reply is the workspace row (no `role`: the web types it as `Workspace` but never reads it).
pub fn update_workspace(c: &Client, id: &str, name: &str) -> ApiResult<Value> {
    c.patch(&format!("/api/v1/workspaces/{id}"), json!({ "name": name }))
}
pub fn remove_workspace(c: &Client, id: &str) -> ApiResult<Value> {
    c.del(&format!("/api/v1/workspaces/{id}"))
}
pub fn members(c: &Client, id: &str) -> ApiResult<Vec<Member>> {
    c.get(&format!("/api/v1/workspaces/{id}/members"))
}
pub fn invite(c: &Client, id: &str, email: &str, role: &str) -> ApiResult<Member> {
    c.post(&format!("/api/v1/workspaces/{id}/members"), json!({ "email": email, "role": role }))
}
/// The reply is the membership row (no `email`/`name`, unlike the members list).
pub fn change_role(c: &Client, id: &str, user_id: &str, role: &str) -> ApiResult<Value> {
    c.post(&format!("/api/v1/workspaces/{id}/members/{user_id}/role"), json!({ "role": role }))
}
pub fn remove_member(c: &Client, id: &str, user_id: &str) -> ApiResult<Value> {
    c.del(&format!("/api/v1/workspaces/{id}/members/{user_id}"))
}
pub fn audit(c: &Client, id: &str, before: Option<&str>) -> ApiResult<Vec<AuditEvent>> {
    c.get(&format!("/api/v1/workspaces/{id}/audit{}", q(&[("before", before), ("limit", Some("100"))])))
}
pub fn templates(c: &Client, id: &str) -> ApiResult<Vec<Template>> {
    c.get(&format!("/api/v1/workspaces/{id}/templates"))
}
pub fn save_template(c: &Client, id: &str, page_id: &str, name: &str, description: &str) -> ApiResult<Template> {
    c.post(&format!("/api/v1/workspaces/{id}/templates"), json!({ "pageId": page_id, "name": name, "description": description }))
}
pub fn delete_template(c: &Client, id: &str, template_id: &str) -> ApiResult<Value> {
    c.del(&format!("/api/v1/workspaces/{id}/templates/{template_id}"))
}
pub fn trash(c: &Client, id: &str) -> ApiResult<Vec<PageSummary>> {
    c.get(&format!("/api/v1/workspaces/{id}/trash"))
}

// ---- pages ---------------------------------------------------------------------------------

#[derive(Default)]
pub struct NewPage {
    pub workspace_id: String,
    pub title: Option<String>,
    pub parent_id: Option<String>,
    pub template_id: Option<String>,
    pub icon: Option<String>,
}

pub fn create_page(c: &Client, p: &NewPage) -> ApiResult<PageSummary> {
    let mut body = json!({ "workspaceId": p.workspace_id, "parentId": opt(&p.parent_id) });
    if let Some(t) = &p.title {
        body["title"] = json!(t);
    }
    if let Some(t) = &p.template_id {
        body["templateId"] = json!(t);
    }
    if let Some(i) = &p.icon {
        body["icon"] = json!(i);
    }
    c.post("/api/v1/pages", body)
}
pub fn page(c: &Client, id: &str) -> ApiResult<Page> {
    c.get(&format!("/api/v1/pages/{id}"))
}
/// `PATCH /pages/:id` with any of `title, icon, parentId, position, version` (a JSON object).
pub fn update_page(c: &Client, id: &str, body: Value) -> ApiResult<PageSummary> {
    c.patch(&format!("/api/v1/pages/{id}"), body)
}
pub fn archive_page(c: &Client, id: &str) -> ApiResult<Value> {
    c.del(&format!("/api/v1/pages/{id}"))
}
pub fn destroy_page(c: &Client, id: &str) -> ApiResult<Value> {
    c.del(&format!("/api/v1/pages/{id}?permanent=true"))
}
pub fn restore_page(c: &Client, id: &str) -> ApiResult<Value> {
    c.request("POST", &format!("/api/v1/pages/{id}/restore"), None, Default::default())
}
pub fn page_blocks(c: &Client, id: &str) -> ApiResult<Vec<Value>> {
    c.get(&format!("/api/v1/pages/{id}/blocks"))
}
/// Markdown text of the page (`GET /pages/:id/export`).
pub fn export_markdown(c: &Client, id: &str) -> ApiResult<String> {
    match c.request("GET", &format!("/api/v1/pages/{id}/export"), None, Default::default())? {
        Value::String(s) => Ok(s),
        other => Ok(other.to_string()),
    }
}
pub fn versions(c: &Client, id: &str) -> ApiResult<Vec<PageVersion>> {
    c.get(&format!("/api/v1/pages/{id}/versions"))
}
pub fn save_version(c: &Client, id: &str, label: Option<&str>) -> ApiResult<PageVersion> {
    c.post(&format!("/api/v1/pages/{id}/versions"), json!({ "label": label }))
}
pub fn version(c: &Client, id: &str, version_id: &str) -> ApiResult<PageVersion> {
    c.get(&format!("/api/v1/pages/{id}/versions/{version_id}"))
}
pub fn restore_version(c: &Client, id: &str, version_id: &str) -> ApiResult<Value> {
    c.request("POST", &format!("/api/v1/pages/{id}/versions/{version_id}/restore"), None, Default::default())
}
pub fn page_permissions(c: &Client, id: &str) -> ApiResult<Vec<Grant>> {
    c.get(&format!("/api/v1/pages/{id}/permissions"))
}
pub fn grant_page(c: &Client, id: &str, email: &str, role: &str) -> ApiResult<Value> {
    c.request("POST", &format!("/api/v1/pages/{id}/permissions"), Some(json!({ "email": email, "role": role })), Default::default())
}
pub fn revoke_page(c: &Client, id: &str, user_id: &str) -> ApiResult<Value> {
    c.del(&format!("/api/v1/pages/{id}/permissions/{user_id}"))
}

// ---- databases -----------------------------------------------------------------------------

pub fn databases(c: &Client, workspace_id: &str) -> ApiResult<Vec<Database>> {
    c.get(&format!("/api/v1/databases{}", q(&[("workspaceId", Some(workspace_id))])))
}
pub fn create_database(c: &Client, workspace_id: &str, name: &str) -> ApiResult<Database> {
    c.post("/api/v1/databases", json!({ "workspaceId": workspace_id, "name": name }))
}
pub fn database(c: &Client, id: &str) -> ApiResult<DatabaseDetail> {
    c.get(&format!("/api/v1/databases/{id}"))
}
pub fn update_database(c: &Client, id: &str, body: Value) -> ApiResult<Database> {
    c.patch(&format!("/api/v1/databases/{id}"), body)
}
pub fn remove_database(c: &Client, id: &str) -> ApiResult<Value> {
    c.del(&format!("/api/v1/databases/{id}"))
}

/// `GET /databases/:id/entries` (optionally applying a saved view or an ad-hoc config on the server).
pub fn entries(c: &Client, id: &str, view_id: Option<&str>, config: Option<&ViewConfig>) -> ApiResult<Vec<DbEntry>> {
    let config = config.and_then(|c| serde_json::to_string(c).ok());
    c.get(&format!("/api/v1/databases/{id}/entries{}", q(&[("viewId", view_id), ("config", config.as_deref())])))
}
/// `title` and/or `values` (a JSON object keyed by property id).
pub fn add_entry(c: &Client, id: &str, title: Option<&str>, values: Map<String, Value>) -> ApiResult<DbEntry> {
    let mut body = json!({ "values": values });
    if let Some(t) = title {
        body["title"] = json!(t);
    }
    c.post(&format!("/api/v1/databases/{id}/entries"), body)
}
/// `PATCH` with any of `title`, `values`, `position`.
pub fn update_entry(c: &Client, id: &str, entry_id: &str, body: Value) -> ApiResult<DbEntry> {
    c.patch(&format!("/api/v1/databases/{id}/entries/{entry_id}"), body)
}
pub fn remove_entry(c: &Client, id: &str, entry_id: &str) -> ApiResult<Value> {
    c.del(&format!("/api/v1/databases/{id}/entries/{entry_id}"))
}
pub fn add_property(c: &Client, id: &str, name: &str, kind: &str, config: Value) -> ApiResult<DbProperty> {
    c.post(&format!("/api/v1/databases/{id}/properties"), json!({ "name": name, "type": kind, "config": config }))
}
/// `PATCH` with any of `name`, `type`, `config`, `position`.
pub fn update_property(c: &Client, id: &str, property_id: &str, body: Value) -> ApiResult<DbProperty> {
    c.patch(&format!("/api/v1/databases/{id}/properties/{property_id}"), body)
}
pub fn remove_property(c: &Client, id: &str, property_id: &str) -> ApiResult<Value> {
    c.del(&format!("/api/v1/databases/{id}/properties/{property_id}"))
}
pub fn views(c: &Client, id: &str) -> ApiResult<DbViews> {
    c.get(&format!("/api/v1/databases/{id}/views"))
}
pub fn save_view(c: &Client, id: &str, name: &str, kind: &str, config: &ViewConfig) -> ApiResult<DbView> {
    c.post(&format!("/api/v1/databases/{id}/views"), json!({ "name": name, "type": kind, "config": config }))
}
/// `PATCH` with any of `name`, `type`, `config`.
pub fn update_view(c: &Client, id: &str, view_id: &str, body: Value) -> ApiResult<DbView> {
    c.patch(&format!("/api/v1/databases/{id}/views/{view_id}"), body)
}
pub fn remove_view(c: &Client, id: &str, view_id: &str) -> ApiResult<Value> {
    c.del(&format!("/api/v1/databases/{id}/views/{view_id}"))
}
/// Remembers the user's preferred view of this database.
pub fn select_view(c: &Client, id: &str, view_id: &str) -> ApiResult<Value> {
    c.request("POST", &format!("/api/v1/databases/{id}/views/{view_id}/select"), None, Default::default())
}

// ---- automations ---------------------------------------------------------------------------

pub fn automations(c: &Client, db_id: &str) -> ApiResult<Vec<Automation>> {
    c.get(&format!("/api/v1/databases/{db_id}/automations"))
}
pub fn create_automation(c: &Client, db_id: &str, name: &str, trigger: &AutomationTrigger, actions: &[AutomationAction], enabled: Option<bool>) -> ApiResult<Automation> {
    let mut body = json!({ "name": name, "trigger": trigger, "actions": actions });
    if let Some(e) = enabled {
        body["enabled"] = json!(e);
    }
    c.post(&format!("/api/v1/databases/{db_id}/automations"), body)
}
/// `PATCH` with any of `name`, `enabled`, `trigger`, `actions`.
pub fn update_automation(c: &Client, id: &str, body: Value) -> ApiResult<Automation> {
    c.patch(&format!("/api/v1/automations/{id}"), body)
}
pub fn remove_automation(c: &Client, id: &str) -> ApiResult<Value> {
    c.del(&format!("/api/v1/automations/{id}"))
}
pub fn automation_runs(c: &Client, id: &str) -> ApiResult<Vec<AutomationRun>> {
    c.get(&format!("/api/v1/automations/{id}/runs"))
}

// ---- plugins -------------------------------------------------------------------------------

pub fn plugins(c: &Client, workspace_id: &str) -> ApiResult<Vec<InstalledPlugin>> {
    c.get(&format!("/api/v1/workspaces/{workspace_id}/plugins"))
}
pub fn install_plugin(c: &Client, workspace_id: &str, manifest: Value, wasm: &[u8]) -> ApiResult<InstalledPlugin> {
    use base64::Engine as _;
    let wasm = base64::engine::general_purpose::STANDARD.encode(wasm);
    c.post(&format!("/api/v1/workspaces/{workspace_id}/plugins"), json!({ "manifest": manifest, "wasm": wasm }))
}
pub fn update_plugin(c: &Client, id: &str, body: Value) -> ApiResult<InstalledPlugin> {
    c.patch(&format!("/api/v1/plugins/{id}"), body)
}
pub fn remove_plugin(c: &Client, id: &str) -> ApiResult<Value> {
    c.del(&format!("/api/v1/plugins/{id}"))
}
pub fn run_plugin(c: &Client, id: &str, dry_run: bool) -> ApiResult<PluginRunResult> {
    c.post(&format!("/api/v1/plugins/{id}/run"), json!({ "dryRun": dry_run }))
}
pub fn plugin_runs(c: &Client, id: &str) -> ApiResult<Vec<PluginRun>> {
    c.get(&format!("/api/v1/plugins/{id}/runs"))
}

// ---- files ---------------------------------------------------------------------------------

pub fn files(c: &Client, workspace_id: &str) -> ApiResult<Vec<FileRecord>> {
    c.get(&format!("/api/v1/files{}", q(&[("workspaceId", Some(workspace_id))])))
}
pub fn download_file(c: &Client, id: &str) -> ApiResult<SignedDownload> {
    c.get(&format!("/api/v1/files/{id}/download"))
}
pub fn remove_file(c: &Client, id: &str) -> ApiResult<Value> {
    c.del(&format!("/api/v1/files/{id}"))
}
/// sign → PUT to storage → finalize (TECHNICAL_SOURCE_OF_TRUTH.md §8). `progress` gets the
/// fraction of the PUT sent (`onProgress`).
pub fn upload_file(c: &Client, workspace_id: &str, name: &str, mime: &str, bytes: &[u8], progress: &(dyn Fn(f64) + Sync)) -> ApiResult<FileRecord> {
    let signed: SignedUpload = c.post("/api/v1/files/sign", json!({ "workspaceId": workspace_id, "filename": name, "mime": mime, "size": bytes.len() }))?;
    c.put_bytes(&signed.url, &signed.headers, bytes, progress)?;
    c.post("/api/v1/files/metadata", json!({ "workspaceId": workspace_id, "key": signed.key, "name": name }))
}

// ---- search --------------------------------------------------------------------------------

pub fn search(c: &Client, query: &str, workspace_id: Option<&str>) -> ApiResult<SearchResult> {
    c.get(&format!("/api/v1/search{}", q(&[("q", Some(query)), ("workspaceId", workspace_id), ("limit", Some("20"))])))
}
