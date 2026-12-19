//! Accounts and sessions (port of modules/auth/service.ts): password + magic-link sign-in,
//! rotating refresh tokens with reuse detection, profile changes.

use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString, rand_core::OsRng};
use argon2::Argon2;
use crate::db::{Connection, params};
use serde::Serialize;
use serde_json::{Value, json};

use super::tokens::{create_opaque_token, hash_token, sign_access_token};
use crate::db::{self, optional};
use crate::http::{ApiError, ApiResult, bad_request, conflict, unauthorized};
use crate::state::AppState;

#[derive(Debug, Clone, Serialize)]
pub struct PublicUser {
    pub id: String,
    pub email: String,
    pub name: Option<String>,
}

impl PublicUser {
    pub fn json(&self) -> Value {
        json!({ "id": self.id, "email": self.email, "name": self.name })
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IssuedTokens {
    pub token: String,
    pub refresh: String,
    pub expires_in: i64,
    pub user: PublicUser,
}

#[derive(Debug, Clone)]
pub struct UserRow {
    pub id: String,
    pub email: String,
    pub name: Option<String>,
    pub password_hash: Option<String>,
}

impl UserRow {
    pub fn public(&self) -> PublicUser {
        PublicUser { id: self.id.clone(), email: self.email.clone(), name: self.name.clone() }
    }
}

/// Port of `normalizeEmail`: trimmed, lowercase, `x@y.z`, at most 254 chars.
pub fn normalize_email(email: &str) -> ApiResult<String> {
    let normalized = email.trim().to_lowercase();
    let valid = {
        let parts: Vec<&str> = normalized.split('@').collect();
        parts.len() == 2
            && !parts[0].is_empty()
            && !normalized.chars().any(char::is_whitespace)
            && parts[1].split('.').count() >= 2
            && {
                let dot = parts[1].rfind('.').unwrap_or(0);
                dot > 0 && dot < parts[1].len() - 1
            }
    };
    if !valid || normalized.len() > 254 {
        return Err(bad_request("valid email required"));
    }
    Ok(normalized)
}

fn user_from_row(r: &crate::db::Row) -> rusqlite::Result<UserRow> {
    Ok(UserRow { id: r.get("id")?, email: r.get("email")?, name: r.get("name")?, password_hash: r.get("password_hash")? })
}

pub fn find_by_email(conn: &Connection, email: &str) -> ApiResult<Option<UserRow>> {
    optional(conn.query_row("SELECT id, email, name, password_hash FROM users WHERE email = ?1", [email], user_from_row))
}

pub fn find_by_id(conn: &Connection, id: &str) -> ApiResult<Option<UserRow>> {
    optional(conn.query_row("SELECT id, email, name, password_hash FROM users WHERE id = ?1", [id], user_from_row))
}

/// Creates a user (passwordless when `password_hash` is None). Name defaults to the email's local part.
pub fn insert_user(conn: &Connection, email: &str, name: Option<&str>, password_hash: Option<&str>) -> ApiResult<UserRow> {
    let id = db::new_id();
    let name = name.map(str::to_string).unwrap_or_else(|| email.split('@').next().unwrap_or(email).to_string());
    conn.execute(
        "INSERT INTO users (id, email, name, password_hash, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![id, email, name, password_hash, db::now()],
    )?;
    Ok(UserRow { id, email: email.into(), name: Some(name), password_hash: password_hash.map(str::to_string) })
}

pub fn hash_password(password: &str) -> ApiResult<String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default().hash_password(password.as_bytes(), &salt).map(|h| h.to_string()).map_err(|e| ApiError::internal(format!("hash: {e}")))
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash).map(|parsed| Argon2::default().verify_password(password.as_bytes(), &parsed).is_ok()).unwrap_or(false)
}

fn assert_password(state: &AppState, password: &str) -> ApiResult<()> {
    let min = state.config.auth.min_password_length;
    if password.encode_utf16().count() < min {
        return Err(bad_request(format!("password must be at least {min} characters")));
    }
    if password.encode_utf16().count() > 512 {
        return Err(bad_request("password too long"));
    }
    Ok(())
}

fn issue_tokens(state: &AppState, conn: &Connection, user: &PublicUser, family_id: Option<&str>, user_agent: Option<&str>) -> ApiResult<IssuedTokens> {
    let auth = &state.config.auth;
    let token = sign_access_token(&auth.jwt_secret, auth.access_ttl_seconds, &user.id, &user.email, user.name.as_deref());
    let refresh = create_opaque_token();
    let family = family_id.map(str::to_string).unwrap_or_else(db::new_id);
    let ua: Option<String> = user_agent.map(|u| u.chars().take(255).collect());
    conn.execute(
        "INSERT INTO refresh_tokens (id, user_id, token_hash, family_id, expires_at, user_agent, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![db::new_id(), user.id, hash_token(&refresh), family, db::from_now(auth.refresh_ttl_seconds), ua, db::now()],
    )?;
    Ok(IssuedTokens { token, refresh, expires_in: auth.access_ttl_seconds, user: user.clone() })
}

