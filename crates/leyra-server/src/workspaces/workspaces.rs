//! Workspace provisioning (port of modules/workspaces/workspaces.ts).

use rand::Rng as _;
use crate::db::{Connection, params};
use serde_json::{Value, json};

use crate::db::{self, optional};
use crate::http::{ApiResult, bad_request, conflict, not_found, slugify};
use crate::state::AppState;

fn slug_ok(slug: &str) -> bool {
    // ^[a-z0-9](?:[a-z0-9-]{0,46}[a-z0-9])?$
    let b = slug.as_bytes();
    let edge = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    !b.is_empty() && b.len() <= 48 && edge(b[0]) && edge(b[b.len() - 1]) && b.iter().all(|&c| edge(c) || c == b'-')
}

fn row_json(r: &crate::db::Row) -> rusqlite::Result<Value> {
    Ok(json!({
        "id": r.get::<_, String>("id")?,
        "name": r.get::<_, String>("name")?,
        "slug": r.get::<_, String>("slug")?,
        "createdAt": r.get::<_, String>("created_at")?,
    }))
}

pub fn get(conn: &Connection, id: &str) -> ApiResult<Option<Value>> {
    optional(conn.query_row("SELECT id, name, slug, created_at FROM workspaces WHERE id = ?1", [id], row_json))
}

pub fn get_by_slug(conn: &Connection, slug: &str) -> ApiResult<Option<Value>> {
    optional(conn.query_row("SELECT id, name, slug, created_at FROM workspaces WHERE slug = ?1", [slug], row_json))
}

fn unique_slug(conn: &Connection, base: &str) -> ApiResult<String> {
    for i in 0..20 {
        let candidate = if i == 0 {
            base.to_string()
        } else {
            let suffix: String = (0..5).map(|_| char::from_digit(rand::thread_rng().gen_range(0..36), 36).unwrap()).collect();
            format!("{}-{suffix}", base.chars().take(40).collect::<String>())
        };
        if get_by_slug(conn, &candidate)?.is_none() {
            return Ok(candidate);
        }
    }
    Ok(format!("{}-{}", base.chars().take(30).collect::<String>(), &db::new_id()[..8]))
}

/// Creates the workspace, the owner membership and a "Getting started" page.
/// An explicit slug that is taken returns 409.
pub fn create(state: &AppState, name: &str, owner_id: &str, requested_slug: Option<&str>) -> ApiResult<Value> {
    let trimmed = name.trim().to_string();
    if trimmed.is_empty() || trimmed.encode_utf16().count() > 80 {
        return Err(bad_request("name must be 1-80 characters"));
    }
    let mut workspace = state.db.tx(|tx| {
        let slug = match requested_slug {
            Some(s) => {
                let s = s.to_lowercase();
                if !slug_ok(&s) {
                    return Err(bad_request("slug may contain lowercase letters, digits and dashes"));
                }
                if get_by_slug(tx, &s)?.is_some() {
                    return Err(conflict("slug already taken"));
                }
                s
            }
            None => unique_slug(tx, &slugify(&trimmed))?,
        };
        let id = db::new_id();
        let now = db::now();
        tx.execute("INSERT INTO workspaces (id, name, slug, created_at) VALUES (?1, ?2, ?3, ?4)", params![id, trimmed, slug, now])?;
        tx.execute(
            "INSERT INTO memberships (id, workspace_id, user_id, role, created_at) VALUES (?1, ?2, ?3, 'owner', ?4)",
            params![db::new_id(), id, owner_id, now],
        )?;
        Ok(json!({ "id": id, "name": trimmed, "slug": slug, "createdAt": now }))
    })?;
    let workspace_id = workspace["id"].as_str().unwrap_or_default().to_string();
    let blocks = vec![
        json!({ "type": "heading", "props": { "text": format!("Welcome to {trimmed}"), "level": 1 } }),
        json!({ "type": "paragraph", "props": { "text": "Type / for commands, or start writing." } }),
        json!({ "type": "todo", "props": { "text": "Create your first page", "done": false } }),
        json!({ "type": "todo", "props": { "text": "Invite a teammate", "done": false } }),
    ];
    let page = super::pages::create(
        state,
        super::pages::CreatePage {
            workspace_id: workspace_id.clone(),
            title: Some("Getting started".into()),
            icon: Some("👋".into()),
            user_id: owner_id.into(),
            blocks: Some(blocks),
            ..Default::default()
        },
    )?;
    workspace["role"] = json!("owner");
    workspace["defaultPageId"] = page["id"].clone();
    Ok(workspace)
}

pub fn list_for_user(conn: &Connection, user_id: &str) -> ApiResult<Vec<Value>> {
    let mut stmt = conn.prepare(
        "SELECT w.id, w.name, w.slug, w.created_at, m.role,
                (SELECT count(*) FROM memberships m2 WHERE m2.workspace_id = w.id) AS member_count
         FROM memberships m JOIN workspaces w ON w.id = m.workspace_id
         WHERE m.user_id = ?1 ORDER BY w.created_at",
    )?;
    let rows = stmt.query_map([user_id], |r| {
        Ok(json!({
            "id": r.get::<_, String>(0)?,
            "name": r.get::<_, String>(1)?,
            "slug": r.get::<_, String>(2)?,
            "createdAt": r.get::<_, String>(3)?,
            "role": r.get::<_, String>(4)?,
            "memberCount": r.get::<_, i64>(5)?,
        }))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn update(conn: &Connection, id: &str, name: Option<String>) -> ApiResult<Value> {
    if let Some(n) = &name {
        if n.trim().is_empty() || n.encode_utf16().count() > 80 {
            return Err(bad_request("name must be 1-80 characters"));
        }
    }
    let name = name.map(|n| n.trim().to_string());
    optional(conn.query_row(
        "UPDATE workspaces SET name = COALESCE(?1, name) WHERE id = ?2 RETURNING id, name, slug, created_at",
        params![name, id],
        row_json,
    ))?
    .ok_or_else(|| not_found("workspace"))
}

pub fn remove(conn: &Connection, id: &str) -> ApiResult<Option<Value>> {
    optional(conn.query_row("DELETE FROM workspaces WHERE id = ?1 RETURNING id, name, slug, created_at", [id], row_json))
}
