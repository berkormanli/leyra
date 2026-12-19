//! Plugin install/run/permissions (port of modules/plugins/service.ts).
//!
//! Phase 8 plugin runtime. Plugins run in the WebAssembly sandbox ([`super::sandbox`]) on entry
//! events or manually; emitted actions are executed by the host only when the manifest grants the
//! matching permission and the target lies inside the plugin's workspace/database scope. Plugin
//! writes are tagged `origin: "plugin"` and never trigger plugins or automations again.

use std::collections::HashMap;
use std::time::Instant;

use leyra_shared::database::js;
use leyra_shared::plugins::{PluginAction, PluginManifest, inspect_plugin_module, limits, parse_plugin_action, validate_manifest};
use crate::db::{Connection, params};
use serde::Serialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::sandbox::{self, SandboxOutcome};
use crate::db::{self, json_col, optional, to_json_text};
use crate::events::DomainEvent;
use crate::http::{ApiResult, bad_request, conflict, not_found};
use crate::state::AppState;
use crate::workspaces::databases::{self, EntryPatch, is_unique_violation};
use crate::workspaces::pages::{self, CreatePage};

pub const PLUGIN_ORIGIN: &str = "plugin";

#[derive(Debug, Clone)]
pub struct PluginRow {
    pub id: String,
    pub workspace_id: String,
    pub name: String,
    pub version: String,
    pub manifest: Value,
    pub wasm: Vec<u8>,
    pub sha256: String,
    pub enabled: bool,
    pub created_by: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

const COLUMNS: &str = "id, workspace_id, name, version, manifest, wasm, sha256, enabled, created_by, created_at, updated_at";

impl PluginRow {
    fn from_row(r: &crate::db::Row) -> rusqlite::Result<PluginRow> {
        Ok(PluginRow {
            id: r.get("id")?,
            workspace_id: r.get("workspace_id")?,
            name: r.get("name")?,
            version: r.get("version")?,
            manifest: json_col(r.get("manifest")?),
            wasm: r.get("wasm")?,
            sha256: r.get("sha256")?,
            enabled: r.get::<_, i64>("enabled")? != 0,
            created_by: r.get("created_by")?,
            created_at: r.get("created_at")?,
            updated_at: r.get("updated_at")?,
        })
    }

    /// `publicPlugin`: the row without the module bytes, plus their `size`.
    pub fn json(&self) -> Value {
        json!({
            "id": self.id,
            "workspaceId": self.workspace_id,
            "name": self.name,
            "version": self.version,
            "manifest": self.manifest,
            "sha256": self.sha256,
            "enabled": self.enabled,
            "createdBy": self.created_by,
            "createdAt": self.created_at,
            "updatedAt": self.updated_at,
            "size": self.wasm.len(),
        })
    }

