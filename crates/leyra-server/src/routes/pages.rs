//! `/api/v1/pages/*` (port of routes/pages.ts), plus test hooks under `/__test/pages` and
//! `/__test/sync`.

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use leyra_shared::markdown::{blocks_to_markdown, markdown_to_blocks};
use leyra_shared::protocol::{from_base64, to_base64};
use leyra_shared::roles::{Role, has_role};
use serde_json::{Value, json};

use super::{Params, QueryMap, param};
use crate::audit::{self, AuditEntry};
use crate::auth::Auth;
use crate::docs::store::{self, ApplyMode, Kind};
use crate::http::{ApiResult, Body, bad_request, created, forbidden, ok, require_uuid};
use crate::permissions;
use crate::state::AppState;
use crate::workspaces::pages::{self, CreatePage, UpdatePage, js_slice, normalize_blocks};
use crate::workspaces::memberships;

pub fn router() -> Router<AppState> {
    let router = Router::new()
        .route("/api/v1/pages", get(list).post(create))
        .route("/api/v1/pages/{id}", get(read).patch(update).delete(remove))
        .route("/api/v1/pages/{id}/restore", post(restore))
        .route("/api/v1/pages/{id}/blocks", get(blocks).post(write_blocks))
        .route("/api/v1/pages/{id}/export", get(export))
        .route("/api/v1/pages/{id}/versions", get(versions).post(create_version))
        .route("/api/v1/pages/{id}/versions/{versionId}", get(version))
        .route("/api/v1/pages/{id}/versions/{versionId}/restore", post(restore_version))
        .route("/api/v1/pages/{id}/permissions", get(grants).post(grant))
        .route("/api/v1/pages/{id}/permissions/{userId}", delete(revoke));
    if crate::routes::test_hooks::enabled() { router.merge(test_hooks()) } else { router }
}

/// `optionalIcon`: `null` clears, strings are cut to 16 UTF-16 units, anything else is ignored.
fn optional_icon(body: &Body) -> Option<Option<String>> {
    match body.raw("icon") {
        Some(Value::Null) => Some(None),
        Some(Value::String(s)) => Some(Some(js_slice(s, 16))),
        _ => None,
    }
}

async fn list(State(state): State<AppState>, auth: Auth, query: QueryMap) -> ApiResult<Response> {
    let workspace_id = require_uuid(query.get("workspaceId").map(|s| Value::String(s.clone())).as_ref(), "workspaceId")?;
    let archived = query.get("archived").is_some_and(|v| v == "true");
    state.db.call(|c| {
        permissions::require_workspace_role(c, &workspace_id, &auth.user_id, Role::Viewer)?;
        Ok(ok(json!(pages::list(c, &workspace_id, archived)?)))
    })
}

async fn create(State(state): State<AppState>, auth: Auth, body: Body) -> ApiResult<Response> {
    let workspace_id = require_uuid(body.raw("workspaceId"), "workspaceId")?;
    state.db.call(|c| permissions::require_workspace_role(c, &workspace_id, &auth.user_id, Role::Editor))?;
    let template_id = body.optional_string("templateId", 100)?.filter(|t| !t.is_empty());
    let template = match &template_id {
        Some(id) => Some(state.db.call(|c| crate::templates::resolve(c, &workspace_id, id))?),
        None => None,
    };
    let blocks = if body.has("blocks") {
        Some(normalize_blocks(body.raw("blocks"))?)
    } else if let Some(Value::String(md)) = body.raw("markdown") {
        Some(markdown_to_blocks(md))
    } else {
        template.as_ref().map(|t| t.blocks.clone())
    };
    let title = body.optional_string("title", 200)?.or_else(|| template.as_ref().map(|t| t.title.clone()));
    let icon = optional_icon(&body).flatten().or_else(|| template.as_ref().and_then(|t| t.icon.clone()));
    let parent_id = body.optional_uuid("parentId")?;
    let page = pages::create(
        &state,
        CreatePage {
            workspace_id: workspace_id.clone(),
            title,
            icon,
            parent_id,
            user_id: auth.user_id.clone(),
            blocks: blocks.map(|list| list.iter().map(|b| b.to_json()).collect()),
            ..Default::default()
        },
    )?;
    let mut metadata = json!({ "title": page["title"] });
    if let Some(t) = &template_id {
        metadata["templateId"] = json!(t);
    }
    audit::record(
        &state,
        AuditEntry::new("page.create", "page").workspace(&workspace_id).actor(&auth.user_id).resource(page["id"].as_str().unwrap_or_default()).metadata(metadata).ip(auth.ip.clone()),
    );
    Ok(created(page))
}

