//! The block editor (port of lib/editor: Editor.svelte, BlockText, SlashMenu, FloatingToolbar,
//! ops, keymap, commands, clipboard, renderers and the blocks/ components).
//!
//! - The page is a yrs document ([`Collab`]) synced over `/sync`; every change goes into the CRDT
//!   (typing as a minimal Y.Text diff, structure through `reconcile`), so concurrent edits merge.
//! - One `TextareaState` edits the focused block and shows its raw text (markers visible, like the
//!   web's focused block); every other block is drawn with the markers hidden (inline.rs).
//! - Keys are taken before the input's own bindings (a keystroke interceptor), so Enter, Backspace,
//!   arrows at the edges, undo/redo and the formatting shortcuts do what keymap.ts says.
//! - Undo/redo is a yrs UndoManager over the whole page (local edits only), so it also undoes
//!   splits, merges, moves and type changes.

mod clipboard;
pub mod commands;
pub mod database_view;
mod embed;
pub(crate) mod html;
pub mod player;
pub mod inline;
pub mod ops;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gpui_kit::component::input::{Copy as CopyAction, Cut as CutAction, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::{Icon, IconName, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use leyra_shared::blocks::{BlockNode, BlockProps, BlockType, create_block, props};
use leyra_shared::protocol::{AWARENESS_THROTTLE_MS, AwarenessState, page_doc_id};
use serde_json::json;

use crate::style::LookExt as _;
use crate::sync::collab::{Caret, Collab, Presence};
use crate::sync::{self, ConnectionStatus, TransportEvent};
use crate::ui::{self, dialog};
use commands::{Command, TOOLBAR, TURN_INTO, ToolbarAction, filter_commands, keymap};
use inline::Style;
use ops::{CaretTarget, Direction, Mark, byte_of16, len16, utf16_of_byte};

const SAVE_DEBOUNCE: Duration = Duration::from_millis(300);
const OFFLINE_AFTER: Duration = Duration::from_millis(2500);
const BLUR_GRACE: Duration = Duration::from_millis(150);

/// Set by the editor when it takes Mod+K (link on a selection), so the shell doesn't open search
/// for the same keystroke (`inEditorSelection` in the workspace layout).
static MOD_K_TAKEN: AtomicBool = AtomicBool::new(false);

/// For the shell's Mod+K handler: true when the editor used this Mod+K.
pub fn take_mod_k() -> bool {
    MOD_K_TAKEN.swap(false, Ordering::SeqCst)
}

/// What the page around the editor needs to know (`onStatus`, `onPeers`, `onMetaChanged`).
#[derive(Clone, Debug)]
pub enum EditorEvent {
    Status(ConnectionStatus),
    Peers(Vec<AwarenessState>),
    MetaChanged,
}

/// Where to put the caret when focusing a block.
#[derive(Clone, Copy, Debug)]
pub enum At {
    End,
    /// UTF-16 offsets
    Range(usize, usize),
}

struct Slash {
    block_id: String,
    query: String,
    index: usize,
}

/// A block being dragged by its handle.
#[derive(Clone)]
pub struct DraggedBlock {
    pub index: usize,
    label: SharedString,
}

impl Render for DraggedBlock {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        div().max_w(px(320.)).px_2().py_1().rounded(px(6.)).bg(p.surface).border_1().border_color(p.line).shadow_md().text_size(px(13.)).text_color(p.ink_soft).truncate().child(self.label.clone()).relative().child(crate::ui::occluder())
    }
}

pub struct Editor {
    pub workspace_id: String,
    pub page_id: String,
    read_only: bool,
    pub collab: Collab,
    pub blocks: Vec<BlockNode>,
    ordinals: Vec<usize>,
    /// The block being edited (shown in `input`).
    pub active: Option<String>,
    pub input: Entity<TextareaState>,
    /// Selection in the input, UTF-16 (kept for paste, which runs while the input is busy).
    selection: (usize, usize),
    suppress: bool,
    slash: Option<Slash>,
    block_menu: Option<String>,
    drop_at: Option<usize>,
    lang_inputs: HashMap<String, (Entity<InputState>, Subscription)>,
    embeds: HashMap<String, embed::EmbedState>,
    images: embed::Images,
    pub(crate) db_blocks: HashMap<String, database_view::DbBlock>,
    loading_dbs: HashSet<String>,
    pending_presence: Option<Presence>,
    presence_task: Option<Task<()>>,
    presence_sent: Option<Instant>,
    save_task: Option<Task<()>>,
    blur_task: Option<Task<()>>,
    _listener: Task<()>,
    _offline: Task<()>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<EditorEvent> for Editor {}

impl Editor {
    pub fn new(workspace_id: String, page_id: String, read_only: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let doc_id = page_doc_id(&page_id);
        let mut transport = sync::connect(&doc_id, cx);
        let listener = sync::listen_in(&mut transport, window, cx, |this: &mut Self, event, window, cx| this.on_transport(event, window, cx));
        let collab = Collab::new(Some(transport), sync::offline_path(&doc_id, cx));
        let input = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx);
            state.set_auto_grow(1, 400, cx);
            state
        });
        let me = cx.entity().downgrade();
        let subs = vec![
            cx.subscribe_in(&input, window, Self::on_input),
            cx.observe(&input, |this: &mut Self, input, cx| {
                // Selection moves (toolbar, presence) without text changes.
                let sel = selection16(input.read(cx));
                if sel != this.selection {
                    this.selection = sel;
                    if let Some(id) = this.active.clone() {
                        this.set_presence(Presence { block_id: Some(id), offset: Some(sel.0 as f64), tool: None }, cx);
                    }
                    cx.notify();
                }
            }),
            cx.intercept_keystrokes(move |event, window, cx| {
                let Some(editor) = me.upgrade() else { return };
                let handled = editor.update(cx, |editor, cx| editor.on_keystroke(&event.keystroke, window, cx));
                if handled {
                    cx.stop_propagation();
                }
            }),
        ];
        // Work offline if the server doesn't answer quickly.
        let offline = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(OFFLINE_AFTER).await;
            let _ = this.update(cx, |this, cx| {
                if !this.collab.synced {
                    this.collab.mark_synced();
                    cx.notify();
                }
            });
        });
        let mut this = Editor {
            workspace_id,
            page_id,
            read_only,
            collab,
            blocks: vec![],
            ordinals: vec![],
            active: None,
            input,
            selection: (0, 0),
            suppress: false,
            slash: None,
            block_menu: None,
            drop_at: None,
            lang_inputs: HashMap::new(),
            embeds: HashMap::new(),
            images: HashMap::new(),
            db_blocks: HashMap::new(),
            loading_dbs: HashSet::new(),
            pending_presence: None,
            presence_task: None,
            presence_sent: None,
            save_task: None,
            blur_task: None,
            _listener: listener,
            _offline: offline,
            _subs: subs,
        };
        this.refresh(None, window, cx);
        this
    }

    /// `readOnly || $remoteReadOnly`
    pub fn locked(&self) -> bool {
        self.read_only || self.collab.read_only
    }

    pub fn set_read_only(&mut self, read_only: bool, cx: &mut Context<Self>) {
        if self.read_only != read_only {
            self.read_only = read_only;
            cx.notify();
        }
    }

    pub fn synced(&self) -> bool {
        self.collab.synced
    }

    fn find(&self, id: &str) -> Option<&BlockNode> {
        self.blocks.iter().find(|b| b.id == id)
    }

    fn index_of(&self, id: &str) -> Option<usize> {
        self.blocks.iter().position(|b| b.id == id)
    }

    fn active_block(&self) -> Option<&BlockNode> {
        self.active.as_deref().and_then(|id| self.find(id))
    }

    pub fn input_focused(&self, window: &Window, cx: &App) -> bool {
        self.input.read(cx).focus_handle(cx).is_focused(window)
    }

    // ---- document ------------------------------------------------------------------------------

    /// Re-reads the blocks; keeps the input in step with its block (remote edits, undo).
    fn refresh(&mut self, caret: Option<Caret>, window: &mut Window, cx: &mut Context<Self>) {
        self.blocks = self.collab.blocks();
        self.ordinals = ops::list_ordinals(&self.blocks);
        let live: HashSet<&str> = self.blocks.iter().map(|b| b.id.as_str()).collect();
        self.lang_inputs.retain(|id, _| live.contains(id.as_str()));
        self.embeds.retain(|id, _| live.contains(id.as_str()));
        self.db_blocks.retain(|id, _| live.contains(id.as_str()));
        if self.block_menu.as_deref().is_some_and(|id| !live.contains(id)) {
            self.block_menu = None;
        }
        match self.active_block().filter(|b| b.block_type.is_text()).map(|b| b.text().to_string()) {
            None => {
                self.active = None;
                self.slash = None;
            }
            Some(text) => {
                let current = self.input.read(cx).value().to_string();
                if current != text {
                    let (start, end) = match caret.filter(|c| Some(&c.block_id) == self.active.as_ref()) {
                        Some(c) => (c.start as usize, c.end as usize),
                        None => self.selection,
                    };
                    let len = len16(&text);
                    self.set_input(&text, start.min(len), end.min(len), window, cx);
                }
            }
        }
        cx.notify();
    }

    fn after_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh(None, window, cx);
        self.schedule_save(cx);
    }

    /// `apply(next)`
    pub fn apply(&mut self, next: Vec<BlockNode>, window: &mut Window, cx: &mut Context<Self>) {
        self.collab.apply(&next);
        self.after_change(window, cx);
    }

    fn apply_cx(&mut self, next: Vec<BlockNode>, cx: &mut Context<Self>) {
        self.collab.apply(&next);
        self.blocks = self.collab.blocks();
        self.ordinals = ops::list_ordinals(&self.blocks);
        self.schedule_save(cx);
        cx.notify();
    }

    /// `updateProps(blockId, props)` (embeds, databases, code language).
    pub fn update_props(&mut self, block_id: &str, update: BlockProps, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        let next = ops::update_block_props(&self.blocks, block_id, &update);
        self.apply_cx(next, cx);
    }

    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        self.save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_DEBOUNCE).await;
            let _ = this.update(cx, |this, _| this.collab.save());
        }));
    }

    fn on_transport(&mut self, event: TransportEvent, window: &mut Window, cx: &mut Context<Self>) {
        let caret = self.active.clone().map(|block_id| Caret { block_id, start: self.selection.0 as u32, end: self.selection.1 as u32 });
        let changes = self.collab.handle(event, caret.as_ref());
        if changes.status {
            cx.emit(EditorEvent::Status(self.collab.status));
        }
        if changes.peers {
            cx.emit(EditorEvent::Peers(self.collab.peers.clone()));
        }
        if changes.meta.is_some() {
            cx.emit(EditorEvent::MetaChanged);
        }
        if changes.blocks || changes.synced || changes.read_only {
            self.refresh(changes.caret, window, cx);
            if changes.blocks {
                self.schedule_save(cx);
            }
        }
        cx.notify();
    }

    pub fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.collab.undo() {
            self.after_change(window, cx);
        }
    }

    pub fn redo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.collab.redo() {
            self.after_change(window, cx);
        }
    }

    // ---- focus / input -------------------------------------------------------------------------

    fn set_input(&mut self, text: &str, start16: usize, end16: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.suppress = true;
        let range = byte_of16(text, start16)..byte_of16(text, end16);
        self.input.update(cx, |s, cx| {
            s.set_value(text.to_string(), window, cx);
            s.set_selected_range(range, cx);
        });
        self.selection = (start16, end16);
        self.suppress = false;
    }

    /// `focusBlock(id, start | "end", end)`
    pub fn focus_block(&mut self, id: &str, at: At, window: &mut Window, cx: &mut Context<Self>) {
        let Some(block) = self.find(id).cloned() else { return };
        if !block.block_type.is_text() {
            return;
        }
        let text = block.text().to_string();
        let len = len16(&text);
        let (start, end) = match at {
            At::End => (len, len),
            At::Range(s, e) => (s.min(len), e.min(len)),
        };
        if self.slash.as_ref().is_some_and(|s| s.block_id != id) {
            self.slash = None;
        }
        if self.active.as_deref() != Some(id) {
            self.collab.stop_capturing();
        }
        self.active = Some(id.to_string());
        self.blur_task = None;
        let placeholder = ops::placeholder_for(block.block_type, block.props.get("level").and_then(|v| v.as_i64()).unwrap_or(1));
        self.input.update(cx, |s, cx| s.set_placeholder(placeholder, window, cx));
        self.set_input(&text, start, end, window, cx);
        self.input.update(cx, |s, cx| s.focus(window, cx));
        if !self.locked() {
            self.set_presence(Presence { block_id: Some(id.to_string()), offset: Some(start as f64), tool: None }, cx);
        }
        cx.notify();
    }

    /// The page title's Enter: into the first text block.
    pub fn focus_first(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.blocks.iter().find(|b| b.block_type.is_text()).map(|b| b.id.clone()) {
            Some(id) => self.focus_block(&id, At::Range(0, 0), window, cx),
            None if !self.locked() => self.add_below(None, window, cx),
            None => {}
        }
    }

    fn on_input(&mut self, _: &Entity<TextareaState>, event: &InputEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            InputEvent::Change => {
                if self.suppress {
                    return;
                }
                let raw = self.input.read(cx).value().to_string();
                self.selection = selection16(self.input.read(cx));
                let Some(block) = self.active_block().cloned() else { return };
                if raw != block.text() {
                    self.handle_change(&block, raw, window, cx);
                }
            }
            InputEvent::Focus => {
                self.blur_task = None;
                if let Some(id) = self.active.clone() {
                    self.set_presence(Presence { block_id: Some(id), offset: Some(self.selection.0 as f64), tool: None }, cx);
                }
            }
            InputEvent::Blur => {
                self.blur_task = Some(cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(BLUR_GRACE).await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        if this.input_focused(window, cx) {
                            return;
                        }
                        this.active = None;
                        this.slash = None;
                        this.set_presence(Presence::default(), cx);
                        cx.notify();
                    });
                }));
            }
            _ => {}
        }
    }

    /// `handleChange`: the slash menu, markdown shortcuts, then the text itself.
    fn handle_change(&mut self, block: &BlockNode, raw: String, window: &mut Window, cx: &mut Context<Self>) {
        let previous = block.text().to_string();
        if self.slash.as_ref().is_some_and(|s| s.block_id == block.id) {
            match ops::slash_query(&raw) {
                Some(q) => {
                    if let Some(s) = &mut self.slash {
                        s.query = q.to_string();
                        s.index = 0;
                    }
                }
                None => self.slash = None,
            }
        } else if !self.locked() && previous.is_empty() {
            if let Some(q) = ops::slash_query(&raw) {
                self.slash = Some(Slash { block_id: block.id.clone(), query: q.to_string(), index: 0 });
            }
        }
        if block.block_type == BlockType::Paragraph {
            if let Some(m) = ops::detect_shortcut(&raw) {
                // Keep the caret where it was, minus the removed trigger characters.
                let caret = self.selection.0;
                let offset = caret.saturating_sub(len16(&raw) - len16(&m.text));
                if m.block_type == BlockType::Divider {
                    let next = ops::change_block_type(&self.blocks, &block.id, BlockType::Divider, &BlockProps::new());
                    let para = create_block(BlockType::Paragraph, BlockProps::new());
                    let pid = para.id.clone();
                    self.apply(ops::insert_block(&next, para, Some(Some(&block.id))), window, cx);
                    self.focus_block(&pid, At::Range(0, 0), window, cx);
                    return;
                }
                let next = ops::change_block_type(&self.blocks, &block.id, m.block_type, &m.props);
                let next = ops::set_block_text(&next, &block.id, &m.text);
                self.slash = None;
                self.apply(next, window, cx);
                self.focus_block(&block.id, At::Range(offset, offset), window, cx);
                return;
            }
        }
        self.collab.set_text(&block.id, &raw);
        self.blocks = self.collab.blocks();
        self.ordinals = ops::list_ordinals(&self.blocks);
        self.schedule_save(cx);
        cx.notify();
    }

    /// `pickCommand`
    pub fn pick_command(&mut self, command: &Command, window: &mut Window, cx: &mut Context<Self>) {
        let Some(slash) = self.slash.take() else { return };
        let id = slash.block_id;
        let Some(block) = self.find(&id).cloned() else { return };
        let raw = block.text();
        let cut = raw.strip_prefix('/').map(|r| r.find(char::is_whitespace).map(|i| i + 1).unwrap_or(raw.len())).unwrap_or(0);
        let text = raw[cut..].to_string();
        let mut next = ops::change_block_type(&self.blocks, &id, command.block_type, &command.props());
        if command.block_type.is_text() {
            next = ops::set_block_text(&next, &id, &text);
            self.apply(next, window, cx);
            self.focus_block(&id, At::Range(len16(&text), len16(&text)), window, cx);
            return;
        }
        let para = create_block(BlockType::Paragraph, BlockProps::new());
        let pid = para.id.clone();
        next = ops::insert_block(&next, para, Some(Some(&id)));
        self.active = None;
        self.apply(next, window, cx);
        if command.block_type == BlockType::Divider {
            self.focus_block(&pid, At::Range(0, 0), window, cx);
        } else {
            window.blur(cx);
        }
    }

    /// Slash menu items for the current query.
    pub fn slash_items(&self) -> Vec<&'static Command> {
        self.slash.as_ref().map(|s| filter_commands(&s.query)).unwrap_or_default()
    }

    pub fn slash_open(&self) -> bool {
        self.slash.is_some()
    }

    // ---- marks -----------------------------------------------------------------------------------

    /// `applyMark` (Mark) and the link prompt.
    pub fn apply_mark(&mut self, block_id: &str, action: ToolbarAction, start: usize, end: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        let Some(block) = self.find(block_id).cloned() else { return };
        match action {
            ToolbarAction::Mark(mark) => {
                if start == end {
                    return;
                }
                let r = ops::toggle_mark(block.text(), start, end, mark);
                self.apply(ops::set_block_text(&self.blocks, block_id, &r.text), window, cx);
                self.focus_block(block_id, At::Range(r.start, r.end), window, cx);
            }
            ToolbarAction::Link => {
                let me = cx.entity().downgrade();
                let id = block_id.to_string();
                dialog::prompt(cx, "Link URL", "https://", move |url, window, cx| {
                    let lower = url.to_ascii_lowercase();
                    if url.is_empty() || !(lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")) {
                        return;
                    }
                    let _ = me.update(cx, |this, cx| {
                        let Some(block) = this.find(&id).cloned() else { return };
                        let r = ops::insert_link(block.text(), start, end, &url);
                        this.apply(ops::set_block_text(&this.blocks, &id, &r.text), window, cx);
                        this.focus_block(&id, At::Range(r.start, r.end), window, cx);
                    });
                });
            }
        }
    }

    fn on_toolbar(&mut self, action: ToolbarAction, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.active.clone() else { return };
        let (s, e) = self.selection;
        self.apply_mark(&id, action, s, e, window, cx);
    }

    // ---- keyboard model --------------------------------------------------------------------------

    /// `handleKey`: true when the keystroke was used (the input doesn't see it).
    fn on_keystroke(&mut self, k: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let mac = keymap::is_mac();
        if keymap::matches(k, keymap::LINK, mac) {
            MOD_K_TAKEN.store(false, Ordering::SeqCst);
        }
        if !self.input_focused(window, cx) {
            return false;
        }
        let Some(block) = self.active_block().cloned() else { return false };
        let plain = !k.modifiers.control && !k.modifiers.alt && !k.modifiers.platform;
        // The slash menu takes the navigation keys.
        if self.slash.as_ref().is_some_and(|s| s.block_id == block.id) && plain && !k.modifiers.shift {
            let n = self.slash_items().len();
            match k.key.as_str() {
                "down" => {
                    if let Some(s) = &mut self.slash {
                        s.index = (s.index + 1) % n.max(1);
                    }
                    cx.notify();
                    return true;
                }
                "up" => {
                    if let Some(s) = &mut self.slash {
                        s.index = (s.index + n.max(1) - 1) % n.max(1);
                    }
                    cx.notify();
                    return true;
                }
                "enter" | "tab" => {
                    let index = self.slash.as_ref().map(|s| s.index).unwrap_or(0);
                    match self.slash_items().get(index).copied() {
                        Some(command) => self.pick_command(command, window, cx),
                        None => self.slash = None,
                    }
                    cx.notify();
                    return true;
                }
                "escape" => {
                    self.slash = None;
                    cx.notify();
                    return true;
                }
                _ => {}
            }
        }
        if keymap::matches(k, keymap::UNDO, mac) {
            self.undo(window, cx);
            return true;
        }
        if keymap::matches(k, keymap::REDO, mac) || keymap::matches(k, keymap::REDO_ALT, mac) {
            self.redo(window, cx);
            return true;
        }
        if self.locked() {
            return false;
        }
        let (start, end) = self.selection;
        let id = block.id.clone();
        let code = block.block_type == BlockType::Code;
        for (binding, mark) in [(keymap::BOLD, Mark::Bold), (keymap::ITALIC, Mark::Italic), (keymap::STRIKE, Mark::Strike), (keymap::CODE, Mark::Code)] {
            if keymap::matches(k, binding, mac) && !(code && mark == Mark::Code) {
                self.apply_mark(&id, ToolbarAction::Mark(mark), start, end, window, cx);
                return true;
            }
        }
        if keymap::matches(k, keymap::LINK, mac) && start != end {
            MOD_K_TAKEN.store(true, Ordering::SeqCst);
            self.apply_mark(&id, ToolbarAction::Link, start, end, window, cx);
            return true;
        }
        if keymap::matches(k, keymap::DUPLICATE, mac) {
            self.apply(ops::duplicate_block(&self.blocks, &id), window, cx);
            return true;
        }
        let up = keymap::matches(k, keymap::MOVE_UP, mac);
        if up || keymap::matches(k, keymap::MOVE_DOWN, mac) {
            self.apply(ops::move_block(&self.blocks, &id, if up { Direction::Up } else { Direction::Down }), window, cx);
            self.focus_block(&id, At::Range(start, start), window, cx);
            return true;
        }
        let text = block.text().to_string();
        let idx = self.index_of(&id).unwrap_or(0);
        let modded = k.modifiers.control || k.modifiers.platform;
        let key = k.key.as_str();
        if code && ((key == "enter" && modded) || (key == "escape" && plain)) {
            let para = create_block(BlockType::Paragraph, BlockProps::new());
            let pid = para.id.clone();
            self.apply(ops::insert_block(&self.blocks, para, Some(Some(&id))), window, cx);
            self.focus_block(&pid, At::Range(0, 0), window, cx);
            return true;
        }
        // The web splits on any Enter without Shift, modifiers or not.
        let enter_split = key == "enter" && !k.modifiers.shift && !code;
        if !plain && !enter_split {
            return false;
        }
        match key {
            "enter" if !k.modifiers.shift && !code => {
                let stripped = if start != end { ops::set_block_text(&self.blocks, &id, &format!("{}{}", ops::slice16(&text, 0, start), ops::slice16(&text, end, len16(&text)))) } else { self.blocks.clone() };
                let (next, caret) = ops::split_block(&stripped, &id, start);
                self.apply(next, window, cx);
                self.focus_target(caret, window, cx);
                true
            }
            "tab" if code && !k.modifiers.shift => {
                self.replace_selection("  ", window, cx);
                true
            }
            "backspace" if start == 0 && end == 0 => {
                if block.block_type != BlockType::Paragraph {
                    self.apply(ops::change_block_type(&self.blocks, &id, BlockType::Paragraph, &BlockProps::new()), window, cx);
                    self.focus_block(&id, At::Range(0, 0), window, cx);
                    return true;
                }
                if idx == 0 {
                    if text.is_empty() && self.blocks.len() > 1 {
                        let next_id = self.blocks[1].id.clone();
                        self.apply(ops::remove_block(&self.blocks, &id), window, cx);
                        self.focus_block(&next_id, At::Range(0, 0), window, cx);
                        return true;
                    }
                    return false;
                }
                let (next, caret) = ops::merge_with_previous(&self.blocks, &id);
                self.apply(next, window, cx);
                if let Some(caret) = caret {
                    self.focus_target(caret, window, cx);
                }
                true
            }
            "delete" if start == len16(&text) && end == start && idx + 1 < self.blocks.len() => {
                let next_id = self.blocks[idx + 1].id.clone();
                let (next, _) = ops::merge_with_previous(&self.blocks, &next_id);
                self.apply(next, window, cx);
                self.focus_block(&id, At::Range(len16(&text), len16(&text)), window, cx);
                true
            }
            "up" if !k.modifiers.shift && idx > 0 && self.caret_on_edge(true, cx) => {
                match self.blocks[..idx].iter().rev().find(|b| b.block_type.is_text()).map(|b| b.id.clone()) {
                    Some(prev) => {
                        self.focus_block(&prev, At::End, window, cx);
                        true
                    }
                    None => false,
                }
            }
            "down" if !k.modifiers.shift && idx + 1 < self.blocks.len() && self.caret_on_edge(false, cx) => {
                match self.blocks[idx + 1..].iter().find(|b| b.block_type.is_text()).map(|b| b.id.clone()) {
                    Some(next) => {
                        self.focus_block(&next, At::Range(0, 0), window, cx);
                        true
                    }
                    None => false,
                }
            }
            _ => false,
        }
    }

    fn focus_target(&mut self, caret: CaretTarget, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_block(&caret.block_id, At::Range(caret.offset, caret.offset), window, cx);
    }

    /// `isCaretOnFirstLine` / `isCaretOnLastLine`, on the laid-out (wrapped) lines.
    fn caret_on_edge(&self, first: bool, cx: &App) -> bool {
        let state = self.input.read(cx);
        let text = state.value().to_string();
        let cursor = state.cursor().min(text.len());
        let edge = if first { 0 } else { text.len() };
        let top = |off: usize| state.range_to_bounds(&(off..off)).map(|b| b.top());
        match (top(cursor), top(edge)) {
            (Some(a), Some(b)) => a.max(b) - a.min(b) < px(2.),
            _ => {
                if first {
                    !text[..cursor].contains('\n')
                } else {
                    !text[cursor..].contains('\n')
                }
            }
        }
    }

    /// BlockText's `replaceRange` at the selection.
    fn replace_selection(&mut self, insert: &str, window: &mut Window, cx: &mut Context<Self>) {
        let insert = insert.to_string();
        self.input.update(cx, |s, cx| s.replace(insert, window, cx));
    }

    // ---- clipboard -------------------------------------------------------------------------------

    /// `handlePaste` (runs inside the input's paste: only decides; the edit is deferred). The
    /// clipboard's HTML, when it has some, wins over its plain text, as in the browser.
    fn handle_paste(&mut self, item: &ClipboardItem, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let html = crate::os_clipboard::read_html();
        self.paste_with(item, html.as_deref(), window, cx)
    }

    fn paste_with(&mut self, item: &ClipboardItem, html: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(plain) = item.text() else { return false };
        let Some(id) = self.active.clone() else { return false };
        if self.locked() {
            return false;
        }
        let (start, end) = self.selection;
        match clipboard::paste(&self.blocks, &id, &plain, html, start, end) {
            clipboard::Paste::Default => false,
            clipboard::Paste::Inline(text) => {
                cx.spawn_in(window, async move |this, cx| {
                    let _ = this.update_in(cx, |this, window, cx| this.replace_selection(&text, window, cx));
                })
                .detach();
                true
            }
            clipboard::Paste::Blocks { blocks, focus } => {
                cx.spawn_in(window, async move |this, cx| {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.apply(blocks, window, cx);
                        this.focus_block(&focus, At::End, window, cx);
                    });
                })
                .detach();
                true
            }
        }
    }

    /// Pastes plain text into the focused block (what Ctrl+V does with that clipboard text).
    pub fn paste_text(&mut self, plain: &str, window: &mut Window, cx: &mut Context<Self>) {
        let item = ClipboardItem::new_string(plain.to_string());
        if !self.paste_with(&item, None, window, cx) {
            self.replace_selection(plain, window, cx);
        }
    }

    /// Copy/Cut in the focused block: the input puts the selected raw text on the clipboard; then
    /// (deferred, after it) the same text goes back with an HTML flavour, the marks rendered
    /// (`renderInline`), like a browser copying from the web's rendered block. Code blocks stay
    /// plain text.
    fn copy_html(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_block().is_none_or(|b| b.block_type == BlockType::Code) {
            return;
        }
        let state = self.input.read(cx);
        let value = state.value();
        let range = state.selected_range();
        let Some(text) = value.get(range).filter(|t| !t.is_empty()).map(str::to_string) else { return };
        let html = html::render_inline(&text);
        window.defer(cx, move |_, _| {
            crate::os_clipboard::write_text_and_html(&text, &html);
        });
    }

    // ---- block chrome ----------------------------------------------------------------------------

    /// `addBelow(blockId | null)`
    pub fn add_below(&mut self, block_id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let para = create_block(BlockType::Paragraph, BlockProps::new());
        let pid = para.id.clone();
        let after = block_id.as_deref().map(Some);
        self.apply(ops::insert_block(&self.blocks, para, after), window, cx);
        self.focus_block(&pid, At::Range(0, 0), window, cx);
    }

    fn turn_into(&mut self, block_id: &str, command: &Command, window: &mut Window, cx: &mut Context<Self>) {
        self.block_menu = None;
        self.apply(ops::change_block_type(&self.blocks, block_id, command.block_type, &command.props()), window, cx);
        if command.block_type.is_text() {
            self.focus_block(block_id, At::End, window, cx);
        }
    }

    pub fn toggle_todo(&mut self, block_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        self.apply(ops::toggle_todo(&self.blocks, block_id), window, cx);
    }

    pub fn on_tail_click(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        match self.blocks.last().cloned() {
            Some(last) if last.block_type == BlockType::Paragraph && last.text().is_empty() => self.focus_block(&last.id, At::Range(0, 0), window, cx),
            last => self.add_below(last.map(|b| b.id), window, cx),
        }
    }

    fn drop_block(&mut self, from: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(at) = self.drop_at.take() {
            let to = if at > from { at - 1 } else { at };
            self.apply(ops::move_block_to(&self.blocks, from, to), window, cx);
        }
        cx.notify();
    }

    /// Clicked a block that isn't being edited: caret where it was clicked (Ctrl/Cmd+click, or
    /// any click when read-only, opens a link instead).
    fn on_text_mouse_down(&mut self, id: &str, shown: Option<usize>, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(block) = self.find(id).cloned() else { return };
        let modded = ev.modifiers.control || ev.modifiers.platform;
        let code = block.block_type == BlockType::Code;
        let model = if code { None } else { Some(inline::highlight(block.text())) };
        if let (Some(model), Some(at)) = (&model, shown) {
            if modded || self.locked() {
                let href = model.spans.iter().find_map(|(r, s)| match s {
                    Style::Link(Some(href)) if r.start <= at && at < r.end => Some(href.clone()),
                    _ => None,
                });
                if let Some(href) = href {
                    cx.open_url(&href);
                    return;
                }
            }
        }
        // Read-only (a "Can view" page, the trash): the block still takes the caret, in a read-only
        // input, so its text can be selected and copied as on the web.
        let raw_byte = match (&model, shown) {
            (Some(m), Some(at)) => m.raw_offset(at),
            (None, Some(at)) => at,
            _ => block.text().len(),
        };
        let offset = utf16_of_byte(block.text(), raw_byte);
        self.focus_block(id, At::Range(offset, offset), window, cx);
    }

    /// After a click in the focused block (the caret is where it landed): Ctrl/Cmd+click, or any
    /// click when read-only, on a link opens it (BlockText.svelte's `handleClick`).
    fn open_link_at_caret(&mut self, modifiers: Modifiers, cx: &mut Context<Self>) {
        if !(modifiers.control || modifiers.platform || self.locked()) || self.active_block().is_none_or(|b| b.block_type == BlockType::Code) {
            return;
        }
        let state = self.input.read(cx);
        let range = state.selected_range();
        if range.start != range.end {
            return;
        }
        if let Some(href) = inline::link_at_raw(&state.value(), range.start) {
            cx.open_url(&href);
        }
    }

    // ---- presence ----------------------------------------------------------------------------------

    /// `setPresence`, throttled to `AWARENESS_THROTTLE_MS`.
    fn set_presence(&mut self, presence: Presence, cx: &mut Context<Self>) {
        self.pending_presence = Some(presence);
        if self.presence_task.is_some() {
            return;
        }
        let throttle = Duration::from_millis(AWARENESS_THROTTLE_MS);
        let wait = self.presence_sent.map(|t| throttle.saturating_sub(t.elapsed())).unwrap_or_default();
        self.presence_task = Some(cx.spawn(async move |this, cx| {
            if !wait.is_zero() {
                cx.background_executor().timer(wait).await;
            }
            let _ = this.update(cx, |this, _| {
                this.presence_task = None;
                this.presence_sent = Some(Instant::now());
                if let Some(p) = this.pending_presence.take() {
                    this.collab.send_presence(&p);
                }
            });
        }));
    }

    // ---- rendering ---------------------------------------------------------------------------------

    fn lang_input(&mut self, block: &BlockNode, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        let value = block.prop_str("language").unwrap_or_default().to_string();
        if let Some((input, _)) = self.lang_inputs.get(&block.id) {
            let input = input.clone();
            if !input.read(cx).focus_handle(cx).is_focused(window) && input.read(cx).value() != value {
                input.update(cx, |s, cx| s.set_value(value, window, cx));
            }
            return input;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("language"));
        input.update(cx, |s, cx| s.set_value(value, window, cx));
        let id = block.id.clone();
        let sub = cx.subscribe_in(&input, window, move |this: &mut Self, input, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                let language: String = input.read(cx).value().trim().chars().take(20).collect();
                if this.find(&id).and_then(|b| b.prop_str("language")).unwrap_or_default() != language {
                    this.update_props(&id, props(&[("language", json!(language))]), cx);
                }
            }
        });
        self.lang_inputs.insert(block.id.clone(), (input.clone(), sub));
        input
    }

    fn render_text_block(&mut self, ix: usize, block: &BlockNode, locked: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.look();
        let level = block.props.get("level").and_then(|v| v.as_i64()).unwrap_or(1);
        let code = block.block_type == BlockType::Code;
        let (size, weight) = match (block.block_type, level) {
            (BlockType::Heading, 1) => (px(27.), FontWeight::SEMIBOLD),
            (BlockType::Heading, 2) => (px(21.), FontWeight::SEMIBOLD),
            (BlockType::Heading, _) => (px(17.5), FontWeight::SEMIBOLD),
            (BlockType::Code, _) => (px(13.5), FontWeight::NORMAL),
            _ => (px(15.5), FontWeight::NORMAL),
        };
        let done = block.block_type == BlockType::Todo && block.props.get("done").is_some_and(ops::truthy);
        let active = self.active.as_deref() == Some(block.id.as_str());
        let id = block.id.clone();
        let body: AnyElement = if active {
            let me = cx.entity().downgrade();
            // The kit's multi-line input keeps its inner padding (10 px across, 8 px down) and a
            // 1.25 rem line height even without its frame: pull it back and use the blocks' line
            // height so the focused block sits exactly where it is drawn when not focused.
            div()
                .mx(px(-10.))
                .my(px(-8.))
                .on_mouse_up(MouseButton::Left, cx.listener(|this, ev: &MouseUpEvent, _, cx| this.open_link_at_caret(ev.modifiers, cx)))
                .capture_action(cx.listener(|this, _: &CopyAction, window, cx| this.copy_html(window, cx)))
                .capture_action(cx.listener(|this, _: &CutAction, window, cx| this.copy_html(window, cx)))
                .child(
                    Textarea::new(&self.input)
                        .appearance(false)
                        .readonly(locked)
                        .line_height(relative(1.65))
                        .text_size(size)
                        .font_weight(weight)
                        .when(code, |t| t.font_family(p.mono_font))
                        .when(done, |t| t.text_color(p.ink_faint))
                        .on_paste(move |item, window, cx| me.update(cx, |this, cx| this.handle_paste(item, window, cx)).unwrap_or(false)),
                )
                .into_any_element()
        } else {
            let (text, highlights, model) = if code {
                (block.text().to_string(), vec![], None)
            } else {
                let model = inline::highlight(block.text());
                let highlights: Vec<(std::ops::Range<usize>, HighlightStyle)> = model
                    .spans
                    .iter()
                    .map(|(range, style)| {
                        let h = match style {
                            Style::Bold => HighlightStyle { font_weight: Some(FontWeight::BOLD), ..Default::default() },
                            Style::Italic => HighlightStyle { font_style: Some(FontStyle::Italic), ..Default::default() },
                            Style::Code => HighlightStyle { background_color: Some(p.code_bg), ..Default::default() },
                            Style::Strike => HighlightStyle { strikethrough: Some(StrikethroughStyle { thickness: px(1.), color: None }), ..Default::default() },
                            Style::Link(_) => HighlightStyle { underline: Some(UnderlineStyle { thickness: px(1.), color: Some(p.ink_faint), wavy: false }), ..Default::default() },
                        };
                        (range.clone(), h)
                    })
                    .collect();
                (model.text.clone(), highlights, Some(model))
            };
            let empty = text.is_empty();
            let styled = StyledText::new(if empty { " ".to_string() } else { text }).with_highlights(highlights);
            let layout = styled.layout().clone();
            let _ = model;
            div()
                .id(("block-text", ix))
                .w_full()
                .text_size(size)
                .font_weight(weight)
                .when(code, |d| d.font_family(p.mono_font))
                .when(done, |d| d.text_color(p.ink_faint).line_through())
                .when(!locked, |d| d.cursor_text())
                .child(styled)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                        let shown = if empty { None } else { Some(layout.index_for_position(ev.position).unwrap_or_else(|i| i)) };
                        this.on_text_mouse_down(&id, shown, ev, window, cx);
                        cx.stop_propagation();
                    }),
                )
                .into_any_element()
        };
        let number = self.ordinals.get(ix).copied().unwrap_or(0);
        let block_id = block.id.clone();
        let marker: Option<AnyElement> = match block.block_type {
            BlockType::BulletedList => Some(div().w(px(22.)).flex_none().pt(px(11.)).child(div().size(px(5.)).mx_auto().rounded_full().bg(p.ink)).into_any_element()),
            BlockType::NumberedList => Some(div().w(px(24.)).flex_none().pr(px(2.)).text_right().text_size(size).text_color(p.ink_soft).child(format!("{number}.")).into_any_element()),
            BlockType::Todo => Some(
                div()
                    .flex_none()
                    .w(px(22.))
                    .pt(px(5.))
                    .child(
                        div()
                            .id(("todo", ix))
                            .mx_auto()
                            .size(px(16.))
                            .rounded(px(4.))
                            .border_1()
                            .flex()
                            .items_center()
                            .justify_center()
                            .map(|d| if done { d.bg(p.accent).border_color(p.accent) } else { d.border_color(p.ink_faint) })
                            .when(!locked, |d| d.cursor_pointer().hover(|s| s.border_color(p.accent)))
                            .when(done, |d| d.child(Icon::new(IconName::Check).size_3().text_color(p.accent_ink)))
                            .when(!locked, |d| {
                                d.on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.toggle_todo(&block_id, window, cx)
                                }))
                            }),
                    )
                    .into_any_element(),
            ),
            _ => None,
        };
        let wrapped: AnyElement = match block.block_type {
            BlockType::Code => {
                let lang = if locked {
                    div().text_size(px(12.)).text_color(p.ink_soft).child(block.prop_str("language").unwrap_or_default().to_string()).into_any_element()
                } else {
                    let input = self.lang_input(block, window, cx);
                    div().w(px(120.)).ml(px(-10.)).text_size(px(12.)).child(ui::text_input(&input).appearance(false).text_size(px(12.))).into_any_element()
                };
                v_flex().flex_1().min_w_0().my_1().px_4().pt(px(6.)).pb(px(14.)).rounded(px(8.)).bg(p.code_bg).line_height(relative(1.6)).child(div().h(px(24.)).child(lang)).child(body).into_any_element()
            }
            BlockType::Quote => div().flex_1().min_w_0().my_1().pl(px(14.)).border_l_3().border_color(p.accent).text_color(p.ink_soft).italic().child(body).into_any_element(),
            _ => div().flex_1().min_w_0().child(body).into_any_element(),
        };
        let top = match (block.block_type, level) {
            (BlockType::Heading, 1) => px(22.),
            (BlockType::Heading, 2) => px(16.),
            (BlockType::Heading, _) => px(10.),
            _ => px(0.),
        };
        h_flex().w_full().items_start().gap(px(6.)).pt(top).line_height(relative(1.65)).children(marker).child(wrapped).into_any_element()
    }

    fn render_row(&mut self, ix: usize, block: &BlockNode, peers: Vec<AwarenessState>, locked: bool, dragging: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.look();
        let id = block.id.clone();
        let body: AnyElement = match block.block_type {
            t if t.is_text() => self.render_text_block(ix, block, locked, window, cx),
            BlockType::Divider => div().w_full().py(px(12.)).child(div().h(px(1.)).bg(p.line)).into_any_element(),
            BlockType::Embed => self.render_embed(block, locked, window, cx),
            BlockType::DatabaseView => self.render_database_view(block, locked, window, cx),
            _ => div().into_any_element(),
        };
        let active = self.active.as_deref() == Some(id.as_str()) || self.block_menu.as_deref() == Some(id.as_str());
        let n = self.blocks.len();
        let drop_before = dragging && self.drop_at == Some(ix);
        let drop_after = dragging && ix + 1 == n && self.drop_at == Some(n);
        let gutter = (!locked).then(|| {
            let (add_id, menu_id) = (id.clone(), id.clone());
            let label: SharedString = {
                let t = inline::highlight(block.text()).text;
                if t.is_empty() { block.block_type.as_str().replace('_', " ").into() } else { t.chars().take(60).collect::<String>().into() }
            };
            let gutter_btn = |eid: (&'static str, usize)| {
                div().id(eid).w(px(22.)).h(px(24.)).flex().items_center().justify_center().rounded(px(4.)).text_color(p.ink_faint).hover(|s| s.bg(p.hover).text_color(p.ink_soft))
            };
            h_flex()
                .absolute()
                .left(px(-52.))
                .top(px(2.))
                .gap(px(2.))
                .when(!active, |d| d.opacity(0.).group_hover("block-row", |s| s.opacity(1.)))
                .child(
                    gutter_btn(("add", ix))
                        .cursor_pointer()
                        .tooltip(|window, cx| crate::ui::tip_view("Add block below", window, cx))
                        .child(Icon::new(IconName::Plus).size_3p5())
                        .on_click(cx.listener(move |this, _, window, cx| this.add_below(Some(add_id.clone()), window, cx))),
                )
                .child(
                    gutter_btn(("handle", ix))
                        .cursor_grab()
                        .tooltip(|window, cx| crate::ui::tip_view("Drag to move · click for options", window, cx))
                        .child(Icon::new(crate::ui::icons::Lucide::GripVertical).size_3p5())
                        .on_drag(DraggedBlock { index: ix, label }, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.block_menu = if this.block_menu.as_deref() == Some(menu_id.as_str()) { None } else { Some(menu_id.clone()) };
                            cx.notify();
                        })),
                )
                .when(self.block_menu.as_deref() == Some(id.as_str()), |d| d.child(self.render_block_menu(&id, cx)))
        });
        let chips = (!peers.is_empty()).then(|| {
            h_flex().absolute().left(relative(1.)).top(px(2.)).pl(px(8.)).gap_1().children(peers.into_iter().map(|peer| {
                let name: String = peer.user.name.chars().take(12).collect();
                let title: SharedString = format!("{} is editing", peer.user.name).into();
                div()
                    .id(SharedString::from(format!("peer-{}", peer.client_id)))
                    .px(px(5.))
                    .rounded(px(4.))
                    .bg(crate::screens::presence::hex_color(&peer.user.color))
                    .text_color(gpui_kit::white())
                    .text_size(px(11.))
                    .line_height(px(18.))
                    .whitespace_nowrap()
                    .tooltip(move |window, cx| crate::ui::tip_view(title.clone(), window, cx))
                    .child(name)
            }))
        });
        let indicator = |top: bool| {
            div().absolute().left_0().right_0().h(px(3.)).rounded(px(2.)).bg(p.accent.opacity(0.6)).map(|d| if top { d.top(px(-2.)) } else { d.bottom(px(-2.)) })
        };
        div()
            .id(("block-row", ix))
            .group("block-row")
            .relative()
            .w_full()
            .my(px(1.))
            .px(px(2.))
            .py(px(3.))
            .rounded(px(4.))
            .on_drag_move(cx.listener(move |this, ev: &DragMoveEvent<DraggedBlock>, _, cx| {
                if !ev.bounds.contains(&ev.event.position) {
                    return;
                }
                let at = if ev.event.position.y < ev.bounds.center().y { ix } else { ix + 1 };
                if this.drop_at != Some(at) {
                    this.drop_at = Some(at);
                    cx.notify();
                }
            }))
            .on_drop(cx.listener(|this, dragged: &DraggedBlock, window, cx| this.drop_block(dragged.index, window, cx)))
            .when(drop_before, |d| d.child(indicator(true)))
            .when(drop_after, |d| d.child(indicator(false)))
            .children(gutter)
            .child(body)
            .children(chips)
            .into_any_element()
    }

    fn render_block_menu(&self, block_id: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        let item = |eid: SharedString, label: SharedString| ui::menu_item(eid, label, cx);
        let menu = ui::popover(cx)
            .id("block-menu")
            .w(px(220.))
            .max_h(px(480.))
            .overflow_y_scroll()
            .mt(px(26.))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.block_menu = None;
                cx.notify();
            }))
            .child(ui::menu_label("Turn into", cx))
            .children(TURN_INTO.iter().filter_map(|cid| commands::command(cid)).map(|command| {
                let id = block_id.to_string();
                ui::menu_item(SharedString::from(format!("turn-{}", command.id)), "", cx)
                    .child(div().w(px(22.)).text_color(p.ink_faint).child(command.icon))
                    .child(command.label)
                    .on_click(cx.listener(move |this, _, window, cx| this.turn_into(&id, command, window, cx)))
            }))
            .child(ui::menu_label("Actions", cx))
            .child({
                let id = block_id.to_string();
                item("m-duplicate".into(), "Duplicate".into()).on_click(cx.listener(move |this, _, window, cx| {
                    this.block_menu = None;
                    this.apply(ops::duplicate_block(&this.blocks, &id), window, cx);
                }))
            })
            .child({
                let id = block_id.to_string();
                item("m-up".into(), "Move up".into()).on_click(cx.listener(move |this, _, window, cx| {
                    this.block_menu = None;
                    this.apply(ops::move_block(&this.blocks, &id, Direction::Up), window, cx);
                }))
            })
            .child({
                let id = block_id.to_string();
                item("m-down".into(), "Move down".into()).on_click(cx.listener(move |this, _, window, cx| {
                    this.block_menu = None;
                    this.apply(ops::move_block(&this.blocks, &id, Direction::Down), window, cx);
                }))
            })
            .child({
                let id = block_id.to_string();
                item("m-delete".into(), "Delete".into()).text_color(p.danger).on_click(cx.listener(move |this, _, window, cx| {
                    this.block_menu = None;
                    this.apply(ops::remove_block(&this.blocks, &id), window, cx);
                }))
            });
        deferred(anchored().snap_to_window_with_margin(px(8.)).child(menu)).with_priority(2)
    }

    fn render_slash(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let slash = self.slash.as_ref()?;
        if self.active.as_deref() != Some(slash.block_id.as_str()) {
            return None;
        }
        let p = *cx.look();
        let state = self.input.read(cx);
        let cursor = state.cursor();
        let at = state.range_to_bounds(&(cursor..cursor)).map(|b| point(b.left(), b.bottom() + px(6.)))?;
        let items = self.slash_items();
        let menu = ui::popover(cx)
            .id("slash-menu")
            .w(px(260.))
            .max_h(px(320.))
            .overflow_y_scroll()
            .child(ui::menu_label("Blocks", cx))
            .map(|d| {
                if items.is_empty() {
                    return d.child(div().p_2().text_size(px(13.)).text_color(p.ink_soft).child("No matching blocks"));
                }
                d.children(items.into_iter().enumerate().map(|(i, command)| {
                    let on = i == slash.index;
                    h_flex()
                        .id(SharedString::from(format!("slash-{}", command.id)))
                        .gap(px(10.))
                        .px_2()
                        .py(px(5.))
                        .rounded(px(5.))
                        .cursor_pointer()
                        .when(on, |d| d.bg(p.hover))
                        .child(
                            div()
                                .size(px(32.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(4.))
                                .border_1()
                                .border_color(p.line)
                                .bg(p.paper)
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(command.icon),
                        )
                        .child(v_flex().line_height(relative(1.25)).child(div().text_size(px(14.)).child(command.label)).child(div().text_size(px(12.)).text_color(p.ink_soft).child(command.description)))
                        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                            if *hovered {
                                if let Some(s) = &mut this.slash {
                                    s.index = i;
                                }
                                cx.notify();
                            }
                        }))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.pick_command(command, window, cx);
                            }),
                        )
                }))
            });
        Some(deferred(anchored().position(at).snap_to_window_with_margin(px(8.)).child(menu)).with_priority(3).into_any_element())
    }

    fn render_toolbar(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.slash.is_some() || self.locked() || !self.input_focused(window, cx) {
            return None;
        }
        let block = self.active_block()?;
        if block.block_type == BlockType::Code || self.selection.0 == self.selection.1 {
            return None;
        }
        let p = *cx.look();
        let state = self.input.read(cx);
        let range = state.selected_range();
        let bounds = state.range_to_bounds(&(range.start..range.start))?;
        let at = point(bounds.left(), bounds.top() - px(8.));
        let mac = keymap::is_mac();
        let bar = h_flex().id("format-toolbar").gap(px(2.)).p(px(3.)).rounded(px(8.)).border_1().border_color(p.line).bg(p.surface).shadow_lg().child(ui::occluder()).children(TOOLBAR.iter().enumerate().map(|(i, item)| {
            let action = item.action;
            let tip: SharedString = format!("{} ({})", item.title, keymap::label(item.shortcut, mac)).into();
            div()
                .id(("tool", i))
                .min_w(px(28.))
                .h(px(28.))
                .px_1()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .cursor_pointer()
                .text_size(px(14.))
                .text_color(p.ink)
                .hover(|s| s.bg(p.hover))
                .map(|d| match action {
                    ToolbarAction::Mark(Mark::Bold) => d.font_weight(FontWeight::BOLD),
                    ToolbarAction::Mark(Mark::Italic) => d.italic().font_family(p.serif_font),
                    ToolbarAction::Mark(Mark::Strike) => d.line_through(),
                    ToolbarAction::Mark(Mark::Code) => d.font_family(p.mono_font).text_size(px(12.)),
                    ToolbarAction::Link => d,
                })
                .tooltip(move |window, cx| crate::ui::tip_view(tip.clone(), window, cx))
                .child(item.label)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.on_toolbar(action, window, cx);
                    }),
                )
        }));
        Some(deferred(anchored().anchor(Anchor::BottomLeft).position(at).snap_to_window_with_margin(px(8.)).child(bar)).with_priority(3).into_any_element())
    }
}

