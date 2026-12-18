//! Leyra server: a 1:1 port of the Bun backend (apps/backend) to Rust.
//!
//! - REST API under `/api/v1` (same routes, payloads and status codes as the Bun API, see docs/api.md)
//! - sync WebSocket at `/sync` (same JSON protocol, Yjs updates via yrs)
//! - SQLite instead of Postgres, SQLite FTS5 instead of Meilisearch, disk storage by default.
//!
//! [`serve`] runs it as a standalone server (`leyra-server` binary); [`start`] embeds it in the
//! desktop app on a local port.

pub mod audit;
pub mod auth;
pub mod automations;
pub mod config;
pub mod db;
pub mod docs;
pub mod events;
pub mod files;
pub mod http;
pub mod jobs;
pub mod logger;
pub mod mail;
pub mod permissions;
pub mod plugins;
pub mod routes;
pub mod search;
pub mod state;
pub mod sync;
pub mod templates;
pub mod web;
pub mod workspaces;

use std::net::SocketAddr;
use std::time::Instant;

use axum::Router;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use serde_json::json;

pub use config::Config;
pub use state::AppState;

const CORS_HEADERS: &str = "authorization, content-type, x-leyra-client";
const CORS_METHODS: &str = "GET, POST, PATCH, PUT, DELETE, OPTIONS";

/// The full HTTP app: API routes, `/sync`, optional SPA, CORS and request logging.
pub fn app(state: AppState) -> Router {
    let mut router = routes::router().merge(sync::router());
    if let Some(web) = web::router(&state) {
        router = router.merge(web);
    }
    router
        .fallback(|| async { http::ApiError::new(404, "not_found", "route not found") })
        .layer(axum::extract::DefaultBodyLimit::max(64 * 1024 * 1024))
        .layer(middleware::from_fn_with_state(state.clone(), cors_and_log))
        .with_state(state)
}

async fn cors_and_log(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let started = Instant::now();
    let origin = request.headers().get(header::ORIGIN).and_then(|v| v.to_str().ok()).map(str::to_string);
    let allowed = origin.filter(|o| state.config.cors_origins.iter().any(|c| c == o));
    let method = request.method().clone();
    let path = request.uri().path().to_string();
    let mut response = if method == Method::OPTIONS {
        StatusCode::NO_CONTENT.into_response()
    } else {
        next.run(request).await
    };
    if let Some(origin) = allowed {
        let h = response.headers_mut();
        if let Ok(v) = HeaderValue::from_str(&origin) {
            h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, v);
        }
        h.insert(header::ACCESS_CONTROL_ALLOW_CREDENTIALS, HeaderValue::from_static("true"));
        h.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, HeaderValue::from_static(CORS_HEADERS));
        h.insert(header::ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static(CORS_METHODS));
        h.insert(header::ACCESS_CONTROL_MAX_AGE, HeaderValue::from_static("600"));
        h.insert(header::VARY, HeaderValue::from_static("Origin"));
    }
    if state.config.log_requests && method != Method::OPTIONS {
        logger::info("request", json!({ "method": method.as_str(), "path": path, "status": response.status().as_u16(), "ms": started.elapsed().as_millis() as u64 }));
    }
    response
}

/// Registers event hooks and starts background jobs (search indexer, automations, plugins, sync
/// timers, cleanup). Call once per [`AppState`], inside a tokio runtime.
pub fn start_background(state: &AppState) {
    search::register_hooks(state);
    automations::register_hooks(state);
    plugins::register_hooks(state);
    sync::start(state);
    jobs::start(state);
}

/// A running embedded server.
pub struct Running {
    pub addr: SocketAddr,
    pub state: AppState,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
}

impl Running {
    pub fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// Stops accepting connections and snapshots open documents.
    pub async fn stop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        self.state.sync.flush(&self.state).await;
    }
}

/// Starts the server on `addr` (port 0 = any free port) and returns once it is listening.
pub async fn start(config: Config, addr: SocketAddr) -> anyhow::Result<Running> {
    let state = AppState::new(config)?;
    start_background(&state);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let addr = listener.local_addr()?;
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let app = app(state.clone());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>())
            .with_graceful_shutdown(async move {
                let _ = rx.await;
            })
            .await;
    });
    Ok(Running { addr, state, shutdown: Some(tx) })
}

/// Standalone server (port of main.ts): the API with `/sync` on `API_PORT`, and the same sync
/// rooms on `SYNC_PORT` for clients that connect to the separate sync port.
pub async fn serve(config: Config) -> anyhow::Result<()> {
    let host: std::net::IpAddr = config.host.parse().unwrap_or([0, 0, 0, 0].into());
    let (api_port, sync_port) = (config.api_port, config.sync_port);
    let state = AppState::new(config)?;
    start_background(&state);
    let api = tokio::net::TcpListener::bind(SocketAddr::new(host, api_port)).await?;
    logger::info("api listening", json!({ "url": format!("http://{}", api.local_addr()?), "sync": true }));
    let api_app = app(state.clone());
    let api_task = tokio::spawn(async move { axum::serve(api, api_app.into_make_service_with_connect_info::<SocketAddr>()).with_graceful_shutdown(shutdown_signal()).await });
    let sync_task = if sync_port != api_port && sync_port != 0 {
        let listener = tokio::net::TcpListener::bind(SocketAddr::new(host, sync_port)).await?;
        logger::info("sync listening", json!({ "url": format!("ws://{}/sync", listener.local_addr()?) }));
        let sync_app = sync::router()
            .route("/health", axum::routing::get(|| async { axum::Json(json!({ "status": "ok", "service": "sync" })) }))
            .with_state(state.clone());
        Some(tokio::spawn(async move { axum::serve(listener, sync_app.into_make_service_with_connect_info::<SocketAddr>()).with_graceful_shutdown(shutdown_signal()).await }))
    } else {
        None
    };
    let _ = api_task.await;
    if let Some(t) = sync_task {
        let _ = t.await;
    }
    logger::info("shutting down", json!({}));
    // Snapshot open documents (main.ts: syncServer.flush() on SIGTERM/SIGINT).
    state.sync.flush(&state).await;
    Ok(())
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
}
