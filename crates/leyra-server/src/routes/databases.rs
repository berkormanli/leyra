//! `/api/v1/databases/*` (port of routes/databases.ts).

use axum::Router;
use axum::extract::State;
use axum::response::Response;
use axum::routing::{get, patch, post};
use leyra_shared::database::ViewConfig;
use leyra_shared::roles::Role;
use serde_json::{Map, Value, json};

use super::{Params, QueryMap, param};
use crate::audit::{self, AuditEntry};
use crate::auth::Auth;
use crate::http::{ApiResult, Body, bad_request, created, ok, require_uuid, require_uuid_str};
use crate::permissions::{self, DatabaseRow};
use crate::state::AppState;
use crate::workspaces::databases::{self as service, DatabasePatch, EntryPatch, NewEntry, PropertyPatch, ViewPatch, entry_json, property_json};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/databases", get(list).post(create))
        .route("/api/v1/databases/{id}", get(read).patch(update).delete(remove))
        .route("/api/v1/databases/{id}/properties", get(list_properties).post(add_property))
        .route("/api/v1/databases/{id}/properties/{propertyId}", patch(update_property).delete(remove_property))
        .route("/api/v1/databases/{id}/entries", get(list_entries).post(add_entry))
        .route("/api/v1/databases/{id}/entries/{entryId}", get(get_entry).patch(update_entry).delete(remove_entry))
        .route("/api/v1/databases/{id}/views", get(list_views).post(upsert_view))
        // POST is the backwards compatible alias used by earlier clients.
        .route("/api/v1/databases/{id}/views/{viewId}", patch(update_view).post(update_view).delete(remove_view))
        .route("/api/v1/databases/{id}/views/{viewId}/select", post(select_view))
}

/// `optionalObject`: absent = `None`, anything but an object = 400.
fn optional_object(body: &Body, name: &str) -> ApiResult<Option<Map<String, Value>>> {
    match body.raw(name) {
        None => Ok(None),
        Some(Value::Object(m)) => Ok(Some(m.clone())),
        Some(_) => Err(bad_request(format!("{name} must be an object"))),
    }
}

fn require_database(state: &AppState, params: &Params, user_id: &str, min: Role) -> ApiResult<(DatabaseRow, Role)> {
    let id = param(params, "id")?;
    state.db.call(|c| permissions::require_database(c, &id, user_id, min))
}

async fn list(State(state): State<AppState>, auth: Auth, query: QueryMap) -> ApiResult<Response> {
    let workspace_id = require_uuid(query.get("workspaceId").map(|s| Value::String(s.clone())).as_ref(), "workspaceId")?;
    state.db.call(|c| {
        permissions::require_workspace_role(c, &workspace_id, &auth.user_id, Role::Viewer)?;
        Ok(ok(json!(service::list(c, &workspace_id)?)))
    })
}

async fn create(State(state): State<AppState>, auth: Auth, body: Body) -> ApiResult<Response> {
    let workspace_id = require_uuid(body.raw("workspaceId"), "workspaceId")?;
    state.db.call(|c| permissions::require_workspace_role(c, &workspace_id, &auth.user_id, Role::Editor))?;
    let name = body.optional_string("name", 200)?;
    let icon = body.optional_string("icon", 16)?;
    let database = service::create(&state, &workspace_id, name.as_deref(), icon)?;
    audit::record(
        &state,
        AuditEntry::new("database.create", "database")
            .workspace(&workspace_id)
            .actor(&auth.user_id)
            .resource(database["id"].as_str().unwrap_or_default())
            .metadata(json!({ "name": database["name"] }))
            .ip(auth.ip.clone()),
    );
    Ok(created(database))
}

/// Everything the database page needs in one round trip.
async fn read(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    let id = param(&params, "id")?;
    state.db.call(|c| {
        let (database, role) = permissions::require_database(c, &id, &auth.user_id, Role::Viewer)?;
        let properties: Vec<Value> = service::list_properties(c, &database.id)?.iter().map(property_json).collect();
        let views = service::list_views_with_preference(c, &auth.user_id, &database.id)?;
        let mut out = database.json();
        out["role"] = json!(role);
        out["properties"] = json!(properties);
        out["views"] = views["views"].clone();
        if let Some(pref) = views.get("preferredViewId") {
            out["preferredViewId"] = pref.clone();
        }
        Ok(ok(out))
    })
}

async fn update(State(state): State<AppState>, auth: Auth, params: Params, body: Body) -> ApiResult<Response> {
    let (database, _) = require_database(&state, &params, &auth.user_id, Role::Editor)?;
    let patch = DatabasePatch {
        name: body.optional_string("name", 200)?,
        icon: if body.raw("icon") == Some(&Value::Null) { Some(None) } else { body.optional_string("icon", 16)?.map(Some) },
        version: body.raw("version").and_then(Value::as_f64),
    };
    let updated = service::update(&state, &database, patch)?;
    audit::record(&state, AuditEntry::new("database.update", "database").workspace(&database.workspace_id).actor(&auth.user_id).resource(&database.id).ip(auth.ip.clone()));
    Ok(ok(updated))
}