/// Starts a normal session for an already-authenticated user (Pulsar Hub sign-in).
pub fn start_session(state: &AppState, user: &PublicUser, user_agent: Option<&str>) -> ApiResult<IssuedTokens> {
    state.db.call(|c| issue_tokens(state, c, user, None, user_agent))
}

pub fn register(state: &AppState, email: &str, password: &str, name: Option<&str>, user_agent: Option<&str>) -> ApiResult<IssuedTokens> {
    if state.config.auth.signup_disabled {
        return Err(ApiError::new(403, "signup_disabled", "self-registration is disabled on this server; ask an administrator for an invitation"));
    }
    let email = normalize_email(email)?;
    assert_password(state, password)?;
    if state.db.call(|c| find_by_email(c, &email))?.is_some() {
        return Err(conflict("an account with this email already exists"));
    }
    // Hash outside the db lock: argon2 is deliberately slow.
    let hash = hash_password(password)?;
    let name = name.map(str::trim).filter(|n| !n.is_empty());
    state.db.tx(|tx| {
        if find_by_email(tx, &email)?.is_some() {
            return Err(conflict("an account with this email already exists"));
        }
        let user = insert_user(tx, &email, name, Some(&hash))?;
        issue_tokens(state, tx, &user.public(), None, user_agent)
    })
}

pub fn login(state: &AppState, email: &str, password: &str, user_agent: Option<&str>) -> ApiResult<IssuedTokens> {
    let email = normalize_email(email)?;
    let user = state.db.call(|c| find_by_email(c, &email))?;
    let Some(user) = user.filter(|u| u.password_hash.is_some()) else {
        // Same cost as a real check, so unknown emails can't be told apart by timing.
        static DUMMY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        let dummy = DUMMY.get_or_init(|| hash_password("leyra-dummy-password").unwrap_or_default());
        let _ = verify_password(if password.is_empty() { "x" } else { password }, dummy);
        return Err(unauthorized("invalid email or password"));
    };
    if !verify_password(password, user.password_hash.as_deref().unwrap_or_default()) {
        return Err(unauthorized("invalid email or password"));
    }
    state.db.call(|c| issue_tokens(state, c, &user.public(), None, user_agent))
}

/// Creates (or reuses) the user and emails a single-use login link. Never reveals whether the email exists.
pub async fn request_magic_link(state: &AppState, raw_email: &str) -> ApiResult<Value> {
    let email = normalize_email(raw_email)?;
    let token = create_opaque_token();
    let ttl = state.config.auth.magic_link_ttl_seconds;
    let proceed = state.db.tx(|tx| {
        let user = match find_by_email(tx, &email)? {
            Some(u) => u,
            None if state.config.auth.signup_disabled => return Ok(false),
            None => insert_user(tx, &email, None, None)?,
        };
        tx.execute(
            "INSERT INTO magic_links (id, user_id, token_hash, expires_at, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![db::new_id(), user.id, hash_token(&token), db::from_now(ttl), db::now()],
        )?;
        Ok(true)
    })?;
    if !proceed {
        return Ok(json!({ "status": "sent" }));
    }
    let link = format!("{}/login/magic?token={}", state.config.app_url, percent_encoding::utf8_percent_encode(&token, crate::http::URI_COMPONENT));
    crate::mail::send_mail(
        state,
        crate::mail::Mail {
            to: email.clone(),
            subject: "Your Leyra sign-in link".into(),
            text: format!("Sign in to Leyra: {link}\n\nThis link expires in {} minutes.", (ttl as f64 / 60.0).round() as i64),
            html: None,
        },
    )
    .await;
    Ok(if state.config.auth.expose_dev_links { json!({ "status": "sent", "devLink": link }) } else { json!({ "status": "sent" }) })
}

pub fn verify_magic_link(state: &AppState, token: &str, user_agent: Option<&str>) -> ApiResult<IssuedTokens> {
    let now = db::now();
    state.db.tx(|tx| {
        let link: Option<(String, String)> = optional(tx.query_row(
            "UPDATE magic_links SET used_at = ?1 WHERE token_hash = ?2 AND used_at IS NULL RETURNING user_id, expires_at",
            params![now, hash_token(token)],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ))?;
        let Some((user_id, expires_at)) = link.filter(|(_, exp)| exp.as_str() >= now.as_str()) else {
            return Err(unauthorized("magic link is invalid or expired"));
        };
        let _ = expires_at;
        let user = find_by_id(tx, &user_id)?.ok_or_else(|| unauthorized("magic link is invalid or expired"))?;
        issue_tokens(state, tx, &user.public(), None, user_agent)
    })
}