fn require_page(state: &AppState, params: &Params, auth: &Auth, min: Role) -> ApiResult<(permissions::PageRow, Role)> {
    let id = param(params, "id")?;
    state.db.call(|c| permissions::require_page(c, &id, &auth.user_id, min))
}

async fn read(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    let (page, role) = require_page(&state, &params, &auth, Role::Viewer)?;
    let mut meta = page.json();
    meta["role"] = json!(role);
    Ok(ok(meta))
}

async fn update(State(state): State<AppState>, auth: Auth, params: Params, body: Body) -> ApiResult<Response> {
    let (page, _) = require_page(&state, &params, &auth, Role::Editor)?;
    let patch = UpdatePage {
        title: body.optional_string("title", 200)?,
        icon: optional_icon(&body),
        parent_id: if matches!(body.raw("parentId"), Some(Value::Null)) { Some(None) } else { body.optional_uuid("parentId")?.map(Some) },
        position: body.optional_string("position", 40)?,
        version: body.raw("version").and_then(Value::as_f64),
    };
    let updated = pages::update(&state, &page, patch)?;
    let fields: Vec<&String> = body.0.keys().collect();
    audit::record(
        &state,
        AuditEntry::new("page.update", "page").workspace(&page.workspace_id).actor(&auth.user_id).resource(&page.id).metadata(json!({ "fields": fields })).ip(auth.ip.clone()),
    );
    Ok(ok(updated))
}

/// Soft delete (trash). `?permanent=true` deletes the page and its subpages for good (admins or the
/// creator).
async fn remove(State(state): State<AppState>, auth: Auth, params: Params, query: QueryMap) -> ApiResult<Response> {
    let (page, role) = require_page(&state, &params, &auth, Role::Editor)?;
    let metadata = json!({ "title": page.title });
    if query.get("permanent").is_some_and(|v| v == "true") {
        if !has_role(Some(role), Role::Admin) && page.created_by.as_deref() != Some(auth.user_id.as_str()) {
            return Err(forbidden("only admins or the page creator can delete permanently"));
        }
        let result = pages::destroy(&state, &page)?;
        audit::record(&state, AuditEntry::new("page.delete", "page").workspace(&page.workspace_id).actor(&auth.user_id).resource(&page.id).metadata(metadata).ip(auth.ip.clone()));
        return Ok(ok(result));
    }
    let result = pages::archive(&state, &page)?;
    audit::record(&state, AuditEntry::new("page.archive", "page").workspace(&page.workspace_id).actor(&auth.user_id).resource(&page.id).metadata(metadata).ip(auth.ip.clone()));
    Ok(ok(result))
}

async fn restore(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    let (page, _) = require_page(&state, &params, &auth, Role::Editor)?;
    let result = pages::restore(&state, &page)?;
    audit::record(&state, AuditEntry::new("page.restore", "page").workspace(&page.workspace_id).actor(&auth.user_id).resource(&page.id).ip(auth.ip.clone()));
    Ok(ok(result))
}

// ---- blocks (REST view of the Yjs document) ----

async fn blocks(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    let (page, _) = require_page(&state, &params, &auth, Role::Viewer)?;
    let list = state.db.call(|c| store::read_page_blocks(c, &page.id))?;
    Ok(ok(json!(list)))
}

async fn write_blocks(State(state): State<AppState>, auth: Auth, params: Params, body: Body) -> ApiResult<Response> {
    let (page, _) = require_page(&state, &params, &auth, Role::Editor)?;
    let mode = if body.raw("mode").and_then(Value::as_str) == Some("replace") { ApplyMode::Replace } else { ApplyMode::Append };
    let list = match body.raw("markdown") {
        Some(Value::String(md)) => markdown_to_blocks(md),
        _ => normalize_blocks(body.raw("blocks"))?,
    };
    let result = store::apply_page_blocks(&state, &page.id, &list, mode, &auth.user_id)?;
    audit::record(
        &state,
        AuditEntry::new(&format!("page.blocks_{}", mode.as_str()), "page")
            .workspace(&page.workspace_id)
            .actor(&auth.user_id)
            .resource(&page.id)
            .metadata(json!({ "count": list.len() }))
            .ip(auth.ip.clone()),
    );
    Ok(ok(json!(result.blocks)))
}

