//! Routes ported from apps/backend/src/routes/plugins.ts. PLACEHOLDER.

use axum::Router;

use crate::state::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
}
