//! Test-only endpoints under `/__test`, mounted when `LEYRA_TEST_HOOKS=1`. They stand in for the
//! internals the Bun test suite reached into directly (mail outbox, rate limiter, ...), so the
//! ported suite in crates/leyra-server/parity can drive the server over HTTP only.
//! Areas add their own hooks in their route module, under `/__test/<area>/...`, guarded by
//! [`enabled`].

use axum::Router;
use axum::extract::State;
use axum::routing::{get, post};
use serde_json::json;

use crate::state::AppState;

pub fn enabled() -> bool {
    std::env::var("LEYRA_TEST_HOOKS").map(|v| v == "1").unwrap_or(false)
}

pub fn router() -> Router<AppState> {
    if !enabled() {
        return Router::new();
    }
    Router::new()
        .route(
            "/__test/outbox",
            get(|State(s): State<AppState>| async move { axum::Json(json!(s.mailer.outbox())) })
                .delete(|State(s): State<AppState>| async move {
                    s.mailer.clear_outbox();
                    axum::Json(json!({ "ok": true }))
                }),
        )
        .route(
            "/__test/reset-limits",
            post(|State(s): State<AppState>| async move {
                s.auth_limiter.reset();
                axum::Json(json!({ "ok": true }))
            }),
        )
}
