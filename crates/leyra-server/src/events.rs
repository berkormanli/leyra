//! In-process domain events and room notices (port of apps/backend/src/modules/events).
//!
//! - [`DomainEvent`]s are emitted by the services after a write (never while holding the db
//!   connection). Listeners (search indexer, automations, plugins, sync) are registered at startup
//!   with [`EventBus::on`]; they must not block: do work in `tokio::spawn`.
//! - [`RoomNotice`]s replace Postgres LISTEN/NOTIFY: the API tells the sync hub that a document got
//!   a persisted delta (`seq`) or changed outside the CRDT (`event: "changed"`). The Rust server is
//!   one process, so this is a broadcast channel.

use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};

use crate::state::AppState;

#[derive(Debug, Clone)]
pub enum DomainEvent {
    PageChanged { page_id: String },
    PageDeleted { page_id: String },
    DatabaseChanged { db_id: String },
    DatabaseDeleted { db_id: String },
    /// `created` distinguishes inserts; `changed` lists updated property ids ("title" included);
    /// `origin` tags automation writes (they never trigger other automations).
    EntryChanged { entry_id: String, db_id: String, created: bool, changed: Option<Vec<String>>, origin: Option<String> },
    EntryDeleted { entry_id: String, db_id: String },
    FileDeleted { file_id: String, storage_key: String },
}

type Listener = Arc<dyn Fn(&AppState, &DomainEvent) + Send + Sync>;

#[derive(Default)]
pub struct EventBus {
    listeners: RwLock<Vec<Listener>>,
}

impl EventBus {
    pub fn on(&self, listener: impl Fn(&AppState, &DomainEvent) + Send + Sync + 'static) {
        self.listeners.write().unwrap_or_else(|p| p.into_inner()).push(Arc::new(listener));
    }

    pub fn emit(&self, state: &AppState, event: DomainEvent) {
        let listeners = self.listeners.read().unwrap_or_else(|p| p.into_inner()).clone();
        for listener in listeners {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| listener(state, &event)));
            if result.is_err() {
                crate::logger::error("event listener failed", serde_json::json!({ "event": format!("{event:?}") }));
            }
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomNotice {
    pub room: String,
    /// A persisted Yjs delta the sync hub should load and broadcast.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seq: Option<i64>,
    /// "changed": a non-CRDT change (REST metadata / database entries) clients should refetch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entity_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
}

impl RoomNotice {
    /// `{ room, event: "changed", reason, entityId? }`
    pub fn changed(room: impl Into<String>, reason: &str, entity_id: Option<String>) -> Self {
        RoomNotice { room: room.into(), event: Some("changed".into()), reason: Some(reason.into()), entity_id, ..Default::default() }
    }
}
