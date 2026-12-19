//! Workspace RBAC with resource-level grants (port of modules/permissions/service.ts).
//!
//! Effective role on a page = max(workspace membership role, grants on the page or any ancestor).
//! Callers with no access at all get 404 (existence is not leaked); insufficient roles get 403.

use leyra_shared::roles::{Role, has_role, max_role};
use crate::db::{Connection, params};
use serde_json::{Value, json};

use crate::db::{self, optional, placeholders};
use crate::http::{ApiResult, forbidden, not_found};

const MAX_PAGE_DEPTH: usize = 32;

/// The `pages` row as the Bun API returned it (without the Yjs snapshot).
#[derive(Debug, Clone)]
pub struct PageRow {
    pub id: String,
    pub workspace_id: String,
    pub parent_id: Option<String>,
    pub title: String,
    pub icon: Option<String>,
    pub position: String,
    pub version: i64,
    pub archived_at: Option<String>,
    pub created_by: Option<String>,
    pub updated_at: String,
    pub created_at: String,
}

pub const PAGE_COLUMNS: &str = "id, workspace_id, parent_id, title, icon, position, version, archived_at, created_by, updated_at, created_at";

impl PageRow {
    pub fn from_row(r: &crate::db::Row) -> rusqlite::Result<PageRow> {
        Ok(PageRow {
            id: r.get("id")?,
            workspace_id: r.get("workspace_id")?,
            parent_id: r.get("parent_id")?,
            title: r.get("title")?,
            icon: r.get("icon")?,
            position: r.get("position")?,
            version: r.get("version")?,
            archived_at: r.get("archived_at")?,
            created_by: r.get("created_by")?,
            updated_at: r.get("updated_at")?,
            created_at: r.get("created_at")?,
        })
    }

    /// camelCase JSON, like drizzle's row objects.
    pub fn json(&self) -> Value {
        json!({
            "id": self.id,
            "workspaceId": self.workspace_id,
            "parentId": self.parent_id,
            "title": self.title,
            "icon": self.icon,
            "position": self.position,
            "version": self.version,
            "archivedAt": self.archived_at,
            "createdBy": self.created_by,
            "updatedAt": self.updated_at,
            "createdAt": self.created_at,
        })
    }
}

pub fn get_page(conn: &Connection, id: &str) -> ApiResult<Option<PageRow>> {
    optional(conn.query_row(&format!("SELECT {PAGE_COLUMNS} FROM pages WHERE id = ?1"), [id], PageRow::from_row))
}

/// The `databases` row (without the snapshot).
#[derive(Debug, Clone)]
pub struct DatabaseRow {
    pub id: String,
    pub workspace_id: String,
    pub name: String,
    pub icon: Option<String>,
    pub version: i64,
    pub archived_at: Option<String>,
    /// The Yjs snapshot JSON (`{state, seq, updatedAt}`) or null, returned like drizzle's full row.
    pub snapshot: Value,
    pub updated_at: String,
    pub created_at: String,
}

pub const DATABASE_COLUMNS: &str = "id, workspace_id, name, icon, version, archived_at, snapshot, updated_at, created_at";

impl DatabaseRow {
    pub fn from_row(r: &crate::db::Row) -> rusqlite::Result<DatabaseRow> {
        Ok(DatabaseRow {
            id: r.get("id")?,
            workspace_id: r.get("workspace_id")?,
            name: r.get("name")?,
            icon: r.get("icon")?,
            version: r.get("version")?,
            archived_at: r.get("archived_at")?,
            snapshot: db::json_col(r.get("snapshot")?),
            updated_at: r.get("updated_at")?,
            created_at: r.get("created_at")?,
        })
    }

    pub fn json(&self) -> Value {
        json!({
            "id": self.id,
            "workspaceId": self.workspace_id,
            "name": self.name,
            "icon": self.icon,
            "version": self.version,
            "archivedAt": self.archived_at,
            "snapshot": self.snapshot,
            "updatedAt": self.updated_at,
            "createdAt": self.created_at,
        })
    }
}

pub fn get_database(conn: &Connection, id: &str) -> ApiResult<Option<DatabaseRow>> {
    optional(conn.query_row(&format!("SELECT {DATABASE_COLUMNS} FROM databases WHERE id = ?1"), [id], DatabaseRow::from_row))
}

pub fn workspace_role(conn: &Connection, workspace_id: &str, user_id: &str) -> ApiResult<Option<Role>> {
    let role: Option<String> = optional(conn.query_row(
        "SELECT role FROM memberships WHERE workspace_id = ?1 AND user_id = ?2",
        params![workspace_id, user_id],
        |r| r.get(0),
    ))?;
    Ok(role.and_then(|r| Role::parse(&r)))
}

pub fn require_workspace_role(conn: &Connection, workspace_id: &str, user_id: &str, min: Role) -> ApiResult<Role> {
    let role = workspace_role(conn, workspace_id, user_id)?.ok_or_else(|| not_found("workspace"))?;
    if !has_role(Some(role), min) {
        return Err(forbidden(format!("requires {min} role")));
    }
    Ok(role)
}

fn grants_for(conn: &Connection, user_id: &str, resource_type: &str, ids: &[String]) -> ApiResult<Option<Role>> {
    if ids.is_empty() {
        return Ok(None);
    }
    let sql = format!("SELECT role FROM permissions WHERE user_id = ? AND resource_type = ? AND resource_id IN ({})", placeholders(ids.len()));
    let mut stmt = conn.prepare(&sql)?;
    let mut values: Vec<&dyn rusqlite::ToSql> = vec![&user_id, &resource_type];
    for id in ids {
        values.push(id);
    }
    let roles = stmt.query_map(values.as_slice(), |r| r.get::<_, String>(0))?;
    let mut acc = None;
    for role in roles {
        acc = max_role(acc, Role::parse(&role?));
    }
    Ok(acc)
}

