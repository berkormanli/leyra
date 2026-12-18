//! Pulsar Hub sign-in (port of modules/auth/hub.ts + the /auth/hub route). PLACEHOLDER (owner: files/search area).

use axum::http::HeaderMap;
use axum::response::Response;

use crate::http::{ApiResult, unauthorized};
use crate::state::AppState;

/// Verifies the X-Pulsar-Hub-Assertion, provisions the user and their membership, starts a session
/// (`routes::auth::with_session`) and audits `auth.hub_login`.
pub async fn sign_in(_state: &AppState, _headers: &HeaderMap) -> ApiResult<Response> {
    Err(unauthorized("sign in to the Pulsar Hub first"))
}
