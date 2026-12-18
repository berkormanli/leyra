//! The database surface (port of apps/frontend/src/lib/database/*): views tabs, the filter/sort/
//! group/properties editors of the active view, table/board/gallery views, the cell editors, the
//! entry drawer, property management and the automations panel.
//!
//! [`DatabaseSurface`] is the reusable component: the database route (`screens::database`) shows
//! it full size, and a page's `DatabaseView` block embeds it with `SurfaceOptions { inline: true,
//! .. }` (no automations button, a bounded height). It emits [`SurfaceEvent`]s: `Meta` after every
//! load (name/icon/role may have changed) and `ViewChanged` when the user picks a view.
//!
//! Memory: entries are kept once (`entries`); a view holds only the order (`rows`, indices) and
//! the table draws the visible rows of a `uniform_list`. Cells are plain elements: one shared
//! input (`cell_input`) and one picker query (`option_query`) serve whichever cell is being edited.

mod automations;
mod board;
mod cells;
pub mod controls;
mod gallery;
pub mod model;
mod settings;
mod table;

use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use leyra_shared::database::{DbEntry, DbProperty, PropertyType, SortDirection, SortRule, TITLE_KEY, ViewConfig, apply_view, coerce_property_value, group_entries, js, value_for_group};
use leyra_shared::protocol::{AwarenessState, AwarenessUser, ClientMessage, ServerMessage, db_doc_id};
use leyra_shared::roles::can_edit;
use serde_json::{Map, Value, json};

use crate::api::{self, ApiError, ApiResult, DatabaseDetail, DbView, FileRecord, Member};
use crate::style::LookExt as _;
use crate::sync::TransportEvent;
use crate::ui::{self, dialog, toast};

pub use automations::AutomationsPanel;
use controls::{Dropdowns, HasDropdowns};

/// How a surface is shown.
#[derive(Clone, Debug, Default)]
pub struct SurfaceOptions {
    /// Embedded in a page: compact table, bounded height, no automations button.
    pub inline: bool,
    /// The view to open (the `?viewId=` of the route, or the block's saved view).
    pub initial_view_id: Option<String>,
    /// An entry to open in the drawer once loaded (`?entryId=`).
    pub initial_entry_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SurfaceEvent {
    /// The database was (re)loaded: read `detail` for name, icon and role.
    Meta,
    /// The user switched to this view (`onViewChange`; also what goes out as `view_select`).
    ViewChanged(String),
}

/// Where a cell editor is open: the table row or the entry drawer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Table,
    Drawer,
}

/// The cell being edited. `prop_id` is `TITLE_KEY` for the name column.
#[derive(Clone, Debug, PartialEq)]
pub struct Editing {
    pub place: Place,
    pub entry_id: String,
    pub prop_id: String,
}

/// The open popover menu.
#[derive(Clone, Debug, PartialEq)]
pub enum Menu {
    /// Column menu of a property (`None`: the Name column).
    Header(Option<String>),
    /// "New property" form, opened from the table's "+" column or the drawer.
    AddProperty(Place),
}

/// Someone else looking at a view (presence dots on the tabs).
#[derive(Clone, Debug, PartialEq)]
pub struct ViewPeer {
    pub client_id: String,
    pub view_id: String,
    pub name: String,
    pub color: String,
}

struct Loaded {
    detail: ApiResult<(DatabaseDetail, bool)>,
    entries: ApiResult<(Vec<DbEntry>, bool)>,
    relations: HashMap<String, Vec<(String, String)>>,
    members: Option<Vec<Member>>,
    files: Option<Vec<FileRecord>>,
}

pub struct DatabaseSurface {
    pub db_id: String,
    pub workspace_id: String,
    pub inline: bool,
    initial_view_id: Option<String>,
    initial_entry_id: Option<String>,

    pub detail: Option<DatabaseDetail>,
    pub entries: Vec<DbEntry>,
    pub members: Vec<Member>,
    pub files: Vec<FileRecord>,
    /// Relation property id → (entry id, title) of its target database (other databases only;
    /// a relation to this database reads `entries`).
    relation_options: HashMap<String, Vec<(String, String)>>,
    pub active_view_id: Option<String>,
    pub loading: bool,
    pub error: String,
    pub offline: bool,
    /// (actor name, view name, server time ms) of the last `view_select` seen in the room.
    pub last_view_change: Option<(Option<String>, String, i64)>,
    view_peers: Vec<ViewPeer>,

    /// The active view's entries, as indices into `entries` (filtered and sorted).
    pub rows: Vec<usize>,

    pub show_settings: bool,
    pub automations: Option<Entity<AutomationsPanel>>,
    pub menu: Option<Menu>,
    pub open_entry_id: Option<String>,
    pub renaming_view: Option<String>,
    pub editing: Option<Editing>,
    dropdowns: Dropdowns,

    pub cell_input: Entity<InputState>,
    pub option_query: Entity<InputState>,
    /// Month shown by the date picker (year, month 1-12).
    pub date_month: (i32, u32),
    pub entry_title: Entity<InputState>,
    pub view_name: Entity<InputState>,
    pub new_prop_name: Entity<InputState>,
    pub new_prop_type: String,
    pub new_option: Entity<InputState>,
    filter_inputs: Vec<Entity<InputState>>,
    filter_subs: Vec<Subscription>,
    /// Entry id whose title is in `entry_title`.
    drawer_title_for: Option<String>,
    title_stale: bool,

    pub(crate) scroll: UniformListScrollHandle,
    save_task: Option<Task<()>>,
    refetch_task: Option<Task<()>>,
    _subs: Vec<Subscription>,
    /// The `db:<id>` sync room (notices, view selection, presence); dropping it disconnects.
    room: Option<crate::sync::Transport>,
    _room_task: Option<Task<()>>,
    own_client_id: Option<String>,
    /// Awareness states of the other clients in the room, by client id.
    peer_states: HashMap<String, AwarenessState>,
}

impl EventEmitter<SurfaceEvent> for DatabaseSurface {}

impl HasDropdowns for DatabaseSurface {
    fn dropdowns(&mut self) -> &mut Dropdowns {
        &mut self.dropdowns
    }
}

