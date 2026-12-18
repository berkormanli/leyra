//! The block editor prototype: a leyra page (yrs document) as a list of blocks.
//!
//! - One `TextareaState` edits the focused block (raw text, markers visible). Every other block is
//!   drawn as styled text with the markers hidden (inline.rs).
//! - Typing goes into the block's Y.Text as a prefix/suffix diff (same as the web editor).
//! - Enter splits a block, Backspace at the start merges it into the previous one, Up/Down at the
//!   edges move between blocks, Ctrl+Z / Ctrl+Y (Ctrl+Shift+Z) are a yrs UndoManager over the
//!   whole page, so they also undo splits and merges.
//! - A simulated remote peer (Ctrl+R, or --remote) types into the focused block *before* the
//!   cursor and into other blocks. The cursor is kept with a yrs StickyIndex, and every remote
//!   change is checked: the text left of the cursor must be what it was.

use std::time::Duration;

use gpui_kit::component::input::{InputEvent, Position, Textarea, TextareaState};
use gpui_kit::component::{Icon, IconName, h_flex, v_flex};
use gpui_kit::*;
use gpui_kit::prelude::FluentBuilder as _;
use serde_json::{Value, json};
use yrs::undo::Options as UndoOptions;
use yrs::{Array, ArrayRef, Assoc, Doc, GetString, IndexedSequence, Origin, ReadTxn, Text, Transact, UndoManager};
use yrs_compat::{apply_text_diff, apply_update, block_text_ref, blocks_array, encode_diff, encode_state_vector, read_blocks};

use crate::inline::{Mark, render_inline};
use crate::style::LookExt as _;

const LOCAL: &str = "local";
const REMOTE: &str = "remote";

#[derive(Clone)]
struct BlockVm {
    id: String,
    kind: String,
    text: String,
    props: Value,
}

fn to_vm(v: &Value) -> BlockVm {
    BlockVm {
        id: v["id"].as_str().unwrap_or_default().to_string(),
        kind: v["type"].as_str().unwrap_or("paragraph").to_string(),
        text: v["props"]["text"].as_str().unwrap_or_default().to_string(),
        props: v["props"].clone(),
    }
}

fn utf16_to_byte(s: &str, utf16: usize) -> usize {
    let mut units = 0;
    for (b, c) in s.char_indices() {
        if units >= utf16 {
            return b;
        }
        units += c.len_utf16();
    }
    s.len()
}

fn byte_to_utf16(s: &str, byte: usize) -> usize {
    s[..byte.min(s.len())].encode_utf16().count()
}

/// The input positions the caret by (line, column in chars).
fn byte_to_position(s: &str, byte: usize) -> Position {
    let byte = byte.min(s.len());
    let before = &s[..byte];
    let line = before.matches('\n').count() as u32;
    let col = before.rsplit('\n').next().unwrap_or("").chars().count() as u32;
    Position::new(line, col)
}

pub struct RemoteStats {
    pub enabled: bool,
    pub edits: u64,
    pub cursor_ok: u64,
    pub cursor_bad: u64,
}

pub struct PageView {
    doc: Doc,
    arr: ArrayRef,
    blocks: Vec<BlockVm>,
    active: Option<usize>,
    input: Entity<TextareaState>,
    undo: UndoManager,
    peer: Doc,
    pub remote: RemoteStats,
    remote_tick: u64,
    remote_task: Option<Task<()>>,
    autotype_task: Option<Task<()>>,
    suppress: bool,
    scroll: ScrollHandle,
    pub dump_path: Option<String>,
    dirty_since_dump: bool,
    _subs: Vec<Subscription>,
}

