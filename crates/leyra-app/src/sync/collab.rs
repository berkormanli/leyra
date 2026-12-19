//! A page's yrs document bound to the offline store and the sync server (port of
//! lib/editor/collab.ts + y-bindings.ts), without any UI: the editor owns one and feeds it the
//! transport's events.
//!
//! - Local edits run in transactions with the [`LOCAL`] origin: only those are tracked by
//!   undo/redo, and every update that isn't remote or offline is sent upstream.
//! - The document is kept on disk (the browser's IndexedDB copy) and merged with the server on
//!   every (re)connect: the initial `sync` carries the server state and state vector, and we send
//!   back only what the server lacks.
//! - Awareness (presence) is relayed by the server; [`Collab::peers`] are the other connections.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use leyra_shared::blocks::BlockNode;
use leyra_shared::protocol::{AwarenessState, AwarenessUser, ClientMessage, ServerMessage, from_base64, to_base64};
use leyra_shared::ydoc::{self, YError};
use yrs::undo::Options as UndoOptions;
use yrs::updates::decoder::Decode;
use yrs::{Array, ArrayRef, Assoc, Doc, IndexedSequence, Map, Origin, Out, ReadTxn, TextRef, Transact, UndoManager, Update};

use super::transport::{ConnectionStatus, Transport, TransportEvent};

/// Origin tag for local edits.
pub const LOCAL: &str = "leyra-local";
const REMOTE: &str = "remote";
const OFFLINE: &str = "offline";
const EMPTY_UPDATE_BYTES: usize = 2;
pub const UNDO_CAPTURE_MS: u64 = 600;

/// `Presence`: what this client reports about itself.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Presence {
    pub block_id: Option<String>,
    pub offset: Option<f64>,
    pub tool: Option<String>,
}

/// A caret in a block: UTF-16 offsets (Yjs units).
#[derive(Clone, Debug, PartialEq)]
pub struct Caret {
    pub block_id: String,
    pub start: u32,
    pub end: u32,
}

/// What handling one transport event changed.
#[derive(Default, Debug)]
pub struct Changes {
    pub blocks: bool,
    pub status: bool,
    pub peers: bool,
    pub synced: bool,
    pub read_only: bool,
    /// `doc_changed` (`onMetaChanged(reason)`).
    pub meta: Option<Option<String>>,
    /// Where the caret passed in is now (after remote edits), if it was given.
    pub caret: Option<Caret>,
}

pub struct Collab {
    doc: Doc,
    arr: ArrayRef,
    undo: UndoManager,
    outbox: Arc<Mutex<Vec<Vec<u8>>>>,
    transport: Option<Transport>,
    store: Option<PathBuf>,
    dirty: bool,
    pub own_client_id: Option<String>,
    pub read_only: bool,
    pub synced: bool,
    pub status: ConnectionStatus,
    /// Other connections, in first-seen order.
    pub peers: Vec<AwarenessState>,
    last_presence: Option<Presence>,
}

impl Collab {
    /// `createCollab` over a transport joined to the document's room (none: local only).
    /// `store` is the offline copy (loaded now, written by [`Collab::save`]).
    pub fn new(transport: Option<Transport>, store: Option<PathBuf>) -> Self {
        let doc = ydoc::new_doc();
        let arr = ydoc::blocks_array(&doc);
        if let Some(bytes) = store.as_ref().and_then(|p| std::fs::read(p).ok()) {
            let _ = apply_with(&doc, &bytes, OFFLINE);
        }
        let mut undo = UndoManager::with_options(UndoOptions { capture_timeout_millis: UNDO_CAPTURE_MS, ..UndoOptions::default() });
        undo.expand_scope(&doc, &arr);
        undo.include_origin(Origin::from(LOCAL));
        let outbox: Arc<Mutex<Vec<Vec<u8>>>> = Arc::default();
        let queue = outbox.clone();
        let remote = Origin::from(REMOTE);
        let offline = Origin::from(OFFLINE);
        let _ = doc.observe_update_v1("leyra-collab", move |txn, e| {
            let origin = txn.origin();
            if origin == Some(&remote) || origin == Some(&offline) {
                return;
            }
            queue.lock().unwrap_or_else(|p| p.into_inner()).push(e.update.clone());
        });
        let status = transport.as_ref().map(Transport::status).unwrap_or(ConnectionStatus::Offline);
        Collab { doc, arr, undo, outbox, transport, store, dirty: false, own_client_id: None, read_only: false, synced: false, status, peers: vec![], last_presence: None }
    }

