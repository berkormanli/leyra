//! Sync WebSocket (port of apps/backend/src/sync/ws.ts + server.ts).
//!
//! - `GET /sync?docId=page:<id>&token=<access>` (the token may also come from the access cookie)
//! - every Yjs update is persisted as a delta; rooms snapshot every N updates, every T ms and once
//!   edits pause; joining recovers snapshot + deltas
//! - awareness (presence/cursors) and view selection are relayed; viewers/commenters are read-only
//! - [`crate::events::RoomNotice`]s from the API (`state.notify_room`) are merged and pushed to
//!   live clients (deltas by seq, `doc_changed` for non-CRDT changes)

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use axum::Router;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use futures_util::{SinkExt, StreamExt};
use leyra_shared::protocol::{
    AwarenessState, AwarenessUser, ClientMessage, DocKind, ParsedDocId, ServerMessage, color_for_user, from_base64, parse_client_message, parse_doc_id,
    to_base64,
};
use leyra_shared::roles::{Role, can_edit};
use leyra_shared::ydoc::{self, yrs::Doc};
use serde_json::json;
use tokio::sync::mpsc;
use tokio::task::AbortHandle;

use crate::auth::middleware::{ACCESS_COOKIE, Via, authenticate_token};
use crate::docs::store::{self, Kind};
use crate::events::RoomNotice;
use crate::http::{ApiResult, parse_cookies};
use crate::logger;
use crate::permissions;
use crate::state::AppState;
use crate::workspaces::pages::js_slice;

const EMPTY_UPDATE_BYTES: usize = 2;
const MIN_AWARENESS_INTERVAL_MS: i64 = 100;
const MAX_PAYLOAD: usize = 8 * 1024 * 1024;
const COMPACT_EVERY: Duration = Duration::from_secs(6 * 60 * 60);

/// Port of `SyncServerOptions` (defaults from `config.sync`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncOptions {
    pub snapshot_every_updates: i64,
    pub snapshot_interval_ms: u64,
    /// Snapshot once edits pause for this long (keeps search fresh).
    pub snapshot_idle_ms: u64,
    pub room_idle_ms: u64,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Rooms of connected clients, keyed by `<kind>:<id>`.
pub struct Hub {
    rooms: Mutex<HashMap<String, Arc<Room>>>,
    overrides: RwLock<Option<SyncOptions>>,
}

struct Room {
    key: String,
    kind: DocKind,
    id: String,
    persistent: bool,
    /// Connections that joined and haven't left (guards idle disposal; changed under the map lock).
    members: AtomicUsize,
    timers: Mutex<Timers>,
    inner: tokio::sync::Mutex<RoomState>,
}

#[derive(Default)]
struct Timers {
    snapshot: Option<AbortHandle>,
    quiet: Option<AbortHandle>,
    idle: Option<AbortHandle>,
}

struct Peer {
    conn_id: String,
    tx: mpsc::UnboundedSender<Message>,
}

struct RoomState {
    doc: Option<Doc>,
    conns: Vec<Peer>,
    /// In first-seen order, like the TS `Map`.
    awareness: Vec<AwarenessState>,
    /// Highest delta seq applied to `doc`.
    seq: i64,
    /// Seq folded into the last committed snapshot.
    snapshot_seq: i64,
    updates_since_snapshot: i64,
    dirty: bool,
    last_actor_id: Option<String>,
    last_view_select: Option<String>,
}

/// The authenticated connection (`ConnData`).
struct Conn {
    conn_id: String,
    parsed: ParsedDocId,
    user_id: String,
    name: String,
    role: Role,
    read_only: bool,
    last_awareness_at: i64,
}

fn text(message: &ServerMessage) -> Message {
    Message::Text(message.to_json().into())
}

impl RoomState {
    fn send_to(&self, conn_id: &str, message: Message) {
        if let Some(peer) = self.conns.iter().find(|p| p.conn_id == conn_id) {
            let _ = peer.tx.send(message);
        }
    }

