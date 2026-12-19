//! File records and lifecycle (port of modules/files/service.ts).
//!
//! Signed-URL upload flow (TECHNICAL_SOURCE_OF_TRUTH.md §8): sign → client PUTs to the signed URL
//! → finalize. Signing records a `pending` row so abandoned uploads can be cleaned up after the
//! orphan TTL (24h). See storage.rs for where the signed URLs point per driver.

use crate::db::{Connection, params};
use serde_json::{Value, json};

use crate::db::{self, optional};
use crate::events::DomainEvent;
use crate::http::{ApiError, ApiResult, bad_request, conflict, not_found};
use crate::state::AppState;

/// Types browsers would execute when served inline from the storage origin.
const BLOCKED_MIME: [&str; 5] = ["text/html", "application/xhtml+xml", "image/svg+xml", "application/javascript", "text/javascript"];

#[derive(Debug, Clone)]
pub struct FileRow {
    pub id: String,
    pub workspace_id: String,
    pub name: String,
    pub mime: String,
    pub size: i64,
    pub storage_key: String,
    pub status: String,
    pub thumbnail_key: Option<String>,
    pub uploaded_by: Option<String>,
    pub created_at: String,
}

const COLUMNS: &str = "id, workspace_id, name, mime, size, storage_key, status, thumbnail_key, uploaded_by, created_at";

impl FileRow {
    fn from_row(r: &crate::db::Row) -> rusqlite::Result<FileRow> {
        Ok(FileRow {
            id: r.get(0)?,
            workspace_id: r.get(1)?,
            name: r.get(2)?,
            mime: r.get(3)?,
            size: r.get(4)?,
            storage_key: r.get(5)?,
            status: r.get(6)?,
            thumbnail_key: r.get(7)?,
            uploaded_by: r.get(8)?,
            created_at: r.get(9)?,
        })
    }

    /// camelCase JSON, like drizzle's row.
    pub fn json(&self) -> Value {
        json!({
            "id": self.id,
            "workspaceId": self.workspace_id,
            "name": self.name,
            "mime": self.mime,
            "size": self.size,
            "storageKey": self.storage_key,
            "status": self.status,
            "thumbnailKey": self.thumbnail_key,
            "uploadedBy": self.uploaded_by,
            "createdAt": self.created_at,
        })
    }
}

/// `^[a-z0-9][a-z0-9!#$&^_.+-]*\/[a-z0-9][a-z0-9!#$&^_.+-]*$` (case-insensitive)
fn mime_ok(mime: &str) -> bool {
    let part = |s: &str| {
        let b = s.as_bytes();
        !b.is_empty() && b[0].is_ascii_alphanumeric() && b.iter().all(|c| c.is_ascii_alphanumeric() || b"!#$&^_.+-".contains(c))
    };
    match mime.split_once('/') {
        Some((a, b)) => part(a) && part(b),
        None => false,
    }
}

/// The NFKC mappings that turn non-ASCII characters into ASCII ones the filter keeps (fullwidth
/// forms, no-break and ideographic spaces). Every other non-ASCII character becomes `_` anyway.
fn nfkc_ascii(c: char) -> char {
    match c as u32 {
        0xFF01..=0xFF5E => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
        0x00A0 | 0x2000..=0x200A | 0x202F | 0x205F | 0x3000 => ' ',
        _ => c,
    }
}

/// Port of `sanitizeFilename`: last path segment, only `[A-Za-z0-9_.- ]` (runs of anything else
/// become `_`), spaces collapsed, trimmed, at most 120 chars, no leading dots, "file" if empty.
pub fn sanitize_filename(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("file");
    let mut cleaned = String::new();
    let mut replaced = false;
    for c in base.chars().map(nfkc_ascii) {
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | ' ') {
            cleaned.push(c);
            replaced = false;
        } else if !replaced {
            cleaned.push('_');
            replaced = true;
        }
    }
    let mut collapsed = String::new();
    for c in cleaned.chars() {
        if c == ' ' && collapsed.ends_with(' ') {
            continue;
        }
        collapsed.push(c);
    }
    let trimmed: String = collapsed.trim().chars().take(120).collect();
    let out = trimmed.trim_start_matches('.');
    if out.is_empty() { "file".into() } else { out.to_string() }
}