async fn remove(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    let (database, _) = require_database(&state, &params, &auth.user_id, Role::Editor)?;
    service::remove(&state, &database)?;
    audit::record(
        &state,
        AuditEntry::new("database.delete", "database")
            .workspace(&database.workspace_id)
            .actor(&auth.user_id)
            .resource(&database.id)
            .metadata(json!({ "name": database.name }))
            .ip(auth.ip.clone()),
    );
    Ok(ok(json!({ "deleted": true })))
}

// ---- properties ----

async fn list_properties(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    let id = param(&params, "id")?;
    state.db.call(|c| {
        let (database, _) = permissions::require_database(c, &id, &auth.user_id, Role::Viewer)?;
        Ok(ok(json!(service::list_properties(c, &database.id)?.iter().map(property_json).collect::<Vec<_>>())))
    })
}

async fn add_property(State(state): State<AppState>, auth: Auth, params: Params, body: Body) -> ApiResult<Response> {
    let (database, _) = require_database(&state, &params, &auth.user_id, Role::Editor)?;
    let name = body.require_string("name", Some(100))?;
    let kind = body.require_string("type", Some(30))?;
    let property = service::add_property(&state, &database.id, &name, &kind, body.raw("config"))?;
    audit::record(
        &state,
        AuditEntry::new("property.create", "database")
            .workspace(&database.workspace_id)
            .actor(&auth.user_id)
            .resource(&database.id)
            .metadata(json!({ "propertyId": property.id, "type": property.kind }))
            .ip(auth.ip.clone()),
    );
    Ok(created(property_json(&property)))
}

async fn update_property(State(state): State<AppState>, auth: Auth, params: Params, body: Body) -> ApiResult<Response> {
    let (database, _) = require_database(&state, &params, &auth.user_id, Role::Editor)?;
    let property_id = param(&params, "propertyId")?;
    let patch = PropertyPatch {
        name: body.optional_string("name", 100)?,
        kind: body.optional_string("type", 30)?,
        config: body.raw("config").cloned(),
        position: body.optional_string("position", 40)?,
    };
    let property = service::update_property(&state, &database.id, &property_id, patch)?;
    audit::record(
        &state,
        AuditEntry::new("property.update", "database")
            .workspace(&database.workspace_id)
            .actor(&auth.user_id)
            .resource(&database.id)
            .metadata(json!({ "propertyId": property.id }))
            .ip(auth.ip.clone()),
    );
    Ok(ok(property_json(&property)))
}

async fn remove_property(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    let (database, _) = require_database(&state, &params, &auth.user_id, Role::Editor)?;
    let property_id = param(&params, "propertyId")?;
    let property = service::remove_property(&state, &database.id, &property_id)?;
    audit::record(
        &state,
        AuditEntry::new("property.delete", "database")
            .workspace(&database.workspace_id)
            .actor(&auth.user_id)
            .resource(&database.id)
            .metadata(json!({ "propertyId": property.id, "name": property.name }))
            .ip(auth.ip.clone()),
    );
    Ok(ok(property_json(&property)))
}

// ---- entries ----

async fn list_entries(State(state): State<AppState>, auth: Auth, params: Params, query: QueryMap) -> ApiResult<Response> {
    let id = param(&params, "id")?;
    let config = match query.get("config").filter(|c| !c.is_empty()) {
        Some(raw) => Some(ViewConfig::from_value(&serde_json::from_str::<Value>(raw).map_err(|_| bad_request("config must be JSON"))?)),
        None => None,
    };
    let view_id = match query.get("viewId").filter(|v| !v.is_empty()) {
        Some(v) => Some(require_uuid_str(v, "viewId")?),
        None => None,
    };
    state.db.call(|c| {
        let (database, _) = permissions::require_database(c, &id, &auth.user_id, Role::Viewer)?;
        let entries = service::list_entries(c, &database.id, view_id.as_deref(), config)?;
        Ok(ok(json!(entries.iter().map(entry_json).collect::<Vec<_>>())))
    })
}

async fn add_entry(State(state): State<AppState>, auth: Auth, params: Params, body: Body) -> ApiResult<Response> {
    let (database, _) = require_database(&state, &params, &auth.user_id, Role::Editor)?;
    let input = NewEntry { title: body.optional_string("title", 500)?, values: optional_object(&body, "values")?, user_id: Some(auth.user_id.clone()), origin: None };
    let entry = service::add_entry(&state, &database.id, input)?;
    audit::record(
        &state,
        AuditEntry::new("entry.create", "database")
            .workspace(&database.workspace_id)
            .actor(&auth.user_id)
            .resource(&database.id)
            .metadata(json!({ "entryId": entry.id }))
            .ip(auth.ip.clone()),
    );
    Ok(created(entry_json(&entry)))
}