impl DatabaseSurface {
    pub fn new(db_id: String, workspace_id: String, options: SurfaceOptions, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let cell_input = ui::input_state("", window, cx);
        let option_query = ui::input_state("Search or create…", window, cx);
        let entry_title = ui::input_state("Untitled", window, cx);
        let view_name = ui::input_state("View name", window, cx);
        let new_prop_name = ui::input_state("Property name", window, cx);
        let new_option = ui::input_state("Add an option", window, cx);
        let subs = vec![
            cx.subscribe_in(&cell_input, window, |this: &mut Self, _, ev: &InputEvent, _, cx| match ev {
                InputEvent::PressEnter { .. } | InputEvent::Blur => this.commit_edit(cx),
                _ => {}
            }),
            cx.subscribe_in(&option_query, window, |this: &mut Self, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => this.create_option_from_query(window, cx),
                _ => {}
            }),
            cx.subscribe_in(&entry_title, window, |this: &mut Self, _, ev: &InputEvent, _, cx| match ev {
                InputEvent::PressEnter { .. } | InputEvent::Blur => this.commit_drawer_title(cx),
                _ => {}
            }),
            cx.subscribe_in(&view_name, window, |this: &mut Self, _, ev: &InputEvent, _, cx| match ev {
                InputEvent::PressEnter { .. } | InputEvent::Blur => this.commit_view_name(cx),
                _ => {}
            }),
            cx.subscribe_in(&new_prop_name, window, |this: &mut Self, _, ev: &InputEvent, _, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.create_property(cx);
                }
            }),
            cx.subscribe_in(&new_option, window, |this: &mut Self, _, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    if let Some(Menu::Header(Some(prop_id))) = this.menu.clone() {
                        let name = ui::value(&this.new_option, cx).trim().to_string();
                        ui::set_value(&this.new_option, "", window, cx);
                        this.add_option(&prop_id, name, false, cx);
                    }
                }
            }),
        ];
        let mut this = DatabaseSurface {
            db_id,
            workspace_id,
            inline: options.inline,
            initial_view_id: options.initial_view_id,
            initial_entry_id: options.initial_entry_id,
            detail: None,
            entries: vec![],
            members: vec![],
            files: vec![],
            relation_options: HashMap::new(),
            active_view_id: None,
            loading: true,
            error: String::new(),
            offline: false,
            last_view_change: None,
            view_peers: vec![],
            rows: vec![],
            show_settings: false,
            automations: None,
            menu: None,
            open_entry_id: None,
            renaming_view: None,
            editing: None,
            dropdowns: Dropdowns::default(),
            cell_input,
            option_query,
            date_month: model::today_month(),
            entry_title,
            view_name,
            new_prop_name,
            new_prop_type: "text".into(),
            new_option,
            filter_inputs: vec![],
            filter_subs: vec![],
            drawer_title_for: None,
            title_stale: false,
            scroll: UniformListScrollHandle::new(),
            save_task: None,
            refetch_task: None,
            _subs: subs,
            room: None,
            _room_task: None,
            own_client_id: None,
            peer_states: HashMap::new(),
        };
        this.join_room(cx);
        this.load_all(window, cx);
        this
    }

    // ---- live updates: the `db:<id>` sync room -------------------------------------------------

    /// `transport.connect(handleMessage)`: notices, view selection and presence for this database.
    fn join_room(&mut self, cx: &mut Context<Self>) {
        let mut room = crate::sync::connect(&db_doc_id(&self.db_id), cx);
        self._room_task = Some(crate::sync::listen(&mut room, cx, |this, event, cx| {
            let TransportEvent::Message(message) = event else { return };
            match message {
                ServerMessage::Ready { client_id, .. } => {
                    this.own_client_id = Some(client_id);
                    if let Some(view_id) = this.active_view_id.clone() {
                        this.send_presence(&view_id);
                    }
                }
                ServerMessage::DocChanged { reason, entity_id } => this.on_remote_change(reason.as_deref(), entity_id.as_deref(), cx),
                ServerMessage::ViewSelect { view_id, actor_name, server_time, .. } => this.on_remote_view_select(actor_name, &view_id, server_time, cx),
                ServerMessage::Awareness { states, removed } => {
                    for state in states {
                        if Some(&state.client_id) != this.own_client_id.as_ref() {
                            this.peer_states.insert(state.client_id.clone(), state);
                        }
                    }
                    for id in removed.unwrap_or_default() {
                        this.peer_states.remove(&id);
                    }
                    let peers = this
                        .peer_states
                        .values()
                        .filter_map(|s| {
                            Some(ViewPeer { client_id: s.client_id.clone(), view_id: s.view_id.clone()?, name: s.user.name.clone(), color: s.user.color.clone() })
                        })
                        .collect();
                    this.set_view_peers(peers, cx);
                }
                _ => {}
            }
        }));
        self.room = Some(room);
    }

    /// Our awareness in the room: which view we look at (`tool: "database"`).
    fn send_presence(&self, view_id: &str) {
        let Some(room) = &self.room else { return };
        room.send(&ClientMessage::Awareness {
            payload: AwarenessState {
                client_id: self.own_client_id.clone().unwrap_or_default(),
                user: AwarenessUser { id: String::new(), name: String::new(), color: String::new() },
                block_id: None,
                offset: None,
                tool: Some("database".into()),
                view_id: Some(view_id.to_string()),
                updated_at: None,
            },
        });
    }

    /// A `doc_changed` notice for this database's room: reload (debounced like the web's 150 ms),
    /// or show that the database is gone.
    pub fn on_remote_change(&mut self, reason: Option<&str>, _entity_id: Option<&str>, cx: &mut Context<Self>) {
        if reason == Some("deleted") {
            self.error = "This database was deleted.".into();
            cx.notify();
            return;
        }
        self.refetch_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(150)).await;
            let _ = this.update(cx, |this, cx| this.reload(cx));
        }));
    }

    /// A `view_select` from someone in the room ("Ada switched to Board · 14:02").
    pub fn on_remote_view_select(&mut self, actor_name: Option<String>, view_id: &str, server_time_ms: i64, cx: &mut Context<Self>) {
        if let Some(view) = self.views().iter().find(|v| v.id == view_id) {
            self.last_view_change = Some((actor_name, view.name.clone(), server_time_ms));
            cx.notify();
        }
    }

    /// Who else is looking at which view (awareness states of the room, without our own).
    pub fn view_peers(&self) -> &[ViewPeer] {
        &self.view_peers
    }

    pub fn set_view_peers(&mut self, peers: Vec<ViewPeer>, cx: &mut Context<Self>) {
        self.view_peers = peers;
        cx.notify();
    }

    // ---- derived state -----------------------------------------------------------------------

    pub fn editable(&self) -> bool {
        can_edit(self.detail.as_ref().map(|d| d.role))
    }

    pub fn properties(&self) -> &[DbProperty] {
        self.detail.as_ref().map(|d| d.properties.as_slice()).unwrap_or(&[])
    }

    pub fn views(&self) -> &[DbView] {
        self.detail.as_ref().map(|d| d.views.as_slice()).unwrap_or(&[])
    }

    pub fn active_view(&self) -> Option<&DbView> {
        let views = self.views();
        self.active_view_id.as_ref().and_then(|id| views.iter().find(|v| &v.id == id)).or(views.first())
    }

    fn config(&self) -> ViewConfig {
        self.active_view().map(|v| v.config.clone()).unwrap_or_default()
    }

    pub fn property(&self, id: &str) -> Option<&DbProperty> {
        self.properties().iter().find(|p| p.id == id)
    }

    pub fn entry(&self, id: &str) -> Option<&DbEntry> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// The board's grouping property.
    pub fn group_prop(&self) -> Option<&DbProperty> {
        let config = self.active_view().map(|v| &v.config);
        model::default_group_by(self.properties(), config.unwrap_or(&ViewConfig::default()))
    }

    /// The active view's entries, in order.
    pub fn row_entries(&self) -> impl Iterator<Item = &DbEntry> {
        self.rows.iter().filter_map(|&i| self.entries.get(i))
    }

    /// (id, title) choices of a relation property.
    fn relation_choices(&self, prop: &DbProperty) -> Vec<(String, String)> {
        match prop.config.db_id.as_deref() {
            Some(target) if target == self.db_id => self.entries.iter().map(|e| (e.id.clone(), e.title.clone())).collect(),
            _ => self.relation_options.get(&prop.id).cloned().unwrap_or_default(),
        }
    }

    fn relation_title(&self, prop: &DbProperty, id: &str) -> Option<String> {
        match prop.config.db_id.as_deref() {
            Some(target) if target == self.db_id => self.entry(id).map(|e| e.title.clone()),
            _ => self.relation_options.get(&prop.id).and_then(|l| l.iter().find(|(i, _)| i == id).map(|(_, t)| t.clone())),
        }
    }

    /// Recomputes `rows` from `entries` and the active view (filters + sorts).
    pub fn refresh_rows(&mut self) {
        let Some(detail) = &self.detail else {
            self.rows.clear();
            return;
        };
        let config = self.active_view().map(|v| v.config.clone()).unwrap_or_default();
        let ordered = apply_view(&self.entries, &detail.properties, &config);
        let index: HashMap<&str, usize> = self.entries.iter().enumerate().map(|(i, e)| (e.id.as_str(), i)).collect();
        self.rows = ordered.iter().filter_map(|e| index.get(e.id.as_str()).copied()).collect();
    }

    // ---- loading -------------------------------------------------------------------------------

    /// `loadAll` without a window (remote changes, after property changes).
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let job = self.load_job(cx);
        ui::spawn_api(cx, job, |this: &mut Self, loaded, cx| this.apply_loaded(loaded, cx));
    }

    fn load_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let job = self.load_job(cx);
        ui::spawn_api_in(window, cx, job, |this: &mut Self, loaded, _, cx| this.apply_loaded(loaded, cx));
    }

    fn load_job(&self, cx: &App) -> impl FnOnce(&api::Client) -> Loaded + Send + 'static {
        let id = self.db_id.clone();
        let ws = self.workspace_id.clone();
        let cache = ui::with_cache(cx);
        let need_members = self.members.is_empty();
        move |c| {
            let detail = match &cache {
                Some(cache) => cache.with_offline(&format!("db:{id}"), || api::database(c, &id)),
                None => api::database(c, &id).map(|d| (d, false)),
            };
            let entries = match &cache {
                Some(cache) => cache.with_offline(&format!("db:{id}:entries"), || api::entries(c, &id, None, None)),
                None => api::entries(c, &id, None, None).map(|e| (e, false)),
            };
            let mut relations = HashMap::new();
            let (mut members, mut files) = (None, None);
            if let Ok((d, _)) = &detail {
                for p in d.properties.iter().filter(|p| p.kind == PropertyType::Relation) {
                    if let Some(target) = p.config.db_id.as_deref().filter(|t| *t != id) {
                        let list = api::entries(c, target, None, None).unwrap_or_default();
                        relations.insert(p.id.clone(), list.into_iter().map(|e| (e.id, e.title)).collect());
                    }
                }
                if need_members && d.properties.iter().any(|p| p.kind == PropertyType::User) {
                    members = Some(api::members(c, &ws).unwrap_or_default());
                }
                if d.properties.iter().any(|p| p.kind == PropertyType::File) {
                    files = Some(api::files(c, &ws).unwrap_or_default());
                }
            }
            Loaded { detail, entries, relations, members, files }
        }
    }

    fn apply_loaded(&mut self, loaded: Loaded, cx: &mut Context<Self>) {
        self.loading = false;
        match (loaded.detail, loaded.entries) {
            (Ok((detail, offline)), Ok((entries, _))) => {
                self.offline = offline;
                self.detail = Some(detail);
                self.entries = entries;
                self.relation_options = loaded.relations;
                if let Some(m) = loaded.members {
                    self.members = m;
                }
                if let Some(f) = loaded.files {
                    self.files = f;
                }
                self.error.clear();
                if self.active_view_id.as_ref().is_none_or(|id| !self.views().iter().any(|v| &v.id == id)) {
                    let saved = saved_view(&self.db_id, cx);
                    let views = self.views();
                    let pick = [self.initial_view_id.clone(), saved, self.detail.as_ref().and_then(|d| d.preferred_view_id.clone())]
                        .into_iter()
                        .flatten()
                        .find(|id| views.iter().any(|v| &v.id == id))
                        .or_else(|| views.first().map(|v| v.id.clone()));
                    self.active_view_id = pick;
                }
                if let Some(id) = self.initial_entry_id.take() {
                    if self.entries.iter().any(|e| e.id == id) {
                        self.open_entry_id = Some(id);
                    }
                }
                self.refresh_rows();
                self.sync_filter_inputs(cx);
                self.title_stale = true;
                cx.emit(SurfaceEvent::Meta);
            }
            (Err(err), _) | (_, Err(err)) => {
                self.error = if err.status == 404 { "This database doesn't exist or you don't have access.".into() } else { err.message };
            }
        }
        cx.notify();
    }

    // ---- views ---------------------------------------------------------------------------------

    pub fn select_view(&mut self, view_id: &str, cx: &mut Context<Self>) {
        self.commit_edit(cx);
        self.active_view_id = Some(view_id.to_string());
        self.menu = None;
        self.refresh_rows();
        self.sync_filter_inputs(cx);
        cx.emit(SurfaceEvent::ViewChanged(view_id.to_string()));
        if let Some(room) = &self.room {
            room.send(&ClientMessage::ViewSelect { view_id: view_id.to_string(), actor_id: None });
        }
        self.send_presence(view_id);
        save_view_pref(&self.db_id, view_id, cx);
        let (db, view) = (self.db_id.clone(), view_id.to_string());
        ui::spawn_api(cx, move |c| api::select_view(c, &db, &view), |_: &mut Self, _, _| {});
        cx.notify();
    }

    /// Updates the active view config locally right away and persists it (debounced, editors only).
    pub fn patch_config(&mut self, f: impl FnOnce(&mut ViewConfig), cx: &mut Context<Self>) {
        let editable = self.editable();
        let Some(view_id) = self.active_view().map(|v| v.id.clone()) else { return };
        let Some(detail) = self.detail.as_mut() else { return };
        let Some(view) = detail.views.iter_mut().find(|v| v.id == view_id) else { return };
        f(&mut view.config);
        let config = view.config.clone();
        self.refresh_rows();
        cx.notify();
        if !editable {
            return;
        }
        let db = self.db_id.clone();
        self.save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(500)).await;
            let _ = this.update(cx, move |_, cx| {
                ui::spawn_api(cx, move |c| api::update_view(c, &db, &view_id, json!({ "config": config })), |_: &mut Self, res, cx| {
                    if let Err(err) = res {
                        toast::error(cx, format!("Couldn't save view: {}", err.message));
                    }
                });
            });
        }));
    }

    pub fn add_view(&mut self, kind: &str, cx: &mut Context<Self>) {
        let names: Vec<&str> = self.views().iter().map(|v| v.name.as_str()).collect();
        let name = model::default_view_name(kind, &names);
        let config = match (kind, self.group_prop()) {
            ("board", Some(g)) => ViewConfig { group_by: Some(g.id.clone()), ..Default::default() },
            _ => ViewConfig::default(),
        };
        let (db, kind) = (self.db_id.clone(), kind.to_string());
        ui::spawn_api(cx, move |c| api::save_view(c, &db, &name, &kind, &config), |this: &mut Self, res, cx| match res {
            Ok(view) => {
                let id = view.id.clone();
                if let Some(d) = this.detail.as_mut() {
                    d.views.push(view);
                }
                this.select_view(&id, cx);
            }
            Err(err) => toast::error(cx, err.message),
        });
    }

    pub fn start_rename_view(&mut self, view_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editable() {
            return;
        }
        let name = self.views().iter().find(|v| v.id == view_id).map(|v| v.name.clone()).unwrap_or_default();
        self.renaming_view = Some(view_id.to_string());
        ui::set_value(&self.view_name, &name, window, cx);
        self.view_name.update(cx, |s, cx| {
            s.focus(window, cx);
            s.select_all(window, cx);
        });
        cx.notify();
    }

    fn commit_view_name(&mut self, cx: &mut Context<Self>) {
        let Some(view_id) = self.renaming_view.take() else { return };
        let name = ui::value(&self.view_name, cx).trim().to_string();
        cx.notify();
        self.rename_view(&view_id, name, cx);
    }

    pub fn rename_view(&mut self, view_id: &str, name: String, cx: &mut Context<Self>) {
        let current = self.views().iter().find(|v| v.id == view_id).map(|v| v.name.clone());
        if name.is_empty() || current.as_deref() == Some(name.as_str()) {
            return;
        }
        let (db, view) = (self.db_id.clone(), view_id.to_string());
        ui::spawn_api(cx, move |c| api::update_view(c, &db, &view, json!({ "name": name })), |this: &mut Self, res, cx| match res {
            Ok(updated) => this.replace_view(updated, cx),
            Err(err) => toast::error(cx, err.message),
        });
    }

    fn replace_view(&mut self, updated: DbView, cx: &mut Context<Self>) {
        if let Some(d) = self.detail.as_mut() {
            if let Some(v) = d.views.iter_mut().find(|v| v.id == updated.id) {
                *v = updated;
            }
        }
        self.refresh_rows();
        cx.notify();
    }

    pub fn delete_view(&mut self, view_id: &str, cx: &mut Context<Self>) {
        let Some(name) = self.views().iter().find(|v| v.id == view_id).map(|v| v.name.clone()) else { return };
        let me = cx.entity().downgrade();
        let view_id = view_id.to_string();
        dialog::confirm(cx, format!("Delete view \"{name}\"?"), "Delete", true, move |_, cx| {
            let _ = me.update(cx, |this, cx| this.delete_view_now(view_id, cx));
        });
    }

    pub fn delete_view_now(&mut self, view_id: String, cx: &mut Context<Self>) {
        let db = self.db_id.clone();
        let id = view_id.clone();
        ui::spawn_api(cx, move |c| api::remove_view(c, &db, &id), move |this: &mut Self, res, cx| match res {
            Ok(_) => {
                let was_active = this.active_view().map(|v| v.id.as_str()) == Some(view_id.as_str());
                if let Some(d) = this.detail.as_mut() {
                    d.views.retain(|v| v.id != view_id);
                }
                match this.views().first().map(|v| v.id.clone()) {
                    Some(first) if was_active => this.select_view(&first, cx),
                    _ => {
                        this.refresh_rows();
                        cx.notify();
                    }
                }
            }
            Err(err) => toast::error(cx, err.message),
        });
    }

    pub fn change_view_type(&mut self, kind: &str, cx: &mut Context<Self>) {
        if !self.editable() {
            return;
        }
        let Some(view_id) = self.active_view().map(|v| v.id.clone()) else { return };
        let (db, kind) = (self.db_id.clone(), kind.to_string());
        ui::spawn_api(cx, move |c| api::update_view(c, &db, &view_id, json!({ "type": kind })), |this: &mut Self, res, cx| match res {
            Ok(updated) => this.replace_view(updated, cx),
            Err(err) => toast::error(cx, err.message),
        });
    }

    // ---- entries -------------------------------------------------------------------------------

    /// Optimistic update; rolls back (with a toast) when the server refuses.
    pub fn update_entry(&mut self, entry_id: &str, title: Option<String>, values: Map<String, Value>, position: Option<String>, cx: &mut Context<Self>) {
        let Some(ix) = self.entries.iter().position(|e| e.id == entry_id) else { return };
        let previous = self.entries[ix].clone();
        {
            let e = &mut self.entries[ix];
            if let Some(t) = &title {
                e.title = t.clone();
            }
            for (k, v) in &values {
                e.values.insert(k.clone(), v.clone());
            }
            if let Some(pos) = &position {
                e.extra.insert("position".into(), Value::String(pos.clone()));
            }
        }
        if position.is_some() {
            self.entries.sort_by(|a, b| model::entry_position(a).total_cmp(&model::entry_position(b)));
        }
        self.refresh_rows();
        cx.notify();
        let mut body = json!({});
        if let Some(t) = title {
            body["title"] = json!(t);
        }
        if !values.is_empty() {
            body["values"] = Value::Object(values);
        }
        if let Some(pos) = position {
            body["position"] = json!(pos);
        }
        let (db, id) = (self.db_id.clone(), entry_id.to_string());
        ui::spawn_api(cx, move |c| api::update_entry(c, &db, &id, body), move |this: &mut Self, res, cx| {
            match res {
                Ok(saved) => {
                    if let Some(e) = this.entries.iter_mut().find(|e| e.id == saved.id) {
                        *e = saved;
                    }
                }
                Err(err) => {
                    if let Some(e) = this.entries.iter_mut().find(|e| e.id == previous.id) {
                        *e = previous;
                    }
                    this.entries.sort_by(|a, b| model::entry_position(a).total_cmp(&model::entry_position(b)));
                    toast::error(cx, error_details(&err));
                }
            }
            this.refresh_rows();
            this.title_stale = true;
            cx.notify();
        });
    }

    /// Validates like the server (`coerce_property_value`) and saves one property value.
    pub fn commit_value(&mut self, entry_id: &str, prop_id: &str, raw: Value, cx: &mut Context<Self>) {
        let Some(prop) = self.property(prop_id) else { return };
        match coerce_property_value(prop.kind, &prop.config, &prop.name, &raw) {
            Ok(value) => {
                let mut values = Map::new();
                values.insert(prop_id.to_string(), value);
                self.update_entry(entry_id, None, values, None, cx);
            }
            Err(message) => toast::error(cx, message),
        }
    }

    pub fn add_entry(&mut self, values: Map<String, Value>, cx: &mut Context<Self>) {
        let seeded = model::seed_values(&self.config(), values);
        let db = self.db_id.clone();
        ui::spawn_api(cx, move |c| api::add_entry(c, &db, Some(""), seeded), |this: &mut Self, res, cx| match res {
            Ok(entry) => {
                let id = entry.id.clone();
                this.entries.push(entry);
                this.refresh_rows();
                this.open_entry(&id, cx);
            }
            Err(err) => toast::error(cx, err.message),
        });
    }

    pub fn delete_entry(&mut self, entry_id: &str, cx: &mut Context<Self>) {
        self.entries.retain(|e| e.id != entry_id);
        if self.open_entry_id.as_deref() == Some(entry_id) {
            self.open_entry_id = None;
        }
        if self.editing.as_ref().is_some_and(|e| e.entry_id == entry_id) {
            self.editing = None;
        }
        self.refresh_rows();
        cx.notify();
        let (db, id) = (self.db_id.clone(), entry_id.to_string());
        ui::spawn_api(cx, move |c| api::remove_entry(c, &db, &id), |this: &mut Self, res, cx| {
            if let Err(err) = res {
                toast::error(cx, err.message);
                this.reload(cx);
            }
        });
    }

    /// Shows a view and/or opens an entry, as `?viewId=`/`?entry=` would on a fresh surface (now
    /// if loaded, else once the load finishes).
    pub fn reveal(&mut self, view_id: Option<String>, entry_id: Option<String>, cx: &mut Context<Self>) {
        if self.loading || self.detail.is_none() {
            self.initial_view_id = view_id.or(self.initial_view_id.take());
            self.initial_entry_id = entry_id.or(self.initial_entry_id.take());
            return;
        }
        if let Some(view) = view_id.filter(|v| self.views().iter().any(|x| &x.id == v)) {
            self.select_view(&view, cx);
        }
        if let Some(entry) = entry_id.filter(|e| self.entries.iter().any(|x| &x.id == e)) {
            self.open_entry(&entry, cx);
        }
    }

    pub fn open_entry(&mut self, entry_id: &str, cx: &mut Context<Self>) {
        self.commit_edit(cx);
        self.open_entry_id = Some(entry_id.to_string());
        self.drawer_title_for = None;
        cx.notify();
    }

    pub fn close_entry(&mut self, cx: &mut Context<Self>) {
        self.commit_drawer_title(cx);
        if self.editing.as_ref().is_some_and(|e| e.place == Place::Drawer) {
            self.commit_edit(cx);
        }
        self.open_entry_id = None;
        self.drawer_title_for = None;
        if matches!(self.menu, Some(Menu::AddProperty(Place::Drawer))) {
            self.menu = None;
        }
        cx.notify();
    }

    /// Fills the drawer's title input: for a newly opened entry, or after the entry changed
    /// (`title_stale`) unless the user is typing in it (`value={openEntry.title}`).
    pub(crate) fn fill_drawer_title(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.open_entry_id.clone() else { return };
        let fresh = self.drawer_title_for.as_ref() != Some(&id);
        let stale = std::mem::take(&mut self.title_stale) && !self.entry_title.read(cx).focus_handle(cx).is_focused(window);
        if !fresh && !stale {
            return;
        }
        let title = self.entry(&id).map(|e| e.title.clone()).unwrap_or_default();
        if ui::value(&self.entry_title, cx) != title {
            ui::set_value(&self.entry_title, &title, window, cx);
        }
        self.drawer_title_for = Some(id);
    }

    pub fn commit_drawer_title(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.drawer_title_for.clone() else { return };
        if self.open_entry_id.as_ref() != Some(&id) || !self.editable() {
            return;
        }
        let title = ui::value(&self.entry_title, cx);
        if self.entry(&id).is_some_and(|e| e.title != title) {
            self.update_entry(&id, Some(title), Map::new(), None, cx);
        }
    }

    /// Board drop on a column: set the grouping property to that column's value.
    pub fn move_card(&mut self, entry_id: &str, group_key: &str, cx: &mut Context<Self>) {
        let Some(prop) = self.group_prop().cloned() else { return };
        let mut values = Map::new();
        values.insert(prop.id.clone(), value_for_group(&prop, group_key));
        self.update_entry(entry_id, None, values, None, cx);
    }

    /// Board drop on a card: put the dragged card before `before_id` (moving it to that column).
    pub fn reorder_card(&mut self, entry_id: &str, before_id: &str, group_key: &str, cx: &mut Context<Self>) {
        if entry_id == before_id {
            return;
        }
        // Neighbours in the global (position) order, so the manual order stays consistent.
        let order: Vec<&DbEntry> = self.entries.iter().filter(|e| e.id != entry_id).collect();
        let Some(at) = order.iter().position(|e| e.id == before_id) else { return };
        let after = model::entry_position(order[at]);
        let before = at.checked_sub(1).map(|i| model::entry_position(order[i]));
        let position = model::position_between(before, Some(after));
        let mut values = Map::new();
        if let Some(prop) = self.group_prop().cloned() {
            let groups = self.entry(entry_id).map(|e| group_entries(std::slice::from_ref(e), Some(&prop))).unwrap_or_default();
            if !groups.iter().any(|g| g.key == group_key && !g.entries.is_empty()) {
                values.insert(prop.id.clone(), value_for_group(&prop, group_key));
            }
        }
        self.update_entry(entry_id, None, values, Some(position), cx);
    }

    // ---- properties ----------------------------------------------------------------------------

    fn replace_property(&mut self, updated: DbProperty, cx: &mut Context<Self>) {
        if let Some(d) = self.detail.as_mut() {
            if let Some(p) = d.properties.iter_mut().find(|p| p.id == updated.id) {
                *p = updated;
            }
        }
        self.refresh_rows();
        cx.notify();
    }

    /// Adds a select option; with `select`, the open cell editor picks it right away.
    pub fn add_option(&mut self, prop_id: &str, name: String, select: bool, cx: &mut Context<Self>) {
        if name.is_empty() {
            return;
        }
        let Some(prop) = self.property(prop_id) else { return };
        let mut config = prop.config.clone();
        let mut options = config.options.clone().unwrap_or_default();
        let color = model::OPTION_COLORS[options.len() % model::OPTION_COLORS.len()].to_string();
        options.push(leyra_shared::database::SelectOption { id: uuid::Uuid::new_v4().to_string(), name: name.clone(), color: Some(color) });
        config.options = Some(options);
        let (db, id) = (self.db_id.clone(), prop_id.to_string());
        let body = json!({ "config": config });
        ui::spawn_api(cx, move |c| api::update_property(c, &db, &id, body), move |this: &mut Self, res, cx| match res {
            Ok(updated) => {
                let option = updated.config.options().iter().find(|o| o.name == name).map(|o| o.id.clone());
                let prop_id = updated.id.clone();
                this.replace_property(updated, cx);
                if let (true, Some(option)) = (select, option) {
                    if let Some(editing) = this.editing.clone().filter(|e| e.prop_id == prop_id) {
                        this.toggle_option(&editing, &option, cx);
                    }
                }
            }
            Err(err) => toast::error(cx, err.message),
        });
    }

    pub fn remove_option(&mut self, prop_id: &str, option_id: &str, cx: &mut Context<Self>) {
        let Some(prop) = self.property(prop_id) else { return };
        let mut config = prop.config.clone();
        config.options = Some(config.options().iter().filter(|o| o.id != option_id).cloned().collect());
        self.save_property(prop_id, json!({ "config": config }), cx);
    }

    fn save_property(&mut self, prop_id: &str, body: Value, cx: &mut Context<Self>) {
        let (db, id) = (self.db_id.clone(), prop_id.to_string());
        ui::spawn_api(cx, move |c| api::update_property(c, &db, &id, body), |this: &mut Self, res, cx| match res {
            Ok(updated) => this.replace_property(updated, cx),
            Err(err) => toast::error(cx, err.message),
        });
    }

    pub fn open_add_property(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = Some(Menu::AddProperty(place));
        ui::set_value(&self.new_prop_name, "", window, cx);
        self.new_prop_type = "text".into();
        self.new_prop_name.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    pub fn create_property(&mut self, cx: &mut Context<Self>) {
        let name = ui::value(&self.new_prop_name, cx).trim().to_string();
        if name.is_empty() {
            return;
        }
        let kind = self.new_prop_type.clone();
        let config = match kind.as_str() {
            "relation" => json!({ "dbId": self.db_id }),
            "select" | "multi_select" => json!({ "options": [] }),
            _ => json!({}),
        };
        let db = self.db_id.clone();
        ui::spawn_api(cx, move |c| api::add_property(c, &db, &name, &kind, config), |this: &mut Self, res, cx| match res {
            Ok(property) => {
                let id = property.id.clone();
                let kind = property.kind;
                if let Some(d) = this.detail.as_mut() {
                    d.properties.push(property);
                }
                if this.active_view().is_some_and(|v| v.config.visible_properties.as_ref().is_some_and(|l| !l.is_empty())) {
                    this.patch_config(|c| c.visible_properties.get_or_insert_with(Vec::new).push(id), cx);
                }
                if matches!(this.menu, Some(Menu::AddProperty(_))) {
                    this.menu = None;
                }
                this.new_prop_type = "text".into();
                if kind == PropertyType::User && this.members.is_empty() {
                    let ws = this.workspace_id.clone();
                    ui::spawn_api(cx, move |c| api::members(c, &ws).unwrap_or_default(), |this: &mut Self, m, cx| {
                        this.members = m;
                        cx.notify();
                    });
                }
                if kind == PropertyType::File && this.files.is_empty() {
                    let ws = this.workspace_id.clone();
                    ui::spawn_api(cx, move |c| api::files(c, &ws).unwrap_or_default(), |this: &mut Self, f, cx| {
                        this.files = f;
                        cx.notify();
                    });
                }
                this.refresh_rows();
                cx.notify();
            }
            Err(err) => toast::error(cx, err.message),
        });
    }

    pub fn rename_property(&mut self, prop_id: &str, cx: &mut Context<Self>) {
        let Some(current) = self.property(prop_id).map(|p| p.name.clone()) else { return };
        let me = cx.entity().downgrade();
        let id = prop_id.to_string();
        dialog::prompt(cx, "Property name", current.clone(), move |name, _, cx| {
            let name = name.trim().to_string();
            if name.is_empty() || name == current {
                return;
            }
            let _ = me.update(cx, |this, cx| this.save_property(&id, json!({ "name": name }), cx));
        });
    }

    pub fn change_property_type(&mut self, prop_id: &str, kind: &str, cx: &mut Context<Self>) {
        let Some(prop) = self.property(prop_id) else { return };
        if prop.kind.as_str() == kind {
            return;
        }
        let message = format!("Change \"{}\" to {}? Existing values in this column will be cleared.", prop.name, model::property_label_str(kind));
        let me = cx.entity().downgrade();
        let (id, kind) = (prop_id.to_string(), kind.to_string());
        dialog::confirm(cx, message, "Change", true, move |_, cx| {
            let _ = me.update(cx, |this, cx| this.change_property_type_now(&id, &kind, cx));
        });
    }

    pub fn change_property_type_now(&mut self, prop_id: &str, kind: &str, cx: &mut Context<Self>) {
        let (db, id, body) = (self.db_id.clone(), prop_id.to_string(), json!({ "type": kind }));
        ui::spawn_api(cx, move |c| api::update_property(c, &db, &id, body), |this: &mut Self, res, cx| match res {
            Ok(_) => this.reload(cx),
            Err(err) => toast::error(cx, err.message),
        });
    }

    pub fn delete_property(&mut self, prop_id: &str, cx: &mut Context<Self>) {
        let Some(name) = self.property(prop_id).map(|p| p.name.clone()) else { return };
        let me = cx.entity().downgrade();
        let id = prop_id.to_string();
        dialog::confirm(cx, format!("Delete property \"{name}\" and all its values?"), "Delete", true, move |_, cx| {
            let _ = me.update(cx, |this, cx| {
                this.menu = None;
                let db = this.db_id.clone();
                ui::spawn_api(cx, move |c| api::remove_property(c, &db, &id), |this: &mut Self, res, cx| {
                    if let Err(err) = res {
                        toast::error(cx, err.message);
                    }
                    this.reload(cx);
                });
            });
        });
    }

    /// Column drag: puts `prop_id` before `before_id` (`None`: at the end). Reorders the view's
    /// explicit column list when it has one, else the properties themselves.
    pub fn move_property(&mut self, prop_id: &str, before_id: Option<&str>, cx: &mut Context<Self>) {
        if Some(prop_id) == before_id {
            return;
        }
        let explicit = self.active_view().and_then(|v| v.config.visible_properties.clone()).filter(|l| !l.is_empty());
        if let Some(mut list) = explicit {
            list.retain(|id| id != prop_id);
            let at = before_id.and_then(|b| list.iter().position(|id| id == b)).unwrap_or(list.len());
            list.insert(at, prop_id.to_string());
            self.patch_config(|c| c.visible_properties = Some(list), cx);
            return;
        }
        if !self.editable() {
            return;
        }
        let others: Vec<&DbProperty> = self.properties().iter().filter(|p| p.id != prop_id).collect();
        let at = before_id.and_then(|b| others.iter().position(|p| p.id == b)).unwrap_or(others.len());
        let before = at.checked_sub(1).map(|i| model::property_position(others[i]));
        let after = others.get(at).map(|p| model::property_position(p));
        let position = model::position_between(before, after);
        if let Some(d) = self.detail.as_mut() {
            if let Some(p) = d.properties.iter_mut().find(|p| p.id == prop_id) {
                p.position = Some(position.clone());
            }
            d.properties.sort_by(|a, b| model::property_position(a).total_cmp(&model::property_position(b)));
        }
        cx.notify();
        self.save_property(prop_id, json!({ "position": position }), cx);
    }

    pub fn sort_by(&mut self, prop_id: &str, direction: SortDirection, cx: &mut Context<Self>) {
        let rule = SortRule { property_id: prop_id.to_string(), direction };
        self.patch_config(
            move |c| {
                c.sorts = Some(vec![rule]);
                c.sort_by = None;
            },
            cx,
        );
        self.menu = None;
    }

    pub fn hide_property(&mut self, prop_id: &str, cx: &mut Context<Self>) {
        let all: Vec<String> = self.properties().iter().map(|p| p.id.clone()).collect();
        let current = self.active_view().and_then(|v| v.config.visible_properties.clone()).filter(|l| !l.is_empty()).unwrap_or(all);
        let next: Vec<String> = current.into_iter().filter(|id| id != prop_id).collect();
        self.patch_config(|c| c.visible_properties = Some(next), cx);
        self.menu = None;
    }

    pub fn toggle_visible(&mut self, prop_id: &str, visible: bool, cx: &mut Context<Self>) {
        let all: Vec<String> = self.properties().iter().map(|p| p.id.clone()).collect();
        let total = all.len();
        let current = self.active_view().and_then(|v| v.config.visible_properties.clone()).filter(|l| !l.is_empty()).unwrap_or(all);
        let mut next: Vec<String> = current.into_iter().filter(|id| id != prop_id).collect();
        if visible {
            next.push(prop_id.to_string());
        }
        let next = if next.len() == total { vec![] } else { next };
        self.patch_config(|c| c.visible_properties = Some(next), cx);
    }

    // ---- filters ---------------------------------------------------------------------------------

    pub fn add_filter(&mut self, cx: &mut Context<Self>) {
        let first = self.properties().first().map(|p| p.id.clone()).unwrap_or_else(|| TITLE_KEY.into());
        self.patch_config(
            |c| c.filters.get_or_insert_with(Vec::new).push(leyra_shared::database::FilterRule { property_id: first, op: "contains".into(), value: Some(json!("")) }),
            cx,
        );
        self.sync_filter_inputs(cx);
    }

    pub fn update_filter(&mut self, i: usize, f: impl FnOnce(&mut leyra_shared::database::FilterRule), cx: &mut Context<Self>) {
        self.patch_config(
            |c| {
                if let Some(rule) = c.filters.get_or_insert_with(Vec::new).get_mut(i) {
                    f(rule);
                }
            },
            cx,
        );
    }

    pub fn remove_filter(&mut self, i: usize, cx: &mut Context<Self>) {
        self.patch_config(
            |c| {
                let filters = c.filters.get_or_insert_with(Vec::new);
                if i < filters.len() {
                    filters.remove(i);
                }
            },
            cx,
        );
        self.sync_filter_inputs(cx);
    }

    /// One text input per filter rule of the active view (values are typed live).
    fn sync_filter_inputs(&mut self, cx: &mut Context<Self>) {
        // Inputs are made in render (they need the window): drop them so they are refilled.
        self.filter_inputs.clear();
        self.filter_subs.clear();
        cx.notify();
    }

    pub(crate) fn ensure_filter_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let filters = self.active_view().and_then(|v| v.config.filters.clone()).unwrap_or_default();
        if self.filter_inputs.len() == filters.len() {
            return;
        }
        self.filter_inputs.clear();
        self.filter_subs.clear();
        for (i, f) in filters.iter().enumerate() {
            let input = ui::input_state("Value", window, cx);
            let text = match &f.value {
                None | Some(Value::Null) => String::new(),
                Some(v) => js::value_to_string(v),
            };
            ui::set_value(&input, &text, window, cx);
            self.filter_subs.push(cx.subscribe_in(&input, window, move |this: &mut Self, input, ev: &InputEvent, _, cx| {
                if let InputEvent::Change = ev {
                    let value = ui::value(input, cx);
                    this.update_filter(i, |r| r.value = Some(Value::String(value)), cx);
                }
            }));
            self.filter_inputs.push(input);
        }
    }

    // ---- cell editing ----------------------------------------------------------------------------

    /// Opens the editor of a cell (`start` in CellEditor.svelte). Commits any other open editor.
    pub fn start_edit(&mut self, place: Place, entry_id: &str, prop_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let target = Editing { place, entry_id: entry_id.to_string(), prop_id: prop_id.to_string() };
        if self.editing.as_ref() == Some(&target) {
            return;
        }
        self.commit_edit(cx);
        if !self.editable() {
            return;
        }
        let Some(entry) = self.entry(entry_id) else { return };
        if prop_id == TITLE_KEY {
            let title = entry.title.clone();
            ui::set_value(&self.cell_input, &title, window, cx);
        } else {
            let Some(prop) = self.property(prop_id) else { return };
            match prop.kind {
                PropertyType::Checkbox => return,
                PropertyType::Date => {
                    // `<input type="date">`: a calendar popover with a typed YYYY-MM-DD field.
                    let draft: String = match entry.values.get(prop_id) {
                        None | Some(Value::Null) => String::new(),
                        Some(v) => js::value_to_string(v).chars().take(10).collect(),
                    };
                    self.date_month = model::parse_day(&draft).map(|(y, m, _)| (y, m)).unwrap_or_else(model::today_month);
                    self.option_query.update(cx, |s, cx| s.set_placeholder("YYYY-MM-DD", window, cx));
                    ui::set_value(&self.option_query, &draft, window, cx);
                }
                PropertyType::Text | PropertyType::Number | PropertyType::Url => {
                    let draft = match entry.values.get(prop_id) {
                        None | Some(Value::Null) => String::new(),
                        Some(v) if prop.kind == PropertyType::Date => js::value_to_string(v).chars().take(10).collect(),
                        Some(v) => js::value_to_string(v),
                    };
                    let placeholder = match prop.kind {
                        PropertyType::Url => "https://",
                        _ => "",
                    };
                    self.cell_input.update(cx, |s, cx| s.set_placeholder(placeholder, window, cx));
                    ui::set_value(&self.cell_input, &draft, window, cx);
                }
                _ => {
                    let placeholder = match prop.kind {
                        PropertyType::Relation => "Find entries…",
                        PropertyType::Select | PropertyType::MultiSelect => "Search or create…",
                        _ => "Search…",
                    };
                    self.option_query.update(cx, |s, cx| s.set_placeholder(placeholder, window, cx));
                    ui::set_value(&self.option_query, "", window, cx);
                }
            }
        }
        let picker = self.is_picker(&target);
        self.editing = Some(target);
        let input = if picker { &self.option_query } else { &self.cell_input };
        input.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    /// Select/multi-select/relation/person/file editors are pickers; the rest edit text.
    fn is_picker(&self, e: &Editing) -> bool {
        e.prop_id != TITLE_KEY && self.property(&e.prop_id).is_some_and(|p| matches!(p.kind, PropertyType::Select | PropertyType::MultiSelect | PropertyType::Relation | PropertyType::User | PropertyType::File | PropertyType::Date))
    }

    /// `commit`: saves the typed draft (text editors) and closes the editor.
    pub fn commit_edit(&mut self, cx: &mut Context<Self>) {
        let Some(editing) = self.editing.take() else { return };
        cx.notify();
        if self.is_picker(&editing) {
            return;
        }
        let draft = ui::value(&self.cell_input, cx);
        let Some(entry) = self.entry(&editing.entry_id) else { return };
        if editing.prop_id == TITLE_KEY {
            if draft.trim() != entry.title {
                self.update_entry(&editing.entry_id, Some(draft), Map::new(), None, cx);
            }
            return;
        }
        if self.property(&editing.prop_id).is_none() {
            return;
        }
        let current = match entry.values.get(&editing.prop_id) {
            None | Some(Value::Null) => String::new(),
            Some(v) => js::value_to_string(v),
        };
        // Number: `draft === "" ? null : Number(draft)`; text/url/date: only when changed.
        if draft != current {
            let raw = if draft.is_empty() { Value::Null } else { Value::String(draft) };
            self.commit_value(&editing.entry_id, &editing.prop_id, raw, cx);
        }
    }

    /// Saves a date picked or typed in the date popover (empty clears) and closes it.
    pub fn commit_date(&mut self, editing: &Editing, day: &str, cx: &mut Context<Self>) {
        self.editing = None;
        let raw = if day.trim().is_empty() { Value::Null } else { Value::String(day.trim().to_string()) };
        self.commit_value(&editing.entry_id, &editing.prop_id, raw, cx);
        cx.notify();
    }

    pub fn shift_date_month(&mut self, delta: i32, cx: &mut Context<Self>) {
        let (y, m) = self.date_month;
        let ix = y * 12 + (m as i32 - 1) + delta;
        self.date_month = (ix.div_euclid(12), (ix.rem_euclid(12) + 1) as u32);
        cx.notify();
    }

    pub fn cancel_edit(&mut self, cx: &mut Context<Self>) {
        self.editing = None;
        cx.notify();
    }

    /// Picks an option in a select (closes) or toggles it in a multi-select / relation.
    pub fn toggle_option(&mut self, editing: &Editing, option_id: &str, cx: &mut Context<Self>) {
        let Some(prop) = self.property(&editing.prop_id).cloned() else { return };
        let Some(entry) = self.entry(&editing.entry_id) else { return };
        let selected = selected_ids(entry.values.get(&prop.id));
        let raw = match prop.kind {
            PropertyType::Select => {
                self.editing = None;
                if selected.first().map(String::as_str) == Some(option_id) || option_id.is_empty() { Value::Null } else { Value::String(option_id.into()) }
            }
            PropertyType::User | PropertyType::File => {
                self.editing = None;
                if option_id.is_empty() { Value::Null } else { Value::String(option_id.into()) }
            }
            _ => {
                let next: Vec<Value> = if selected.iter().any(|s| s == option_id) {
                    selected.into_iter().filter(|s| s != option_id).map(Value::String).collect()
                } else {
                    selected.into_iter().chain([option_id.to_string()]).map(Value::String).collect()
                };
                Value::Array(next)
            }
        };
        self.commit_value(&editing.entry_id, &prop.id, raw, cx);
    }

    /// Enter in "Search or create…": creates the typed option and picks it.
    pub fn create_option_from_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editing) = self.editing.clone() else { return };
        let Some(prop) = self.property(&editing.prop_id).cloned() else { return };
        if !matches!(prop.kind, PropertyType::Select | PropertyType::MultiSelect) {
            return;
        }
        let name = ui::value(&self.option_query, cx).trim().to_string();
        if name.is_empty() {
            return;
        }
        ui::set_value(&self.option_query, "", window, cx);
        match prop.config.options().iter().find(|o| o.name.to_lowercase() == name.to_lowercase()) {
            Some(existing) => {
                let id = existing.id.clone();
                self.toggle_option(&editing, &id, cx);
            }
            None => self.add_option(&prop.id, name, true, cx),
        }
    }

    // ---- automations -------------------------------------------------------------------------

    pub fn open_automations(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        let (db, ws, editable) = (self.db_id.clone(), self.workspace_id.clone(), self.editable());
        let properties = self.properties().to_vec();
        let panel = cx.new(|cx| AutomationsPanel::new(me, db, ws, properties, editable, window, cx));
        self.automations = Some(panel);
        cx.notify();
    }

    pub fn close_automations(&mut self, cx: &mut Context<Self>) {
        self.automations = None;
        cx.notify();
    }
}