impl PageView {
    pub fn new(updates: &[Vec<u8>], remote: bool, dump_path: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let doc = yrs_compat::new_doc(Some(1001));
        for u in updates {
            apply_update(&doc, u).expect("fixture applies");
        }
        let arr = blocks_array(&doc);
        let mut undo = UndoManager::with_options(UndoOptions { capture_timeout_millis: 600, ..UndoOptions::default() });
        undo.expand_scope(&doc, &arr);
        undo.include_origin(Origin::from(LOCAL));

        // The simulated remote replica starts from the same state.
        let peer = yrs_compat::new_doc(Some(2002));
        apply_update(&peer, &yrs_compat::encode_state(&doc)).unwrap();

        let input = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx);
            state.set_auto_grow(1, 40, cx);
            state.set_submit_on_enter(true, cx);
            state
        });
        let subs = vec![cx.subscribe_in(&input, window, Self::on_input)];

        let blocks = read_blocks(&doc).iter().map(to_vm).collect();
        let mut this = Self {
            doc,
            arr,
            blocks,
            active: None,
            input,
            undo,
            peer,
            remote: RemoteStats { enabled: remote, edits: 0, cursor_ok: 0, cursor_bad: 0 },
            remote_tick: 0,
            remote_task: None,
            autotype_task: None,
            suppress: false,
            scroll: ScrollHandle::new(),
            dump_path,
            dirty_since_dump: true,
            _subs: subs,
        };
        this.activate(1, None, window, cx);
        this.start_timers(window, cx);
        this
    }

    fn start_timers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.remote.enabled {
            self.remote.enabled = false;
            self.toggle_remote(window, cx);
        }
        if self.dump_path.is_some() {
            cx.spawn_in(window, async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(2)).await;
                    let Ok(()) = this.update_in(cx, |this, _, _| this.dump()) else { break };
                }
            })
            .detach();
        }
    }

    fn dump(&mut self) {
        if !self.dirty_since_dump {
            return;
        }
        if let Some(path) = &self.dump_path {
            let out = json!({
                "blocks": read_blocks(&self.doc),
                "remote": { "edits": self.remote.edits, "cursorOk": self.remote.cursor_ok, "cursorBad": self.remote.cursor_bad },
            });
            let _ = std::fs::write(path, serde_json::to_string_pretty(&out).unwrap());
            self.dirty_since_dump = false;
        }
    }

    /// Remote peer: ~7 edits/s while on. When off there is no timer at all (idle = no wakeups).
    pub fn toggle_remote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.remote.enabled = !self.remote.enabled;
        if self.remote.enabled {
            self.remote_task = Some(cx.spawn_in(window, async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_millis(150)).await;
                    if this.update_in(cx, |this, window, cx| this.remote_edit(window, cx)).is_err() {
                        break;
                    }
                }
            }));
        } else {
            self.remote_task = None;
        }
        cx.notify();
    }

    /// Text input exactly as the platform delivers it (typing and committed IME text).
    fn type_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        for ch in text.chars() {
            let s = ch.to_string();
            self.input.update(cx, |state, cx| state.replace_text_in_range(None, &s, window, cx));
        }
    }

    /// IME composition: marked (uncommitted) text, as the platform IME sends it.
    fn compose(&mut self, marked: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |state, cx| state.replace_and_mark_text_in_range(None, marked, None, window, cx));
    }

    fn doc_text(&self, ix: usize) -> String {
        let txn = self.doc.transact();
        block_text_ref(&txn, &self.arr, ix as u32).map(|t| t.get_string(&txn)).unwrap_or_default()
    }

    /// Measurement driver: after `after`, type ~8 chars/s into block 2 for `secs` seconds.
    pub fn start_autotype(&mut self, after: u64, secs: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.autotype_task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(after)).await;
            let _ = this.update_in(cx, |this, window, cx| this.activate(1, None, window, cx));
            let text: Vec<char> = "leyra typing test ".chars().collect();
            let started = std::time::Instant::now();
            let mut i = 0;
            while started.elapsed() < Duration::from_secs(secs) {
                cx.background_executor().timer(Duration::from_millis(120)).await;
                let ch = text[i % text.len()].to_string();
                if this.update_in(cx, |this, window, cx| this.type_text(&ch, window, cx)).is_err() {
                    return;
                }
                i += 1;
            }
            let _ = this.update_in(cx, |this, _, _| {
                this.dirty_since_dump = true;
                this.dump();
            });
        }));
    }

    /// Scripted checks of the editor logic; writes `out` and quits.
    pub fn start_selftest(&mut self, out: String, window: &mut Window, cx: &mut Context<Self>) {
        self.autotype_task = Some(cx.spawn_in(window, async move |this, cx| {
            let exec = cx.background_executor().clone();
            let pause = move |ms: u64| exec.timer(Duration::from_millis(ms));
            let mut checks: Vec<Value> = vec![];
            macro_rules! step {
                ($body:expr) => {{
                    let r = this.update_in(cx, $body);
                    pause(80).await;
                    r
                }};
            }
            macro_rules! check {
                ($name:expr, $f:expr) => {{
                    let (ok, detail): (bool, String) = this.update_in(cx, $f).unwrap_or((false, "view gone".into()));
                    checks.push(json!({ "check": $name, "ok": ok, "detail": detail }));
                }};
            }
            pause(500).await;

            // 1. typing goes into the block's Y.Text
            let _ = step!(|this: &mut Self, w, cx| { this.activate(1, None, w, cx); this.type_text("XY", w, cx) });
            check!("typing reaches the yrs document", |this: &mut Self, _, _| {
                let t = this.doc_text(1);
                (t.ends_with("XY") && this.blocks[1].text == t, t)
            });

            // 2. Enter at the end splits; typing lands in the new block
            let _ = step!(|this: &mut Self, w, cx| this.split(w, cx));
            let _ = step!(|this: &mut Self, w, cx| this.type_text("split", w, cx));
            check!("split creates a block and moves the caret into it", |this: &mut Self, _, _| {
                (this.blocks.len() == 201 && this.blocks[2].text == "split" && this.active == Some(2), format!("len {} active {:?} text {:?}", this.blocks.len(), this.active, this.blocks[2].text))
            });

            // 3. Backspace at the start merges into the previous block, caret at the join
            pause(700).await; // new undo group
            let _ = step!(|this: &mut Self, w, cx| { this.activate(2, Some(0), w, cx); this.merge_into_previous(w, cx) });
            check!("merge joins blocks and keeps the caret at the join", |this: &mut Self, _, cx| {
                let t = this.blocks[1].text.clone();
                let cursor = this.cursor_byte(cx);
                (this.blocks.len() == 200 && t.ends_with("XYsplit") && cursor == t.len() - "split".len(), format!("len {} cursor {cursor} text {t:?}", this.blocks.len()))
            });

            // 4. undo / redo cover structural edits (yrs UndoManager over the whole page)
            pause(700).await;
            let _ = step!(|this: &mut Self, w, cx| this.undo_redo(false, w, cx));
            check!("undo restores the merged block", |this: &mut Self, _, _| {
                (this.blocks.len() == 201 && this.blocks[2].text == "split", format!("len {} [2]={:?}", this.blocks.len(), this.blocks.get(2).map(|b| b.text.clone())))
            });
            let _ = step!(|this: &mut Self, w, cx| this.undo_redo(true, w, cx));
            check!("redo merges again", |this: &mut Self, _, _| {
                (this.blocks.len() == 200 && this.blocks[1].text.ends_with("XYsplit"), format!("len {}", this.blocks.len()))
            });

            // 5. remote edits before the caret while typing: the caret must not jump
            let _ = step!(|this: &mut Self, w, cx| this.activate(1, None, w, cx));
            for ch in "remotetest".chars() {
                let _ = step!(|this: &mut Self, w, cx| this.remote_edit(w, cx));
                let s = ch.to_string();
                let _ = step!(move |this: &mut Self, w, cx| this.type_text(&s, w, cx));
            }
            check!("remote edits before the caret do not move it", |this: &mut Self, _, _| {
                let t = this.doc_text(1);
                (t.ends_with("XYsplitremotetest") && this.remote.cursor_bad == 0 && this.remote.edits == 10, format!("cursor kept {}/{} text {t:?}", this.remote.cursor_ok, this.remote.cursor_ok + this.remote.cursor_bad))
            });

            // 6. IME: composing text stays out of the document until it is committed
            let _ = step!(|this: &mut Self, w, cx| this.compose("にほん", w, cx));
            check!("IME composition is not written to the document", |this: &mut Self, _, cx| {
                let composing = this.input.read(cx).is_composing();
                let t = this.doc_text(1);
                (composing && t.ends_with("remotetest"), format!("composing {composing} doc {t:?} input {:?}", this.input_text(cx)))
            });
            let _ = step!(|this: &mut Self, w, cx| this.type_text("日本", w, cx));
            check!("committed IME text reaches the document", |this: &mut Self, _, cx| {
                let composing = this.input.read(cx).is_composing();
                let t = this.doc_text(1);
                (!composing && t.ends_with("remotetest日本"), format!("composing {composing} doc {t:?}"))
            });

            // 7. astral characters + a remote edit: UTF-16 sticky index vs byte cursor
            let _ = step!(|this: &mut Self, w, cx| this.type_text("👍🏽", w, cx));
            let _ = step!(|this: &mut Self, w, cx| this.remote_edit(w, cx));
            let _ = step!(|this: &mut Self, w, cx| this.type_text("x", w, cx));
            check!("emoji + remote edit keeps the caret", |this: &mut Self, _, _| {
                let t = this.doc_text(1);
                (t.ends_with("日本👍🏽x") && this.remote.cursor_bad == 0, format!("{t:?}"))
            });

            // 8. the peer replica converged with everything
            check!("local doc and remote peer converge", |this: &mut Self, _, _| {
                let a = read_blocks(&this.doc);
                let b = read_blocks(&this.peer);
                (a == b, format!("{} vs {} blocks", a.len(), b.len()))
            });

            let _ = this.update_in(cx, |this, _, cx| {
                let passed = checks.iter().filter(|c| c["ok"] == true).count();
                let report = json!({
                    "passed": passed,
                    "failed": checks.len() - passed,
                    "checks": checks,
                    // Yjs reads this back in spike/yrs-compat/js/verify.ts
                    "yjsCheck": {
                        "name": "gpui_selftest",
                        "updates": [base64::Engine::encode(&base64::engine::general_purpose::STANDARD, yrs_compat::encode_state(&this.doc))],
                        "expected": read_blocks(&this.doc),
                    }
                });
                let _ = std::fs::write(&out, serde_json::to_string_pretty(&report).unwrap());
                cx.quit();
            });
        }));
    }

    pub fn status(&self) -> String {
        format!(
            "{} blocks · editing #{} · undo {} · remote {} ({} edits, cursor kept {}/{})",
            self.blocks.len(),
            self.active.map(|a| (a + 1).to_string()).unwrap_or("-".into()),
            self.undo.undo_stack().len(),
            if self.remote.enabled { "on" } else { "off" },
            self.remote.edits,
            self.remote.cursor_ok,
            self.remote.cursor_ok + self.remote.cursor_bad
        )
    }

    // ---- yrs <-> view ---------------------------------------------------------------------

    fn reload_blocks(&mut self) {
        self.blocks = read_blocks(&self.doc).iter().map(to_vm).collect();
        self.dirty_since_dump = true;
    }

    fn cursor_byte(&self, cx: &App) -> usize {
        self.input.read(cx).cursor()
    }

    fn input_text(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }

    fn set_input(&mut self, text: &str, cursor_byte: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.suppress = true;
        let pos = byte_to_position(text, cursor_byte);
        self.input.update(cx, |state, cx| {
            state.set_value(text.to_string(), window, cx);
            state.set_cursor_position(pos, window, cx);
        });
        self.suppress = false;
    }

    /// Focus block `ix` with the caret at `cursor_utf16` (None = end of text).
    fn activate(&mut self, ix: usize, cursor_utf16: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= self.blocks.len() {
            return;
        }
        self.active = Some(ix);
        let text = self.blocks[ix].text.clone();
        let byte = cursor_utf16.map(|u| utf16_to_byte(&text, u)).unwrap_or(text.len());
        self.set_input(&text, byte, window, cx);
        self.input.update(cx, |state, cx| state.focus(window, cx));
        self.scroll.scroll_to_item(ix);
        cx.notify();
    }

    /// Local edits are sent to the peer right away (what the sync socket would do).
    fn push_to_peer(&mut self) {
        let sv = encode_state_vector(&self.peer);
        if let Ok(diff) = encode_diff(&self.doc, &sv) {
            let _ = apply_update(&self.peer, &diff);
        }
    }

    fn on_input(&mut self, _: &Entity<TextareaState>, event: &InputEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            InputEvent::Change => {
                if self.suppress || self.input.read(cx).is_composing() {
                    return; // IME: only committed text goes into the document
                }
                let Some(ix) = self.active else { return };
                let value = self.input_text(cx);
                if value == self.blocks[ix].text {
                    return;
                }
                {
                    let mut txn = self.doc.transact_mut_with(LOCAL);
                    if let Some(t) = block_text_ref(&txn, &self.arr, ix as u32) {
                        apply_text_diff(&mut txn, &t, &value);
                    }
                }
                self.blocks[ix].text = value;
                self.dirty_since_dump = true;
                self.push_to_peer();
                cx.notify();
            }
            InputEvent::PressEnter { shift, .. } => {
                if *shift {
                    self.input.update(cx, |s, cx| s.insert("\n", window, cx));
                } else {
                    self.split(window, cx);
                }
            }
            _ => {}
        }
    }

    fn split(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.active else { return };
        let text = self.input_text(cx);
        let cursor = self.cursor_byte(cx).min(text.len());
        let (head, tail) = text.split_at(cursor);
        let kind = match self.blocks[ix].kind.as_str() {
            k @ ("bulleted_list" | "numbered_list" | "todo") => k.to_string(),
            _ => "paragraph".to_string(),
        };
        let mut props = json!({ "text": tail });
        if kind == "todo" {
            props["done"] = json!(false);
        }
        let new_block = json!({ "id": uuid_v4(), "type": kind, "props": props, "children": [] });
        {
            let mut txn = self.doc.transact_mut_with(LOCAL);
            if let Some(t) = block_text_ref(&txn, &self.arr, ix as u32) {
                apply_text_diff(&mut txn, &t, head);
            }
            self.arr.insert(&mut txn, ix as u32 + 1, yrs_compat::block_prelim(&new_block));
        }
        self.reload_blocks();
        self.push_to_peer();
        self.activate(ix + 1, Some(0), window, cx);
    }

    fn merge_into_previous(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.active else { return };
        if ix == 0 {
            return;
        }
        let prev_len16 = self.blocks[ix - 1].text.encode_utf16().count();
        let joined = format!("{}{}", self.blocks[ix - 1].text, self.blocks[ix].text);
        {
            let mut txn = self.doc.transact_mut_with(LOCAL);
            if let Some(t) = block_text_ref(&txn, &self.arr, ix as u32 - 1) {
                apply_text_diff(&mut txn, &t, &joined);
            }
            self.arr.remove(&mut txn, ix as u32);
        }
        self.reload_blocks();
        self.push_to_peer();
        self.activate(ix - 1, Some(prev_len16), window, cx);
    }

    fn undo_redo(&mut self, redo: bool, window: &mut Window, cx: &mut Context<Self>) {
        let changed = if redo { self.undo.redo_blocking() } else { self.undo.undo_blocking() };
        if !changed {
            return;
        }
        let keep = self.active.unwrap_or(0);
        self.reload_blocks();
        self.push_to_peer();
        let ix = keep.min(self.blocks.len().saturating_sub(1));
        self.activate(ix, None, window, cx);
    }

    /// Capture phase: runs before the input sees the key.
    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.active else { return };
        let ks = &ev.keystroke;
        let m = &ks.modifiers;
        let state = self.input.read(cx);
        let cursor = state.cursor();
        let has_selection = !state.selected_range().is_empty();
        let len = state.text().len();
        match ks.key.as_str() {
            "z" if m.control && !m.shift => {
                self.undo_redo(false, window, cx);
                cx.stop_propagation();
            }
            "y" if m.control => {
                self.undo_redo(true, window, cx);
                cx.stop_propagation();
            }
            "z" if m.control && m.shift => {
                self.undo_redo(true, window, cx);
                cx.stop_propagation();
            }
            "r" if m.control => {
                self.toggle_remote(window, cx);
                cx.stop_propagation();
            }
            "backspace" if cursor == 0 && !has_selection && ix > 0 => {
                self.merge_into_previous(window, cx);
                cx.stop_propagation();
            }
            "up" if cursor == 0 && ix > 0 => {
                self.activate(ix - 1, None, window, cx);
                cx.stop_propagation();
            }
            "down" if cursor == len && ix + 1 < self.blocks.len() => {
                self.activate(ix + 1, Some(0), window, cx);
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    // ---- simulated remote peer --------------------------------------------------------------

    fn remote_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.remote_tick += 1;
        let n = self.blocks.len() as u32;
        if n == 0 {
            return;
        }
        let active = self.active;
        // The peer types at the *start* of the focused block (left of the local cursor, the
        // worst case for cursor stability) and at the end of some other block.
        let peer_arr = blocks_array(&self.peer);
        {
            let mut txn = self.peer.transact_mut_with(REMOTE);
            let word = ["remote ", "edit ", "· "][(self.remote_tick % 3) as usize];
            if let Some(a) = active {
                if let Some(t) = block_text_ref(&txn, &peer_arr, a as u32) {
                    t.insert(&mut txn, 0, word);
                }
            }
            let other = ((self.remote_tick * 37) % n as u64) as u32;
            if let Some(t) = block_text_ref(&txn, &peer_arr, other) {
                let len = t.len(&txn);
                t.insert(&mut txn, len, "+");
            }
        }
        // Receive it like a sync message: keep the caret with a sticky index.
        let local_sv = encode_state_vector(&self.doc);
        let Ok(diff) = encode_diff(&self.peer, &local_sv) else { return };
        let (before_left, sticky) = match active {
            Some(a) => {
                let text = self.input_text(cx);
                let cursor = self.cursor_byte(cx).min(text.len());
                let left: String = text[..cursor].chars().rev().take(8).collect();
                let txn = self.doc.transact();
                let sticky = block_text_ref(&txn, &self.arr, a as u32)
                    .and_then(|t| t.sticky_index(&txn, byte_to_utf16(&text, cursor) as u32, Assoc::After));
                (Some(left), sticky)
            }
            None => (None, None),
        };
        if apply_update(&self.doc, &diff).is_err() {
            return;
        }
        self.remote.edits += 1;
        self.reload_blocks();
        if let (Some(a), Some(sticky)) = (active, sticky) {
            let new16 = {
                let txn = self.doc.transact();
                sticky.get_offset(&txn).map(|o| o.index as usize)
            };
            if let Some(new16) = new16 {
                let text = self.blocks[a].text.clone();
                let byte = utf16_to_byte(&text, new16);
                self.set_input(&text, byte, window, cx);
                let after_left: String = text[..byte].chars().rev().take(8).collect();
                if Some(after_left) == before_left {
                    self.remote.cursor_ok += 1;
                } else {
                    self.remote.cursor_bad += 1;
                }
            }
        }
        cx.notify();
    }

    // ---- rendering --------------------------------------------------------------------------

    fn render_block(&self, ix: usize, block: &BlockVm, number: usize, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.look();
        let level = block.props["level"].as_i64();
        let heading = block.kind == "heading";
        let (size, weight, top) = match (block.kind.as_str(), level) {
            ("heading", Some(1)) => (px(27.), FontWeight::SEMIBOLD, px(22.)),
            ("heading", Some(2)) => (px(21.), FontWeight::SEMIBOLD, px(16.)),
            ("heading", _) => (px(17.5), FontWeight::SEMIBOLD, px(10.)),
            _ => (px(15.5), FontWeight::NORMAL, px(0.)),
        };
        let done = block.props["done"].as_bool().unwrap_or(false);
        let marker: Option<AnyElement> = match block.kind.as_str() {
            "bulleted_list" => Some(div().size(px(5.)).mt(px(10.)).mx_auto().rounded_full().bg(p.ink_soft).into_any_element()),
            "numbered_list" => Some(div().text_color(p.ink_soft).text_right().child(format!("{number}.")).into_any_element()),
            "todo" => Some(
                div()
                    .id(("todo", ix))
                    .mt(px(4.))
                    .size(px(16.))
                    .rounded(px(4.))
                    .border_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .map(|d| if done { d.bg(p.accent).border_color(p.accent) } else { d.border_color(p.ink_faint).hover(|s| s.bg(p.hover)) })
                    .when(done, |d| d.child(Icon::new(IconName::Check).size_3().text_color(p.accent_ink)))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_todo(ix, cx)))
                    .into_any_element(),
            ),
            _ => None,
        };
        let body: AnyElement = if Some(ix) == self.active {
            // The kit's multi-line editor keeps a 10px inner padding even without its frame;
            // pull it back so the focused block lines up with the others.
            div()
                .ml(px(-10.))
                .child(
                    Textarea::new(&self.input)
                        .appearance(false)
                        .text_size(size)
                        .font_weight(weight)
                        .when(heading, |t| t.font_family(p.title_font)),
                )
                .into_any_element()
        } else {
            let inline = render_inline(&block.text);
            let highlights = inline.marks.iter().map(|(range, mark)| {
                let style = match mark {
                    Mark::Bold => HighlightStyle { font_weight: Some(FontWeight::BOLD), ..Default::default() },
                    Mark::Italic => HighlightStyle { font_style: Some(FontStyle::Italic), ..Default::default() },
                    Mark::Code => HighlightStyle { background_color: Some(p.code_bg), color: Some(p.code_ink), ..Default::default() },
                    Mark::Strike => HighlightStyle { strikethrough: Some(StrikethroughStyle { thickness: px(1.), color: None }), ..Default::default() },
                    Mark::Link => HighlightStyle {
                        color: Some(p.accent),
                        underline: Some(UnderlineStyle { thickness: px(1.), color: Some(p.accent.opacity(0.4)), wavy: false }),
                        ..Default::default()
                    },
                };
                (range.clone(), style)
            });
            let text = if inline.text.is_empty() { " ".to_string() } else { inline.text };
            div()
                .id(("block-text", ix))
                .w_full()
                .text_size(size)
                .font_weight(weight)
                .when(heading, |d| d.font_family(p.title_font))
                .when(block.kind == "todo" && done, |d| d.text_color(p.ink_faint).line_through())
                .when(block.kind == "quote", |d| d.text_color(p.ink_soft).italic())
                .cursor_text()
                .child(StyledText::new(text).with_highlights(highlights))
                .on_click(cx.listener(move |this, _, window, cx| this.activate(ix, None, window, cx)))
                .into_any_element()
        };
        let handle = div()
            .flex_none()
            .w(px(20.))
            .mt(px(3.))
            .opacity(0.)
            .group_hover("block", |s| s.opacity(1.))
            .child(Icon::new(IconName::EllipsisVertical).size_4().text_color(p.ink_faint));
        let row = h_flex().id(("block", ix)).group("block").w_full().items_start().pt(top).child(handle);
        match block.kind.as_str() {
            "divider" => row.child(div().flex_1().py(px(12.)).child(div().h(px(1.)).bg(p.line))).into_any_element(),
            "code" => row
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .my_1()
                        .px_4()
                        .py_3()
                        .rounded(px(8.))
                        .bg(p.code_bg)
                        .font_family(p.mono_font)
                        .text_size(px(13.5))
                        .child(body),
                )
                .into_any_element(),
            "quote" => row.child(div().flex_1().min_w_0().my_1().pl_4().border_l_2().border_color(p.accent).child(body)).into_any_element(),
            _ => row
                .gap_1()
                .line_height(relative(1.65))
                .when_some(marker, |r, m| r.child(div().flex_none().w(px(24.)).child(m)))
                .child(div().flex_1().min_w_0().py(px(2.)).child(body))
                .into_any_element(),
        }
    }

    pub fn remote_enabled(&self) -> bool {
        self.remote.enabled
    }

    /// Todo checkbox: flips `props.done` in the block's Y.Map (synced and undoable like any edit).
    fn toggle_todo(&mut self, ix: usize, cx: &mut Context<Self>) {
        let mut props = self.blocks[ix].props.clone();
        if let Some(obj) = props.as_object_mut() {
            obj.remove("text");
            let done = obj.get("done").and_then(|v| v.as_bool()).unwrap_or(false);
            obj.insert("done".into(), json!(!done));
        }
        {
            let mut txn = self.doc.transact_mut_with(LOCAL);
            if let Some(yrs::Out::YMap(map)) = self.arr.get(&txn, ix as u32) {
                yrs::Map::insert(&map, &mut txn, "props", yrs_compat::json_to_any(&props));
            }
        }
        self.reload_blocks();
        self.push_to_peer();
        cx.notify();
    }
}

