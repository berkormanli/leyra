//! `/api/v1/files/*` (port of routes/files.ts), plus `/api/v1/files/blob`, which serves the objects
//! of the disk and memory storage drivers through signed URLs (see files/storage.rs).

use axum::Router;
use axum::body::Body as RawBody;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use leyra_shared::roles::Role;
use serde_json::{Value, json};

use super::{Params, QueryMap, param};
use crate::audit::{self, AuditEntry};
use crate::auth::Auth;
use crate::files::service::{self, FileRow, SignUploadInput};
use crate::files::storage::{BLOB_PATH, BlobGrant};
use crate::http::{ApiError, ApiResult, Body, bad_request, forbidden, not_found, ok, require_uuid};
use crate::permissions;
use crate::state::AppState;

pub fn router() -> Router<AppState> {
    let router = Router::new()
        .route("/api/v1/files/sign", post(sign))
        .route("/api/v1/files/metadata", post(metadata))
        .route("/api/v1/files", get(list))
        .route(BLOB_PATH, get(blob_get).put(blob_put).layer(DefaultBodyLimit::disable()))
        .route("/api/v1/files/sign-download", post(sign_download))
        .route("/api/v1/files/{id}", get(read).delete(remove))
        .route("/api/v1/files/{id}/download", get(download))
        .route("/api/v1/files/{id}/content", get(content));
    if crate::routes::test_hooks::enabled() { router.merge(test_router()) } else { router }
}

/// The API's origin as the caller sees it (X-Forwarded-Proto/-Host or Host), for signed blob URLs.
/// Empty (a relative URL) when the request has no Host.
fn public_base(headers: &HeaderMap) -> String {
    let first = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).and_then(|v| v.split(',').next()).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let Some(host) = first("x-forwarded-host").or_else(|| first("host")) else { return String::new() };
    let proto = first("x-forwarded-proto").unwrap_or_else(|| "http".into());
    format!("{proto}://{host}")
}

async fn sign(State(state): State<AppState>, auth: Auth, headers: HeaderMap, body: Body) -> ApiResult<Response> {
    let workspace_id = require_uuid(body.raw("workspaceId"), "workspaceId")?;
    state.db.call(|c| permissions::require_workspace_role(c, &workspace_id, &auth.user_id, Role::Editor))?;
    let Some(size) = body.raw("size").and_then(Value::as_f64) else { return Err(bad_request("size required")) };
    let input = SignUploadInput {
        filename: body.require_string("filename", Some(255))?,
        mime: body.require_string("mime", Some(255))?,
        size,
        workspace_id,
        user_id: auth.user_id.clone(),
    };
    Ok(ok(service::sign_upload(&state, &public_base(&headers), input)?))
}

async fn metadata(State(state): State<AppState>, auth: Auth, body: Body) -> ApiResult<Response> {
    let workspace_id = require_uuid(body.raw("workspaceId"), "workspaceId")?;
    state.db.call(|c| permissions::require_workspace_role(c, &workspace_id, &auth.user_id, Role::Editor))?;
    let key = body.require_string("key", Some(600))?;
    let name = body.optional_string("name", 255)?;
    let record = service::finalize(&state, &workspace_id, &key, name).await?;
    audit::record(
        &state,
        AuditEntry::new("file.upload", "file")
            .workspace(&workspace_id)
            .actor(&auth.user_id)
            .resource(&record.id)
            .metadata(json!({ "name": record.name, "size": record.size }))
            .ip(auth.ip.clone()),
    );
    Ok(ok(record.json()))
}

async fn list(State(state): State<AppState>, auth: Auth, query: QueryMap) -> ApiResult<Response> {
    let workspace_id = require_uuid(query.get("workspaceId").map(|s| Value::String(s.clone())).as_ref(), "workspaceId")?;
    state.db.call(|c| {
        permissions::require_workspace_role(c, &workspace_id, &auth.user_id, Role::Viewer)?;
        Ok(ok(json!(service::list(c, &workspace_id)?)))
    })
}

/// A ready file the caller has at least `min` on (404 otherwise, like the TS `loadFile`).
fn load_file(state: &AppState, params: &Params, user_id: &str, min: Role) -> ApiResult<FileRow> {
    let id = param(params, "id")?;
    state.db.call(|c| {
        let record = service::get(c, &id)?.filter(|r| r.status == "ready").ok_or_else(|| not_found("file"))?;
        permissions::require_workspace_role(c, &record.workspace_id, user_id, min)?;
        Ok(record)
    })
}

async fn read(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    Ok(ok(load_file(&state, &params, &auth.user_id, Role::Viewer)?.json()))
}

async fn download(State(state): State<AppState>, auth: Auth, headers: HeaderMap, params: Params) -> ApiResult<Response> {
    let record = load_file(&state, &params, &auth.user_id, Role::Viewer)?;
    Ok(ok(service::sign_download(&state, &public_base(&headers), &record)))
}

/// Redirects to a short-lived signed URL; usable directly as `<img src>` (cookie auth).
async fn content(State(state): State<AppState>, auth: Auth, headers: HeaderMap, params: Params) -> ApiResult<Response> {
    let record = load_file(&state, &params, &auth.user_id, Role::Viewer)?;
    let signed = service::sign_download(&state, &public_base(&headers), &record);
    let location = signed["url"].as_str().unwrap_or_default();
    let mut res = StatusCode::FOUND.into_response();
    res.headers_mut().insert(header::LOCATION, HeaderValue::from_str(location).map_err(ApiError::internal)?);
    res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=60"));
    Ok(res)
}