    #[cfg(test)]
    pub fn doc(&self) -> &Doc {
        &self.doc
    }

    pub fn transport_mut(&mut self) -> Option<&mut Transport> {
        self.transport.as_mut()
    }

    /// `readBlocks`
    pub fn blocks(&self) -> Vec<BlockNode> {
        let txn = self.doc.transact();
        ydoc::read_blocks_in(&txn, &self.arr)
    }

    /// `apply(next)`: reconciles the block list into the document as one local edit.
    pub fn apply(&mut self, next: &[BlockNode]) {
        {
            let mut txn = self.doc.transact_mut_with(LOCAL);
            ydoc::reconcile_blocks_in(&mut txn, &self.arr, next);
        }
        self.after_local();
    }

    /// Typing: the minimal text diff into one block's Y.Text (what `apply(setBlockText(..))`
    /// amounts to, without re-reading the whole list).
    pub fn set_text(&mut self, block_id: &str, text: &str) -> bool {
        let found = {
            let mut txn = self.doc.transact_mut_with(LOCAL);
            match block_text(&txn, &self.arr, block_id) {
                Some(t) => {
                    ydoc::apply_text_diff(&mut txn, &t, text);
                    true
                }
                None => false,
            }
        };
        self.after_local();
        found
    }

    pub fn undo(&mut self) -> bool {
        let changed = self.undo.undo_blocking();
        self.after_local();
        changed
    }

    pub fn redo(&mut self) -> bool {
        let changed = self.undo.redo_blocking();
        self.after_local();
        changed
    }

    /// Ends the current undo group (the next edit starts a new one).
    pub fn stop_capturing(&mut self) {
        self.undo.reset();
    }

    fn after_local(&mut self) {
        let updates: Vec<Vec<u8>> = std::mem::take(&mut *self.outbox.lock().unwrap_or_else(|p| p.into_inner()));
        if updates.is_empty() {
            return;
        }
        self.dirty = true;
        if let Some(t) = &self.transport {
            for u in updates {
                t.send(&ClientMessage::Sync { payload: to_base64(&u) });
            }
        }
    }

    /// True when the document changed since the last [`Collab::save`].
    #[cfg(test)]
    pub fn dirty(&self) -> bool {
        self.dirty
    }