fn revoke_family(conn: &Connection, family_id: &str) -> ApiResult<()> {
    conn.execute("UPDATE refresh_tokens SET revoked_at = ?1 WHERE family_id = ?2 AND revoked_at IS NULL", params![db::now(), family_id])?;
    Ok(())
}

/// Rotates a refresh token. Presenting an already-rotated token is treated as theft: the whole
/// token family is revoked.
pub fn refresh(state: &AppState, raw_token: &str, user_agent: Option<&str>) -> ApiResult<IssuedTokens> {
    // Committed even when the reuse error is returned, like the TS version (no transaction there).
    state.db.call(|c| {
        let record: Option<(String, String, String, String, Option<String>)> = optional(c.query_row(
            "SELECT id, user_id, family_id, expires_at, revoked_at FROM refresh_tokens WHERE token_hash = ?1",
            [hash_token(raw_token)],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        ))?;
        let Some((id, user_id, family_id, expires_at, revoked_at)) = record else { return Err(unauthorized("invalid refresh token")) };
        if revoked_at.is_some() {
            revoke_family(c, &family_id)?;
            return Err(ApiError::new(401, "refresh_reused", "refresh token reuse detected; please sign in again"));
        }
        if expires_at < db::now() {
            return Err(unauthorized("refresh token expired"));
        }
        let user = find_by_id(c, &user_id)?.ok_or_else(|| unauthorized("invalid refresh token"))?;
        let issued = issue_tokens(state, c, &user.public(), Some(&family_id), user_agent)?;
        let next: Option<String> = optional(c.query_row("SELECT id FROM refresh_tokens WHERE token_hash = ?1", [hash_token(&issued.refresh)], |r| r.get(0)))?;
        let revoked = c.execute(
            "UPDATE refresh_tokens SET revoked_at = ?1, replaced_by = ?2 WHERE id = ?3 AND revoked_at IS NULL",
            params![db::now(), next, id],
        )?;
        if revoked == 0 {
            c.execute("UPDATE refresh_tokens SET revoked_at = ?1 WHERE family_id = ?2", params![db::now(), family_id])?;
            return Err(ApiError::new(401, "refresh_reused", "refresh token reuse detected; please sign in again"));
        }
        Ok(issued)
    })
}

pub fn logout(state: &AppState, raw_token: Option<&str>) -> ApiResult<()> {
    let Some(raw) = raw_token else { return Ok(()) };
    state.db.call(|c| {
        let family: Option<String> = optional(c.query_row("SELECT family_id FROM refresh_tokens WHERE token_hash = ?1", [hash_token(raw)], |r| r.get(0)))?;
        if let Some(family) = family {
            revoke_family(c, &family)?;
        }
        Ok(())
    })
}

pub fn get_user(state: &AppState, id: &str) -> ApiResult<Option<PublicUser>> {
    Ok(state.db.call(|c| find_by_id(c, id))?.map(|u| u.public()))
}

pub fn update_profile(state: &AppState, id: &str, name: Option<String>, current_password: Option<String>, new_password: Option<String>) -> ApiResult<PublicUser> {
    let user = state.db.call(|c| find_by_id(c, id))?.ok_or_else(|| unauthorized("authentication required"))?;
    let mut new_name = None;
    if let Some(name) = name {
        let name = name.trim().to_string();
        if name.is_empty() || name.encode_utf16().count() > 120 {
            return Err(bad_request("name must be 1-120 characters"));
        }
        new_name = Some(name);
    }
    let mut new_hash = None;
    if let Some(pw) = new_password {
        assert_password(state, &pw)?;
        if let Some(existing) = &user.password_hash {
            let ok = current_password.as_deref().is_some_and(|cur| verify_password(cur, existing));
            if !ok {
                return Err(unauthorized("current password is incorrect"));
            }
        }
        new_hash = Some(hash_password(&pw)?);
    }
    if new_name.is_none() && new_hash.is_none() {
        return Ok(user.public());
    }
    state.db.tx(|tx| {
        if let Some(name) = &new_name {
            tx.execute("UPDATE users SET name = ?1 WHERE id = ?2", params![name, id])?;
        }
        if let Some(hash) = &new_hash {
            tx.execute("UPDATE users SET password_hash = ?1 WHERE id = ?2", params![hash, id])?;
            // Changing the password signs out every other session.
            tx.execute("UPDATE refresh_tokens SET revoked_at = ?1 WHERE user_id = ?2 AND revoked_at IS NULL", params![db::now(), id])?;
        }
        Ok(find_by_id(tx, id)?.map(|u| u.public()).unwrap_or_else(|| user.public()))
    })
}
