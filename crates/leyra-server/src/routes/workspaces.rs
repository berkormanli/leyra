//! `/api/v1/workspaces/*` (port of routes/workspaces.ts).

use std::collections::HashMap;

use axum::Router;
use axum::extract::State;
use axum::response::Response;
use axum::routing::{delete, get, post};
use leyra_shared::roles::Role;
use serde_json::{Value, json};

use super::{Params, QueryMap, param};
use crate::audit::{self, AuditEntry};
use crate::auth::Auth;
use crate::events::RoomNotice;
use crate::http::{ApiResult, Body, bad_request, created, not_found, ok, optional_int_str};
use crate::permissions;
use crate::state::AppState;
use crate::workspaces::{databases, memberships, pages, workspaces};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/workspaces", get(list).post(create))
        .route("/api/v1/workspaces/{id}", get(read).patch(update).delete(remove))
        .route("/api/v1/workspaces/{id}/tree", get(tree))
        .route("/api/v1/workspaces/{id}/members", get(members).post(invite))
        .route("/api/v1/workspaces/{id}/members/{userId}/role", post(change_role))
        .route("/api/v1/workspaces/{id}/members/{userId}", delete(remove_member))
        .route("/api/v1/workspaces/{id}/audit", get(audit_log))
        .route("/api/v1/workspaces/{id}/templates", get(templates).post(create_template))
        .route("/api/v1/workspaces/{id}/templates/{templateId}", delete(remove_template))
        .route("/api/v1/workspaces/{id}/trash", get(trash))
}

async fn list(State(state): State<AppState>, auth: Auth) -> ApiResult<Response> {
    Ok(ok(json!(state.db.call(|c| workspaces::list_for_user(c, &auth.user_id))?)))
}

async fn create(State(state): State<AppState>, auth: Auth, body: Body) -> ApiResult<Response> {
    let name = body.require_string("name", Some(80))?;
    let slug = body.optional_string("slug", 48)?;
    let workspace = workspaces::create(&state, &name, &auth.user_id, slug.as_deref())?;
    let id = workspace["id"].as_str().unwrap_or_default().to_string();
    audit::record(&state, AuditEntry::new("workspace.create", "workspace").workspace(&id).actor(&auth.user_id).resource(&id).ip(auth.ip.clone()));
    Ok(created(workspace))
}

async fn read(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    let id = param(&params, "id")?;
    let (role, workspace) = state.db.call(|c| {
        let role = permissions::require_workspace_role(c, &id, &auth.user_id, Role::Viewer)?;
        Ok((role, workspaces::get(c, &id)?))
    })?;
    let mut workspace = workspace.ok_or_else(|| not_found("workspace"))?;
    workspace["role"] = json!(role);
    Ok(ok(workspace))
}

/// Sidebar payload: page tree + databases in one call.
async fn tree(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    let id = param(&params, "id")?;
    state.db.call(|c| {
        let role = permissions::require_workspace_role(c, &id, &auth.user_id, Role::Viewer)?;
        Ok(ok(json!({ "role": role, "pages": pages::list(c, &id, false)?, "databases": databases::list(c, &id)? })))
    })
}

async fn update(State(state): State<AppState>, auth: Auth, params: Params, body: Body) -> ApiResult<Response> {
    let id = param(&params, "id")?;
    let name = body.optional_string("name", 80)?;
    let updated = state.db.call(|c| {
        permissions::require_workspace_role(c, &id, &auth.user_id, Role::Admin)?;
        workspaces::update(c, &id, name)
    })?;
    audit::record(&state, AuditEntry::new("workspace.update", "workspace").workspace(&id).actor(&auth.user_id).resource(&id).metadata(json!({ "name": updated["name"] })).ip(auth.ip.clone()));
    state.notify_room(RoomNotice::changed(format!("workspace:{id}"), "workspace.updated", None));
    Ok(ok(updated))
}

async fn remove(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    let id = param(&params, "id")?;
    state.db.call(|c| {
        permissions::require_workspace_role(c, &id, &auth.user_id, Role::Owner)?;
        workspaces::remove(c, &id)
    })?;
    audit::record(&state, AuditEntry::new("workspace.delete", "workspace").actor(&auth.user_id).resource(&id).ip(auth.ip.clone()));
    Ok(ok(json!({ "deleted": true })))
}

async fn members(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    let id = param(&params, "id")?;
    state.db.call(|c| {
        permissions::require_workspace_role(c, &id, &auth.user_id, Role::Viewer)?;
        Ok(ok(json!(memberships::list(c, &id)?)))
    })
}

