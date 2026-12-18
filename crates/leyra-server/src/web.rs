//! Static SPA handler (port of web.ts): serves the built web app from LEYRA_WEB_DIR (pulsar-hub
//! `products/leyra/dist`) from the API process. GET/HEAD requests outside /api/, /health and /sync
//! get the file under the directory when it exists, otherwise index.html so client-side routes
//! load (missing files under /assets/ are a 404 instead). Everything else gets the API's
//! `route not found` 404, as when no web dir is set.
//!
//! Mounted as a catch-all route (`/` and `/{*path}`): the router prefers every concrete API route.

use std::path::{Path, PathBuf};
use std::sync::RwLock;

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, post};
use serde_json::json;

use crate::http::{ApiError, Body as JsonBody, ok};
use crate::state::AppState;

/// Test-only override of `config.web_dir` (`/__test/web/dir`).
static TEST_DIR: RwLock<Option<String>> = RwLock::new(None);

/// Whether a path belongs to the web app rather than the API, health checks or sync.
pub fn is_web_path(pathname: &str) -> bool {
    !(pathname == "/api" || pathname.starts_with("/api/") || pathname == "/health" || pathname.starts_with("/health/") || pathname == "/sync")
}

fn web_dir(state: &AppState) -> String {
    TEST_DIR.read().unwrap_or_else(|p| p.into_inner()).clone().unwrap_or_else(|| state.config.web_dir.clone())
}

/// Static file routes for `config.web_dir` (None when unset and test hooks are off).
pub fn router(state: &AppState) -> Option<Router<AppState>> {
    let hooks = crate::routes::test_hooks::enabled();
    if state.config.web_dir.is_empty() && !hooks {
        return None;
    }
    let mut router = Router::new().route("/", any(handle)).route("/{*path}", any(handle));
    if hooks {
        router = router.route(
            "/__test/web/dir",
            post(|body: JsonBody| async move {
                let dir = body.raw("dir").and_then(|v| v.as_str()).filter(|d| !d.is_empty()).map(str::to_string);
                *TEST_DIR.write().unwrap_or_else(|p| p.into_inner()) = dir.clone();
                ok(json!({ "dir": dir }))
            }),
        );
    }
    Some(router)
}

fn route_not_found() -> Response {
    ApiError::new(404, "not_found", "route not found").into_response()
}

fn text(status: StatusCode, body: &'static str) -> Response {
    let mut res = (status, body).into_response();
    res.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain;charset=utf-8"));
    res.headers_mut().insert("x-content-type-options", HeaderValue::from_static("nosniff"));
    res
}

async fn handle(State(state): State<AppState>, request: Request) -> Response {
    let dir = web_dir(&state);
    let method = request.method().clone();
    let raw_path = request.uri().path().to_string();
    if dir.is_empty() || (method != Method::GET && method != Method::HEAD) || !is_web_path(&raw_path) {
        return route_not_found();
    }
    match serve(Path::new(&dir), &raw_path, method == Method::HEAD).await {
        Some(res) => res,
        None => route_not_found(),
    }
}

/// `root` joined with the decoded path, or None when it would leave `root`.
fn resolve(root: &Path, pathname: &str) -> Option<PathBuf> {
    let mut parts: Vec<&str> = Vec::new();
    for seg in pathname.split(['/', '\\']) {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            // Drive letters / alternate data streams on Windows.
            s if s.contains(':') => return None,
            s => parts.push(s),
        }
    }
    let mut target = root.to_path_buf();
    target.extend(parts);
    Some(target)
}

/// Answers a web request, or None for the API 404 (no index.html).
async fn serve(root: &Path, raw_path: &str, head: bool) -> Option<Response> {
    let Ok(pathname) = percent_encoding::percent_decode_str(raw_path).decode_utf8() else {
        return Some(text(StatusCode::BAD_REQUEST, "Bad Request"));
    };
    let pathname = pathname.into_owned();
    let index = root.join("index.html");
    let Some(target) = (!pathname.contains('\0')).then(|| resolve(root, &pathname)).flatten() else {
        return Some(text(StatusCode::NOT_FOUND, "Not Found"));
    };
    if target != root && target != index && is_file(&target).await {
        let cache = if pathname.starts_with("/assets/") { "public, max-age=31536000, immutable" } else { "public, max-age=300" };
        return Some(file_response(&target, cache, head).await);
    }
    if pathname.starts_with("/assets/") {
        return Some(text(StatusCode::NOT_FOUND, "Not Found"));
    }
    if !is_file(&index).await {
        return None;
    }
    Some(file_response(&index, "no-cache", head).await)
}

async fn is_file(path: &Path) -> bool {
    tokio::fs::metadata(path).await.map(|m| m.is_file()).unwrap_or(false)
}

async fn file_response(path: &Path, cache: &'static str, head: bool) -> Response {
    let (body, len) = if head {
        (Body::empty(), tokio::fs::metadata(path).await.map(|m| m.len()).unwrap_or(0))
    } else {
        match tokio::fs::read(path).await {
            Ok(bytes) => {
                let len = bytes.len() as u64;
                (Body::from(bytes), len)
            }
            Err(_) => return text(StatusCode::NOT_FOUND, "Not Found"),
        }
    };
    let mut res = Response::new(body);
    let h = res.headers_mut();
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type(path)));
    h.insert("x-content-type-options", HeaderValue::from_static("nosniff"));
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
    res
}

/// Content types for what a built SPA ships (Bun's `file.type` for the same extensions).
fn content_type(path: &Path) -> &'static str {
    let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
    match ext.as_str() {
        "html" | "htm" => "text/html;charset=utf-8",
        "js" | "mjs" | "cjs" => "text/javascript;charset=utf-8",
        "css" => "text/css;charset=utf-8",
        "json" | "map" => "application/json;charset=utf-8",
        "webmanifest" => "application/manifest+json",
        "txt" => "text/plain;charset=utf-8",
        "xml" => "application/xml",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "wasm" => "application/wasm",
        "pdf" => "application/pdf",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_paths() {
        assert!(is_web_path("/"));
        assert!(is_web_path("/apiary"));
        assert!(is_web_path("/w/123"));
        assert!(!is_web_path("/api"));
        assert!(!is_web_path("/api/v1/workspaces"));
        assert!(!is_web_path("/health"));
        assert!(!is_web_path("/health/x"));
        assert!(!is_web_path("/sync"));
    }

    #[test]
    fn resolves_inside_root_only() {
        let root = Path::new("/srv/dist");
        assert_eq!(resolve(root, "/assets/x.js"), Some(root.join("assets").join("x.js")));
        assert_eq!(resolve(root, "/assets/../index.html"), Some(root.join("index.html")));
        assert_eq!(resolve(root, "/../secret.txt"), None);
        assert_eq!(resolve(root, "/assets/../../secret.txt"), None);
        assert_eq!(resolve(root, "/..\\secret.txt"), None);
        assert_eq!(resolve(root, "/C:/Windows/win.ini"), None);
        assert_eq!(resolve(root, "/"), Some(root.to_path_buf()));
    }
}
