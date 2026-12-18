//! The authenticated caller, as an axum extractor (port of middleware.ts + routes/context.ts `authed`).
//!
//! `Authorization: Bearer <jwt>` or the httpOnly `leyra_access` cookie. Cookie-authenticated
//! state-changing requests must carry the `x-leyra-client` header (CSRF guard).

use axum::extract::FromRequestParts;
use axum::http::Method;
use axum::http::request::Parts;

use crate::http::{ApiError, client_ip, parse_cookies, unauthorized};
use crate::state::AppState;

pub const ACCESS_COOKIE: &str = "leyra_access";
pub const REFRESH_COOKIE: &str = "leyra_refresh";
pub const CSRF_HEADER: &str = "x-leyra-client";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    Bearer,
    Cookie,
    Query,
}

#[derive(Debug, Clone)]
pub struct Auth {
    pub user_id: String,
    pub email: String,
    pub name: Option<String>,
    pub via: Via,
    /// Caller IP (x-forwarded-for / x-real-ip), for the audit log.
    pub ip: Option<String>,
}

pub fn read_access_token(parts: &Parts) -> Option<(String, Via)> {
    if let Some(h) = parts.headers.get("authorization").and_then(|v| v.to_str().ok()) {
        if let Some(t) = h.strip_prefix("Bearer ") {
            return Some((t.trim().to_string(), Via::Bearer));
        }
    }
    parse_cookies(&parts.headers).remove(ACCESS_COOKIE).map(|t| (t, Via::Cookie))
}

pub fn authenticate_token(state: &AppState, token: &str, via: Via) -> Result<Auth, ApiError> {
    let claims = super::tokens::verify_access_token(&state.config.auth.jwt_secret, token).map_err(|_| unauthorized("invalid or expired token"))?;
    Ok(Auth { user_id: claims.sub, email: claims.email, name: claims.name, via, ip: None })
}

impl FromRequestParts<AppState> for Auth {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let Some((token, via)) = read_access_token(parts) else { return Err(unauthorized("authentication required")) };
        let mut auth = authenticate_token(state, &token, via)?;
        let safe = matches!(parts.method, Method::GET | Method::HEAD | Method::OPTIONS);
        if via == Via::Cookie && !safe && !parts.headers.contains_key(CSRF_HEADER) {
            return Err(ApiError::new(403, "csrf", format!("missing {CSRF_HEADER} header")));
        }
        auth.ip = client_ip(&parts.headers);
        Ok(auth)
    }
}