    fn broadcast(&self, message: &ServerMessage, except: Option<&str>) {
        let data = message.to_json();
        for peer in &self.conns {
            if Some(peer.conn_id.as_str()) == except {
                continue;
            }
            let _ = peer.tx.send(Message::Text(data.clone().into()));
        }
    }

    fn broadcast_diff(&self, doc: &Doc, before: &yrs::StateVector) {
        let diff = ydoc::encode_diff(doc, before);
        if diff.len() > EMPTY_UPDATE_BYTES {
            self.broadcast(&ServerMessage::Sync { payload: to_base64(&diff), initial: None, state_vector: None }, None);
        }
    }
}

impl Default for Hub {
    fn default() -> Self {
        Self::new()
    }
}

impl Hub {
    pub fn new() -> Self {
        Hub { rooms: Mutex::new(HashMap::new()), overrides: RwLock::new(None) }
    }

    /// Effective options: test overrides, else `config.sync`.
    pub fn options(&self, state: &AppState) -> SyncOptions {
        if let Some(o) = *self.overrides.read().unwrap_or_else(|p| p.into_inner()) {
            return o;
        }
        let c = &state.config.sync;
        SyncOptions {
            snapshot_every_updates: c.snapshot_every_updates,
            snapshot_interval_ms: c.snapshot_interval_ms,
            snapshot_idle_ms: c.snapshot_idle_ms,
            room_idle_ms: c.room_idle_ms,
        }
    }

    pub fn set_options(&self, options: SyncOptions) {
        *self.overrides.write().unwrap_or_else(|p| p.into_inner()) = Some(options);
    }

    fn rooms(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<Room>>> {
        self.rooms.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Open rooms.
    pub fn room_count(&self) -> usize {
        self.rooms().len()
    }

    /// Joined connections over all rooms.
    pub fn connection_count(&self) -> usize {
        self.rooms().values().map(|r| r.members.load(Ordering::SeqCst)).sum()
    }

    /// Snapshots every dirty room (tests / graceful shutdown).
    pub async fn flush(&self, state: &AppState) {
        let rooms: Vec<Arc<Room>> = self.rooms().values().cloned().collect();
        for room in rooms {
            let mut inner = room.inner.lock().await;
            snapshot(state, &room, &mut inner);
        }
    }

    /// Finds or creates (and loads) the room and counts the caller in.
    fn join(&self, state: &AppState, parsed: &ParsedDocId) -> ApiResult<Arc<Room>> {
        let mut rooms = self.rooms();
        if let Some(room) = rooms.get(&parsed.room) {
            if let Some(idle) = room.timers.lock().unwrap_or_else(|p| p.into_inner()).idle.take() {
                idle.abort();
            }
            room.members.fetch_add(1, Ordering::SeqCst);
            return Ok(room.clone());
        }
        let persisted = Kind::of(parsed.kind);
        let (doc, seq) = match persisted {
            Some(kind) => {
                let (doc, seq) = state.db.call(|c| store::load_doc(c, kind, &parsed.id))?;
                (Some(doc), seq)
            }
            None => (None, 0),
        };
        let room = Arc::new(Room {
            key: parsed.room.clone(),
            kind: parsed.kind,
            id: parsed.id.clone(),
            persistent: persisted.is_some(),
            members: AtomicUsize::new(1),
            timers: Mutex::new(Timers::default()),
            inner: tokio::sync::Mutex::new(RoomState {
                doc,
                conns: vec![],
                awareness: vec![],
                seq,
                snapshot_seq: seq,
                updates_since_snapshot: 0,
                dirty: false,
                last_actor_id: None,
                last_view_select: None,
            }),
        });
        if room.persistent {
            let interval = Duration::from_millis(self.options(state).snapshot_interval_ms.max(1));
            let (st, r) = (state.clone(), room.clone());
            let task = tokio::spawn(async move {
                loop {
                    tokio::time::sleep(interval).await;
                    let mut inner = r.inner.lock().await;
                    if inner.dirty {
                        snapshot(&st, &r, &mut inner);
                    }
                }
            });
            room.timers.lock().unwrap_or_else(|p| p.into_inner()).snapshot = Some(task.abort_handle());
        }
        rooms.insert(parsed.room.clone(), room.clone());
        Ok(room)
    }

    /// Disposes the room after `room_idle_ms` unless someone joined in the meantime.
    fn schedule_dispose(&self, state: &AppState, room: &Arc<Room>) {
        let delay = Duration::from_millis(self.options(state).room_idle_ms);
        let (st, r) = (state.clone(), room.clone());
        let task = tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            st.sync.dispose(&r);
        });
        let mut timers = room.timers.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(old) = timers.idle.replace(task.abort_handle()) {
            old.abort();
        }
    }