/// The input's selection in UTF-16 units.
fn selection16(state: &TextareaState) -> (usize, usize) {
    let text = state.value();
    let r = state.selected_range();
    (utf16_of_byte(&text, r.start), utf16_of_byte(&text, r.end))
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        let locked = self.locked();
        let synced = self.collab.synced;
        let dragging = cx.has_active_drag();
        if !dragging {
            self.drop_at = None;
        }
        let blocks = self.blocks.clone();
        let mut by_block: HashMap<String, Vec<AwarenessState>> = HashMap::new();
        for peer in &self.collab.peers {
            if let Some(b) = &peer.block_id {
                by_block.entry(b.clone()).or_default().push(peer.clone());
            }
        }
        let rows: Vec<AnyElement> = blocks.iter().enumerate().map(|(ix, b)| self.render_row(ix, b, by_block.remove(&b.id).unwrap_or_default(), locked, dragging, window, cx)).collect();
        let empty: Option<AnyElement> = if blocks.is_empty() {
            Some(if synced {
                if locked {
                    ui::faint("This page is empty.", cx).py_1().into_any_element()
                } else {
                    div()
                        .id("start-writing")
                        .py_1()
                        .text_size(px(16.))
                        .text_color(p.ink_faint)
                        .cursor_text()
                        .child("Click to start writing…")
                        .on_click(cx.listener(|this, _, window, cx| this.add_below(None, window, cx)))
                        .into_any_element()
                }
            } else {
                ui::faint("Loading…", cx).py_1().into_any_element()
            })
        } else {
            None
        };
        let slash = self.render_slash(cx);
        let toolbar = self.render_toolbar(window, cx);
        v_flex()
            .id("editor")
            .relative()
            .w_full()
            .pb(px(40.))
            .text_color(p.ink)
            .children(empty)
            .children(rows)
            .when(!locked && !blocks.is_empty(), |d| {
                d.child(div().id("editor-tail").w_full().h(px(80.)).cursor_text().on_click(cx.listener(|this, _, window, cx| this.on_tail_click(window, cx))))
            })
            .children(slash)
            .children(toolbar)
    }
}

