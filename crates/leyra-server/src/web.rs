//! Serves a built SPA from LEYRA_WEB_DIR with an index.html fallback (port of web.ts). PLACEHOLDER.

use axum::Router;

use crate::state::AppState;

/// Static file routes for `config.web_dir` (None when unset).
pub fn router(_state: &AppState) -> Option<Router<AppState>> {
    None
}