    fn dispose(&self, room: &Arc<Room>) {
        let mut rooms = self.rooms();
        if room.members.load(Ordering::SeqCst) > 0 {
            return;
        }
        if rooms.get(&room.key).is_some_and(|r| Arc::ptr_eq(r, room)) {
            rooms.remove(&room.key);
        }
        let mut timers = room.timers.lock().unwrap_or_else(|p| p.into_inner());
        for handle in [timers.snapshot.take(), timers.quiet.take()].into_iter().flatten() {
            handle.abort();
        }
        timers.idle = None;
    }

    /// Applies a room notice (`handleNotice`).
    pub async fn handle_notice(&self, state: &AppState, notice: RoomNotice) {
        let room = self.rooms().get(&notice.room).cloned();
        let Some(room) = room else { return };
        let mut inner = room.inner.lock().await;
        if notice.event.as_deref() == Some("changed") {
            inner.broadcast(&ServerMessage::DocChanged { reason: notice.reason, entity_id: notice.entity_id }, None);
            return;
        }
        let (Some(seq), Some(kind)) = (notice.seq, Kind::of(room.kind)) else { return };
        if inner.doc.is_none() {
            return;
        }
        let update = match state.db.call(|c| store::get_update(c, kind, &room.id, seq)) {
            Ok(Some(u)) => u,
            Ok(None) => return,
            Err(err) => {
                logger::warn("notice failed", json!({ "room": room.key, "error": err.to_string() }));
                return;
            }
        };
        let Some(doc) = inner.doc.as_ref() else { return };
        let before = ydoc::state_vector(doc);
        if let Err(err) = ydoc::apply_update(doc, &update) {
            logger::warn("notice failed", json!({ "room": room.key, "error": err.to_string() }));
            return;
        }
        inner.seq = inner.seq.max(seq);
        if let Some(doc) = inner.doc.as_ref() {
            inner.broadcast_diff(doc, &before);
        }
    }
}

/// Applies deltas persisted elsewhere (API writes) the room hasn't seen; broadcasts the difference.
fn catch_up(state: &AppState, room: &Room, inner: &mut RoomState) -> ApiResult<()> {
    let (Some(kind), Some(doc)) = (Kind::of(room.kind), inner.doc.as_ref()) else { return Ok(()) };
    let missing = state.db.call(|c| store::updates_after(c, kind, &room.id, inner.snapshot_seq))?;
    if missing.is_empty() {
        return Ok(());
    }
    let before = ydoc::state_vector(doc);
    let mut seq = inner.seq;
    for (s, update) in &missing {
        ydoc::apply_update(doc, update).map_err(|e| crate::http::ApiError::internal(e.to_string()))?;
        seq = seq.max(*s);
    }
    inner.seq = seq;
    if let Some(doc) = inner.doc.as_ref() {
        inner.broadcast_diff(doc, &before);
    }
    Ok(())
}

