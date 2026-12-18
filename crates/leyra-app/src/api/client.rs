//! HTTP client (port of apps/frontend/src/lib/api/client.ts + stores/auth.ts).
//!
//! Sends the access token as a Bearer header, marks requests with `x-leyra-client` and refreshes
//! once on 401. Browsers keep the refresh token in an httpOnly cookie; the desktop app keeps it in
//! the session file instead (per server) and sends it in the body of `/auth/refresh` and
//! `/auth/logout`, which both servers accept. Rotation: every refresh returns a new refresh token,
//! which replaces the stored one.
//!
//! Calls are blocking (`ureq`); the UI runs them on GPUI's background executor (`ui::spawn_api`).

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::types::{TokenResponse, User};

#[derive(Debug, Clone)]
pub struct ApiError {
    /// HTTP status; 0 when the server could not be reached.
    pub status: u16,
    pub code: String,
    pub message: String,
    pub details: Option<Value>,
}

impl ApiError {
    pub fn network(err: impl std::fmt::Display) -> Self {
        ApiError { status: 0, code: "network".into(), message: format!("Could not reach the server ({err})"), details: None }
    }

    pub fn is_network(&self) -> bool {
        self.status == 0
    }

    /// `details` joined (plugin validation errors), else the message. Port of PluginsPanel `errorText`.
    pub fn detail_text(&self) -> String {
        match self.details.as_ref().and_then(|d| d.as_array()) {
            Some(list) if !list.is_empty() => list.iter().map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())).collect::<Vec<_>>().join("; "),
            _ => self.message.clone(),
        }
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

pub type ApiResult<T> = Result<T, ApiError>;

/// What the session file holds for one server.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct StoredSession {
    pub refresh: Option<String>,
    pub user: Option<User>,
}

#[derive(Default)]
struct Tokens {
    access: Option<String>,
    refresh: Option<String>,
    user: Option<User>,
    /// Bumped on every token change, so concurrent 401s refresh only once.
    generation: u64,
}

pub enum Refresh {
    Ok(TokenResponse),
    /// The session is gone (no refresh token, or the server rejected it).
    Invalid,
    /// Network failure: distinct from an invalid session (offline-first).
    Offline,
}

pub struct Client {
    base: String,
    agent: ureq::Agent,
    tokens: Mutex<Tokens>,
    refresh_lock: Mutex<()>,
    unauthorized: AtomicBool,
    session_file: Option<PathBuf>,
}

#[derive(Clone, Copy, Default)]
pub struct Opts {
    /// Skip the automatic refresh-and-retry on 401.
    pub no_refresh: bool,
}

pub const NO_REFRESH: Opts = Opts { no_refresh: true };