    /// Writes the offline copy (`saveDoc`).
    pub fn save(&mut self) {
        self.dirty = false;
        let Some(path) = &self.store else { return };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, ydoc::encode_state(&self.doc));
    }

    /// `handleMessage` (plus the transport status). `caret` is the local caret to keep in place
    /// across remote edits (sticky indices, like the DOM keeps a selection).
    pub fn handle(&mut self, event: TransportEvent, caret: Option<&Caret>) -> Changes {
        let mut changes = Changes::default();
        match event {
            TransportEvent::Status(status) => {
                self.status = status;
                changes.status = true;
                if status != ConnectionStatus::Online && !self.peers.is_empty() {
                    self.peers.clear();
                    changes.peers = true;
                }
            }
            TransportEvent::Message(message) => match message {
                ServerMessage::Ready { client_id, read_only, .. } => {
                    self.own_client_id = Some(client_id);
                    if self.read_only != read_only {
                        self.read_only = read_only;
                        changes.read_only = true;
                    }
                }
                ServerMessage::Sync { payload, initial, state_vector } => {
                    let sticky = caret.and_then(|c| {
                        let txn = self.doc.transact();
                        let text = block_text(&txn, &self.arr, &c.block_id)?;
                        Some((text.sticky_index(&txn, c.start, Assoc::After)?, text.sticky_index(&txn, c.end, Assoc::After)?))
                    });
                    if apply_with(&self.doc, &from_base64(&payload), REMOTE).is_ok() {
                        self.dirty = true;
                        changes.blocks = true;
                    }
                    if let (Some(c), Some((s, e))) = (caret, sticky) {
                        let txn = self.doc.transact();
                        if let (Some(s), Some(e)) = (s.get_offset(&txn), e.get_offset(&txn)) {
                            changes.caret = Some(Caret { block_id: c.block_id.clone(), start: s.index, end: e.index });
                        }
                    }
                    if initial == Some(true) {
                        // Send back only what the server is missing (offline edits).
                        let diff = match state_vector.as_deref() {
                            Some(sv) => ydoc::encode_diff_from(&self.doc, &from_base64(sv)).unwrap_or_default(),
                            None => ydoc::encode_state(&self.doc),
                        };
                        if diff.len() > EMPTY_UPDATE_BYTES {
                            if let Some(t) = &self.transport {
                                t.send(&ClientMessage::Sync { payload: to_base64(&diff) });
                            }
                        }
                        self.mark_synced();
                        changes.synced = true;
                        if let Some(p) = self.last_presence.clone() {
                            self.send_presence(&p);
                        }
                    }
                }
                ServerMessage::Awareness { states, removed } => {
                    for state in states {
                        if Some(&state.client_id) == self.own_client_id.as_ref() {
                            continue;
                        }
                        match self.peers.iter_mut().find(|p| p.client_id == state.client_id) {
                            Some(existing) => *existing = state,
                            None => self.peers.push(state),
                        }
                    }
                    for id in removed.unwrap_or_default() {
                        self.peers.retain(|p| p.client_id != id);
                    }
                    changes.peers = true;
                }
                ServerMessage::DocChanged { reason, .. } => changes.meta = Some(reason),
                _ => {}
            },
        }
        changes
    }

    /// True once the server state was merged (or we gave up waiting and work offline).
    pub fn mark_synced(&mut self) {
        self.synced = true;
    }

    /// `setPresence` (the caller throttles to `AWARENESS_THROTTLE_MS`).
    pub fn send_presence(&mut self, presence: &Presence) {
        self.last_presence = Some(presence.clone());
        let Some(t) = &self.transport else { return };
        let payload = AwarenessState {
            client_id: self.own_client_id.clone().unwrap_or_else(|| "pending".into()),
            user: AwarenessUser { id: String::new(), name: String::new(), color: String::new() },
            block_id: presence.block_id.clone(),
            offset: presence.offset,
            tool: presence.tool.clone(),
            view_id: None,
            updated_at: None,
        };
        t.send(&ClientMessage::Awareness { payload });
    }
}

impl Drop for Collab {
    fn drop(&mut self) {
        if self.dirty {
            self.save();
        }
    }
}

/// `Y.applyUpdate(doc, update, origin)`.
pub fn apply_with(doc: &Doc, update: &[u8], origin: &str) -> Result<(), YError> {
    let update = Update::decode_v1(update).map_err(|e| YError(format!("decode: {e}")))?;
    doc.transact_mut_with(origin).apply_update(update).map_err(|e| YError(format!("apply: {e}")))
}

