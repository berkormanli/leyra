//! Pulsar Hub sign-in (port of modules/auth/hub.ts and the `/api/v1/auth/hub` route).
//!
//! The Hub's gateway adds a signed X-Pulsar-Hub-Assertion (see [`super::hubsso`]); with
//! LEYRA_HUB_SSO_SECRET set, a valid assertion for "leyra" finds or creates the user (and their
//! workspace membership, see [`provision`]) and starts the same session as /login does. Without
//! the secret the route answers 404, so a standalone Leyra behaves as before.

use std::sync::{Mutex, RwLock};

use axum::Router;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::post;
use leyra_shared::roles::Role;
use crate::db::params;
use serde_json::{Value, json};

use super::hubsso::{self, Assertion, HubSsoError};
use super::service::{self, PublicUser};
use crate::audit::{self, AuditEntry};
use crate::config::HubConfig;
use crate::db::{self, optional};
use crate::http::{ApiError, ApiResult, Body, client_ip, ok, unauthorized, user_agent};
use crate::state::AppState;
use crate::workspaces::workspaces;

const DEFAULT_WORKSPACE: &str = "Pulsar";
const AUDIENCE: &str = "leyra";

/// Serialises Hub provisioning so two first sign-ins create one workspace (the TS version took a
/// Postgres advisory lock).
static PROVISION_LOCK: Mutex<()> = Mutex::new(());

/// Test-only override of `config.hub` (the Bun tests mutated `config.hub` at runtime).
static TEST_OVERRIDE: RwLock<Option<HubConfig>> = RwLock::new(None);

/// The Hub settings in effect: `config.hub`, or the `/__test/hub/config` override.
pub fn settings(state: &AppState) -> HubConfig {
    TEST_OVERRIDE.read().unwrap_or_else(|p| p.into_inner()).clone().unwrap_or_else(|| state.config.hub.clone())
}

/// Whether `/api/v1/auth/hub` exists (LEYRA_HUB_SSO_SECRET set).
pub fn enabled(state: &AppState) -> bool {
    !settings(state).sso_secret.is_empty()
}

#[derive(Debug, Clone)]
pub struct HubProvisioned {
    pub user: PublicUser,
    pub workspace_id: Option<String>,
    pub role: Option<Role>,
    pub created_workspace: bool,
}

/// Finds or creates the person the Hub vouches for and their workspace membership.
///
/// - The user is matched by (lowercased) email; a new user gets no password (sign-in only through
///   the Hub or a magic link), like invited accounts.
/// - Workspace: LEYRA_HUB_WORKSPACE_SLUG (created with that slug when missing), else the only
///   workspace, else, when there is none yet, a new "Pulsar" workspace. With several workspaces
///   and no slug configured nobody is added anywhere; members invite them as usual.
/// - Whoever creates the workspace is its owner. Existing members keep their role; new members
///   are admins when the Hub says so (Hub admin group), editors otherwise.
pub fn provision(state: &AppState, a: &Assertion) -> ApiResult<HubProvisioned> {
    let _guard = PROVISION_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let email = service::normalize_email(&a.email)?;
    let user = state.db.call(|c| match service::find_by_email(c, &email)? {
        Some(u) => Ok(u),
        None => {
            // `name.trim().slice(0, 120)` (UTF-16 units, like JS)
            let name = String::from_utf16_lossy(&a.name.trim().encode_utf16().take(120).collect::<Vec<u16>>());
            let fallback = email.split('@').next().unwrap_or_default().to_string();
            service::insert_user(c, &email, Some(if name.is_empty() { &fallback } else { &name }), None)
        }
    })?;
    let public = user.public();

    let slug = settings(state).workspace_slug.trim().to_lowercase();
    let workspace_id = if !slug.is_empty() {
        match state.db.call(|c| workspaces::get_by_slug(c, &slug))? {
            Some(ws) => ws["id"].as_str().map(str::to_string),
            None => {
                let created = workspaces::create(state, DEFAULT_WORKSPACE, &public.id, Some(&slug))?;
                return Ok(owner(public, &created));
            }
        }
    } else {
        let all: Vec<String> = state.db.call(|c| {
            let mut stmt = c.prepare("SELECT id FROM workspaces LIMIT 2")?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            Ok(rows.collect::<Result<_, _>>()?)
        })?;
        match all.len() {
            0 => {
                let created = workspaces::create(state, DEFAULT_WORKSPACE, &public.id, None)?;
                return Ok(owner(public, &created));
            }
            1 => Some(all[0].clone()),
            _ => None,
        }
    };
    let Some(workspace_id) = workspace_id else {
        return Ok(HubProvisioned { user: public, workspace_id: None, role: None, created_workspace: false });
    };

    let role = state.db.call(|c| {
        let existing: Option<String> = optional(c.query_row(
            "SELECT role FROM memberships WHERE workspace_id = ?1 AND user_id = ?2",
            params![workspace_id, public.id],
            |r| r.get(0),
        ))?;
        if let Some(existing) = existing {
            return Ok(Role::parse(&existing));
        }
        let role = if a.role == "admin" { Role::Admin } else { Role::Editor };
        c.execute(
            "INSERT INTO memberships (id, workspace_id, user_id, role, created_at) VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT DO NOTHING",
            params![db::new_id(), workspace_id, public.id, role.as_str(), db::now()],
        )?;
        Ok(Some(role))
    })?;
    Ok(HubProvisioned { user: public, workspace_id: Some(workspace_id), role, created_workspace: false })
}

