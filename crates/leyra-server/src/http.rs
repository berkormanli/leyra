//! HTTP conventions shared by every route (port of apps/backend/src/http.ts).
//!
//! - Errors are `{ "error": code, "message": ..., "details"?: ... }` with the status of the
//!   [`ApiError`]; handlers return [`ApiResult`].
//! - Request bodies are read leniently with [`Body`]: an empty body or a non-object JSON value is
//!   `{}`, malformed JSON is a 400 (same as Elysia's PARSE error).
//! - Field helpers (`require_string`, `optional_uuid`, ...) produce the same messages as the TS ones.

use axum::extract::{FromRequest, Request};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};

#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub code: String,
    pub message: String,
    pub details: Option<Value>,
}

pub type ApiResult<T> = Result<T, ApiError>;

impl ApiError {
    pub fn new(status: u16, code: &str, message: impl Into<String>) -> Self {
        Self { status: StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), code: code.into(), message: message.into(), details: None }
    }

    pub fn with_details(mut self, details: Value) -> Self {
        self.details = Some(details);
        self
    }

    pub fn internal(err: impl std::fmt::Display) -> Self {
        crate::logger::error("unhandled error", json!({ "error": err.to_string() }));
        Self::new(500, "internal", "internal server error")
    }
}

pub fn bad_request(message: impl Into<String>) -> ApiError {
    ApiError::new(400, "bad_request", message)
}
pub fn unauthorized(message: impl Into<String>) -> ApiError {
    ApiError::new(401, "unauthorized", message)
}
pub fn forbidden(message: impl Into<String>) -> ApiError {
    ApiError::new(403, "forbidden", message)
}
/// `"<what> not found"`
pub fn not_found(what: &str) -> ApiError {
    ApiError::new(404, "not_found", format!("{what} not found"))
}
pub fn conflict(message: impl Into<String>) -> ApiError {
    ApiError::new(409, "conflict", message)
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}: {}", self.status.as_u16(), self.code, self.message)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut body = json!({ "error": self.code, "message": self.message });
        if let Some(details) = self.details {
            body["details"] = details;
        }
        (self.status, axum::Json(body)).into_response()
    }
}

impl From<rusqlite::Error> for ApiError {
    fn from(err: rusqlite::Error) -> Self {
        ApiError::internal(format!("db: {err}"))
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(err: anyhow::Error) -> Self {
        ApiError::internal(err)
    }
}

impl From<serde_json::Error> for ApiError {
    fn from(err: serde_json::Error) -> Self {
        ApiError::internal(format!("json: {err}"))
    }
}

/// 200 JSON response.
pub fn ok(value: Value) -> Response {
    (StatusCode::OK, axum::Json(value)).into_response()
}

/// JSON response with a status.
pub fn json_status(value: Value, status: u16) -> Response {
    (StatusCode::from_u16(status).unwrap_or(StatusCode::OK), axum::Json(value)).into_response()
}

pub fn created(value: Value) -> Response {
    json_status(value, 201)
}

// ---------------------------------------------------------------------------------------------
// Request body
// ---------------------------------------------------------------------------------------------

/// The request body as a JSON object (`asBody`): `{}` when empty or not an object.
#[derive(Debug, Default, Clone)]
pub struct Body(pub Map<String, Value>);

impl<S: Send + Sync> FromRequest<S> for Body {
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let bytes = axum::body::Bytes::from_request(req, state)
            .await
            .map_err(|_| ApiError::new(413, "payload_too_large", "request body too large"))?;
        if bytes.iter().all(|b| b.is_ascii_whitespace()) {
            return Ok(Body::default());
        }
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| bad_request("malformed request body"))?;
        Ok(Body(match value {
            Value::Object(map) => map,
            _ => Map::new(),
        }))
    }
}

impl Body {
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.0.get(key).filter(|v| !v.is_null())
    }

    pub fn raw(&self, key: &str) -> Option<&Value> {
        self.0.get(key)
    }

    pub fn has(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }

    /// `requireString`: trimmed, at least `min` (default 1) chars, at most `max` when given.
    pub fn require_string(&self, key: &str, max: Option<usize>) -> ApiResult<String> {
        require_string_value(self.0.get(key), key, max, 1)
    }

    pub fn require_string_min(&self, key: &str, max: Option<usize>, min: usize) -> ApiResult<String> {
        require_string_value(self.0.get(key), key, max, min)
    }

    /// `optionalString`: untrimmed; `max` defaults to 2000 in the TS helper.
    pub fn optional_string(&self, key: &str, max: usize) -> ApiResult<Option<String>> {
        optional_string_value(self.0.get(key), key, max)
    }

    pub fn optional_uuid(&self, key: &str) -> ApiResult<Option<String>> {
        optional_uuid(self.0.get(key), key)
    }

    pub fn optional_int(&self, key: &str, min: i64, max: i64) -> ApiResult<Option<i64>> {
        optional_int(self.0.get(key), key, min, max)
    }

    pub fn value(&self) -> Value {
        Value::Object(self.0.clone())
    }
}

pub fn require_string_value(value: Option<&Value>, key: &str, max: Option<usize>, min: usize) -> ApiResult<String> {
    let Some(Value::String(s)) = value else { return Err(bad_request(format!("{key} required"))) };
    if s.trim().chars().count() < min {
        return Err(bad_request(format!("{key} required")));
    }
    if let Some(max) = max {
        if utf16_len(s) > max {
            return Err(bad_request(format!("{key} too long (max {max})")));
        }
    }
    Ok(s.trim().to_string())
}

pub fn optional_string_value(value: Option<&Value>, key: &str, max: usize) -> ApiResult<Option<String>> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            if utf16_len(s) > max {
                Err(bad_request(format!("{key} too long (max {max})")))
            } else {
                Ok(Some(s.clone()))
            }
        }
        Some(_) => Err(bad_request(format!("{key} must be a string"))),
    }
}

