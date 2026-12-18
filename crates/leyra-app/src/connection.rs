//! Where the app's server is.
//!
//! - **Local**: `leyra-server` runs in-process on 127.0.0.1 (random port) with its data under the
//!   app-data folder; the app talks to it over HTTP like any client.
//! - **Remote**: a server URL the user entered.
//!
//! The choice is remembered in `connection.json`; sessions are kept per server (`sessions/`).

use std::path::{Path, PathBuf};
use std::sync::mpsc;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "lowercase")]
pub enum Mode {
    Local,
    Remote { url: String },
}

impl Mode {
    pub fn label(&self) -> String {
        match self {
            Mode::Local => "This computer".into(),
            Mode::Remote { url } => url.clone(),
        }
    }

    /// Key for per-server files (session, last workspace).
    pub fn key(&self) -> String {
        match self {
            Mode::Local => "local".into(),
            Mode::Remote { url } => url.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect(),
        }
    }
}

/// The app's folders under the OS app-data directory (or `--data-dir`).
#[derive(Debug, Clone)]
pub struct Paths {
    pub root: PathBuf,
}

impl Paths {
    pub fn new(root: Option<PathBuf>) -> Self {
        let root = root.unwrap_or_else(|| dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("Leyra"));
        let _ = std::fs::create_dir_all(&root);
        Paths { root }
    }
    pub fn connection_file(&self) -> PathBuf {
        self.root.join("connection.json")
    }
    pub fn local_server_dir(&self) -> PathBuf {
        self.root.join("local")
    }
    pub fn session_file(&self, mode: &Mode) -> PathBuf {
        self.root.join("sessions").join(format!("{}.json", mode.key()))
    }
    pub fn prefs_file(&self) -> PathBuf {
        self.root.join("prefs.json")
    }
    pub fn cache_file(&self, mode: &Mode) -> PathBuf {
        self.root.join("cache").join(format!("{}.json", mode.key()))
    }
}

pub fn load_mode(paths: &Paths) -> Option<Mode> {
    std::fs::read_to_string(paths.connection_file()).ok().and_then(|s| serde_json::from_str(&s).ok())
}

pub fn save_mode(paths: &Paths, mode: Option<&Mode>) {
    match mode {
        Some(m) => {
            let _ = std::fs::write(paths.connection_file(), serde_json::to_string_pretty(m).unwrap_or_default());
        }
        None => {
            let _ = std::fs::remove_file(paths.connection_file());
        }
    }
}

/// Normalizes what the user typed as a server address: adds `http://` when the scheme is
/// missing and drops trailing slashes.
pub fn normalize_url(input: &str) -> Option<String> {
    let s = input.trim().trim_end_matches('/');
    if s.is_empty() || s.contains(char::is_whitespace) {
        return None;
    }
    let url = if s.starts_with("http://") || s.starts_with("https://") { s.to_string() } else { format!("http://{s}") };
    let host = url.split("://").nth(1).unwrap_or("");
    if host.is_empty() { None } else { Some(url) }
}

/// A per-install signing secret for the embedded server (the default `changeme` would let any
/// local process mint tokens).
fn local_secret(dir: &Path) -> String {
    let path = dir.join("jwt-secret");
    if let Ok(s) = std::fs::read_to_string(&path) {
        let s = s.trim().to_string();
        if s.len() >= 32 {
            return s;
        }
    }
    let secret = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
    let _ = std::fs::write(&path, &secret);
    secret
}

/// The running embedded server: the signal that stops it and its thread.
static LOCAL: std::sync::Mutex<Option<(tokio::sync::oneshot::Sender<()>, std::thread::JoinHandle<()>)>> = std::sync::Mutex::new(None);
/// Where the embedded server runs: its data folder and address (kept to restart it, see
/// [`restart_local`]).
static PLACE: std::sync::Mutex<Option<(PathBuf, std::net::SocketAddr)>> = std::sync::Mutex::new(None);

/// Starts the embedded server on its own thread (a current-thread tokio runtime: the server is
/// single-user here, and one thread keeps the footprint small). Returns its base URL. Starting
/// again while it runs returns the same server.
pub fn start_local(dir: PathBuf) -> anyhow::Result<String> {
    if let Some((_, addr)) = PLACE.lock().unwrap().clone() {
        return Ok(format!("http://{addr}"));
    }
    std::fs::create_dir_all(&dir)?;
    let addr = spawn_local(&dir, ([127, 0, 0, 1], 0).into())?;
    *PLACE.lock().unwrap() = Some((dir, addr));
    Ok(format!("http://{addr}"))
}

/// Runs the server on `addr` until [`stop_local`]; returns the address it listens on.
fn spawn_local(dir: &Path, addr: std::net::SocketAddr) -> anyhow::Result<std::net::SocketAddr> {
    let mut config = leyra_server::Config::local(dir.to_path_buf());
    config.auth.jwt_secret = local_secret(dir);
    let (tx, rx) = mpsc::channel::<anyhow::Result<std::net::SocketAddr>>();
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let handle = std::thread::Builder::new().name("leyra-server".into()).spawn(move || {
        let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(rt) => rt,
            Err(e) => {
                let _ = tx.send(Err(e.into()));
                return;
            }
        };
        rt.block_on(async move {
            match leyra_server::start(config, addr).await {
                Ok(mut running) => {
                    let _ = tx.send(Ok(running.addr));
                    // Serve until the app quits, then flush (sync rooms) and stop.
                    let _ = stop_rx.await;
                    running.stop().await;
                }
                Err(e) => {
                    let _ = tx.send(Err(e));
                }
            }
        });
        // Dropping the runtime ends every connection still open (sync sockets included).
    })?;
    let addr = rx.recv()??;
    *LOCAL.lock().unwrap() = Some((stop_tx, handle));
    Ok(addr)
}

/// Stops the embedded server, if one runs, and waits (up to 5 s) for it to finish.
pub fn stop_local() {
    let Some((stop, handle)) = LOCAL.lock().unwrap().take() else { return };
    let _ = stop.send(());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !handle.is_finished() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// Starts the embedded server again after [`stop_local`], on the same port and data folder (the
/// self-test's "server back" step: clients reconnect to the address they knew). Blocking.
pub fn restart_local() -> anyhow::Result<String> {
    let Some((dir, addr)) = PLACE.lock().unwrap().clone() else { anyhow::bail!("the local server never started") };
    if LOCAL.lock().unwrap().is_some() {
        return Ok(format!("http://{addr}"));
    }
    // The port was ours a moment ago; give the OS a few tries to release it.
    let mut last = None;
    for _ in 0..50 {
        match spawn_local(&dir, addr) {
            Ok(addr) => return Ok(format!("http://{addr}")),
            Err(e) => last = Some(e),
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Err(last.unwrap_or_else(|| anyhow::anyhow!("could not restart the local server")))
}