/// `snapshot(room)`: folds a dirty room into its snapshot.
fn snapshot(state: &AppState, room: &Room, inner: &mut RoomState) {
    let Some(kind) = Kind::of(room.kind) else { return };
    if inner.doc.is_none() || !inner.dirty {
        return;
    }
    inner.dirty = false;
    inner.updates_since_snapshot = 0;
    let result = catch_up(state, room, inner).and_then(|_| {
        let doc = inner.doc.as_ref().expect("persistent room has a doc");
        store::commit_snapshot(state, kind, &room.id, doc, inner.seq, inner.last_actor_id.as_deref())
    });
    match result {
        Ok(true) => inner.snapshot_seq = inner.seq,
        Ok(false) => {}
        Err(err) => {
            inner.dirty = true;
            logger::error("snapshot failed", json!({ "room": room.key, "error": err.to_string() }));
        }
    }
}

fn handle_sync(state: &AppState, room: &Arc<Room>, inner: &mut RoomState, conn: &Conn, payload: String) {
    if conn.read_only {
        inner.send_to(&conn.conn_id, text(&ServerMessage::error("read-only access: updates are not accepted")));
        return;
    }
    let Some(doc) = inner.doc.as_ref() else { return };
    let update = from_base64(&payload);
    if update.len() <= EMPTY_UPDATE_BYTES {
        return;
    }
    let applied = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| ydoc::apply_update(doc, &update)));
    if let Err(err) = applied.unwrap_or_else(|_| Err(ydoc::YError("panic while applying".into()))) {
        inner.send_to(&conn.conn_id, text(&ServerMessage::error("invalid update")));
        logger::warn("invalid sync update", json!({ "room": room.key, "error": err.to_string() }));
        return;
    }
    inner.broadcast(&ServerMessage::Sync { payload, initial: None, state_vector: None }, Some(&conn.conn_id));
    inner.dirty = true;
    inner.last_actor_id = Some(conn.user_id.clone());
    inner.updates_since_snapshot += 1;
    if let Some(kind) = Kind::of(room.kind) {
        match state.db.call(|c| store::append(c, kind, &room.id, &update, &conn.conn_id)) {
            Ok(seq) => inner.seq = inner.seq.max(seq),
            Err(err) => logger::error("delta persist failed", json!({ "room": room.key, "error": err.to_string() })),
        }
    }
    let options = state.sync.options(state);
    if inner.updates_since_snapshot >= options.snapshot_every_updates {
        snapshot(state, room, inner);
    }
    let (st, r) = (state.clone(), room.clone());
    let delay = Duration::from_millis(options.snapshot_idle_ms);
    let task = tokio::spawn(async move {
        tokio::time::sleep(delay).await;
        let mut inner = r.inner.lock().await;
        if inner.dirty {
            snapshot(&st, &r, &mut inner);
        }
    });
    let mut timers = room.timers.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(old) = timers.quiet.replace(task.abort_handle()) {
        old.abort();
    }
}

fn handle_awareness(inner: &mut RoomState, conn: &mut Conn, state_in: AwarenessState) {
    let now = now_ms();
    if now - conn.last_awareness_at < MIN_AWARENESS_INTERVAL_MS {
        return;
    }
    conn.last_awareness_at = now;
    // Identity always comes from the authenticated connection, never from the client.
    let trusted = AwarenessState {
        client_id: conn.conn_id.clone(),
        user: AwarenessUser { id: conn.user_id.clone(), name: conn.name.clone(), color: color_for_user(&conn.user_id).to_string() },
        block_id: state_in.block_id.map(|b| js_slice(&b, 64)),
        offset: state_in.offset,
        tool: state_in.tool.map(|t| js_slice(&t, 32)),
        view_id: state_in.view_id.map(|v| js_slice(&v, 64)),
        updated_at: Some(now),
    };
    match inner.awareness.iter_mut().find(|a| a.client_id == conn.conn_id) {
        Some(existing) => *existing = trusted.clone(),
        None => inner.awareness.push(trusted.clone()),
    }
    inner.broadcast(&ServerMessage::Awareness { states: vec![trusted], removed: None }, Some(&conn.conn_id));
}

