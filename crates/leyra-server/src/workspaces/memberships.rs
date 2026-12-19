//! Workspace members (port of modules/workspaces/memberships.ts).

use leyra_shared::roles::{Role, has_role};
use crate::db::{Connection, params};
use serde_json::{Value, json};

use crate::auth::service::{UserRow, find_by_email, find_by_id, insert_user, normalize_email};
use crate::db::{self, optional};
use crate::http::{ApiResult, bad_request, conflict, forbidden, not_found};

fn membership_json(r: &crate::db::Row) -> rusqlite::Result<Value> {
    Ok(json!({
        "id": r.get::<_, String>("id")?,
        "workspaceId": r.get::<_, String>("workspace_id")?,
        "userId": r.get::<_, String>("user_id")?,
        "role": r.get::<_, String>("role")?,
        "createdAt": r.get::<_, String>("created_at")?,
    }))
}

const MEMBERSHIP_COLUMNS: &str = "id, workspace_id, user_id, role, created_at";

pub fn list(conn: &Connection, workspace_id: &str) -> ApiResult<Vec<Value>> {
    let mut stmt = conn.prepare(
        "SELECT m.id, m.role, m.user_id, u.email, u.name, m.created_at FROM memberships m JOIN users u ON u.id = m.user_id
         WHERE m.workspace_id = ?1 ORDER BY m.created_at",
    )?;
    let rows = stmt.query_map([workspace_id], |r| {
        Ok(json!({
            "id": r.get::<_, String>(0)?,
            "role": r.get::<_, String>(1)?,
            "userId": r.get::<_, String>(2)?,
            "email": r.get::<_, String>(3)?,
            "name": r.get::<_, Option<String>>(4)?,
            "createdAt": r.get::<_, String>(5)?,
        }))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn get(conn: &Connection, workspace_id: &str, user_id: &str) -> ApiResult<Option<Value>> {
    optional(conn.query_row(
        &format!("SELECT {MEMBERSHIP_COLUMNS} FROM memberships WHERE workspace_id = ?1 AND user_id = ?2"),
        params![workspace_id, user_id],
        membership_json,
    ))
}

/// Resolves an invitee by id or email; unknown emails get a passwordless account (magic-link sign-in).
pub fn resolve_user(conn: &Connection, user_id: Option<&str>, email: Option<&str>) -> ApiResult<UserRow> {
    if let Some(id) = user_id {
        return find_by_id(conn, id)?.ok_or_else(|| not_found("user"));
    }
    let Some(email) = email else { return Err(bad_request("userId or email required")) };
    let email = normalize_email(email)?;
    if let Some(existing) = find_by_email(conn, &email)? {
        return Ok(existing);
    }
    insert_user(conn, &email, None, None)
}

fn assert_can_assign(actor_role: Role, role: Role) -> ApiResult<()> {
    if role == Role::Owner && actor_role != Role::Owner {
        return Err(forbidden("only owners can grant the owner role"));
    }
    Ok(())
}

fn owner_count(conn: &Connection, workspace_id: &str) -> ApiResult<i64> {
    Ok(conn.query_row("SELECT count(*) FROM memberships WHERE workspace_id = ?1 AND role = 'owner'", [workspace_id], |r| r.get(0))?)
}

pub fn invite(conn: &Connection, workspace_id: &str, actor_role: Role, user_id: Option<&str>, email: Option<&str>, role: Option<&str>) -> ApiResult<Value> {
    let role = match role {
        None => Role::Editor,
        Some(r) => Role::parse(r).ok_or_else(|| bad_request("invalid role"))?,
    };
    assert_can_assign(actor_role, role)?;
    let user = resolve_user(conn, user_id, email)?;
    if get(conn, workspace_id, &user.id)?.is_some() {
        return Err(conflict("user is already a member"));
    }
    let mut inserted = conn.query_row(
        &format!("INSERT INTO memberships (id, workspace_id, user_id, role, created_at) VALUES (?1, ?2, ?3, ?4, ?5) RETURNING {MEMBERSHIP_COLUMNS}"),
        params![db::new_id(), workspace_id, user.id, role.as_str(), db::now()],
        membership_json,
    )?;
    inserted["email"] = json!(user.email);
    inserted["name"] = json!(user.name);
    Ok(inserted)
}

pub fn change_role(conn: &Connection, workspace_id: &str, actor_role: Role, user_id: &str, role: &str) -> ApiResult<Value> {
    let role = Role::parse(role).ok_or_else(|| bad_request("invalid role"))?;
    let target = get(conn, workspace_id, user_id)?.ok_or_else(|| not_found("member"))?;
    let target_is_owner = target["role"] == "owner";
    if target_is_owner && actor_role != Role::Owner {
        return Err(forbidden("only owners can change an owner's role"));
    }
    assert_can_assign(actor_role, role)?;
    if target_is_owner && role != Role::Owner && owner_count(conn, workspace_id)? <= 1 {
        return Err(conflict("a workspace needs at least one owner"));
    }
    Ok(conn.query_row(
        &format!("UPDATE memberships SET role = ?1 WHERE workspace_id = ?2 AND user_id = ?3 RETURNING {MEMBERSHIP_COLUMNS}"),
        params![role.as_str(), workspace_id, user_id],
        membership_json,
    )?)
}

/// Admins remove others; anyone can leave. The last owner cannot leave.
pub fn remove(conn: &Connection, workspace_id: &str, actor_id: &str, actor_role: Role, user_id: &str) -> ApiResult<Value> {
    let target = get(conn, workspace_id, user_id)?.ok_or_else(|| not_found("member"))?;
    let is_self = actor_id == user_id;
    let target_is_owner = target["role"] == "owner";
    if !is_self && !has_role(Some(actor_role), Role::Admin) {
        return Err(forbidden("requires admin role"));
    }
    if !is_self && target_is_owner && actor_role != Role::Owner {
        return Err(forbidden("only owners can remove owners"));
    }
    if target_is_owner && owner_count(conn, workspace_id)? <= 1 {
        return Err(conflict("a workspace needs at least one owner"));
    }
    Ok(conn.query_row(
        &format!("DELETE FROM memberships WHERE workspace_id = ?1 AND user_id = ?2 RETURNING {MEMBERSHIP_COLUMNS}"),
        params![workspace_id, user_id],
        membership_json,
    )?)
}