async fn invite(State(state): State<AppState>, auth: Auth, params: Params, body: Body) -> ApiResult<Response> {
    let id = param(&params, "id")?;
    let user_id = body.optional_uuid("userId")?;
    let email = body.optional_string("email", 254)?;
    let role = body.optional_string("role", 20)?;
    let member = state.db.tx(|tx| {
        let actor_role = permissions::require_workspace_role(tx, &id, &auth.user_id, Role::Admin)?;
        memberships::invite(tx, &id, actor_role, user_id.as_deref(), email.as_deref(), role.as_deref())
    })?;
    audit::record(
        &state,
        AuditEntry::new("member.invite", "membership")
            .workspace(&id)
            .actor(&auth.user_id)
            .resource(member["userId"].as_str().unwrap_or_default())
            .metadata(json!({ "role": member["role"], "email": member["email"] }))
            .ip(auth.ip.clone()),
    );
    Ok(created(member))
}

async fn change_role(State(state): State<AppState>, auth: Auth, params: Params, body: Body) -> ApiResult<Response> {
    let id = param(&params, "id")?;
    let user_id = param(&params, "userId")?;
    let updated = state.db.tx(|tx| {
        let actor_role = permissions::require_workspace_role(tx, &id, &auth.user_id, Role::Admin)?;
        let role = body.require_string("role", Some(20))?;
        memberships::change_role(tx, &id, actor_role, &user_id, &role)
    })?;
    audit::record(&state, AuditEntry::new("member.role_change", "membership").workspace(&id).actor(&auth.user_id).resource(&user_id).metadata(json!({ "role": updated["role"] })).ip(auth.ip.clone()));
    Ok(ok(updated))
}

async fn remove_member(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    let id = param(&params, "id")?;
    let user_id = param(&params, "userId")?;
    let removed = state.db.tx(|tx| {
        let actor_role = permissions::require_workspace_role(tx, &id, &auth.user_id, Role::Viewer)?;
        memberships::remove(tx, &id, &auth.user_id, actor_role, &user_id)
    })?;
    let action = if user_id == auth.user_id { "member.leave" } else { "member.remove" };
    audit::record(&state, AuditEntry::new(action, "membership").workspace(&id).actor(&auth.user_id).resource(&user_id).ip(auth.ip.clone()));
    Ok(ok(removed))
}

async fn audit_log(State(state): State<AppState>, auth: Auth, params: Params, query: QueryMap) -> ApiResult<Response> {
    let id = param(&params, "id")?;
    let q: &HashMap<String, String> = &query;
    state.db.call(|c| {
        permissions::require_workspace_role(c, &id, &auth.user_id, Role::Admin)?;
        let before = match q.get("before").filter(|s| !s.is_empty()) {
            Some(b) => Some(crate::db::iso(crate::db::parse_time(b).ok_or_else(|| bad_request("before must be a date"))?)),
            None => None,
        };
        let limit = optional_int_str(q.get("limit"), "limit", 1, 200)?;
        Ok(ok(json!(audit::list(c, &id, limit, before)?)))
    })
}

async fn templates(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    let id = param(&params, "id")?;
    state.db.call(|c| {
        permissions::require_workspace_role(c, &id, &auth.user_id, Role::Viewer)?;
        Ok(ok(json!(crate::templates::list(c, &id)?)))
    })
}

async fn create_template(State(state): State<AppState>, auth: Auth, params: Params, body: Body) -> ApiResult<Response> {
    let id = param(&params, "id")?;
    let page_id = body.optional_uuid("pageId")?;
    let page = state.db.call(|c| {
        permissions::require_workspace_role(c, &id, &auth.user_id, Role::Editor)?;
        let Some(page_id) = page_id else { return Err(bad_request("pageId required")) };
        let (page, _) = permissions::require_page(c, &page_id, &auth.user_id, Role::Viewer)?;
        if page.workspace_id != id {
            return Err(bad_request("page belongs to another workspace"));
        }
        Ok(page)
    })?;
    let template = crate::templates::create_from_page(&state, &id, &page, body.optional_string("name", 100)?, body.optional_string("description", 500)?, &auth.user_id)?;
    audit::record(&state, AuditEntry::new("template.create", "template").workspace(&id).actor(&auth.user_id).resource(template["id"].as_str().unwrap_or_default()).ip(auth.ip.clone()));
    Ok(created(template))
}

async fn remove_template(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    let id = param(&params, "id")?;
    let template_id = param(&params, "templateId")?;
    let removed = state.db.call(|c| {
        permissions::require_workspace_role(c, &id, &auth.user_id, Role::Editor)?;
        crate::templates::remove(c, &id, &template_id)
    })?;
    audit::record(&state, AuditEntry::new("template.delete", "template").workspace(&id).actor(&auth.user_id).resource(&template_id).ip(auth.ip.clone()));
    Ok(ok(removed))
}

/// Only the top-most archived page of each archived subtree.
async fn trash(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    let id = param(&params, "id")?;
    state.db.call(|c| {
        permissions::require_workspace_role(c, &id, &auth.user_id, Role::Viewer)?;
        let archived = pages::list(c, &id, true)?;
        let ids: std::collections::HashSet<String> = archived.iter().filter_map(|p| p["id"].as_str().map(str::to_string)).collect();
        let top: Vec<Value> = archived.into_iter().filter(|p| p["parentId"].as_str().is_none_or(|pid| !ids.contains(pid))).collect();
        Ok(ok(json!(top)))
    })
}
