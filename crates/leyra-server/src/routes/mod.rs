//! All REST routes (port of apps/backend/src/routes). Each module exposes `router()`; handlers use
//! the extractors `State<AppState>`, [`crate::auth::Auth`], `Path<HashMap<String, String>>`,
//! `Query<HashMap<String, String>>` and [`crate::http::Body`] (last), and return
//! `ApiResult<Response>`.

pub mod auth;
pub mod automations;
pub mod databases;
pub mod files;
pub mod health;
pub mod pages;
pub mod plugins;
pub mod search;
pub mod test_hooks;
pub mod workspaces;

use std::collections::HashMap;

use axum::Router;

use crate::http::{ApiResult, require_uuid_str};
use crate::state::AppState;

pub type Params = axum::extract::Path<HashMap<String, String>>;
pub type QueryMap = axum::extract::Query<HashMap<String, String>>;

pub fn router() -> Router<AppState> {
    Router::new()
        .merge(health::router())
        .merge(auth::router())
        .merge(workspaces::router())
        .merge(pages::router())
        .merge(databases::router())
        .merge(files::router())
        .merge(search::router())
        .merge(automations::router())
        .merge(plugins::router())
        .merge(test_hooks::router())
}

/// A uuid path parameter (`optionalUuid(params.x, "x")!`): 400 `"<name> must be a uuid"`.
pub fn param(params: &HashMap<String, String>, name: &str) -> ApiResult<String> {
    require_uuid_str(params.get(name).map(String::as_str).unwrap_or_default(), name)
}