async fn handle_message(state: &AppState, room: &Arc<Room>, conn: &mut Conn, message: Message) {
    let mut inner = room.inner.lock().await;
    let raw = match message {
        Message::Text(t) => t.to_string(),
        // Binary frames are raw Yjs updates (compact alternative to the JSON envelope).
        Message::Binary(b) => {
            handle_sync(state, room, &mut inner, conn, to_base64(&b));
            return;
        }
        _ => return,
    };
    let Some(message) = parse_client_message(&raw) else {
        inner.send_to(&conn.conn_id, text(&ServerMessage::error("unrecognised message")));
        return;
    };
    match message {
        ClientMessage::Sync { payload } => handle_sync(state, room, &mut inner, conn, payload),
        ClientMessage::Awareness { payload } => handle_awareness(&mut inner, conn, payload),
        ClientMessage::Ping => inner.send_to(&conn.conn_id, text(&ServerMessage::Pong { server_time: now_ms() })),
        ClientMessage::ViewSelect { view_id, .. } => {
            let enriched = ServerMessage::ViewSelect {
                view_id: js_slice(&view_id, 64),
                actor_id: Some(conn.user_id.clone()),
                actor_name: Some(conn.name.clone()),
                server: true,
                server_time: now_ms(),
            };
            inner.last_view_select = Some(enriched.to_json());
            inner.broadcast(&enriched, Some(&conn.conn_id));
        }
    }
}

async fn run_connection(state: AppState, socket: WebSocket, mut conn: Conn) {
    let (mut sink, mut stream) = socket.split();
    let (tx, mut rx) = mpsc::unbounded_channel::<Message>();
    let writer = tokio::spawn(async move {
        while let Some(message) = rx.recv().await {
            let closing = matches!(message, Message::Close(_));
            if sink.send(message).await.is_err() || closing {
                break;
            }
        }
        let _ = sink.close().await;
    });

    let room = match state.sync.join(&state, &conn.parsed) {
        Ok(room) => room,
        Err(err) => {
            logger::error("room load failed", json!({ "room": conn.parsed.room, "error": err.to_string() }));
            let _ = tx.send(text(&ServerMessage::error("failed to load document")));
            let _ = tx.send(Message::Close(Some(CloseFrame { code: 1011, reason: "load failed".into() })));
            drop(tx);
            let _ = writer.await;
            return;
        }
    };
    {
        let mut inner = room.inner.lock().await;
        inner.conns.push(Peer { conn_id: conn.conn_id.clone(), tx: tx.clone() });
        let send = |m: Message| {
            let _ = tx.send(m);
        };
        send(text(&ServerMessage::Ready {
            doc_id: room.key.clone(),
            client_id: conn.conn_id.clone(),
            role: conn.role.as_str().to_string(),
            read_only: conn.read_only,
            persistent: room.persistent,
        }));
        if let Some(doc) = inner.doc.as_ref() {
            send(text(&ServerMessage::Sync {
                payload: to_base64(&ydoc::encode_state(doc)),
                initial: Some(true),
                state_vector: Some(to_base64(&ydoc::encode_state_vector(doc))),
            }));
        }
        if !inner.awareness.is_empty() {
            send(text(&ServerMessage::Awareness { states: inner.awareness.clone(), removed: None }));
        }
        if let Some(view) = &inner.last_view_select {
            send(Message::Text(view.clone().into()));
        }
    }
    drop(tx);

    while let Some(Ok(message)) = stream.next().await {
        if matches!(message, Message::Close(_)) {
            break;
        }
        handle_message(&state, &room, &mut conn, message).await;
    }

    // close
    {
        let mut inner = room.inner.lock().await;
        inner.conns.retain(|p| p.conn_id != conn.conn_id);
        let before = inner.awareness.len();
        inner.awareness.retain(|a| a.client_id != conn.conn_id);
        if inner.awareness.len() != before {
            inner.broadcast(&ServerMessage::Awareness { states: vec![], removed: Some(vec![conn.conn_id.clone()]) }, None);
        }
        if inner.conns.is_empty() {
            snapshot(&state, &room, &mut inner);
        }
    }
    let left = {
        let _rooms = state.sync.rooms();
        room.members.fetch_sub(1, Ordering::SeqCst) == 1
    };
    if left {
        state.sync.schedule_dispose(&state, &room);
    }
    let _ = writer.await;
}