/// `title.replace(/[^\w.-]+/g, "_").slice(0, 60) || "page"` (JS `\w` is ASCII).
fn export_filename(title: &str) -> String {
    let mut out = String::new();
    let mut in_run = false;
    for c in title.chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-' {
            out.push(c);
            in_run = false;
        } else if !in_run {
            out.push('_');
            in_run = true;
        }
    }
    let out = js_slice(&out, 60);
    if out.is_empty() { "page".into() } else { out }
}

async fn export(State(state): State<AppState>, auth: Auth, params: Params, query: QueryMap) -> ApiResult<Response> {
    let (page, _) = require_page(&state, &params, &auth, Role::Viewer)?;
    let list = state.db.call(|c| store::read_page_blocks(c, &page.id))?;
    if query.get("format").is_some_and(|f| f == "json") {
        return Ok(ok(json!({ "title": page.title, "blocks": list })));
    }
    let markdown = format!("# {}\n\n{}\n", page.title, blocks_to_markdown(&list));
    let disposition = format!("attachment; filename=\"{}.md\"", export_filename(&page.title));
    let mut response = (StatusCode::OK, markdown).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/markdown; charset=utf-8"));
    if let Ok(v) = HeaderValue::from_str(&disposition) {
        headers.insert(header::CONTENT_DISPOSITION, v);
    }
    Ok(response)
}

// ---- versions ----

async fn versions(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    let (page, _) = require_page(&state, &params, &auth, Role::Viewer)?;
    Ok(ok(json!(state.db.call(|c| pages::list_versions(c, &page.id))?)))
}

async fn create_version(State(state): State<AppState>, auth: Auth, params: Params, body: Body) -> ApiResult<Response> {
    let (page, _) = require_page(&state, &params, &auth, Role::Editor)?;
    let label = body.optional_string("label", 120)?;
    let version = state.db.call(|c| store::create_version(c, &page.id, &auth.user_id, label.as_deref()))?;
    Ok(created(json!({ "id": version["id"], "revision": version["revision"], "createdAt": version["createdAt"] })))
}

async fn version(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    let (page, _) = require_page(&state, &params, &auth, Role::Viewer)?;
    let version_id = param(&params, "versionId")?;
    let version = state.db.call(|c| pages::get_version(c, &page.id, &version_id))?;
    let plaintext = version["data"].get("plaintext").and_then(Value::as_str).unwrap_or("");
    Ok(ok(json!({ "id": version["id"], "revision": version["revision"], "createdAt": version["createdAt"], "plaintext": plaintext })))
}

async fn restore_version(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    let (page, _) = require_page(&state, &params, &auth, Role::Editor)?;
    let version_id = param(&params, "versionId")?;
    let version = state.db.call(|c| pages::get_version(c, &page.id, &version_id))?;
    let Some(content) = version["data"].get("state").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
        return Err(bad_request("version has no content"));
    };
    let result = store::restore_version(&state, &page.id, content, &auth.user_id)?;
    audit::record(
        &state,
        AuditEntry::new("page.version_restore", "page")
            .workspace(&page.workspace_id)
            .actor(&auth.user_id)
            .resource(&page.id)
            .metadata(json!({ "versionId": version["id"] }))
            .ip(auth.ip.clone()),
    );
    Ok(ok(json!(result.blocks)))
}

// ---- resource-level sharing ----

async fn grants(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    let (page, _) = require_page(&state, &params, &auth, Role::Admin)?;
    Ok(ok(json!(state.db.call(|c| permissions::list_grants(c, "page", &page.id))?)))
}

async fn grant(State(state): State<AppState>, auth: Auth, params: Params, body: Body) -> ApiResult<Response> {
    let (page, _) = require_page(&state, &params, &auth, Role::Admin)?;
    let role = body.require_string("role", Some(20))?;
    let role = Role::parse(&role).filter(|r| *r != Role::Owner).ok_or_else(|| bad_request("invalid role"))?;
    let user_id = body.optional_uuid("userId")?;
    let email = body.optional_string("email", 254)?;
    let (grant, user_id) = state.db.call(|c| {
        let user = memberships::resolve_user(c, user_id.as_deref(), email.as_deref())?;
        Ok((permissions::grant(c, &page.workspace_id, "page", &page.id, &user.id, role)?, user.id))
    })?;
    audit::record(
        &state,
        AuditEntry::new("permission.grant", "page")
            .workspace(&page.workspace_id)
            .actor(&auth.user_id)
            .resource(&page.id)
            .metadata(json!({ "userId": user_id, "role": role }))
            .ip(auth.ip.clone()),
    );
    Ok(created(grant))
}

