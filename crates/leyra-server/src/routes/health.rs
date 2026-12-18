//! `GET /health`: liveness + dependency status (port of routes/health.ts).

use axum::Router;
use axum::extract::State;
use axum::response::Response;
use axum::routing::get;
use serde_json::json;

use crate::http::json_status;
use crate::state::AppState;

pub fn router() -> Router<AppState> {
    Router::new().route("/health", get(health))
}

async fn health(State(state): State<AppState>) -> Response {
    let db_ok = state.db.ping();
    let search_ok = state.search.healthy().await;
    let storage_ok = state.storage.healthy().await;
    json_status(
        json!({
            "status": if db_ok { "ok" } else { "degraded" },
            "service": "api",
            "checks": { "db": db_ok, "search": search_ok, "storage": storage_ok },
            "time": crate::db::now(),
        }),
        if db_ok { 200 } else { 503 },
    )
}
