//! `/api/v1/auth/*` (port of routes/auth.ts).

use axum::Router;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use serde_json::{Value, json};

use crate::audit::{self, AuditEntry};
use crate::auth::service::{self, IssuedTokens};
use crate::auth::{ACCESS_COOKIE, Auth, REFRESH_COOKIE};
use crate::http::{ApiError, ApiResult, Body, CookieOptions, append_cookie, client_ip, json_status, ok, parse_cookies, serialize_cookie, user_agent};
use crate::state::AppState;

const REFRESH_PATH: &str = "/api/v1/auth";

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/auth/register", post(register))
        .route("/api/v1/auth/login", post(login))
        .route("/api/v1/auth/hub", post(hub))
        .route("/api/v1/auth/magic", post(magic))
        .route("/api/v1/auth/magic/verify", post(magic_verify))
        .route("/api/v1/auth/refresh", post(refresh))
        .route("/api/v1/auth/logout", post(logout))
        .route("/api/v1/auth/me", axum::routing::get(me).patch(update_me))
        .merge(crate::auth::hub::test_router())
}

fn cookie(state: &AppState, path: &str, max_age: i64) -> CookieOptions {
    CookieOptions { max_age: Some(max_age), path: path.into(), http_only: true, secure: state.config.auth.secure_cookies, same_site: "Lax" }
}

pub fn with_session(state: &AppState, tokens: &IssuedTokens, status: u16) -> Response {
    let mut res = json_status(serde_json::to_value(tokens).unwrap_or(Value::Null), status);
    let a = &state.config.auth;
    append_cookie(&mut res, serialize_cookie(ACCESS_COOKIE, &tokens.token, &cookie(state, "/", a.access_ttl_seconds)));
    append_cookie(&mut res, serialize_cookie(REFRESH_COOKIE, &tokens.refresh, &cookie(state, REFRESH_PATH, a.refresh_ttl_seconds)));
    res
}

fn clear_session(state: &AppState, body: Value, status: u16) -> Response {
    let mut res = json_status(body, status);
    append_cookie(&mut res, serialize_cookie(ACCESS_COOKIE, "", &cookie(state, "/", 0)));
    append_cookie(&mut res, serialize_cookie(REFRESH_COOKIE, "", &cookie(state, REFRESH_PATH, 0)));
    res
}

pub fn limit(state: &AppState, headers: &HeaderMap, scope: &str, key: &str) -> ApiResult<()> {
    let ip = client_ip(headers).unwrap_or_else(|| "local".into());
    if !state.auth_limiter.take(&format!("{scope}:{ip}:{key}")) {
        return Err(ApiError::new(429, "rate_limited", "too many attempts, try again in a minute"));
    }
    Ok(())
}

fn read_refresh(headers: &HeaderMap, body: &Body) -> Option<String> {
    match body.raw("refresh") {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        _ => parse_cookies(headers).remove(REFRESH_COOKIE).filter(|s| !s.is_empty()),
    }
}

fn password(body: &Body) -> String {
    match body.raw("password") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

async fn register(State(state): State<AppState>, headers: HeaderMap, body: Body) -> ApiResult<Response> {
    let email = body.require_string("email", Some(254))?;
    limit(&state, &headers, "register", &email.to_lowercase())?;
    let name = body.optional_string("name", 120)?;
    let st = state.clone();
    let pw = password(&body);
    let ua = user_agent(&headers);
    let tokens = tokio::task::spawn_blocking(move || service::register(&st, &email, &pw, name.as_deref(), ua.as_deref())).await.map_err(ApiError::internal)??;
    audit::record(&state, AuditEntry::new("auth.register", "user").actor(&tokens.user.id).resource(&tokens.user.id).ip(client_ip(&headers)));
    Ok(with_session(&state, &tokens, 201))
}

async fn login(State(state): State<AppState>, headers: HeaderMap, body: Body) -> ApiResult<Response> {
    let email = body.require_string("email", Some(254))?;
    limit(&state, &headers, "login", &email.to_lowercase())?;
    let st = state.clone();
    let pw = password(&body);
    let ua = user_agent(&headers);
    let tokens = tokio::task::spawn_blocking(move || service::login(&st, &email, &pw, ua.as_deref())).await.map_err(ApiError::internal)??;
    audit::record(&state, AuditEntry::new("auth.login", "user").actor(&tokens.user.id).resource(&tokens.user.id).ip(client_ip(&headers)));
    Ok(with_session(&state, &tokens, 200))
}

/// Pulsar Hub sign-in (404 unless LEYRA_HUB_SSO_SECRET is set). See auth/hub.rs.
async fn hub(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Response> {
    if !crate::auth::hub::enabled(&state) {
        return Err(ApiError::new(404, "not_found", "route not found"));
    }
    crate::auth::hub::sign_in(&state, &headers).await
}

async fn magic(State(state): State<AppState>, headers: HeaderMap, body: Body) -> ApiResult<Response> {
    let email = body.require_string("email", Some(254))?;
    limit(&state, &headers, "magic", &email.to_lowercase())?;
    Ok(ok(service::request_magic_link(&state, &email).await?))
}

async fn magic_verify(State(state): State<AppState>, headers: HeaderMap, body: Body) -> ApiResult<Response> {
    let token = body.require_string("token", Some(200))?;
    limit(&state, &headers, "magic-verify", "")?;
    let tokens = service::verify_magic_link(&state, &token, user_agent(&headers).as_deref())?;
    audit::record(&state, AuditEntry::new("auth.magic_login", "user").actor(&tokens.user.id).resource(&tokens.user.id).ip(client_ip(&headers)));
    Ok(with_session(&state, &tokens, 200))
}

async fn refresh(State(state): State<AppState>, headers: HeaderMap, body: Body) -> ApiResult<Response> {
    let Some(token) = read_refresh(&headers, &body) else { return Err(ApiError::new(401, "unauthorized", "no session")) };
    match service::refresh(&state, &token, user_agent(&headers).as_deref()) {
        Ok(tokens) => Ok(with_session(&state, &tokens, 200)),
        Err(err) if err.status.as_u16() == 401 => Ok(clear_session(&state, json!({ "error": err.code, "message": err.message }), 401)),
        Err(err) => Err(err),
    }
}

async fn logout(State(state): State<AppState>, headers: HeaderMap, body: Body) -> ApiResult<Response> {
    service::logout(&state, read_refresh(&headers, &body).as_deref())?;
    Ok(clear_session(&state, json!({ "status": "signed_out" }), 200))
}

async fn me(State(state): State<AppState>, auth: Auth) -> ApiResult<Response> {
    let user = service::get_user(&state, &auth.user_id)?.ok_or_else(|| ApiError::new(401, "unauthorized", "user no longer exists"))?;
    Ok(ok(user.json()))
}

async fn update_me(State(state): State<AppState>, auth: Auth, body: Body) -> ApiResult<Response> {
    let name = body.optional_string("name", 120)?;
    let current = body.optional_string("currentPassword", 512)?;
    let new = body.optional_string("newPassword", 512)?;
    let st = state.clone();
    let user = tokio::task::spawn_blocking(move || service::update_profile(&st, &auth.user_id, name, current, new)).await.map_err(ApiError::internal)??;
    Ok(user.json().into_response_json())
}

trait IntoResponseJson {
    fn into_response_json(self) -> Response;
}

impl IntoResponseJson for Value {
    fn into_response_json(self) -> Response {
        axum::Json(self).into_response()
    }
}