async fn revoke(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    let (page, _) = require_page(&state, &params, &auth, Role::Admin)?;
    let user_id = param(&params, "userId")?;
    let removed = state.db.call(|c| permissions::revoke(c, "page", &page.id, &user_id))?;
    audit::record(
        &state,
        AuditEntry::new("permission.revoke", "page").workspace(&page.workspace_id).actor(&auth.user_id).resource(&page.id).metadata(json!({ "userId": user_id })).ip(auth.ip.clone()),
    );
    Ok(ok(removed.unwrap_or_else(|| json!({ "revoked": false }))))
}

// ---- test hooks (LEYRA_TEST_HOOKS=1): stand-ins for the Bun suite's direct docStore/sql use ----

fn test_hooks() -> Router<AppState> {
    Router::new()
        .route("/__test/pages/{id}/doc", get(hook_doc))
        .route("/__test/pages/{id}/append", post(hook_append))
        .route("/__test/pages/{id}/commit", post(hook_commit))
        .route("/__test/pages/{id}/updates", delete(hook_delete_updates))
        .route("/__test/sync/flush", post(hook_flush))
        .route("/__test/sync/options", post(hook_options))
}

/// `docStore.load` + `readPageBlocks` + the stored snapshot + the delta count.
async fn hook_doc(State(state): State<AppState>, params: Params) -> ApiResult<Response> {
    let id = param(&params, "id")?;
    state.db.call(|c| {
        let loaded = store::load(c, Kind::Page, &id)?;
        Ok(ok(json!({
            "state": to_base64(&loaded.state),
            "seq": loaded.seq,
            "snapshotSeq": loaded.snapshot_seq,
            "blocks": store::read_page_blocks(c, &id)?,
            "snapshot": store::snapshot(c, Kind::Page, &id)?,
            "updates": store::update_count(c, Kind::Page, &id)?,
        })))
    })
}

/// `docStore.append(kind, id, update, clientId)` → `{ seq }`
async fn hook_append(State(state): State<AppState>, params: Params, body: Body) -> ApiResult<Response> {
    let id = param(&params, "id")?;
    let update = from_base64(body.raw("update").and_then(Value::as_str).unwrap_or_default());
    let client = body.raw("clientId").and_then(Value::as_str).unwrap_or("test").to_string();
    let seq = state.db.call(|c| store::append(c, Kind::Page, &id, &update, &client))?;
    Ok(ok(json!({ "seq": seq })))
}

/// `docStore.commitSnapshot("page", id, doc(state), seq)` → `{ committed }`
async fn hook_commit(State(state): State<AppState>, params: Params, body: Body) -> ApiResult<Response> {
    let id = param(&params, "id")?;
    let doc = leyra_shared::ydoc::doc_from_state(&from_base64(body.raw("state").and_then(Value::as_str).unwrap_or_default()))
        .map_err(|e| bad_request(e.to_string()))?;
    let seq = body.raw("seq").and_then(Value::as_i64).unwrap_or(0);
    let committed = store::commit_snapshot(&state, Kind::Page, &id, &doc, seq, None)?;
    Ok(ok(json!({ "committed": committed })))
}

async fn hook_delete_updates(State(state): State<AppState>, params: Params) -> ApiResult<Response> {
    let id = param(&params, "id")?;
    let deleted = state.db.call(|c| Ok(c.execute("DELETE FROM page_updates WHERE page_id = ?1", [&id])?))?;
    Ok(ok(json!({ "deleted": deleted })))
}

/// `sync.flush()`: snapshots every dirty room.
async fn hook_flush(State(state): State<AppState>) -> ApiResult<Response> {
    state.sync.flush(&state).await;
    Ok(ok(json!({ "ok": true })))
}

/// Overrides the hub's `SyncServerOptions` (`snapshotEveryUpdates`, `snapshotIntervalMs`,
/// `snapshotIdleMs`, `roomIdleMs`) for rooms opened afterwards.
async fn hook_options(State(state): State<AppState>, body: Body) -> ApiResult<Response> {
    let mut options = state.sync.options(&state);
    let num = |k: &str| body.raw(k).and_then(Value::as_u64);
    if let Some(v) = num("snapshotEveryUpdates") {
        options.snapshot_every_updates = v as i64;
    }
    if let Some(v) = num("snapshotIntervalMs") {
        options.snapshot_interval_ms = v;
    }
    if let Some(v) = num("snapshotIdleMs") {
        options.snapshot_idle_ms = v;
    }
    if let Some(v) = num("roomIdleMs") {
        options.room_idle_ms = v;
    }
    state.sync.set_options(options);
    Ok(ok(json!({ "ok": true })))
}
