//! Phase 0 / part B: how small can the Rust core be?
//!
//! A minimal leyra node: axum on a single-threaded tokio runtime, SQLite (WAL) and yrs rooms.
//! It speaks the existing sync protocol (`/sync?docId=page:<uuid>`, JSON envelopes with base64
//! Yjs updates, see packages/shared/src/protocol.ts) so the Bun load client (load.ts, real Yjs)
//! can drive it exactly like the current backend.
//!
//!   core-footprint [--port 3100] [--db leyra-spike.db]
//!
//! Persistence follows TECHNICAL_SOURCE_OF_TRUTH.md §5: every update is a delta row
//! (page_updates), folded into pages.snapshot every 50 updates and when the last client leaves;
//! empty rooms are dropped from memory. No auth: this measures the footprint, not the features.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Json, Response};
use axum::routing::get;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use futures_util::{SinkExt, StreamExt};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use yrs::Doc;
use yrs_compat::{apply_update, encode_state, encode_state_vector, plaintext, read_blocks};

const SNAPSHOT_EVERY: u32 = 50;
const EMPTY_UPDATE_BYTES: usize = 2;

struct Room {
    doc: Doc,
    seq: i64,
    since_snapshot: u32,
    conns: HashMap<String, mpsc::UnboundedSender<Message>>,
    awareness: HashMap<String, Value>,
}

struct App {
    db: Mutex<Connection>,
    rooms: Mutex<HashMap<String, Room>>,
}

type Shared = Arc<App>;

fn open_db(path: &str) -> anyhow::Result<Connection> {
    let db = Connection::open(path)?;
    db.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA cache_size = -2000;          -- ~2 MB page cache
         CREATE TABLE IF NOT EXISTS pages (
           id TEXT PRIMARY KEY,
           snapshot BLOB,
           snapshot_seq INTEGER NOT NULL DEFAULT 0,
           plaintext TEXT NOT NULL DEFAULT '',
           updated_at TEXT NOT NULL DEFAULT (datetime('now'))
         );
         CREATE TABLE IF NOT EXISTS page_updates (
           page_id TEXT NOT NULL,
           seq INTEGER NOT NULL,
           data BLOB NOT NULL,
           PRIMARY KEY (page_id, seq)
         );",
    )?;
    Ok(db)
}

/// Snapshot + deltas after it (recovery, §5).
fn load_doc(db: &Connection, page_id: &str) -> anyhow::Result<(Doc, i64)> {
    let doc = yrs_compat::new_doc(None);
    db.execute("INSERT OR IGNORE INTO pages (id) VALUES (?1)", params![page_id])?;
    let (snapshot, snapshot_seq): (Option<Vec<u8>>, i64) =
        db.query_row("SELECT snapshot, snapshot_seq FROM pages WHERE id = ?1", params![page_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    if let Some(state) = snapshot {
        apply_update(&doc, &state)?;
    }
    let mut seq = snapshot_seq;
    let mut stmt = db.prepare_cached("SELECT seq, data FROM page_updates WHERE page_id = ?1 AND seq > ?2 ORDER BY seq")?;
    let rows = stmt.query_map(params![page_id, snapshot_seq], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?)))?;
    for row in rows {
        let (s, data) = row?;
        apply_update(&doc, &data)?;
        seq = s;
    }
    Ok((doc, seq))
}

fn snapshot(db: &Connection, page_id: &str, room: &mut Room) -> anyhow::Result<()> {
    let state = encode_state(&room.doc);
    let text = plaintext(&read_blocks(&room.doc));
    db.execute(
        "UPDATE pages SET snapshot = ?2, snapshot_seq = ?3, plaintext = ?4, updated_at = datetime('now') WHERE id = ?1 AND snapshot_seq <= ?3",
        params![page_id, state, room.seq, text],
    )?;
    // Compaction: deltas folded into the snapshot (the real server keeps them 7 days for history).
    db.execute("DELETE FROM page_updates WHERE page_id = ?1 AND seq <= ?2", params![page_id, room.seq])?;
    room.since_snapshot = 0;
    Ok(())
}

fn send(tx: &mpsc::UnboundedSender<Message>, msg: &Value) {
    let _ = tx.send(Message::Text(msg.to_string().into()));
}

fn broadcast(room: &Room, msg: &Value, except: Option<&str>) {
    let text = msg.to_string();
    for (id, tx) in &room.conns {
        if Some(id.as_str()) != except {
            let _ = tx.send(Message::Text(text.clone().into()));
        }
    }
}

async fn health() -> Json<Value> {
    Json(json!({ "ok": true, "service": "leyra-core-spike" }))
}

