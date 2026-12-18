//! WebSocket transport for the sync server (port of lib/editor/y-transport.ts): the §5 message
//! envelope as JSON text frames, exponential-backoff reconnects, keep-alive pings and the
//! connection status. Messages sent while disconnected are dropped: Yjs state is re-exchanged on
//! every (re)connect, so nothing is lost.
//!
//! Every connection is a task on one small current-thread tokio runtime ("leyra-sync" thread):
//! idle sockets cost no wakeups. The UI side holds a [`Transport`] handle (send, status, events);
//! dropping it closes the socket.

use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use leyra_shared::protocol::{ClientMessage, ServerMessage, parse_doc_id};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::mpsc;
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::rustls::{ClientConfig, RootCertStore};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

/// `ConnectionStatus`
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ConnectionStatus {
    Connecting,
    Online,
    Offline,
    Denied,
}

/// What a [`Transport`] delivers, in order.
#[derive(Clone, Debug)]
pub enum TransportEvent {
    Status(ConnectionStatus),
    Message(ServerMessage),
}

/// Provides the access token for each (re)connect. May block (it can refresh the session over
/// HTTP): it runs on a blocking thread, never on the sync runtime itself.
pub type TokenFn = Arc<dyn Fn() -> Option<String> + Send + Sync>;

pub struct TransportConfig {
    /// `page:<id>`, `db:<id>`, `view:<dbId>`, `workspace:<id>` or a bare page id.
    pub doc_id: String,
    /// The server origin (`http(s)://host:port`); sync is on the API port at `/sync`.
    pub base_url: String,
    pub token: TokenFn,
    pub max_backoff: Duration,
    pub ping_interval: Duration,
}

impl TransportConfig {
    pub fn new(doc_id: &str, base_url: &str, token: TokenFn) -> Self {
        TransportConfig { doc_id: doc_id.to_string(), base_url: base_url.to_string(), token, max_backoff: Duration::from_millis(15_000), ping_interval: Duration::from_millis(25_000) }
    }
}

const BASE_BACKOFF_MS: f64 = 500.0;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

enum Cmd {
    Send(String),
}

/// Handle to one sync connection. Dropping it disconnects.
pub struct Transport {
    out: mpsc::UnboundedSender<Cmd>,
    status: Arc<Mutex<ConnectionStatus>>,
    events: Option<mpsc::UnboundedReceiver<TransportEvent>>,
}

impl Transport {
    /// Opens the connection (in the background) and keeps it open until dropped.
    pub fn connect(config: TransportConfig) -> Transport {
        let room = parse_doc_id(&config.doc_id).map(|p| p.room).unwrap_or_else(|| config.doc_id.clone());
        let url = format!("{}/sync?docId={}", ws_origin(&config.base_url), crate::api::encode(&room));
        let (out, out_rx) = mpsc::unbounded_channel();
        let (ev_tx, ev_rx) = mpsc::unbounded_channel();
        let status = Arc::new(Mutex::new(ConnectionStatus::Connecting));
        let task = Task { url, config, status: status.clone(), events: ev_tx, out: out_rx, attempts: 0 };
        runtime().spawn(task.run());
        Transport { out, status, events: Some(ev_rx) }
    }

    pub fn status(&self) -> ConnectionStatus {
        *self.status.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Sends when the socket is open; returns false (and drops the message) otherwise.
    pub fn send(&self, message: &ClientMessage) -> bool {
        if self.status() != ConnectionStatus::Online {
            return false;
        }
        let Ok(text) = serde_json::to_string(message) else { return false };
        self.out.send(Cmd::Send(text)).is_ok()
    }

    /// The event stream (status changes and server messages). Taken once.
    pub fn take_events(&mut self) -> Option<mpsc::UnboundedReceiver<TransportEvent>> {
        self.events.take()
    }
}

/// The browser's `online` event for every transport (y-transport.ts `onOnline`): connections
/// waiting to retry reconnect now, with a fresh backoff. Called when the session is back.
pub fn reconnect_all() {
    reconnect_signal().notify_waiters();
}

fn reconnect_signal() -> &'static tokio::sync::Notify {
    static SIGNAL: OnceLock<tokio::sync::Notify> = OnceLock::new();
    SIGNAL.get_or_init(tokio::sync::Notify::new)
}