pub fn page_role(conn: &Connection, page: &PageRow, user_id: &str) -> ApiResult<Option<Role>> {
    let membership = workspace_role(conn, &page.workspace_id, user_id)?;
    if membership == Some(Role::Owner) {
        return Ok(membership);
    }
    let mut chain = vec![page.id.clone()];
    let mut parent_id = page.parent_id.clone();
    while let Some(pid) = parent_id {
        if chain.len() >= MAX_PAGE_DEPTH {
            break;
        }
        chain.push(pid.clone());
        parent_id = optional(conn.query_row("SELECT parent_id FROM pages WHERE id = ?1", [&pid], |r| r.get::<_, Option<String>>(0)))?.flatten();
    }
    Ok(max_role(membership, grants_for(conn, user_id, "page", &chain)?))
}

pub fn require_page(conn: &Connection, page_id: &str, user_id: &str, min: Role) -> ApiResult<(PageRow, Role)> {
    let page = get_page(conn, page_id)?.ok_or_else(|| not_found("page"))?;
    let role = page_role(conn, &page, user_id)?.ok_or_else(|| not_found("page"))?;
    if !has_role(Some(role), min) {
        return Err(forbidden(format!("requires {min} role")));
    }
    Ok((page, role))
}

pub fn database_role(conn: &Connection, database: &DatabaseRow, user_id: &str) -> ApiResult<Option<Role>> {
    let membership = workspace_role(conn, &database.workspace_id, user_id)?;
    Ok(max_role(membership, grants_for(conn, user_id, "database", std::slice::from_ref(&database.id))?))
}

pub fn require_database(conn: &Connection, db_id: &str, user_id: &str, min: Role) -> ApiResult<(DatabaseRow, Role)> {
    let database = get_database(conn, db_id)?.ok_or_else(|| not_found("database"))?;
    let role = database_role(conn, &database, user_id)?.ok_or_else(|| not_found("database"))?;
    if !has_role(Some(role), min) {
        return Err(forbidden(format!("requires {min} role")));
    }
    Ok((database, role))
}

/// Workspaces the user belongs to (search/permission filtering).
pub fn workspace_ids(conn: &Connection, user_id: &str) -> ApiResult<Vec<String>> {
    let mut stmt = conn.prepare("SELECT workspace_id FROM memberships WHERE user_id = ?1")?;
    let rows = stmt.query_map([user_id], |r| r.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Resources shared directly with the user (guests outside the workspace): (page ids, database ids).
pub fn granted_resource_ids(conn: &Connection, user_id: &str) -> ApiResult<(Vec<String>, Vec<String>)> {
    let mut stmt = conn.prepare("SELECT resource_type, resource_id FROM permissions WHERE user_id = ?1 AND resource_type IN ('page', 'database') AND resource_id IS NOT NULL")?;
    let rows = stmt.query_map([user_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let (mut pages, mut dbs) = (vec![], vec![]);
    for row in rows {
        let (kind, id) = row?;
        if kind == "page" { pages.push(id) } else { dbs.push(id) }
    }
    Ok((pages, dbs))
}

pub fn list_grants(conn: &Connection, resource_type: &str, resource_id: &str) -> ApiResult<Vec<Value>> {
    let mut stmt = conn.prepare(
        "SELECT p.id, p.user_id, p.role, u.email, u.name, p.created_at FROM permissions p JOIN users u ON u.id = p.user_id
         WHERE p.resource_type = ?1 AND p.resource_id = ?2",
    )?;
    let rows = stmt.query_map(params![resource_type, resource_id], |r| {
        Ok(json!({
            "id": r.get::<_, String>(0)?,
            "userId": r.get::<_, String>(1)?,
            "role": r.get::<_, String>(2)?,
            "email": r.get::<_, String>(3)?,
            "name": r.get::<_, Option<String>>(4)?,
            "createdAt": r.get::<_, String>(5)?,
        }))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn grant_json(r: &crate::db::Row) -> rusqlite::Result<Value> {
    Ok(json!({
        "id": r.get::<_, String>("id")?,
        "workspaceId": r.get::<_, String>("workspace_id")?,
        "userId": r.get::<_, String>("user_id")?,
        "resourceType": r.get::<_, String>("resource_type")?,
        "resourceId": r.get::<_, Option<String>>("resource_id")?,
        "role": r.get::<_, String>("role")?,
        "createdAt": r.get::<_, String>("created_at")?,
    }))
}

pub fn grant(conn: &Connection, workspace_id: &str, resource_type: &str, resource_id: &str, user_id: &str, role: Role) -> ApiResult<Value> {
    Ok(conn.query_row(
        "INSERT INTO permissions (id, workspace_id, resource_type, resource_id, user_id, role, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT (user_id, resource_type, resource_id) DO UPDATE SET role = excluded.role
         RETURNING id, workspace_id, user_id, resource_type, resource_id, role, created_at",
        params![db::new_id(), workspace_id, resource_type, resource_id, user_id, role.as_str(), db::now()],
        grant_json,
    )?)
}

pub fn revoke(conn: &Connection, resource_type: &str, resource_id: &str, user_id: &str) -> ApiResult<Option<Value>> {
    optional(conn.query_row(
        "DELETE FROM permissions WHERE resource_type = ?1 AND resource_id = ?2 AND user_id = ?3
         RETURNING id, workspace_id, user_id, resource_type, resource_id, role, created_at",
        params![resource_type, resource_id, user_id],
        grant_json,
    ))
}