/// The ids a select-like value holds (`selected` in CellEditor.svelte).
pub fn selected_ids(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items.iter().map(js::value_to_string).collect(),
        None | Some(Value::Null) => vec![],
        Some(Value::String(s)) if s.is_empty() => vec![],
        Some(v) => vec![js::value_to_string(v)],
    }
}

/// `err.details ? String(err.details) : err.message`.
fn error_details(err: &ApiError) -> String {
    match &err.details {
        Some(Value::Array(items)) if !items.is_empty() => items.iter().map(js::value_to_string).collect::<Vec<_>>().join(","),
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        _ => err.message.clone(),
    }
}

/// `loadViewState(dbId).viewId` (the desktop keeps it in prefs.json).
fn saved_view(db_id: &str, cx: &App) -> Option<String> {
    let root = cx.try_global::<ui::Shell>()?.0.upgrade()?;
    root.read(cx).prefs.db_views.get(db_id).cloned()
}

/// `saveViewState(dbId, { viewId })`.
fn save_view_pref(db_id: &str, view_id: &str, cx: &mut App) {
    let (db, view) = (db_id.to_string(), view_id.to_string());
    ui::with_root(cx, move |app, _, _| {
        if app.prefs.db_views.get(&db) != Some(&view) {
            app.prefs.db_views.insert(db, view);
            app.prefs.save();
        }
    });
}