fn owner(user: PublicUser, workspace: &Value) -> HubProvisioned {
    HubProvisioned { user, workspace_id: workspace["id"].as_str().map(str::to_string), role: Some(Role::Owner), created_workspace: true }
}

/// `POST /api/v1/auth/hub`: verifies the X-Pulsar-Hub-Assertion, provisions the user and their
/// membership, starts a session (`routes::auth::with_session`) and audits `auth.hub_login`.
pub async fn sign_in(state: &AppState, headers: &HeaderMap) -> ApiResult<Response> {
    let hub = settings(state);
    if hub.sso_secret.is_empty() {
        return Err(ApiError::new(404, "not_found", "route not found"));
    }
    let assertion = hubsso::from_headers(headers, hub.sso_secret.as_bytes(), AUDIENCE, chrono::Utc::now().timestamp_millis()).map_err(|err| {
        unauthorized(if err == HubSsoError::Missing { "sign in to the Pulsar Hub first" } else { "the Pulsar Hub sign-in could not be verified" })
    })?;
    crate::routes::auth::limit(state, headers, "hub", &assertion.email)?;
    let st = state.clone();
    let a = assertion.clone();
    let provisioned = tokio::task::spawn_blocking(move || provision(&st, &a)).await.map_err(ApiError::internal)??;
    let tokens = service::start_session(state, &provisioned.user, user_agent(headers).as_deref())?;
    let mut entry = AuditEntry::new("auth.hub_login", "user")
        .actor(&provisioned.user.id)
        .resource(&provisioned.user.id)
        .metadata(json!({ "role": provisioned.role, "createdWorkspace": provisioned.created_workspace }))
        .ip(client_ip(headers));
    entry.workspace_id = provisioned.workspace_id.clone();
    audit::record(state, entry);
    Ok(crate::routes::auth::with_session(state, &tokens, 200))
}

/// Test-only endpoints (LEYRA_TEST_HOOKS=1) standing in for the Bun tests' direct use of
/// `config.hub` and of hubsso's `sign`/`verify`/`fromRequest`.
pub fn test_router() -> Router<AppState> {
    if !crate::routes::test_hooks::enabled() {
        return Router::new();
    }
    Router::new()
        .route(
            "/__test/hub/config",
            post(|State(state): State<AppState>, body: Body| async move {
                let mut hub = settings(&state);
                if let Some(Value::String(s)) = body.raw("ssoSecret") {
                    hub.sso_secret = s.clone();
                }
                if let Some(Value::String(s)) = body.raw("workspaceSlug") {
                    hub.workspace_slug = s.clone();
                }
                *TEST_OVERRIDE.write().unwrap_or_else(|p| p.into_inner()) = Some(hub.clone());
                ok(json!({ "ssoSecret": hub.sso_secret, "workspaceSlug": hub.workspace_slug }))
            })
            .delete(|| async {
                *TEST_OVERRIDE.write().unwrap_or_else(|p| p.into_inner()) = None;
                ok(json!({ "ok": true }))
            }),
        )
        .route(
            "/__test/hub/sign",
            post(|body: Body| async move {
                let secret = body.raw("secret").and_then(Value::as_str).unwrap_or_default().to_string();
                let assertion: Result<Assertion, _> = serde_json::from_value({
                    let mut v = body.raw("assertion").cloned().unwrap_or(json!({}));
                    if v.get("iss").is_none() {
                        v["iss"] = json!("pulsar-hub");
                    }
                    v
                });
                match assertion {
                    Ok(a) => match hubsso::sign(secret.as_bytes(), &a) {
                        Ok(value) => ok(json!({ "value": value })),
                        Err(e) => ok(json!({ "error": e })),
                    },
                    Err(e) => ok(json!({ "error": e.to_string() })),
                }
            }),
        )
        .route(
            "/__test/hub/verify",
            post(|headers: HeaderMap, body: Body| async move {
                let secret = body.raw("secret").and_then(Value::as_str).unwrap_or_default().to_string();
                let audience = body.raw("audience").and_then(Value::as_str).unwrap_or_default().to_string();
                let now = body.raw("now").and_then(Value::as_f64).map(|n| n as i64).unwrap_or_else(|| chrono::Utc::now().timestamp_millis());
                let result = if body.has("value") {
                    hubsso::verify(secret.as_bytes(), &audience, body.raw("value").and_then(Value::as_str), now)
                } else {
                    hubsso::from_headers(&headers, secret.as_bytes(), &audience, now)
                };
                match result {
                    Ok(a) => ok(json!({ "kind": "ok", "assertion": a })),
                    Err(e) => ok(json!({ "kind": e.kind() })),
                }
            }),
        )
}