impl Client {
    pub fn new(base: &str, session_file: Option<PathBuf>) -> Self {
        let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(5)).timeout(Duration::from_secs(60)).user_agent(concat!("leyra-desktop/", env!("CARGO_PKG_VERSION"))).build();
        let stored: StoredSession = session_file.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        Client {
            base: base.trim_end_matches('/').to_string(),
            agent,
            tokens: Mutex::new(Tokens { access: None, refresh: stored.refresh, user: stored.user, generation: 0 }),
            refresh_lock: Mutex::new(()),
            unauthorized: AtomicBool::new(false),
            session_file,
        }
    }

    pub fn base_url(&self) -> &str {
        &self.base
    }

    /// Absolute URL for a server path (or the URL itself when it already is one).
    pub fn url(&self, path: &str) -> String {
        if path.starts_with("http://") || path.starts_with("https://") { path.to_string() } else { format!("{}{}", self.base, path) }
    }

    pub fn has_access_token(&self) -> bool {
        self.tokens.lock().unwrap().access.is_some()
    }

    pub fn access_token(&self) -> Option<String> {
        self.tokens.lock().unwrap().access.clone()
    }

    pub fn refresh_token(&self) -> Option<String> {
        self.tokens.lock().unwrap().refresh.clone()
    }

    pub fn has_stored_session(&self) -> bool {
        self.tokens.lock().unwrap().refresh.is_some()
    }

    /// The user from the session file (offline start).
    pub fn cached_user(&self) -> Option<User> {
        self.tokens.lock().unwrap().user.clone()
    }

    /// Set when a request got 401 and the session could not be refreshed (the web client's
    /// `onUnauthorized`). The UI reads and clears it after each call.
    pub fn take_unauthorized(&self) -> bool {
        self.unauthorized.swap(false, Ordering::SeqCst)
    }

    /// Flags the session as gone outside a request (the sync client's refresh was rejected).
    pub fn mark_unauthorized(&self) {
        self.unauthorized.store(true, Ordering::SeqCst);
    }

    /// Port of `applyTokens` (the in-memory part) + the cookie the server would set.
    pub fn apply_tokens(&self, t: &TokenResponse) {
        let mut tokens = self.tokens.lock().unwrap();
        tokens.access = Some(t.token.clone());
        if t.refresh.is_some() {
            tokens.refresh = t.refresh.clone();
        }
        tokens.user = Some(t.user.clone());
        tokens.generation += 1;
        self.persist(&tokens);
    }

    pub fn set_user(&self, user: &User) {
        let mut tokens = self.tokens.lock().unwrap();
        tokens.user = Some(user.clone());
        self.persist(&tokens);
    }

    pub fn clear_tokens(&self) {
        let mut tokens = self.tokens.lock().unwrap();
        tokens.access = None;
        tokens.refresh = None;
        tokens.user = None;
        tokens.generation += 1;
        self.persist(&tokens);
    }

    fn persist(&self, tokens: &Tokens) {
        let Some(path) = &self.session_file else { return };
        let stored = StoredSession { refresh: tokens.refresh.clone(), user: tokens.user.clone() };
        if stored.refresh.is_none() && stored.user.is_none() {
            let _ = std::fs::remove_file(path);
            return;
        }
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, serde_json::to_string_pretty(&stored).unwrap_or_default());
    }

    /// `POST /auth/refresh` with the stored refresh token. Concurrent callers wait for one refresh.
    pub fn refresh(&self) -> Refresh {
        let seen = self.tokens.lock().unwrap().generation;
        let _guard = self.refresh_lock.lock().unwrap();
        {
            // Someone else refreshed while we waited for the lock.
            let t = self.tokens.lock().unwrap();
            if t.generation != seen {
                if let (Some(access), Some(user)) = (t.access.clone(), t.user.clone()) {
                    return Refresh::Ok(TokenResponse { token: access, refresh: t.refresh.clone(), expires_in: 0, user });
                }
            }
        }
        let Some(refresh) = self.tokens.lock().unwrap().refresh.clone() else { return Refresh::Invalid };
        let res = self.agent.post(&self.url("/api/v1/auth/refresh")).set("x-leyra-client", "desktop").set("content-type", "application/json").send_string(&json!({ "refresh": refresh }).to_string());
        match res {
            Ok(r) => match r.into_string().ok().and_then(|t| serde_json::from_str::<TokenResponse>(&t).ok()).ok_or(()) {
                Ok(tokens) => {
                    self.apply_tokens(&tokens);
                    Refresh::Ok(tokens)
                }
                Err(_) => Refresh::Offline,
            },
            Err(ureq::Error::Status(..)) => {
                self.clear_tokens();
                Refresh::Invalid
            }
            Err(ureq::Error::Transport(_)) => Refresh::Offline,
        }
    }

    fn send(&self, method: &str, path: &str, body: Option<&Value>) -> Result<(u16, String), ApiError> {
        let mut req = self.agent.request(method, &self.url(path)).set("x-leyra-client", "desktop");
        if let Some(token) = self.access_token() {
            req = req.set("authorization", &format!("Bearer {token}"));
        }
        let res = match body {
            Some(b) => req.set("content-type", "application/json").send_string(&b.to_string()),
            None => req.call(),
        };
        match res {
            Ok(r) => {
                let status = r.status();
                Ok((status, r.into_string().unwrap_or_default()))
            }
            Err(ureq::Error::Status(status, r)) => Ok((status, r.into_string().unwrap_or_default())),
            Err(ureq::Error::Transport(t)) => Err(ApiError::network(t)),
        }
    }

    /// Port of `request`: JSON in, JSON (or text) out, `ApiError` from `{error, message, details}`.
    pub fn request(&self, method: &str, path: &str, body: Option<Value>, opts: Opts) -> ApiResult<Value> {
        let (mut status, mut text) = self.send(method, path, body.as_ref())?;
        if status == 401 && !opts.no_refresh {
            match self.refresh() {
                Refresh::Ok(_) => (status, text) = self.send(method, path, body.as_ref())?,
                Refresh::Invalid => self.unauthorized.store(true, Ordering::SeqCst),
                Refresh::Offline => {}
            }
        }
        let data: Value = if text.is_empty() { Value::Null } else { serde_json::from_str(&text).unwrap_or(Value::String(text)) };
        if !(200..300).contains(&status) {
            let message = data["message"].as_str().map(str::to_string).unwrap_or_else(|| format!("API error {status}"));
            let code = data["error"].as_str().unwrap_or("error").to_string();
            let details = data.get("details").cloned().filter(|d| !d.is_null());
            return Err(ApiError { status, code, message, details });
        }
        Ok(data)
    }

    pub fn typed<T: DeserializeOwned>(&self, method: &str, path: &str, body: Option<Value>, opts: Opts) -> ApiResult<T> {
        let v = self.request(method, path, body, opts)?;
        serde_json::from_value(v).map_err(|e| ApiError { status: 200, code: "decode".into(), message: format!("Unexpected response from the server: {e}"), details: None })
    }

    pub fn get<T: DeserializeOwned>(&self, path: &str) -> ApiResult<T> {
        self.typed("GET", path, None, Opts::default())
    }
    pub fn post<T: DeserializeOwned>(&self, path: &str, body: Value) -> ApiResult<T> {
        self.typed("POST", path, Some(body), Opts::default())
    }
    pub fn patch<T: DeserializeOwned>(&self, path: &str, body: Value) -> ApiResult<T> {
        self.typed("PATCH", path, Some(body), Opts::default())
    }
    pub fn del(&self, path: &str) -> ApiResult<Value> {
        self.request("DELETE", path, None, Opts::default())
    }

    /// PUT raw bytes to a storage URL (signed upload); no auth header, like the browser's XHR.
    /// The body is streamed with a Content-Length; `progress` gets the fraction sent so far
    /// (`xhr.upload.onprogress`).
    pub fn put_bytes(&self, url: &str, headers: &serde_json::Map<String, Value>, bytes: &[u8], progress: &(dyn Fn(f64) + Sync)) -> ApiResult<()> {
        let mut req = self.agent.put(&self.url(url));
        for (k, v) in headers {
            if let Some(v) = v.as_str() {
                req = req.set(k, v);
            }
        }
        let req = req.set("content-length", &bytes.len().to_string());
        match req.send(Progress { bytes, sent: 0, progress }) {
            Ok(_) => Ok(()),
            Err(ureq::Error::Status(status, _)) => Err(ApiError { status, code: "upload".into(), message: format!("upload failed ({status})"), details: None }),
            Err(ureq::Error::Transport(_)) => Err(ApiError { status: 0, code: "upload".into(), message: "upload failed: storage unreachable".into(), details: None }),
        }
    }
}

/// The upload body: hands ureq at most 64 KiB at a time and reports how much went out.
struct Progress<'a> {
    bytes: &'a [u8],
    sent: usize,
    progress: &'a (dyn Fn(f64) + Sync),
}

impl std::io::Read for Progress<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = buf.len().min(64 * 1024).min(self.bytes.len() - self.sent);
        buf[..n].copy_from_slice(&self.bytes[self.sent..self.sent + n]);
        self.sent += n;
        if !self.bytes.is_empty() {
            (self.progress)(self.sent as f64 / self.bytes.len() as f64);
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read as _;
    use std::sync::Mutex;

    #[test]
    fn upload_body_reports_progress() {
        let data = vec![7u8; 150 * 1024];
        let seen = Mutex::new(vec![]);
        let report = |p: f64| seen.lock().unwrap().push(p);
        let mut body = super::Progress { bytes: &data, sent: 0, progress: &report };
        let mut out = vec![];
        body.read_to_end(&mut out).unwrap();
        assert_eq!(out, data);
        let seen = seen.into_inner().unwrap();
        assert!(seen.len() >= 3 && seen.windows(2).all(|w| w[0] <= w[1]));
        assert_eq!(seen.last().copied(), Some(1.0));
    }
}
