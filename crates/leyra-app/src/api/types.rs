//! Payload types (port of apps/frontend/src/lib/api/types.ts and the interfaces in api/index.ts).
//! Same JSON keys as the TS client (camelCase). Fields the app does not read are still kept so the
//! editor/database phase can use them.

use leyra_shared::automations::{AutomationAction, AutomationTrigger};
use leyra_shared::database::{DbProperty, ViewConfig};
use leyra_shared::roles::Role;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

/// `position` is a string in the TS types but sorts as a number; accept either.
fn lenient_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::String(s) => s,
        Value::Null => String::new(),
        other => other.to_string(),
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct User {
    pub id: String,
    pub email: String,
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenResponse {
    pub token: String,
    /// Also set as an httpOnly cookie for browsers; the desktop app keeps it on disk instead.
    #[serde(default)]
    pub refresh: Option<String>,
    pub expires_in: i64,
    pub user: User,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Workspace {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub slug: String,
    pub role: Role,
    #[serde(default)]
    pub member_count: Option<i64>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub default_page_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageSummary {
    pub id: String,
    pub workspace_id: String,
    #[serde(default)]
    pub parent_id: Option<String>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default, deserialize_with = "lenient_string")]
    pub position: String,
    #[serde(default)]
    pub version: i64,
    #[serde(default)]
    pub archived_at: Option<String>,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub created_by: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Page {
    #[serde(flatten)]
    pub summary: PageSummary,
    pub role: Role,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Database {
    pub id: String,
    pub workspace_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub version: i64,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub created_at: String,
}

/// `GET /databases/:id`: the database plus role, properties and views.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseDetail {
    #[serde(flatten)]
    pub database: Database,
    pub role: Role,
    #[serde(default)]
    pub properties: Vec<DbProperty>,
    #[serde(default)]
    pub views: Vec<DbView>,
    #[serde(default)]
    pub preferred_view_id: Option<String>,
}

fn lenient_view_config<'de, D: Deserializer<'de>>(d: D) -> Result<ViewConfig, D::Error> {
    Ok(ViewConfig::from_value(&Value::deserialize(d)?))
}

/// A saved view (`DbView` in api/types.ts). `kind` is "table" | "board" | "gallery".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DbView {
    pub id: String,
    #[serde(default)]
    pub db_id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, deserialize_with = "lenient_view_config")]
    pub config: ViewConfig,
    #[serde(default, deserialize_with = "lenient_string")]
    pub position: String,
}

/// `GET /databases/:id/views`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DbViews {
    pub views: Vec<DbView>,
    #[serde(default)]
    pub preferred_view_id: Option<String>,
}

fn lenient_trigger<'de, D: Deserializer<'de>>(d: D) -> Result<AutomationTrigger, D::Error> {
    Ok(AutomationTrigger::from_value(&Value::deserialize(d)?))
}

fn lenient_actions<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<AutomationAction>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Array(items) => items.iter().filter_map(AutomationAction::from_value).collect(),
        _ => vec![],
    })
}

/// `Automation` in api/index.ts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Automation {
    pub id: String,
    #[serde(default)]
    pub db_id: String,
    pub name: String,
    pub enabled: bool,
    #[serde(deserialize_with = "lenient_trigger")]
    pub trigger: AutomationTrigger,
    #[serde(default, deserialize_with = "lenient_actions")]
    pub actions: Vec<AutomationAction>,
    #[serde(default)]
    pub updated_at: String,
}

/// `AutomationRun` in api/index.ts. `status` is "success" | "error" | "skipped".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationRun {
    pub id: String,
    #[serde(default)]
    pub entry_id: Option<String>,
    pub status: String,
    #[serde(default)]
    pub error: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tree {
    pub role: Role,
    #[serde(default)]
    pub pages: Vec<PageSummary>,
    #[serde(default)]
    pub databases: Vec<Database>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Member {
    #[serde(default)]
    pub id: String,
    pub user_id: String,
    pub email: String,
    #[serde(default)]
    pub name: Option<String>,
    pub role: Role,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileRecord {
    pub id: String,
    pub workspace_id: String,
    pub name: String,
    #[serde(default)]
    pub mime: String,
    #[serde(default)]
    pub size: i64,
    #[serde(default)]
    pub storage_key: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditEvent {
    pub id: String,
    pub action: String,
    #[serde(default)]
    pub resource_type: String,
    #[serde(default)]
    pub resource_id: Option<String>,
    #[serde(default)]
    pub metadata: Value,
    #[serde(default)]
    pub actor_id: Option<String>,
    #[serde(default)]
    pub actor_email: Option<String>,
    #[serde(default)]
    pub actor_name: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Template {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub builtin: bool,
    #[serde(default)]
    pub block_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageVersion {
    pub id: String,
    #[serde(default, deserialize_with = "lenient_string")]
    pub revision: String,
    pub created_at: String,
    #[serde(default)]
    pub created_by: Option<String>,
    /// Only on `GET /pages/:id/versions/:vid`.
    #[serde(default)]
    pub plaintext: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub id: String,
    /// "page" | "entry"
    pub kind: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub snippet: Option<String>,
    #[serde(default)]
    pub workspace_id: String,
    #[serde(default)]
    pub db_id: Option<String>,
    #[serde(default)]
    pub db_name: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResult {
    #[serde(default)]
    pub hits: Vec<SearchHit>,
    #[serde(default)]
    pub total: i64,
    #[serde(default)]
    pub query: String,
    #[serde(default)]
    pub error: Option<String>,
}

/// A page grant (`GET /pages/:id/permissions`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Grant {
    pub user_id: String,
    pub role: String,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledPlugin {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub manifest: Value,
    pub enabled: bool,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub size: i64,
    #[serde(default)]
    pub created_at: String,
}

impl InstalledPlugin {
    fn list(&self, key: &str) -> Vec<String> {
        self.manifest[key].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default()
    }
    pub fn events(&self) -> Vec<String> {
        self.list("events")
    }
    pub fn permissions(&self) -> Vec<String> {
        self.list("permissions")
    }
    pub fn description(&self) -> Option<String> {
        self.manifest["description"].as_str().filter(|s| !s.is_empty()).map(str::to_string)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginAction {
    #[serde(default)]
    pub action: Value,
    #[serde(default)]
    pub raw: String,
    #[serde(default)]
    pub outcome: String,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginRunResult {
    pub status: String,
    #[serde(default)]
    pub duration_ms: i64,
    #[serde(default)]
    pub logs: Vec<String>,
    #[serde(default)]
    pub actions: Vec<PluginAction>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginRun {
    pub id: String,
    #[serde(default)]
    pub event: String,
    pub created_at: String,
    #[serde(flatten)]
    pub result: PluginRunResult,
}

/// `POST /files/sign`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignedUpload {
    pub url: String,
    pub key: String,
    #[serde(default)]
    pub headers: serde_json::Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignedDownload {
    pub url: String,
    #[serde(default)]
    pub expires_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MagicResponse {
    pub status: String,
    #[serde(default, rename = "devLink")]
    pub dev_link: Option<String>,
}