/// Default access rules: page → page role, db/view → database role, workspace → membership.
fn access(state: &AppState, parsed: &ParsedDocId, user_id: &str) -> ApiResult<Role> {
    state.db.call(|c| match parsed.kind {
        DocKind::Page => Ok(permissions::require_page(c, &parsed.id, user_id, Role::Viewer)?.1),
        DocKind::Db | DocKind::View => Ok(permissions::require_database(c, &parsed.id, user_id, Role::Viewer)?.1),
        DocKind::Workspace => permissions::require_workspace_role(c, &parsed.id, user_id, Role::Viewer),
    })
}

fn plain(status: u16, body: &str) -> Response {
    (StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), body.to_string()).into_response()
}

/// `GET /sync?docId=...`: authenticates, checks access, then upgrades.
async fn upgrade(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
    ws: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    let Some(parsed) = parse_doc_id(query.get("docId").map(String::as_str).unwrap_or_default()) else {
        return plain(400, "invalid docId");
    };
    let query_token = query.get("token").filter(|t| !t.is_empty()).cloned();
    let (token, via) = match query_token {
        Some(t) => (t, Via::Query),
        None => match parse_cookies(&headers).remove(ACCESS_COOKIE).filter(|t| !t.is_empty()) {
            Some(t) => (t, Via::Cookie),
            None => return plain(401, "token required"),
        },
    };
    let auth = match authenticate_token(&state, &token, via) {
        Ok(a) => a,
        Err(err) => return plain(err.status.as_u16(), &err.message),
    };
    let role = match access(&state, &parsed, &auth.user_id) {
        Ok(r) => r,
        Err(err) => return plain(err.status.as_u16(), if err.status.as_u16() == 500 { "error" } else { &err.message }),
    };
    let Ok(ws) = ws else { return plain(400, "Upgrade failed") };
    let conn = Conn {
        conn_id: crate::db::new_id(),
        parsed,
        name: auth.name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| auth.email.clone()),
        user_id: auth.user_id,
        role,
        read_only: !can_edit(Some(role)),
        last_awareness_at: 0,
    };
    ws.max_message_size(MAX_PAYLOAD).on_upgrade(move |socket| run_connection(state, socket, conn))
}

/// `GET /sync?docId=...&token=...` (WebSocket upgrade).
pub fn router() -> Router<AppState> {
    Router::new().route("/sync", get(upgrade))
}

/// Background work: room notices from the API, delta compaction.
pub fn start(state: &AppState) {
    let mut notices = state.rooms.subscribe();
    let st = state.clone();
    tokio::spawn(async move {
        loop {
            match notices.recv().await {
                Ok(notice) => st.sync.handle_notice(&st, notice).await,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => logger::warn("room notices lagged", json!({ "skipped": n })),
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
    let st = state.clone();
    tokio::spawn(async move {
        let mut every = tokio::time::interval(COMPACT_EVERY);
        every.tick().await;
        loop {
            every.tick().await;
            match st.db.call(|c| store::compact_all(c, &st.config.sync)) {
                Ok(n) => logger::debug("job deltas.compact done", json!({ "result": n })),
                Err(err) => logger::error("job deltas.compact failed", json!({ "error": err.to_string() })),
            }
        }
    });
}