impl Render for DatabaseSurface {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        if self.loading {
            return div().text_size(px(14.)).text_color(p.ink_faint).child("Loading database…").into_any_element();
        }
        if !self.error.is_empty() {
            return ui::error_text(self.error.clone(), cx).into_any_element();
        }
        if self.detail.is_none() {
            return div().into_any_element();
        }
        self.ensure_filter_inputs(window, cx);
        self.fill_drawer_title(window, cx);
        let kind = self.active_view().map(|v| v.kind.clone()).unwrap_or_else(|| "table".into());
        let body: AnyElement = match kind.as_str() {
            "board" => self.render_board(cx).into_any_element(),
            "gallery" => self.render_gallery(cx).into_any_element(),
            _ => self.render_table(window, cx).into_any_element(),
        };
        v_flex()
            .w_full()
            .when(!self.inline, |d| d.size_full())
            .relative()
            .child(self.render_view_bar(cx))
            .when_some(self.last_view_change.clone(), |d, (actor, view, at)| {
                let time = chrono::DateTime::from_timestamp_millis(at).map(|t| t.with_timezone(&chrono::Local).format("%H:%M").to_string()).unwrap_or_default();
                d.child(div().text_size(px(12.)).text_color(p.ink_faint).mb(px(6.)).child(format!("{} switched to {view} · {time}", actor.unwrap_or_else(|| "Someone".into()))))
            })
            .when(self.show_settings, |d| d.child(self.render_settings(cx)))
            .child(div().w_full().when(!self.inline, |d| d.flex_1().min_h_0()).child(body))
            .when_some(self.open_entry_id.clone().filter(|id| self.entry(id).is_some()), |d, id| d.child(self.render_drawer(&id, window, cx)))
            .when_some(self.automations.clone(), |d, panel| d.child(automations::panel_frame(panel, window, cx)))
            .into_any_element()
    }
}