fn uuid_v4() -> String {
    let n: u128 = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    format!("{:08x}-{:04x}-4{:03x}-8{:03x}-{:012x}", (n >> 64) as u32, (n >> 48) as u16, (n >> 36) as u16 & 0xfff, (n >> 24) as u16 & 0xfff, n as u64 & 0xffff_ffff_ffff)
}

impl Render for PageView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        let mut number = 0;
        let blocks: Vec<AnyElement> = self
            .blocks
            .clone()
            .iter()
            .enumerate()
            .map(|(ix, b)| {
                number = if b.kind == "numbered_list" { number + 1 } else { 0 };
                self.render_block(ix, b, number, cx)
            })
            .collect();
        let header = v_flex()
            .pl(px(20.))
            .pb_6()
            .gap_1()
            .child(div().font_family(p.title_font).text_size(px(38.)).font_weight(FontWeight::SEMIBOLD).text_color(p.ink).child("Spike page"))
            .child(div().text_size(px(13.)).text_color(p.ink_faint).child(format!("{} blocks · stored as a yrs document", self.blocks.len())));
        v_flex()
            .id("page")
            .size_full()
            .capture_key_down(cx.listener(Self::on_key))
            .child(
                div()
                    .id("page-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(v_flex().max_w(px(760.)).mx_auto().pt(px(56.)).pb(px(160.)).px_8().text_color(p.ink).child(header).children(blocks)),
            )
    }
}
