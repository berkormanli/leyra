//! The sync client (port of lib/editor/y-transport.ts + collab.ts): one WebSocket per room on the
//! server's `/sync` endpoint, authenticated with the current access token.
//!
//! Reusable for any room (`page:<id>`, `db:<id>`, `view:<dbId>`, `workspace:<id>`):
//!
//! ```ignore
//! // In a view: join `db:<id>` and react to its notices.
//! let mut room = sync::connect(&leyra_shared::protocol::db_doc_id(&db_id), cx);
//! self.listener = Some(sync::listen(&mut room, cx, |this, event, cx| match event {
//!     TransportEvent::Message(ServerMessage::DocChanged { reason, entity_id }) => this.reload(cx),
//!     TransportEvent::Message(ServerMessage::ViewSelect { view_id, .. }) => this.select(view_id, cx),
//!     TransportEvent::Status(status) => this.status = status,
//!     _ => {}
//! }));
//! room.send(&ClientMessage::ViewSelect { view_id, actor_id: None });
//! self.room = Some(room); // dropping the Transport disconnects
//! ```
//!
//! [`collab::Collab`] adds the yrs document on top (pages): offline copy, initial sync exchange,
//! local-update upload, undo/redo, awareness.

pub mod collab;
pub mod transport;

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::*;

pub use transport::{ConnectionStatus, Transport, TransportConfig, TransportEvent, reconnect_all};

use crate::api::{Client, Refresh};
use crate::ui;

/// Connects to a room on the current server with the session's access token (read again on
/// every reconnect, so refreshed tokens are picked up).
pub fn connect(doc_id: &str, cx: &App) -> Transport {
    let client = ui::client(cx);
    let base = client.base_url().to_string();
    let token: transport::TokenFn = Arc::new(move || access_token(&client));
    Transport::connect(TransportConfig::new(doc_id, &base, token))
}

/// Port of `getAccessToken` (session.ts): the in-memory token, or, when there is none (an
/// offline start, a dropped session), a refresh with the stored refresh token first. Blocking.
pub fn access_token(client: &Client) -> Option<String> {
    if let Some(token) = client.access_token() {
        return Some(token);
    }
    if !client.has_stored_session() {
        return None;
    }
    match client.refresh() {
        Refresh::Ok(tokens) => Some(tokens.token),
        // The session is gone: the next API call takes the app back to sign-in.
        Refresh::Invalid => {
            client.mark_unauthorized();
            None
        }
        Refresh::Offline => None,
    }
}

/// Delivers the transport's events to a view, in order, until the returned task is dropped or
/// the view goes away. For rooms without a document (`db:<id>` notices); pages use [`listen_in`].
pub fn listen<V: 'static>(transport: &mut Transport, cx: &mut Context<V>, mut f: impl FnMut(&mut V, TransportEvent, &mut Context<V>) + 'static) -> Task<()> {
    let Some(mut rx) = transport.take_events() else { return Task::ready(()) };
    cx.spawn(async move |this, cx| {
        while let Some(event) = rx.recv().await {
            if this.update(cx, |view, cx| f(view, event, cx)).is_err() {
                break;
            }
        }
    })
}

/// [`listen`] with the window (views that move focus or edit inputs on remote changes).
pub fn listen_in<V: 'static>(
    transport: &mut Transport,
    window: &mut Window,
    cx: &mut Context<V>,
    mut f: impl FnMut(&mut V, TransportEvent, &mut Window, &mut Context<V>) + 'static,
) -> Task<()> {
    let Some(mut rx) = transport.take_events() else { return Task::ready(()) };
    cx.spawn_in(window, async move |this, cx| {
        while let Some(event) = rx.recv().await {
            if this.update_in(cx, |view, window, cx| f(view, event, window, cx)).is_err() {
                break;
            }
        }
    })
}

/// Where the offline copy of a document lives: next to the server's offline cache, one file per
/// doc. `None` without a cache (no server chosen yet).
pub fn offline_path(doc_id: &str, cx: &App) -> Option<PathBuf> {
    let cache = ui::with_cache(cx)?;
    let name: String = doc_id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
    Some(cache.docs_dir().join(format!("{name}.ydoc")))
}
