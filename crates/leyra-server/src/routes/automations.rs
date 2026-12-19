//! Automation routes (port of routes/automations.ts), plus the `/__test/automations/idle` hook.

use axum::Router;
use axum::extract::State;
use axum::response::Response;
use axum::routing::{get, patch, post};
use leyra_shared::roles::Role;
use serde_json::{Value, json};

use super::{Params, param};
use crate::audit::{self, AuditEntry};
use crate::auth::Auth;
use crate::automations::{self as service, AutomationPatch, AutomationRow, NewAutomation};
use crate::http::{ApiResult, Body, created, ok};
use crate::permissions;
use crate::state::AppState;

pub fn router() -> Router<AppState> {
    let router = Router::new()
        .route("/api/v1/databases/{id}/automations", get(list).post(create))
        .route("/api/v1/automations/{automationId}", patch(update).delete(remove))
        .route("/api/v1/automations/{automationId}/runs", get(runs));
    if !super::test_hooks::enabled() {
        return router;
    }
    // `automationsService.idle()`: waits until every triggered automation has finished.
    router.route(
        "/__test/automations/idle",
        post(|| async {
            service::pending().idle().await;
            axum::Json(json!({ "ok": true }))
        }),
    )
}

fn enabled_flag(body: &Body) -> Option<bool> {
    body.raw("enabled").and_then(Value::as_bool)
}

async fn list(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    let id = param(&params, "id")?;
    state.db.call(|c| {
        let (database, _) = permissions::require_database(c, &id, &auth.user_id, Role::Viewer)?;
        Ok(ok(json!(service::list(c, &database.id)?.iter().map(AutomationRow::json).collect::<Vec<_>>())))
    })
}

async fn create(State(state): State<AppState>, auth: Auth, params: Params, body: Body) -> ApiResult<Response> {
    let id = param(&params, "id")?;
    let (database, automation) = state.db.call(|c| {
        let (database, _) = permissions::require_database(c, &id, &auth.user_id, Role::Editor)?;
        let input = NewAutomation {
            name: body.require_string("name", Some(120))?,
            trigger: body.raw("trigger").cloned(),
            actions: body.raw("actions").cloned(),
            enabled: enabled_flag(&body),
            user_id: auth.user_id.clone(),
        };
        let automation = service::create(c, &database, input)?;
        Ok((database, automation))
    })?;
    audit::record(
        &state,
        AuditEntry::new("automation.create", "database")
            .workspace(&database.workspace_id)
            .actor(&auth.user_id)
            .resource(&database.id)
            .metadata(json!({ "automationId": automation.id, "name": automation.name }))
            .ip(auth.ip.clone()),
    );
    Ok(created(automation.json()))
}

/// `load`: the automation (404) and the caller's role on its database.
fn load(c: &crate::db::Connection, params: &Params, user_id: &str, min: Role) -> ApiResult<AutomationRow> {
    let automation = service::get(c, &param(params, "automationId")?)?;
    permissions::require_database(c, &automation.db_id, user_id, min)?;
    Ok(automation)
}

async fn update(State(state): State<AppState>, auth: Auth, params: Params, body: Body) -> ApiResult<Response> {
    let (automation, updated) = state.db.call(|c| {
        let automation = load(c, &params, &auth.user_id, Role::Editor)?;
        let patch = AutomationPatch {
            name: body.optional_string("name", 120)?,
            trigger: body.raw("trigger").cloned(),
            actions: body.raw("actions").cloned(),
            enabled: enabled_flag(&body),
        };
        let updated = service::update(c, &automation, patch)?;
        Ok((automation, updated))
    })?;
    audit::record(
        &state,
        AuditEntry::new("automation.update", "database")
            .workspace(&automation.workspace_id)
            .actor(&auth.user_id)
            .resource(&automation.db_id)
            .metadata(json!({ "automationId": automation.id }))
            .ip(auth.ip.clone()),
    );
    Ok(ok(updated.json()))
}

async fn remove(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    let automation = state.db.call(|c| {
        let automation = load(c, &params, &auth.user_id, Role::Editor)?;
        service::remove(c, &automation.id)?;
        Ok(automation)
    })?;
    audit::record(
        &state,
        AuditEntry::new("automation.delete", "database")
            .workspace(&automation.workspace_id)
            .actor(&auth.user_id)
            .resource(&automation.db_id)
            .metadata(json!({ "automationId": automation.id }))
            .ip(auth.ip.clone()),
    );
    Ok(ok(json!({ "deleted": true })))
}

async fn runs(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    state.db.call(|c| {
        let automation = load(c, &params, &auth.user_id, Role::Viewer)?;
        Ok(ok(json!(service::runs(c, &automation.id)?)))
    })
}