pub struct SignUploadInput {
    pub workspace_id: String,
    pub filename: String,
    pub mime: String,
    pub size: f64,
    pub user_id: String,
}

/// Records a pending upload and returns where to PUT it:
/// `{ fileId, key, url, method: "PUT", headers: { "content-type" }, expiresAt }`.
pub fn sign_upload(state: &AppState, base: &str, input: SignUploadInput) -> ApiResult<Value> {
    if !mime_ok(&input.mime) {
        return Err(bad_request("invalid mime type"));
    }
    if input.size.fract() != 0.0 || !input.size.is_finite() || input.size <= 0.0 {
        return Err(bad_request("size must be a positive integer"));
    }
    let max = state.config.storage.max_upload_bytes;
    if input.size > max as f64 {
        return Err(ApiError::new(413, "too_large", format!("files are limited to {max} bytes")));
    }
    let mime = input.mime.to_lowercase();
    let name = sanitize_filename(&input.filename);
    let key = format!("{}/{}/{}", input.workspace_id, db::new_id(), name);
    let stored_mime = if BLOCKED_MIME.contains(&mime.as_str()) { "application/octet-stream".to_string() } else { mime };
    let id = db::new_id();
    state.db.call(|c| {
        c.execute(
            "INSERT INTO files (id, workspace_id, name, mime, size, storage_key, status, uploaded_by, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'pending', ?7, ?8)",
            params![id, input.workspace_id, name, stored_mime, input.size as i64, key, input.user_id, db::now()],
        )?;
        Ok(())
    })?;
    let expires_in = state.config.storage.expires_in_seconds;
    Ok(json!({
        "fileId": id,
        "key": key,
        "url": state.storage.presign(base, &key, "PUT", expires_in, Some(&stored_mime)),
        "method": "PUT",
        "headers": { "content-type": stored_mime },
        "expiresAt": chrono::Utc::now().timestamp() + expires_in,
    }))
}

/// Marks an upload as complete after confirming the object landed in storage.
pub async fn finalize(state: &AppState, workspace_id: &str, key: &str, name: Option<String>) -> ApiResult<FileRow> {
    let record = state.db.call(|c| get_by_key(c, workspace_id, key))?.ok_or_else(|| not_found("upload"))?;
    if record.status == "ready" {
        return Ok(record);
    }
    let exists = match state.storage.exists(key).await {
        Ok(e) => e,
        Err(err) => {
            crate::logger::error("storage exists check failed", json!({ "key": key, "error": err.to_string() }));
            return Err(ApiError::new(502, "storage_unavailable", "object storage is unavailable"));
        }
    };
    if !exists {
        return Err(conflict("upload not found in storage; PUT the file to the signed URL first"));
    }
    let name = name.filter(|n| !n.is_empty()).map(|n| sanitize_filename(&n));
    state.db.call(|c| {
        Ok(c.query_row(
            &format!("UPDATE files SET status = 'ready', name = coalesce(?2, name) WHERE id = ?1 RETURNING {COLUMNS}"),
            params![record.id, name],
            FileRow::from_row,
        )?)
    })
}

pub fn list(conn: &Connection, workspace_id: &str) -> ApiResult<Vec<Value>> {
    let mut stmt = conn.prepare(&format!("SELECT {COLUMNS} FROM files WHERE workspace_id = ?1 AND status = 'ready' ORDER BY created_at DESC, rowid DESC"))?;
    let rows = stmt.query_map([workspace_id], FileRow::from_row)?;
    Ok(rows.map(|r| r.map(|f| f.json())).collect::<Result<_, _>>()?)
}

pub fn get(conn: &Connection, id: &str) -> ApiResult<Option<FileRow>> {
    optional(conn.query_row(&format!("SELECT {COLUMNS} FROM files WHERE id = ?1"), [id], FileRow::from_row))
}

pub fn get_by_key(conn: &Connection, workspace_id: &str, key: &str) -> ApiResult<Option<FileRow>> {
    optional(conn.query_row(&format!("SELECT {COLUMNS} FROM files WHERE storage_key = ?1 AND workspace_id = ?2"), params![key, workspace_id], FileRow::from_row))
}

