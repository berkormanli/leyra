//! Plugin routes (port of routes/plugins.ts), plus `/__test/plugins/{idle,sandbox}` hooks.
//! Plugin management is restricted to workspace admins (plugins act on behalf of the workspace).

use axum::Router;
use axum::extract::State;
use axum::response::Response;
use axum::routing::{get, patch, post};
use leyra_shared::plugins::limits;
use leyra_shared::roles::Role;
use serde_json::{Value, json};

use super::{Params, param};
use crate::audit::{self, AuditEntry};
use crate::auth::Auth;
use crate::http::{ApiResult, Body, bad_request, created, ok};
use crate::permissions;
use crate::plugins::sandbox;
use crate::plugins::service::{self, PluginPatch, PluginRow, RunContext};
use crate::state::AppState;

pub fn router() -> Router<AppState> {
    let router = Router::new()
        .route("/api/v1/workspaces/{id}/plugins", get(list).post(install))
        .route("/api/v1/plugins/{pluginId}", patch(update).delete(remove))
        .route("/api/v1/plugins/{pluginId}/run", post(run))
        .route("/api/v1/plugins/{pluginId}/runs", get(runs));
    if !super::test_hooks::enabled() {
        return router;
    }
    router
        // `pluginsService.idle()`: waits until every dispatched plugin run has finished.
        .route(
            "/__test/plugins/idle",
            post(|State(state): State<AppState>| async move {
                state.plugins.pending.idle().await;
                axum::Json(json!({ "ok": true }))
            }),
        )
        // `runInSandbox(wasm, input, timeoutMs?)` with `{ wasm: base64, input, timeoutMs? }`.
        .route("/__test/plugins/sandbox", post(sandbox_hook))
}

async fn sandbox_hook(body: Body) -> ApiResult<Response> {
    let wasm = decode_wasm(body.raw("wasm"))?.ok_or_else(|| bad_request("wasm required"))?;
    let input = body.raw("input").cloned().unwrap_or(Value::Null);
    let timeout = body.raw("timeoutMs").and_then(Value::as_u64).unwrap_or(limits::TIMEOUT_MS);
    let outcome = tokio::task::spawn_blocking(move || sandbox::run_in_sandbox(&wasm, &input, timeout)).await.map_err(crate::http::ApiError::internal)?;
    Ok(ok(serde_json::to_value(outcome)?))
}

/// `fromBase64`: lenient (characters outside the alphabet are skipped).
pub fn from_base64(input: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let (mut buffer, mut bits) = (0u32, 0u32);
    for c in input.bytes() {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    out
}

/// `decodeWasm`: absent = `None`; must be a non-empty base64 string within the module size limit.
fn decode_wasm(value: Option<&Value>) -> ApiResult<Option<Vec<u8>>> {
    let Some(value) = value else { return Ok(None) };
    let Some(s) = value.as_str().filter(|s| !s.is_empty()) else { return Err(bad_request("wasm must be a base64 string")) };
    if s.encode_utf16().count() > (limits::MAX_MODULE_BYTES * 4).div_ceil(3) + 4 {
        return Err(bad_request(format!("module exceeds {} bytes", limits::MAX_MODULE_BYTES)));
    }
    Ok(Some(from_base64(s)))
}

async fn list(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    let id = param(&params, "id")?;
    state.db.call(|c| {
        permissions::require_workspace_role(c, &id, &auth.user_id, Role::Admin)?;
        Ok(ok(json!(service::list(c, &id)?.iter().map(PluginRow::json).collect::<Vec<_>>())))
    })
}

async fn install(State(state): State<AppState>, auth: Auth, params: Params, body: Body) -> ApiResult<Response> {
    let id = param(&params, "id")?;
    let plugin = state.db.call(|c| {
        permissions::require_workspace_role(c, &id, &auth.user_id, Role::Admin)?;
        let wasm = decode_wasm(body.raw("wasm"))?.ok_or_else(|| bad_request("wasm required"))?;
        service::install(c, &id, body.raw("manifest"), wasm, &auth.user_id)
    })?;
    audit::record(
        &state,
        AuditEntry::new("plugin.install", "plugin")
            .workspace(&id)
            .actor(&auth.user_id)
            .resource(&plugin.id)
            .metadata(json!({ "name": plugin.name, "version": plugin.version, "sha256": plugin.sha256 }))
            .ip(auth.ip.clone()),
    );
    Ok(created(plugin.json()))
}

/// `load`: the plugin (404) and an admin check on its workspace.
fn load(c: &crate::db::Connection, params: &Params, user_id: &str) -> ApiResult<PluginRow> {
    let plugin = service::get(c, &param(params, "pluginId")?)?;
    permissions::require_workspace_role(c, &plugin.workspace_id, user_id, Role::Admin)?;
    Ok(plugin)
}

async fn update(State(state): State<AppState>, auth: Auth, params: Params, body: Body) -> ApiResult<Response> {
    let (plugin, updated) = state.db.call(|c| {
        let plugin = load(c, &params, &auth.user_id)?;
        let patch = PluginPatch { enabled: body.raw("enabled").and_then(Value::as_bool), manifest: body.raw("manifest").cloned(), wasm: decode_wasm(body.raw("wasm"))? };
        let updated = service::update(c, &plugin, patch)?;
        Ok((plugin, updated))
    })?;
    let fields: Vec<&String> = body.0.keys().collect();
    audit::record(
        &state,
        AuditEntry::new("plugin.update", "plugin").workspace(&plugin.workspace_id).actor(&auth.user_id).resource(&plugin.id).metadata(json!({ "fields": fields })).ip(auth.ip.clone()),
    );
    Ok(ok(updated.json()))
}

async fn remove(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    let plugin = state.db.call(|c| {
        let plugin = load(c, &params, &auth.user_id)?;
        service::remove(c, &plugin.id)?;
        Ok(plugin)
    })?;
    audit::record(
        &state,
        AuditEntry::new("plugin.uninstall", "plugin").workspace(&plugin.workspace_id).actor(&auth.user_id).resource(&plugin.id).metadata(json!({ "name": plugin.name })).ip(auth.ip.clone()),
    );
    Ok(ok(json!({ "deleted": true })))
}

/// Manual trigger (event "manual", optional payload); `dryRun` reports actions without applying them.
async fn run(State(state): State<AppState>, auth: Auth, params: Params, body: Body) -> ApiResult<Response> {
    let plugin = state.db.call(|c| load(c, &params, &auth.user_id))?;
    if !plugin.enabled {
        return Err(bad_request("plugin is disabled"));
    }
    let ctx = RunContext { payload: body.raw("payload").cloned(), ..Default::default() };
    let result = service::execute(&state, &plugin, "manual", ctx, body.raw("dryRun") == Some(&Value::Bool(true))).await?;
    Ok(ok(serde_json::to_value(result)?))
}

async fn runs(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    state.db.call(|c| {
        let plugin = load(c, &params, &auth.user_id)?;
        Ok(ok(json!(service::runs(c, &plugin.id)?)))
    })
}