    pub fn manifest(&self) -> PluginManifest {
        PluginManifest::from_value(&self.manifest)
    }
}

pub fn list(conn: &Connection, workspace_id: &str) -> ApiResult<Vec<PluginRow>> {
    let mut stmt = conn.prepare(&format!("SELECT {COLUMNS} FROM plugins WHERE workspace_id = ?1 ORDER BY created_at, rowid"))?;
    let rows = stmt.query_map([workspace_id], PluginRow::from_row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn get(conn: &Connection, id: &str) -> ApiResult<PluginRow> {
    optional(conn.query_row(&format!("SELECT {COLUMNS} FROM plugins WHERE id = ?1"), [id], PluginRow::from_row))?.ok_or_else(|| not_found("plugin"))
}

fn check_scope(conn: &Connection, workspace_id: &str, manifest: &PluginManifest) -> ApiResult<()> {
    for db_id in manifest.databases.iter().flatten() {
        let found: Option<String> = optional(conn.query_row("SELECT id FROM databases WHERE id = ?1 AND workspace_id = ?2", params![db_id, workspace_id], |r| r.get(0)))?;
        if found.is_none() {
            return Err(bad_request(format!("database {db_id} is not in this workspace")));
        }
    }
    Ok(())
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn checked_manifest(input: Option<&Value>) -> ApiResult<PluginManifest> {
    validate_manifest(input).map_err(|errors| bad_request("invalid manifest").with_details(json!(errors)))
}

pub fn install(conn: &Connection, workspace_id: &str, manifest: Option<&Value>, wasm: Vec<u8>, user_id: &str) -> ApiResult<PluginRow> {
    let manifest = checked_manifest(manifest)?;
    let inspection = inspect_plugin_module(&wasm);
    if !inspection.ok || !sandbox::validate(&wasm) {
        let errors = if inspection.errors.is_empty() { vec!["module failed WebAssembly validation".to_string()] } else { inspection.errors };
        return Err(bad_request("invalid plugin module").with_details(json!(errors)));
    }
    check_scope(conn, workspace_id, &manifest)?;
    let sha = sha256_hex(&wasm);
    let now = db::now();
    let result = conn.query_row(
        &format!(
            "INSERT INTO plugins (id, workspace_id, name, version, manifest, wasm, sha256, enabled, created_by, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, TRUE, ?8, ?9, ?9) RETURNING {COLUMNS}"
        ),
        params![db::new_id(), workspace_id, manifest.name, manifest.version, to_json_text(&serde_json::to_value(&manifest)?), wasm, sha, user_id, now],
        PluginRow::from_row,
    );
    match result {
        Ok(row) => Ok(row),
        Err(e) if is_unique_violation(&e) => Err(conflict("a plugin with this name is already installed")),
        Err(e) => Err(e.into()),
    }
}

#[derive(Debug, Default, Clone)]
pub struct PluginPatch {
    pub enabled: Option<bool>,
    pub manifest: Option<Value>,
    pub wasm: Option<Vec<u8>>,
}

pub fn update(conn: &Connection, row: &PluginRow, patch: PluginPatch) -> ApiResult<PluginRow> {
    let mut manifest_text = None;
    let mut version = None;
    if let Some(input) = &patch.manifest {
        let manifest = checked_manifest(Some(input))?;
        if manifest.name != row.name {
            return Err(bad_request("plugin name cannot change"));
        }
        check_scope(conn, &row.workspace_id, &manifest)?;
        version = Some(manifest.version.clone());
        manifest_text = Some(to_json_text(&serde_json::to_value(&manifest)?));
    }
    let mut sha = None;
    if let Some(wasm) = &patch.wasm {
        let inspection = inspect_plugin_module(wasm);
        if !inspection.ok || !sandbox::validate(wasm) {
            return Err(bad_request("invalid plugin module").with_details(json!(inspection.errors)));
        }
        sha = Some(sha256_hex(wasm));
    }
    Ok(conn.query_row(
        &format!(
            "UPDATE plugins SET updated_at = ?1, enabled = COALESCE(?2, enabled), manifest = COALESCE(?3, manifest), version = COALESCE(?4, version),
               wasm = COALESCE(?5, wasm), sha256 = COALESCE(?6, sha256) WHERE id = ?7 RETURNING {COLUMNS}"
        ),
        params![db::now(), patch.enabled, manifest_text, version, patch.wasm, sha, row.id],
        PluginRow::from_row,
    )?)
}

pub fn remove(conn: &Connection, id: &str) -> ApiResult<Option<PluginRow>> {
    optional(conn.query_row(&format!("DELETE FROM plugins WHERE id = ?1 RETURNING {COLUMNS}"), [id], PluginRow::from_row))
}

/// The last 50 runs, newest first.
pub fn runs(conn: &Connection, plugin_id: &str) -> ApiResult<Vec<Value>> {
    let mut stmt = conn.prepare(
        "SELECT id, plugin_id, event, status, duration_ms, logs, actions, error, created_at FROM plugin_runs WHERE plugin_id = ?1 ORDER BY created_at DESC, rowid DESC LIMIT 50",
    )?;
    let rows = stmt.query_map([plugin_id], |r| {
        Ok(json!({
            "id": r.get::<_, String>(0)?,
            "pluginId": r.get::<_, String>(1)?,
            "event": r.get::<_, String>(2)?,
            "status": r.get::<_, String>(3)?,
            "durationMs": r.get::<_, i64>(4)?,
            "logs": json_col(r.get(5)?),
            "actions": json_col(r.get(6)?),
            "error": r.get::<_, Option<String>>(7)?,
            "createdAt": r.get::<_, String>(8)?,
        }))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

// ---------------------------------------------------------------------------------------------
// Runs
// ---------------------------------------------------------------------------------------------

/// What a run is about: an entry event (`db_id` + `entry_id`) or a manual `payload`.
#[derive(Debug, Default, Clone)]
pub struct RunContext {
    pub db_id: Option<String>,
    pub entry_id: Option<String>,
    pub changed: Option<Vec<String>>,
    /// `None` = undefined (not passed to the plugin).
    pub payload: Option<Value>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionOutcome {
    pub action: Option<PluginAction>,
    pub raw: String,
    /// "applied" | "denied" | "invalid" | "failed" | "dry-run"
    pub outcome: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunResult {
    /// "success" | "error" | "timeout"
    pub status: &'static str,
    pub duration_ms: u64,
    pub logs: Vec<String>,
    pub actions: Vec<ActionOutcome>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// `buildInput`: entry contents are only included with `entries:read`.
fn build_input(conn: &Connection, plugin: &PluginRow, manifest: &PluginManifest, kind: &str, ctx: &RunContext) -> ApiResult<Value> {
    let mut input = Map::new();
    input.insert("event".into(), json!(kind));
    input.insert("workspaceId".into(), json!(plugin.workspace_id));
    input.insert("plugin".into(), json!({ "name": manifest.name, "version": manifest.version }));
    input.insert("config".into(), Value::Object(manifest.config.clone().unwrap_or_default()));
    if let Some(payload) = &ctx.payload {
        input.insert("payload".into(), payload.clone());
    }
    if let (Some(db_id), Some(entry_id)) = (ctx.db_id.as_deref().filter(|s| !s.is_empty()), ctx.entry_id.as_deref().filter(|s| !s.is_empty())) {
        input.insert("dbId".into(), json!(db_id));
        input.insert("entryId".into(), json!(entry_id));
        input.insert("changed".into(), json!(ctx.changed.clone().unwrap_or_default()));
        if manifest.has_permission("entries:read") {
            if let Ok(entry) = databases::get_entry(conn, db_id, entry_id) {
                input.insert("entry".into(), json!({ "id": entry.id, "title": entry.title, "values": entry.values }));
            }
            let properties: Vec<Value> = databases::list_properties(conn, db_id)?
                .into_iter()
                .map(|p| {
                    let mut out = json!({ "id": p.id, "name": p.name, "type": p.kind });
                    if let Some(options) = &p.config.options {
                        out["options"] = json!(options);
                    }
                    out
                })
                .collect();
            input.insert("properties".into(), json!(properties));
        }
    }
    Ok(Value::Object(input))
}

/// Replaces `{{entry.id}}`, `{{entry.title}}`, `{{event}}` placeholders in string fields of an action.
fn interpolate_action(action: PluginAction, vars: &HashMap<&str, String>) -> PluginAction {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"\{\{\s*([A-Za-z0-9_.]+)\s*\}\}").unwrap());
    action.map_strings(&|s: &str| RE.replace_all(s, |caps: &regex::Captures| vars.get(&caps[1]).cloned().unwrap_or_default()).into_owned())
}

/// Runs a plugin once (`execute`) and records the run. `dry_run` reports actions without applying them.
pub async fn execute(state: &AppState, plugin: &PluginRow, kind: &str, ctx: RunContext, dry_run: bool) -> ApiResult<RunResult> {
    let manifest = plugin.manifest();
    let started = Instant::now();
    let input = state.db.call(|c| build_input(c, plugin, &manifest, kind, &ctx))?;
    let wasm = plugin.wasm.clone();
    let outcome = tokio::task::spawn_blocking(move || sandbox::run_in_sandbox(&wasm, &input, limits::TIMEOUT_MS))
        .await
        .unwrap_or_else(|e| SandboxOutcome { status: "error", ok: false, result: None, emitted: vec![], logs: vec![], rejected: 0, error: Some(format!("worker error: {e}")) });
    let mut vars: HashMap<&str, String> = HashMap::from([("event", kind.to_string()), ("entry.id", ctx.entry_id.clone().unwrap_or_default())]);
    if let (Some(db_id), Some(entry_id)) = (ctx.db_id.as_deref().filter(|s| !s.is_empty()), ctx.entry_id.as_deref().filter(|s| !s.is_empty())) {
        let entry = state.db.call(|c| Ok(databases::get_entry(c, db_id, entry_id).ok()))?;
        if let Some(entry) = entry.filter(|_| manifest.has_permission("entries:read")) {
            vars.insert("entry.title", entry.title);
        }
    }
    let mut result = RunResult { status: outcome.status, duration_ms: 0, logs: outcome.logs, actions: vec![], error: outcome.error };
    if outcome.status == "success" {
        for raw in outcome.emitted {
            let Some(parsed) = parse_plugin_action(&raw) else {
                result.actions.push(ActionOutcome { action: None, raw, outcome: "invalid", error: None });
                continue;
            };
            let action = interpolate_action(parsed, &vars);
            if !manifest.has_permission(action.permission()) {
                let error = Some(format!("requires {}", action.permission()));
                result.actions.push(ActionOutcome { action: Some(action), raw, outcome: "denied", error });
                continue;
            }
            if dry_run {
                result.actions.push(ActionOutcome { action: Some(action), raw, outcome: "dry-run", error: None });
                continue;
            }
            match apply(state, plugin, &manifest, &action, &ctx).await {
                Ok(()) => result.actions.push(ActionOutcome { action: Some(action), raw, outcome: "applied", error: None }),
                Err(e) => result.actions.push(ActionOutcome { action: Some(action), raw, outcome: "failed", error: Some(e) }),
            }
        }
        if outcome.rejected > 0 {
            result.logs.push(format!("[host] {} action(s) rejected by limits", outcome.rejected));
        }
    }
    result.duration_ms = started.elapsed().as_millis() as u64;
    let event = if dry_run { format!("{kind} (dry run)") } else { kind.to_string() };
    state.db.call(|c| {
        c.execute(
            "INSERT INTO plugin_runs (id, plugin_id, event, status, duration_ms, logs, actions, error, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                db::new_id(),
                plugin.id,
                event,
                result.status,
                result.duration_ms as i64,
                to_json_text(&json!(result.logs)),
                to_json_text(&serde_json::to_value(&result.actions)?),
                result.error,
                db::now()
            ],
        )?;
        Ok(())
    })?;
    Ok(result)
}

async fn apply(state: &AppState, plugin: &PluginRow, manifest: &PluginManifest, action: &PluginAction, ctx: &RunContext) -> Result<(), String> {
    let db_err = |e: crate::http::ApiError| e.message;
    match action {
        PluginAction::SetProperty { property_id, entry_id, value } => {
            let entry_id = entry_id.clone().filter(|e| !e.is_empty()).or_else(|| ctx.entry_id.clone().filter(|e| !e.is_empty())).ok_or("no target entry")?;
            let target_db_id = match ctx.db_id.as_deref().filter(|d| !d.is_empty() && ctx.entry_id.as_deref() == Some(entry_id.as_str())) {
                Some(db_id) => db_id.to_string(),
                None => state.db.call(|c| databases::db_of_entry(c, &entry_id)).map_err(db_err)?.ok_or("entry not found")?,
            };
            let workspace_id: Option<String> =
                state.db.call(|c| optional(c.query_row("SELECT workspace_id FROM databases WHERE id = ?1", [&target_db_id], |r| r.get(0)))).map_err(db_err)?;
            if workspace_id.as_deref() != Some(plugin.workspace_id.as_str()) {
                return Err("entry is outside the plugin's workspace".into());
            }
            if manifest.databases.as_ref().is_some_and(|d| !d.is_empty() && !d.contains(&target_db_id)) {
                return Err("entry is outside the plugin's databases".into());
            }
            let patch = EntryPatch { values: Some(Map::from_iter([(property_id.clone(), value.clone().unwrap_or(Value::Null))])), ..Default::default() };
            databases::update_entry(state, &target_db_id, &entry_id, patch, Some(PLUGIN_ORIGIN)).map_err(db_err)?;
        }
        PluginAction::CreatePage { title, parent_id, markdown } => {
            if let Some(parent_id) = parent_id.as_deref().filter(|p| !p.is_empty()) {
                let parent = state.db.call(|c| crate::permissions::get_page(c, parent_id)).map_err(db_err)?;
                if parent.is_none_or(|p| p.workspace_id != plugin.workspace_id) {
                    return Err("parent page is outside the plugin's workspace".into());
                }
            }
            let title = js::slice_utf16(title, 200);
            pages::create(
                state,
                CreatePage {
                    workspace_id: plugin.workspace_id.clone(),
                    parent_id: parent_id.clone().filter(|p| !p.is_empty()),
                    title: Some(if title.is_empty() { "Untitled".into() } else { title }),
                    // `userId: createdBy ?? undefined`: pages::create stores an empty user_id as no creator.
                    user_id: plugin.created_by.clone().unwrap_or_default(),
                    // `markdownToBlocks(markdown.slice(0, 50_000))`: the pages area converts `markdown`.
                    markdown: markdown.as_deref().filter(|m| !m.is_empty()).map(|m| js::slice_utf16(m, 50_000)),
                    ..Default::default()
                },
            )
            .map_err(db_err)?;
        }
        PluginAction::SendEmail { user_id, subject, body } => {
            let email: Option<String> = state
                .db
                .call(|c| {
                    optional(c.query_row(
                        "SELECT u.email FROM memberships m JOIN users u ON u.id = m.user_id WHERE m.workspace_id = ?1 AND m.user_id = ?2",
                        params![plugin.workspace_id, user_id],
                        |r| r.get(0),
                    ))
                })
                .map_err(db_err)?;
            let Some(email) = email else { return Err("recipient is not a workspace member".into()) };
            let mail = crate::mail::Mail {
                to: email,
                subject: format!("[{}] {}", manifest.name, js::slice_utf16(subject, 200)),
                text: js::slice_utf16(body.as_deref().unwrap_or_default(), 10_000),
                html: None,
            };
            crate::mail::send_mail(state, mail).await;
        }
    }
    Ok(())
}

/// Domain hook: entry events fan out to enabled plugins that subscribed to them.
pub fn register_hooks(state: &AppState) {
    state.events.on(|state, event| {
        let DomainEvent::EntryChanged { entry_id, db_id, created, changed, origin } = event else { return };
        if matches!(origin.as_deref(), Some(PLUGIN_ORIGIN) | Some(crate::automations::AUTOMATION_ORIGIN)) {
            return;
        }
        let state = state.clone();
        let ctx = RunContext { db_id: Some(db_id.clone()), entry_id: Some(entry_id.clone()), changed: Some(changed.clone().unwrap_or_default()), payload: None };
        let kind = if *created { "entry.created" } else { "entry.updated" };
        let guard = state.plugins.pending.start();
        tokio::spawn(async move {
            let _guard = guard;
            if let Err(err) = dispatch_entry_event(&state, kind, ctx).await {
                crate::logger::error("plugin dispatch failed", json!({ "error": err.to_string() }));
            }
        });
    });
}

async fn dispatch_entry_event(state: &AppState, kind: &str, ctx: RunContext) -> ApiResult<()> {
    let db_id = ctx.db_id.clone().unwrap_or_default();
    let installed = state.db.call(|c| {
        let workspace_id: Option<String> = optional(c.query_row("SELECT workspace_id FROM databases WHERE id = ?1", [&db_id], |r| r.get(0)))?;
        match workspace_id {
            None => Ok(vec![]),
            Some(ws) => Ok(list(c, &ws)?.into_iter().filter(|p| p.enabled).collect::<Vec<_>>()),
        }
    })?;
    for plugin in installed {
        let manifest = plugin.manifest();
        if !manifest.has_event(kind) {
            continue;
        }
        if manifest.databases.as_ref().is_some_and(|d| !d.is_empty() && !d.contains(&db_id)) {
            continue;
        }
        execute(state, &plugin, kind, ctx.clone(), false).await?;
    }
    Ok(())
}