/// `http://h:p` → `ws://h:p` (`https` → `wss`).
pub fn ws_origin(base: &str) -> String {
    let base = base.trim_end_matches('/');
    if let Some(rest) = base.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = base.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        base.to_string()
    }
}

/// The shared runtime: one thread, started on first use.
fn runtime() -> &'static tokio::runtime::Handle {
    static RT: OnceLock<tokio::runtime::Handle> = OnceLock::new();
    RT.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("leyra-sync".into())
            .stack_size(512 * 1024)
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("sync runtime");
                let _ = tx.send(rt.handle().clone());
                rt.block_on(std::future::pending::<()>());
            })
            .expect("sync thread");
        rx.recv().expect("sync runtime handle")
    })
}

struct Task {
    url: String,
    config: TransportConfig,
    status: Arc<Mutex<ConnectionStatus>>,
    events: mpsc::UnboundedSender<TransportEvent>,
    out: mpsc::UnboundedReceiver<Cmd>,
    attempts: u32,
}

/// How a session ended.
enum End {
    /// The handle was dropped.
    Stopped,
    Closed(Option<u16>),
}

impl Task {
    fn set_status(&self, status: ConnectionStatus) {
        let mut current = self.status.lock().unwrap_or_else(|p| p.into_inner());
        if *current != status {
            *current = status;
            drop(current);
            let _ = self.events.send(TransportEvent::Status(status));
        }
    }

    async fn run(mut self) {
        loop {
            self.set_status(ConnectionStatus::Connecting);
            let token_fn = self.config.token.clone();
            let token = tokio::task::spawn_blocking(move || token_fn()).await.ok().flatten();
            let full = match &token {
                Some(t) => format!("{}&token={}", self.url, crate::api::encode(t)),
                None => self.url.clone(),
            };
            let end = match tokio::time::timeout(CONNECT_TIMEOUT, open(&full)).await {
                Ok(Ok(Stream::Plain(ws))) => self.session(ws).await,
                Ok(Ok(Stream::Tls(ws))) => self.session(*ws).await,
                // 1008/4xxx-style refusals happen before the upgrade (HTTP 401/403): retry with
                // backoff either way, like the web client.
                _ => End::Closed(None),
            };
            match end {
                End::Stopped => return,
                End::Closed(code) => self.set_status(if code == Some(1008) { ConnectionStatus::Denied } else { ConnectionStatus::Offline }),
            }
            if !self.backoff().await {
                return;
            }
        }
    }

    /// Waits before reconnecting; false when the handle was dropped meanwhile.
    async fn backoff(&mut self) -> bool {
        let jitter = 0.75 + (uuid::Uuid::new_v4().as_u128() % 1000) as f64 / 2000.0;
        let max = self.config.max_backoff.as_millis() as f64;
        let delay = (BASE_BACKOFF_MS * 2f64.powi(self.attempts.min(16) as i32)).min(max) * jitter;
        self.attempts += 1;
        let sleep = tokio::time::sleep(Duration::from_millis(delay as u64));
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                _ = &mut sleep => return true,
                _ = reconnect_signal().notified() => {
                    self.attempts = 0;
                    return true;
                }
                cmd = self.out.recv() => if cmd.is_none() { return false },
            }
        }
    }

    async fn session<S: AsyncRead + AsyncWrite + Unpin>(&mut self, mut ws: tokio_tungstenite::WebSocketStream<S>) -> End {
        self.attempts = 0;
        self.set_status(ConnectionStatus::Online);
        let every = self.config.ping_interval;
        let mut ping = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
        let ping_text = serde_json::to_string(&ClientMessage::Ping).unwrap_or_default();
        loop {
            tokio::select! {
                frame = ws.next() => match frame {
                    Some(Ok(Message::Text(text))) => {
                        // Malformed or unknown frames are ignored.
                        if let Ok(message) = serde_json::from_str::<ServerMessage>(text.as_str()) {
                            let _ = self.events.send(TransportEvent::Message(message));
                        }
                    }
                    Some(Ok(Message::Close(frame))) => return End::Closed(frame.map(|f| u16::from(f.code))),
                    Some(Ok(_)) => {}
                    Some(Err(_)) | None => return End::Closed(None),
                },
                cmd = self.out.recv() => match cmd {
                    Some(Cmd::Send(text)) => {
                        if ws.send(Message::text(text)).await.is_err() {
                            return End::Closed(None);
                        }
                    }
                    None => {
                        let _ = ws.close(Some(tokio_tungstenite::tungstenite::protocol::CloseFrame { code: CloseCode::Normal, reason: "".into() })).await;
                        return End::Stopped;
                    }
                },
                _ = ping.tick() => {
                    if ws.send(Message::text(ping_text.clone())).await.is_err() {
                        return End::Closed(None);
                    }
                }
            }
        }
    }
}

