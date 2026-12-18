//! Sync WebSocket (port of apps/backend/src/sync). PLACEHOLDER: to be ported (owner: pages/sync area).

use axum::Router;

use crate::state::AppState;

/// Rooms of connected clients, keyed by doc id.
pub struct Hub {}

impl Hub {
    pub fn new() -> Self {
        Hub {}
    }
}

impl Default for Hub {
    fn default() -> Self {
        Self::new()
    }
}

/// `GET /sync?docId=...&token=...` (WebSocket upgrade).
pub fn router() -> Router<AppState> {
    Router::new()
}

/// Background work: room notices, snapshot timers, idle room unloading.
pub fn start(_state: &AppState) {}