/// Legacy key-based download signing.
async fn sign_download(State(state): State<AppState>, auth: Auth, headers: HeaderMap, body: Body) -> ApiResult<Response> {
    let workspace_id = require_uuid(body.raw("workspaceId"), "workspaceId")?;
    state.db.call(|c| permissions::require_workspace_role(c, &workspace_id, &auth.user_id, Role::Viewer))?;
    let key = body.require_string("key", Some(600))?;
    let record = state.db.call(|c| service::get_by_key(c, &workspace_id, &key))?.filter(|r| r.status == "ready").ok_or_else(|| not_found("file"))?;
    Ok(ok(service::sign_download(&state, &public_base(&headers), &record)))
}

async fn remove(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    let record = load_file(&state, &params, &auth.user_id, Role::Editor)?;
    service::remove(&state, &record.id).await?;
    audit::record(
        &state,
        AuditEntry::new("file.delete", "file").workspace(&record.workspace_id).actor(&auth.user_id).resource(&record.id).metadata(json!({ "name": record.name })).ip(auth.ip.clone()),
    );
    Ok(ok(json!({ "deleted": true })))
}

// ---------------------------------------------------------------------------------------------
// Signed object access (disk / memory drivers)
// ---------------------------------------------------------------------------------------------

fn check_grant(state: &AppState, query: &QueryMap, method: &str) -> ApiResult<String> {
    if !state.storage.serves_blobs() {
        return Err(not_found("object"));
    }
    let key = query.get("key").cloned().unwrap_or_default();
    let expires = query.get("expires").and_then(|e| e.parse::<i64>().ok()).unwrap_or(0);
    if query.get("method").map(String::as_str) != Some(method) {
        return Err(forbidden("invalid signature"));
    }
    let grant = BlobGrant { key: &key, method, expires, content_type: query.get("type").map(String::as_str) };
    state.storage.verify_blob(&grant, query.get("signature").map(String::as_str).unwrap_or_default()).map_err(forbidden)?;
    Ok(key)
}

async fn blob_get(State(state): State<AppState>, query: QueryMap) -> ApiResult<Response> {
    let key = check_grant(&state, &query, "GET")?;
    let bytes = state.storage.get(&key).await.map_err(ApiError::internal)?.ok_or_else(|| not_found("object"))?;
    let mime = state.db.call(|c| service::get_by_storage_key(c, &key))?.map(|r| r.mime).unwrap_or_else(|| "application/octet-stream".into());
    let mut res = Response::new(RawBody::from(bytes));
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_str(&mime).unwrap_or(HeaderValue::from_static("application/octet-stream")));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=60"));
    h.insert("x-content-type-options", HeaderValue::from_static("nosniff"));
    // User content may share the app's origin: never let it run scripts there.
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("sandbox"));
    Ok(res)
}

async fn blob_put(State(state): State<AppState>, query: QueryMap, headers: HeaderMap, body: RawBody) -> ApiResult<Response> {
    let key = check_grant(&state, &query, "PUT")?;
    if let Some(expected) = query.get("type") {
        let sent = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or_default();
        if !sent.trim().eq_ignore_ascii_case(expected) {
            return Err(forbidden("content-type does not match the signed upload"));
        }
    }
    let max = state.config.storage.max_upload_bytes.max(0) as usize;
    let bytes = axum::body::to_bytes(body, max)
        .await
        .map_err(|_| ApiError::new(413, "too_large", format!("files are limited to {max} bytes")))?;
    state.storage.put(&key, bytes.to_vec()).await.map_err(ApiError::internal)?;
    Ok(StatusCode::OK.into_response())
}

// ---------------------------------------------------------------------------------------------
// Test hooks (LEYRA_TEST_HOOKS=1): the Bun test used the memory driver, filesService and db directly.
// ---------------------------------------------------------------------------------------------

fn test_router() -> Router<AppState> {
    Router::new()
        // `storage.objects.has(key)`
        .route(
            "/__test/files/object",
            get(|State(state): State<AppState>, query: QueryMap| async move {
                let key = query.get("key").cloned().unwrap_or_default();
                ok(json!({ "exists": state.storage.exists(&key).await.unwrap_or(false) }))
            }),
        )
        // `filesService.cleanupOrphans(now)`
        .route(
            "/__test/files/cleanup",
            post(|State(state): State<AppState>, body: Body| async move {
                let now = body.raw("now").and_then(Value::as_f64).map(|n| n as i64).unwrap_or_else(|| chrono::Utc::now().timestamp_millis());
                Ok::<_, ApiError>(ok(json!({ "removed": service::cleanup_orphans(&state, now).await? })))
            }),
        )
        // `db.select().from(files).where(eq(files.id, id))`
        .route(
            "/__test/files/record/{id}",
            get(|State(state): State<AppState>, params: Params| async move {
                let id = params.get("id").cloned().unwrap_or_default();
                let row = state.db.call(|c| service::get(c, &id))?;
                Ok::<_, ApiError>(ok(json!(row.map(|r| vec![r.json()]).unwrap_or_default())))
            }),
        )
}