enum Stream {
    Plain(tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>),
    Tls(Box<tokio_tungstenite::WebSocketStream<tokio_rustls::client::TlsStream<tokio::net::TcpStream>>>),
}

/// TCP (+ TLS for wss) and the WebSocket handshake.
async fn open(url: &str) -> anyhow::Result<Stream> {
    let (secure, rest) = if let Some(r) = url.strip_prefix("wss://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("ws://") {
        (false, r)
    } else {
        anyhow::bail!("not a websocket url");
    };
    let authority = rest.split(['/', '?']).next().unwrap_or_default();
    let (host, port) = split_host_port(authority, if secure { 443 } else { 80 });
    let tcp = tokio::net::TcpStream::connect((host.as_str(), port)).await?;
    let _ = tcp.set_nodelay(true);
    if secure {
        let name = ServerName::try_from(host.clone())?;
        let tls = tokio_rustls::TlsConnector::from(tls_config()?).connect(name, tcp).await?;
        let (ws, _) = tokio_tungstenite::client_async(url, tls).await?;
        Ok(Stream::Tls(Box::new(ws)))
    } else {
        let (ws, _) = tokio_tungstenite::client_async(url, tcp).await?;
        Ok(Stream::Plain(ws))
    }
}

/// `host:port`, `[v6]:port`, `host` → (host without brackets, port).
fn split_host_port(authority: &str, default_port: u16) -> (String, u16) {
    if let Some(rest) = authority.strip_prefix('[') {
        let (host, after) = rest.split_once(']').unwrap_or((rest, ""));
        let port = after.strip_prefix(':').and_then(|p| p.parse().ok()).unwrap_or(default_port);
        return (host.to_string(), port);
    }
    match authority.rsplit_once(':') {
        Some((host, port)) if port.chars().all(|c| c.is_ascii_digit()) && !port.is_empty() => (host.to_string(), port.parse().unwrap_or(default_port)),
        _ => (authority.to_string(), default_port),
    }
}

fn tls_config() -> anyhow::Result<Arc<ClientConfig>> {
    static CONFIG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    if let Some(c) = CONFIG.get() {
        return Ok(c.clone());
    }
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    // Same as the server's SMTP client: ring keeps the build C-compiler-only.
    #[allow(deprecated)]
    let provider = tokio_rustls::rustls::crypto::ring::default_provider();
    let config = ClientConfig::builder_with_provider(Arc::new(provider)).with_safe_default_protocol_versions()?.with_root_certificates(roots).with_no_client_auth();
    Ok(CONFIG.get_or_init(|| Arc::new(config)).clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        assert_eq!(ws_origin("http://127.0.0.1:3000/"), "ws://127.0.0.1:3000");
        assert_eq!(ws_origin("https://leyra.example"), "wss://leyra.example");
        assert_eq!(split_host_port("127.0.0.1:3000", 80), ("127.0.0.1".into(), 3000));
        assert_eq!(split_host_port("leyra.example", 443), ("leyra.example".into(), 443));
        assert_eq!(split_host_port("[::1]:8080", 80), ("::1".into(), 8080));
    }
}