/// GET /api/v1/pages/{id}/blocks — from the open room, or snapshot + deltas.
async fn page_blocks(State(app): State<Shared>, Path(id): Path<String>) -> Response {
    if let Some(room) = app.rooms.lock().unwrap().get(&format!("page:{id}")) {
        return Json(json!({ "blocks": read_blocks(&room.doc), "open": true })).into_response();
    }
    let db = app.db.lock().unwrap();
    let exists: Option<String> = db.query_row("SELECT id FROM pages WHERE id = ?1", params![id], |r| r.get(0)).optional().unwrap_or(None);
    if exists.is_none() {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "not_found" }))).into_response();
    }
    match load_doc(&db, &id) {
        Ok((doc, _)) => Json(json!({ "blocks": read_blocks(&doc), "open": false })).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn sync_upgrade(State(app): State<Shared>, Query(q): Query<HashMap<String, String>>, ws: WebSocketUpgrade) -> Response {
    let doc_id = q.get("docId").cloned().unwrap_or_default();
    let Some(page_id) = doc_id.strip_prefix("page:").map(str::to_string) else {
        return (StatusCode::BAD_REQUEST, "docId must be page:<id>").into_response();
    };
    ws.max_message_size(8 * 1024 * 1024).on_upgrade(move |socket| connection(app, socket, doc_id, page_id))
}

async fn connection(app: Shared, socket: WebSocket, room_key: String, page_id: String) {
    let conn_id = uuid::Uuid::new_v4().to_string();
    let (mut sink, mut stream) = socket.split();
    let (tx, mut rx) = mpsc::unbounded_channel::<Message>();

    // Join: load the room if needed, send ready + full state + state vector + current awareness.
    {
        let mut rooms = app.rooms.lock().unwrap();
        if !rooms.contains_key(&room_key) {
            let loaded = load_doc(&app.db.lock().unwrap(), &page_id);
            match loaded {
                Ok((doc, seq)) => {
                    rooms.insert(room_key.clone(), Room { doc, seq, since_snapshot: 0, conns: HashMap::new(), awareness: HashMap::new() });
                }
                Err(e) => {
                    send(&tx, &json!({ "type": "error", "message": format!("failed to load document: {e}") }));
                    return;
                }
            }
        }
        let room = rooms.get_mut(&room_key).unwrap();
        room.conns.insert(conn_id.clone(), tx.clone());
        send(&tx, &json!({ "type": "ready", "docId": room_key, "clientId": conn_id, "role": "owner", "readOnly": false, "persistent": true }));
        send(&tx, &json!({
            "type": "sync",
            "payload": B64.encode(encode_state(&room.doc)),
            "initial": true,
            "stateVector": B64.encode(encode_state_vector(&room.doc)),
        }));
        if !room.awareness.is_empty() {
            send(&tx, &json!({ "type": "awareness", "states": room.awareness.values().cloned().collect::<Vec<_>>() }));
        }
    }

    let writer = tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            if sink.send(msg).await.is_err() {
                break;
            }
        }
    });

    while let Some(Ok(msg)) = stream.next().await {
        let Message::Text(text) = msg else {
            if matches!(msg, Message::Close(_)) {
                break;
            }
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(text.as_str()) else {
            send(&tx, &json!({ "type": "error", "message": "unrecognised message" }));
            continue;
        };
        match value["type"].as_str() {
            Some("sync") => {
                let Some(bytes) = value["payload"].as_str().and_then(|p| B64.decode(p).ok()) else {
                    send(&tx, &json!({ "type": "error", "message": "invalid update" }));
                    continue;
                };
                if bytes.len() <= EMPTY_UPDATE_BYTES {
                    continue;
                }
                let mut rooms = app.rooms.lock().unwrap();
                let Some(room) = rooms.get_mut(&room_key) else { continue };
                if apply_update(&room.doc, &bytes).is_err() {
                    send(&tx, &json!({ "type": "error", "message": "invalid update" }));
                    continue;
                }
                room.seq += 1;
                room.since_snapshot += 1;
                let db = app.db.lock().unwrap();
                if let Err(e) = db.execute("INSERT INTO page_updates (page_id, seq, data) VALUES (?1, ?2, ?3)", params![page_id, room.seq, bytes]) {
                    eprintln!("persist failed: {e}");
                }
                broadcast(room, &json!({ "type": "sync", "payload": value["payload"] }), Some(&conn_id));
                if room.since_snapshot >= SNAPSHOT_EVERY {
                    if let Err(e) = snapshot(&db, &page_id, room) {
                        eprintln!("snapshot failed: {e}");
                    }
                }
            }
            Some("awareness") => {
                let mut rooms = app.rooms.lock().unwrap();
                if let Some(room) = rooms.get_mut(&room_key) {
                    let mut state = value["payload"].clone();
                    if let Some(obj) = state.as_object_mut() {
                        obj.insert("clientId".into(), json!(conn_id));
                    }
                    room.awareness.insert(conn_id.clone(), state.clone());
                    broadcast(room, &json!({ "type": "awareness", "states": [state] }), Some(&conn_id));
                }
            }
            Some("ping") => {
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
                send(&tx, &json!({ "type": "pong", "serverTime": now }));
            }
            _ => send(&tx, &json!({ "type": "error", "message": "unrecognised message" })),
        }
    }

    // Leave: drop presence; the last one out snapshots and unloads the room.
    {
        let mut rooms = app.rooms.lock().unwrap();
        let mut unload = false;
        if let Some(room) = rooms.get_mut(&room_key) {
            room.conns.remove(&conn_id);
            room.awareness.remove(&conn_id);
            broadcast(room, &json!({ "type": "awareness", "states": [], "removed": [conn_id] }), None);
            if room.conns.is_empty() {
                if room.since_snapshot > 0 {
                    if let Err(e) = snapshot(&app.db.lock().unwrap(), &page_id, room) {
                        eprintln!("snapshot failed: {e}");
                    }
                }
                unload = true;
            }
        }
        if unload {
            rooms.remove(&room_key);
        }
    }
    drop(tx);
    let _ = writer.await;
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let arg = |name: &str, default: &str| -> String {
        args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned().unwrap_or_else(|| default.to_string())
    };
    let port: u16 = arg("--port", "3100").parse()?;
    let db_path = arg("--db", "leyra-spike.db");

    let app: Shared = Arc::new(App { db: Mutex::new(open_db(&db_path)?), rooms: Mutex::new(HashMap::new()) });
    let router = Router::new()
        .route("/health", get(health))
        .route("/api/v1/pages/{id}/blocks", get(page_blocks))
        .route("/sync", get(sync_upgrade))
        .with_state(app);

    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    println!("leyra core spike on http://127.0.0.1:{port} (db {db_path}, pid {})", std::process::id());
    axum::serve(listener, router)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