/// Any record for a storage key (serving blobs).
pub fn get_by_storage_key(conn: &Connection, key: &str) -> ApiResult<Option<FileRow>> {
    optional(conn.query_row(&format!("SELECT {COLUMNS} FROM files WHERE storage_key = ?1"), [key], FileRow::from_row))
}

/// `{ url, key, expiresAt }` for a short-lived download.
pub fn sign_download(state: &AppState, base: &str, record: &FileRow) -> Value {
    let expires_in = state.config.storage.expires_in_seconds;
    json!({
        "url": state.storage.presign(base, &record.storage_key, "GET", expires_in, None),
        "key": record.storage_key,
        "expiresAt": chrono::Utc::now().timestamp() + expires_in,
    })
}

/// Deletes the record and its object, then emits `FileDeleted`.
pub async fn remove(state: &AppState, id: &str) -> ApiResult<Option<FileRow>> {
    let record = state.db.call(|c| optional(c.query_row(&format!("DELETE FROM files WHERE id = ?1 RETURNING {COLUMNS}"), [id], FileRow::from_row)))?;
    let Some(record) = record else { return Ok(None) };
    if let Err(err) = state.storage.delete(&record.storage_key).await {
        crate::logger::warn("storage delete failed", json!({ "key": record.storage_key, "error": err.to_string() }));
    }
    state.emit(DomainEvent::FileDeleted { file_id: record.id.clone(), storage_key: record.storage_key.clone() });
    Ok(Some(record))
}

/// Cleanup job: removes uploads that were signed but never finalised within the orphan TTL.
/// `now_ms` is the current time in ms (tests pass a future time).
pub async fn cleanup_orphans(state: &AppState, now_ms: i64) -> ApiResult<usize> {
    let cutoff_ms = now_ms - state.config.storage.orphan_ttl_seconds * 1000;
    let cutoff = chrono::DateTime::from_timestamp_millis(cutoff_ms).map(db::iso).unwrap_or_default();
    let stale: Vec<FileRow> = state.db.call(|c| {
        let mut stmt = c.prepare(&format!("SELECT {COLUMNS} FROM files WHERE status = 'pending' AND created_at < ?1"))?;
        let rows = stmt.query_map([&cutoff], FileRow::from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    })?;
    for record in &stale {
        let _ = state.storage.delete(&record.storage_key).await;
        state.db.call(|c| Ok(c.execute("DELETE FROM files WHERE id = ?1", [&record.id])?))?;
    }
    Ok(stale.len())
}

/// `FileDeleted` → make sure the object (and its thumbnail, when the event comes with one later)
/// is gone from storage. [`remove`] already deletes it; this covers other emitters and retries
/// a failed delete. Deleting a missing object is a no-op for every driver.
pub fn register_hooks(state: &AppState) {
    state.events.on(|state, event| {
        if let DomainEvent::FileDeleted { storage_key, .. } = event {
            let (state, key) = (state.clone(), storage_key.clone());
            tokio::spawn(async move {
                if let Err(err) = state.storage.delete(&key).await {
                    crate::logger::warn("storage delete failed", json!({ "key": key, "error": err.to_string() }));
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filenames() {
        assert_eq!(sanitize_filename("../../etc/report final.pdf"), "report final.pdf");
        assert_eq!(sanitize_filename("C:\\Users\\me\\a<b>c.txt"), "a_b_c.txt");
        assert_eq!(sanitize_filename("...hidden"), "hidden");
        assert_eq!(sanitize_filename("  a   b  "), "a b");
        assert_eq!(sanitize_filename("çok güzel.png"), "_ok g_zel.png");
        assert_eq!(sanitize_filename("ＡＢＣ.txt"), "ABC.txt");
        assert_eq!(sanitize_filename("dir/"), "file");
        assert_eq!(sanitize_filename(&"x".repeat(200)).len(), 120);
    }

    #[test]
    fn mimes() {
        assert!(mime_ok("application/pdf"));
        assert!(mime_ok("Image/PNG"));
        assert!(mime_ok("application/vnd.openxmlformats-officedocument.wordprocessingml.document"));
        assert!(!mime_ok("text"));
        assert!(!mime_ok("text/"));
        assert!(!mime_ok("text/plain; charset=utf-8"));
        assert!(!mime_ok("a/b/c"));
    }
}
