//! `GET /api/v1/search` (port of routes/search.ts).

use axum::Router;
use axum::extract::State;
use axum::response::Response;
use axum::routing::{get, post};
use serde_json::{Value, json};

use super::QueryMap;
use crate::auth::Auth;
use crate::http::{ApiResult, Body, ok, optional_int_str, optional_uuid};
use crate::search::{indexer, service};
use crate::state::AppState;

pub fn router() -> Router<AppState> {
    let router = Router::new().route("/api/v1/search", get(search));
    if crate::routes::test_hooks::enabled() { router.merge(test_router()) } else { router }
}

async fn search(State(state): State<AppState>, auth: Auth, query: QueryMap) -> ApiResult<Response> {
    let q: String = query.get("q").map(|q| String::from_utf16_lossy(&q.encode_utf16().take(200).collect::<Vec<u16>>())).unwrap_or_default();
    let workspace_id = optional_uuid(query.get("workspaceId").map(|s| Value::String(s.clone())).as_ref(), "workspaceId")?;
    let limit = optional_int_str(query.get("limit"), "limit", 1, 50)?;
    let offset = optional_int_str(query.get("offset"), "offset", 0, 10_000)?;
    Ok(ok(service::query(&state, &auth.user_id, &q, workspace_id.as_deref(), limit, offset)?))
}

/// Test hooks (LEYRA_TEST_HOOKS=1): `indexer.flush()` and `buildAccessFilter` from the Bun tests.
fn test_router() -> Router<AppState> {
    Router::new()
        .route(
            "/__test/search/flush",
            post(|State(state): State<AppState>| async move {
                indexer::flush(&state).await;
                ok(json!({ "ok": true }))
            }),
        )
        .route(
            "/__test/search/access-filter",
            post(|body: Body| async move {
                let list = |k: &str| -> Vec<String> { body.raw(k).and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default() };
                let field = if body.raw("grantedField").and_then(Value::as_str) == Some("dbId") { "dbId" } else { "id" };
                let filter = service::build_access_filter(&list("workspaceIds"), &list("grantedIds"), field);
                ok(json!({ "filter": filter.map(|f| f.meili()) }))
            }),
        )
}