/// JS `string.length` (UTF-16 code units), so length limits match the TS server.
pub fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

pub fn require_uuid(value: Option<&Value>, name: &str) -> ApiResult<String> {
    match value {
        Some(Value::String(s)) if leyra_shared::protocol::is_uuid(s) => Ok(s.clone()),
        _ => Err(bad_request(format!("{name} must be a uuid"))),
    }
}

pub fn require_uuid_str(value: &str, name: &str) -> ApiResult<String> {
    if leyra_shared::protocol::is_uuid(value) { Ok(value.to_string()) } else { Err(bad_request(format!("{name} must be a uuid"))) }
}

pub fn optional_uuid(value: Option<&Value>, name: &str) -> ApiResult<Option<String>> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.is_empty() => Ok(None),
        other => require_uuid(other, name).map(Some),
    }
}

/// `optionalInt` for query strings and bodies.
pub fn optional_int(value: Option<&Value>, name: &str, min: i64, max: i64) -> ApiResult<Option<i64>> {
    let n = match value {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(s)) if s.is_empty() => return Ok(None),
        Some(Value::String(s)) => s.trim().parse::<f64>().ok(),
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::Bool(b)) => Some(if *b { 1.0 } else { 0.0 }),
        _ => None,
    };
    match n {
        Some(n) if n.fract() == 0.0 && n >= min as f64 && n <= max as f64 => Ok(Some(n as i64)),
        _ => Err(bad_request(format!("{name} must be an integer between {min} and {max}"))),
    }
}

pub fn optional_int_str(value: Option<&String>, name: &str, min: i64, max: i64) -> ApiResult<Option<i64>> {
    optional_int(value.map(|s| Value::String(s.clone())).as_ref(), name, min, max)
}

// ---------------------------------------------------------------------------------------------
// Headers, cookies, misc
// ---------------------------------------------------------------------------------------------

pub fn client_ip(headers: &HeaderMap) -> Option<String> {
    if let Some(v) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
        if let Some(first) = v.split(',').next().map(str::trim).filter(|s| !s.is_empty()) {
            return Some(first.to_string());
        }
    }
    headers.get("x-real-ip").and_then(|v| v.to_str().ok()).map(str::to_string)
}

pub fn user_agent(headers: &HeaderMap) -> Option<String> {
    headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).map(str::to_string)
}

pub fn parse_cookies(headers: &HeaderMap) -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    for value in headers.get_all(header::COOKIE) {
        let Ok(value) = value.to_str() else { continue };
        for part in value.split(';') {
            let Some(idx) = part.find('=') else { continue };
            let key = part[..idx].trim();
            if key.is_empty() {
                continue;
            }
            let raw = part[idx + 1..].trim();
            let decoded = percent_encoding::percent_decode_str(raw).decode_utf8().map(|s| s.to_string()).unwrap_or_else(|_| raw.to_string());
            out.insert(key.to_string(), decoded);
        }
    }
    out
}

pub struct CookieOptions {
    pub max_age: Option<i64>,
    pub path: String,
    pub http_only: bool,
    pub secure: bool,
    pub same_site: &'static str,
}

impl Default for CookieOptions {
    fn default() -> Self {
        Self { max_age: None, path: "/".into(), http_only: true, secure: false, same_site: "Lax" }
    }
}

/// Same format as the TS `serializeCookie` (`encodeURIComponent` on the value).
pub fn serialize_cookie(name: &str, value: &str, opts: &CookieOptions) -> String {
    let encoded = percent_encoding::utf8_percent_encode(value, URI_COMPONENT).to_string();
    let mut parts = vec![format!("{name}={encoded}"), format!("Path={}", opts.path), format!("SameSite={}", opts.same_site)];
    if let Some(max_age) = opts.max_age {
        parts.push(format!("Max-Age={max_age}"));
    }
    if opts.http_only {
        parts.push("HttpOnly".into());
    }
    if opts.secure {
        parts.push("Secure".into());
    }
    parts.join("; ")
}

/// Characters `encodeURIComponent` escapes.
pub const URI_COMPONENT: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'!')
    .remove(b'~')
    .remove(b'*')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')');

pub fn append_cookie(response: &mut Response, cookie: String) {
    if let Ok(v) = HeaderValue::from_str(&cookie) {
        response.headers_mut().append(header::SET_COOKIE, v);
    }
}

/// Port of `slugify`: lowercase, strip accents, non-alphanumerics to dashes, max 48, fallback "workspace".
pub fn slugify(input: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in input.to_lowercase().chars() {
        let c = strip_accent(c);
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        } else if out.is_empty() {
            dash = true;
        }
    }
    let trimmed: String = out.trim_matches('-').chars().take(48).collect();
    if trimmed.is_empty() { "workspace".into() } else { trimmed }
}

fn strip_accent(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'č' | 'ĉ' => 'c',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' => 'e',
        'ì' | 'í' | 'î' | 'ï' | 'ī' | 'į' => 'i',
        'ñ' | 'ń' | 'ň' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ō' | 'ő' => 'o',
        'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' | 'ų' => 'u',
        'ý' | 'ÿ' => 'y',
        'ğ' | 'ĝ' => 'g',
        'ş' | 'ś' | 'š' => 's',
        'ž' | 'ź' | 'ż' => 'z',
        'ř' => 'r',
        'ť' => 't',
        'ď' => 'd',
        'ľ' | 'ĺ' => 'l',
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        assert_eq!(slugify("Test Workspace"), "test-workspace");
        assert_eq!(slugify("  Çok Güzel!! "), "cok-guzel");
        assert_eq!(slugify("!!!"), "workspace");
    }
}