/// The Y.Text of the block with `id`.
pub fn block_text<T: ReadTxn>(txn: &T, arr: &ArrayRef, id: &str) -> Option<TextRef> {
    arr.iter(txn).find_map(|item| match item {
        Out::YMap(map) => {
            let matches = matches!(map.get(txn, "id"), Some(Out::Any(yrs::Any::String(s))) if &*s == id);
            if !matches {
                return None;
            }
            match map.get(txn, "text") {
                Some(Out::YText(t)) => Some(t),
                _ => None,
            }
        }
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use leyra_shared::blocks::{BlockType, create_block, props};
    use serde_json::json;

    fn para(text: &str) -> BlockNode {
        create_block(BlockType::Paragraph, props(&[("text", json!(text))]))
    }

    #[test]
    fn local_edits_undo_and_redo() {
        let mut c = Collab::new(None, None);
        let a = para("hello");
        c.apply(std::slice::from_ref(&a));
        c.stop_capturing();
        assert!(c.set_text(&a.id, "hello world"));
        assert_eq!(c.blocks()[0].text(), "hello world");
        assert!(c.undo());
        assert_eq!(c.blocks()[0].text(), "hello");
        assert!(c.redo());
        assert_eq!(c.blocks()[0].text(), "hello world");
        assert!(c.dirty());
    }

    #[test]
    fn remote_edits_keep_the_caret_and_are_not_undone() {
        let mut a = Collab::new(None, None);
        let block = para("abcdef");
        a.apply(std::slice::from_ref(&block));
        a.stop_capturing();
        // A peer starting from the same state types at the start.
        let peer = ydoc::doc_from_state(&ydoc::encode_state(a.doc())).unwrap();
        let before = ydoc::state_vector(&peer);
        {
            let arr = ydoc::blocks_array(&peer);
            let mut txn = peer.transact_mut();
            let t = block_text(&txn, &arr, &block.id).unwrap();
            yrs::Text::insert(&t, &mut txn, 0, "XY");
        }
        let update = ydoc::encode_diff(&peer, &before);
        let caret = Caret { block_id: block.id.clone(), start: 3, end: 3 };
        let ch = a.handle(TransportEvent::Message(ServerMessage::Sync { payload: to_base64(&update), initial: None, state_vector: None }), Some(&caret));
        assert!(ch.blocks);
        assert_eq!(a.blocks()[0].text(), "XYabcdef");
        assert_eq!(ch.caret.unwrap().start, 5);
        // undo only touches our own edits
        a.set_text(&block.id, "XYabcdef!");
        assert!(a.undo());
        assert_eq!(a.blocks()[0].text(), "XYabcdef");
    }

    /// y-bindings.ts (`bindEditorToYDoc`): `read` is `readBlocks`, `apply(next)` reconciles
    /// `next` into the doc, and the blocks follow every change, local or remote.
    #[test]
    fn binds_the_block_list_like_y_bindings() {
        let mut c = Collab::new(None, None);
        let (a, b, d) = (para("one"), para("two"), create_block(BlockType::Todo, props(&[("text", json!("three")), ("done", json!(false))])));
        let steps: Vec<Vec<BlockNode>> = vec![
            vec![a.clone()],
            vec![a.clone(), b.clone(), d.clone()],
            // props change
            vec![a.clone(), b.clone(), { let mut d = d.clone(); d.props.insert("done".into(), json!(true)); d }],
            // move
            vec![d.clone(), a.clone(), b.clone()],
            // delete
            vec![d.clone(), b.clone()],
        ];
        for next in &steps {
            c.apply(next);
            let read = c.blocks();
            let ids = |l: &[BlockNode]| l.iter().map(|x| (x.id.clone(), x.text().to_string())).collect::<Vec<_>>();
            assert_eq!(ids(&read), ids(next));
            for (r, n) in read.iter().zip(next) {
                assert_eq!(r.props, n.props, "props of {}", n.id);
            }
        }
        // A peer's change (here: a block it inserts) shows in the bound list.
        let peer = ydoc::doc_from_state(&ydoc::encode_state(c.doc())).unwrap();
        let before = ydoc::state_vector(&peer);
        {
            let arr = ydoc::blocks_array(&peer);
            let mut txn = peer.transact_mut();
            let mut list = ydoc::read_blocks_in(&txn, &arr);
            list.push(para("from a peer"));
            ydoc::reconcile_blocks_in(&mut txn, &arr, &list);
        }
        let update = ydoc::encode_diff(&peer, &before);
        let ch = c.handle(TransportEvent::Message(ServerMessage::Sync { payload: to_base64(&update), initial: None, state_vector: None }), None);
        assert!(ch.blocks);
        assert_eq!(c.blocks().last().map(|x| x.text().to_string()).as_deref(), Some("from a peer"));
    }

    #[test]
    fn offline_copy_round_trips() {
        let dir = std::env::temp_dir().join(format!("leyra-collab-{}", uuid::Uuid::new_v4().simple()));
        let path = dir.join("page.ydoc");
        {
            let mut c = Collab::new(None, Some(path.clone()));
            c.apply(&[para("kept")]);
        }
        let c = Collab::new(None, Some(path));
        assert_eq!(c.blocks()[0].text(), "kept");
        let _ = std::fs::remove_dir_all(dir);
    }
}