async fn get_entry(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    let id = param(&params, "id")?;
    state.db.call(|c| {
        let (database, _) = permissions::require_database(c, &id, &auth.user_id, Role::Viewer)?;
        let entry_id = param(&params, "entryId")?;
        Ok(ok(entry_json(&service::get_entry(c, &database.id, &entry_id)?)))
    })
}

async fn update_entry(State(state): State<AppState>, auth: Auth, params: Params, body: Body) -> ApiResult<Response> {
    let (database, _) = require_database(&state, &params, &auth.user_id, Role::Editor)?;
    let entry_id = param(&params, "entryId")?;
    let patch = EntryPatch { title: body.optional_string("title", 500)?, values: optional_object(&body, "values")?, position: body.optional_string("position", 40)? };
    let entry = service::update_entry(&state, &database.id, &entry_id, patch, None)?;
    audit::record(
        &state,
        AuditEntry::new("entry.update", "database")
            .workspace(&database.workspace_id)
            .actor(&auth.user_id)
            .resource(&database.id)
            .metadata(json!({ "entryId": entry.id }))
            .ip(auth.ip.clone()),
    );
    Ok(ok(entry_json(&entry)))
}

async fn remove_entry(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    let (database, _) = require_database(&state, &params, &auth.user_id, Role::Editor)?;
    let entry_id = param(&params, "entryId")?;
    let removed = service::remove_entry(&state, &database.id, &entry_id)?;
    audit::record(
        &state,
        AuditEntry::new("entry.delete", "database")
            .workspace(&database.workspace_id)
            .actor(&auth.user_id)
            .resource(&database.id)
            .metadata(json!({ "entryId": removed["id"] }))
            .ip(auth.ip.clone()),
    );
    Ok(ok(removed))
}

// ---- views ----

async fn list_views(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    let id = param(&params, "id")?;
    state.db.call(|c| {
        let (database, _) = permissions::require_database(c, &id, &auth.user_id, Role::Viewer)?;
        Ok(ok(service::list_views_with_preference(c, &auth.user_id, &database.id)?))
    })
}

async fn upsert_view(State(state): State<AppState>, auth: Auth, params: Params, body: Body) -> ApiResult<Response> {
    let (database, _) = require_database(&state, &params, &auth.user_id, Role::Editor)?;
    let name = body.require_string("name", Some(100))?;
    let kind = body.require_string("type", Some(20))?;
    let config = optional_object(&body, "config")?.map(Value::Object);
    let view = service::upsert_view(&state, &database.id, &name, &kind, config)?;
    audit::record(
        &state,
        AuditEntry::new("view.save", "database")
            .workspace(&database.workspace_id)
            .actor(&auth.user_id)
            .resource(&database.id)
            .metadata(json!({ "viewId": view["id"] }))
            .ip(auth.ip.clone()),
    );
    Ok(created(view))
}

async fn update_view(State(state): State<AppState>, auth: Auth, params: Params, body: Body) -> ApiResult<Response> {
    let (database, _) = require_database(&state, &params, &auth.user_id, Role::Editor)?;
    let view_id = param(&params, "viewId")?;
    let patch = ViewPatch {
        name: body.optional_string("name", 100)?,
        kind: body.optional_string("type", 20)?,
        config: optional_object(&body, "config")?.map(Value::Object),
    };
    let view = service::update_view(&state, &database.id, &view_id, patch)?;
    audit::record(
        &state,
        AuditEntry::new("view.update", "database")
            .workspace(&database.workspace_id)
            .actor(&auth.user_id)
            .resource(&database.id)
            .metadata(json!({ "viewId": view["id"] }))
            .ip(auth.ip.clone()),
    );
    Ok(ok(view))
}

async fn remove_view(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    let (database, _) = require_database(&state, &params, &auth.user_id, Role::Editor)?;
    let view_id = param(&params, "viewId")?;
    let removed = service::remove_view(&state, &database.id, &view_id)?;
    audit::record(
        &state,
        AuditEntry::new("view.delete", "database")
            .workspace(&database.workspace_id)
            .actor(&auth.user_id)
            .resource(&database.id)
            .metadata(json!({ "viewId": removed["id"] }))
            .ip(auth.ip.clone()),
    );
    Ok(ok(removed))
}

async fn select_view(State(state): State<AppState>, auth: Auth, params: Params) -> ApiResult<Response> {
    let id = param(&params, "id")?;
    state.db.call(|c| {
        let (database, _) = permissions::require_database(c, &id, &auth.user_id, Role::Viewer)?;
        let view_id = param(&params, "viewId")?;
        Ok(ok(service::set_user_preferred_view(c, &auth.user_id, &database.id, &view_id)?))
    })
}
