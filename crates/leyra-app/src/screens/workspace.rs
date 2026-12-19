//! Port of routes/(app)/w/[workspaceId]/+layout.svelte (+layout.ts): the workspace shell with the
//! sidebar (switcher, nav, page tree, databases, trash) around the current view, plus the search
//! modal and the template picker. `lib/components/workspace.ts` (`buildTree`, `ancestors`) is at
//! the bottom.
//!
//! Desktop addition: pages can be moved by dragging a row onto another page (it becomes a subpage)
//! or onto the "Pages" header (back to the top level), via `PATCH /pages/:id {parentId}`.

use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

use gpui_kit::component::{Icon, IconName, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use leyra_shared::protocol::{ServerMessage, workspace_doc_id};
use leyra_shared::roles::{Role, can_edit};
use serde_json::json;

use crate::api::{self, Database, PageSummary, Template, Tree, Workspace};
use crate::app::{Route, WsView};
use crate::database::SurfaceOptions;
use crate::screens::database::DatabaseView;
use crate::screens::page::PageView;
use crate::screens::search::SearchModal;
use crate::screens::settings::SettingsView;
use crate::screens::templates::TemplatePicker;
use crate::screens::trash::TrashView;
use crate::style::{ACCENTS, LookExt as _, Palette};
use crate::sync::{self, ConnectionStatus, Transport, TransportEvent};
use crate::ui::icons::Lucide;
use crate::ui::{self, dialog, toast};

pub enum Content {
    Home,
    Page(Entity<PageView>),
    Database(Entity<DatabaseView>),
    Settings(Entity<SettingsView>),
    Trash(Entity<TrashView>),
}

/// The sidebar column; the title bar lines up with it.
pub const SIDEBAR_WIDTH: f32 = 248.;

pub struct WorkspaceView {
    pub workspace_id: String,
    pub workspace: Option<Workspace>,
    pub tree: Option<Tree>,
    pub workspaces: Vec<Workspace>,
    pub offline: bool,
    pub not_found: bool,
    pub view: WsView,
    pub content: Content,
    pub expanded: BTreeMap<String, bool>,
    pub sidebar_open: bool,
    pub switcher_open: bool,
    pub search: Option<Entity<SearchModal>>,
    pub templates: Option<Entity<TemplatePicker>>,
    templates_parent: Option<String>,
    loaded: bool,
    /// The `workspace:<id>` sync room: other members' page/database changes refresh the sidebar.
    /// Dropped with the view (a workspace switch builds a new one, joining the new room).
    room: Option<Transport>,
    _room_task: Option<Task<()>>,
    room_reload: Option<Task<()>>,
}

/// A page row being dragged in the tree.
#[derive(Clone)]
pub struct DraggedPage {
    pub id: String,
    pub title: String,
    pub icon: Option<String>,
}

impl Render for DraggedPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        h_flex()
            .gap_1p5()
            .px_2()
            .py_1()
            .rounded(px(6.))
            .bg(p.surface)
            .border_1()
            .border_color(p.line)
            .shadow_md()
            .text_size(px(14.))
            .text_color(p.ink)
            .child(self.icon.clone().unwrap_or("📄".into()))
            .child(if self.title.is_empty() { "Untitled".to_string() } else { self.title.clone() })
            .relative()
            .child(crate::ui::occluder())
    }
}

impl WorkspaceView {
    pub fn new(workspace_id: String, view: WsView, expanded: BTreeMap<String, bool>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = WorkspaceView {
            workspace_id,
            workspace: None,
            tree: None,
            workspaces: vec![],
            offline: false,
            not_found: false,
            view: WsView::Home,
            content: Content::Home,
            expanded,
            sidebar_open: true,
            switcher_open: false,
            search: None,
            templates: None,
            templates_parent: None,
            loaded: false,
            room: None,
            _room_task: None,
            room_reload: None,
        };
        this.join_room(cx);
        this.reload(cx);
        this.show(view, window, cx);
        this
    }

    // ---- data (+layout.ts load / invalidateAll) ---------------------------------------------

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let id = self.workspace_id.clone();
        let Some(cache) = ui::with_cache(cx) else { return };
        ui::spawn_api(
            cx,
            move |c| {
                let ws = cache.with_offline(&format!("ws:{id}"), || api::workspace(c, &id));
                let tree = cache.with_offline(&format!("ws:{id}:tree"), || api::tree(c, &id));
                let all = cache.with_offline("workspaces", || api::workspaces(c)).map(|(v, _)| v).unwrap_or_default();
                (ws, tree, all)
            },
            |this: &mut Self, (ws, tree, all), cx| {
                match (ws, tree) {
                    (Ok((ws, _)), Ok((tree, offline))) => {
                        this.workspace = Some(ws);
                        this.tree = Some(tree);
                        this.offline = offline;
                        this.workspaces = all;
                        this.expand_active(cx);
                    }
                    (Err(err), _) | (_, Err(err)) => {
                        if err.status == 404 || err.status == 403 {
                            this.not_found = true;
                        } else {
                            toast::error(cx, err.message);
                        }
                    }
                }
                this.loaded = true;
                cx.notify();
            },
        );
    }

    /// Live sidebar (+layout.svelte): join the workspace room; each `doc_changed` reloads the
    /// tree after 200 ms (coalescing bursts), like `invalidateAll` there. Coming back online after
    /// an offline start reloads too, so the offline copy is replaced.
    fn join_room(&mut self, cx: &mut Context<Self>) {
        let mut room = sync::connect(&workspace_doc_id(&self.workspace_id), cx);
        self._room_task = Some(sync::listen(&mut room, cx, |this: &mut Self, event, cx| match event {
            TransportEvent::Message(ServerMessage::DocChanged { .. }) => this.schedule_reload(cx),
            TransportEvent::Status(ConnectionStatus::Online) if this.offline => this.schedule_reload(cx),
            _ => {}
        }));
        self.room = Some(room);
    }

    fn schedule_reload(&mut self, cx: &mut Context<Self>) {
        self.room_reload = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(200)).await;
            let _ = this.update(cx, |this, cx| this.reload(cx));
        }));
    }

    /// The room connection's status (for tests and diagnostics).
    pub fn room_status(&self) -> Option<ConnectionStatus> {
        self.room.as_ref().map(Transport::status)
    }

    pub fn pages(&self) -> &[PageSummary] {
        self.tree.as_ref().map(|t| t.pages.as_slice()).unwrap_or(&[])
    }

    pub fn databases(&self) -> &[Database] {
        self.tree.as_ref().map(|t| t.databases.as_slice()).unwrap_or(&[])
    }

    pub fn role(&self) -> Option<Role> {
        self.tree.as_ref().map(|t| t.role).or(self.workspace.as_ref().map(|w| w.role))
    }

    pub fn editable(&self) -> bool {
        can_edit(self.role())
    }

    pub fn active_page_id(&self) -> Option<&str> {
        match &self.view {
            WsView::Page(id) => Some(id),
            _ => None,
        }
    }

    pub fn window_title(&self, cx: &App) -> String {
        let ws = self.workspace.as_ref().map(|w| w.name.clone()).unwrap_or_default();
        match &self.content {
            Content::Page(p) => format!("{} · Leyra", p.read(cx).display_title_or_untitled()),
            Content::Database(d) => format!("{} · Leyra", d.read(cx).title(cx)),
            Content::Settings(_) => format!("Settings · {ws}"),
            _ => format!("{ws} · Leyra"),
        }
    }

    // ---- navigation within the workspace ----------------------------------------------------

    pub fn show(&mut self, view: WsView, window: &mut Window, cx: &mut Context<Self>) {
        // The database already open, with a view or entry to show (a search result): keep it.
        if let (WsView::Database { id, view: view_id, entry }, Content::Database(db)) = (&view, &self.content) {
            if &db.read(cx).db_id == id {
                let (view_id, entry) = (view_id.clone(), entry.clone());
                let surface = db.read(cx).surface.clone();
                surface.update(cx, |s, cx| s.reveal(view_id, entry, cx));
                self.view = view;
                cx.notify();
                return;
            }
        }
        if view == self.view && !matches!(self.content, Content::Home) {
            return;
        }
        let me = cx.entity().downgrade();
        let ws_id = self.workspace_id.clone();
        self.content = match &view {
            WsView::Home => Content::Home,
            WsView::Page(id) => Content::Page(cx.new(|cx| PageView::new(me, ws_id, id.clone(), window, cx))),
            WsView::Database { id, view, entry } => {
                let options = SurfaceOptions { inline: false, initial_view_id: view.clone(), initial_entry_id: entry.clone() };
                Content::Database(cx.new(|cx| DatabaseView::new(me, ws_id, id.clone(), options, window, cx)))
            }
            WsView::Settings(tab) => Content::Settings(cx.new(|cx| SettingsView::new(me, ws_id, *tab, window, cx))),
            WsView::Trash => Content::Trash(cx.new(|cx| TrashView::new(me, ws_id, cx))),
        };
        self.view = view;
        self.switcher_open = false;
        self.expand_active(cx);
        cx.notify();
    }

    fn go(&self, view: WsView, cx: &mut App) {
        ui::navigate(cx, Route::Workspace { id: self.workspace_id.clone(), view });
    }

    /// Expand ancestors of the active page so it's visible in the tree.
    fn expand_active(&mut self, cx: &mut App) {
        let Some(active) = self.active_page_id().map(str::to_string) else { return };
        let by_id: HashMap<String, Option<String>> = self.pages().iter().map(|p| (p.id.clone(), p.parent_id.clone())).collect();
        let mut parent = by_id.get(active.as_str()).cloned().flatten();
        let mut changed = false;
        let mut guard = 0;
        while let Some(id) = parent {
            guard += 1;
            if guard > 32 {
                break;
            }
            if !self.expanded.get(&id).copied().unwrap_or(false) {
                self.expanded.insert(id.clone(), true);
                changed = true;
            }
            parent = by_id.get(id.as_str()).cloned().flatten();
        }
        if changed {
            self.persist_expanded(cx);
        }
    }

    /// `localStorage["leyra:tree:<id>"]` (saved by the root, after this update).
    fn persist_expanded(&self, cx: &mut App) {
        let (id, expanded) = (self.workspace_id.clone(), self.expanded.clone());
        ui::with_root(cx, move |app, _, _| app.save_tree_state(&id, expanded));
    }

    fn toggle(&mut self, id: &str, cx: &mut Context<Self>) {
        let open = !self.expanded.get(id).copied().unwrap_or(false);
        self.expanded.insert(id.to_string(), open);
        self.persist_expanded(cx);
        cx.notify();
    }

    // ---- actions -----------------------------------------------------------------------------

    pub fn create_page(&mut self, parent_id: Option<String>, template_id: Option<String>, cx: &mut Context<Self>) {
        if let Some(parent) = &parent_id {
            self.expanded.insert(parent.clone(), true);
            self.persist_expanded(cx);
        }
        let ws = self.workspace_id.clone();
        ui::spawn_api(cx, move |c| api::create_page(c, &api::NewPage { workspace_id: ws, parent_id, template_id, ..Default::default() }), |this: &mut Self, res, cx| match res {
            Ok(page) => {
                this.reload(cx);
                this.go(WsView::Page(page.id), cx);
            }
            Err(err) => toast::error(cx, err.message),
        });
    }

    pub fn open_templates(&mut self, parent_id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        let ws = self.workspace_id.clone();
        let editable = self.editable();
        self.templates_parent = parent_id;
        self.templates = Some(cx.new(|cx| TemplatePicker::new(me, ws, editable, window, cx)));
        cx.notify();
    }

    pub fn pick_template(&mut self, template: Template, cx: &mut Context<Self>) {
        let parent = self.templates_parent.take();
        self.templates = None;
        self.create_page(parent, Some(template.id), cx);
    }

    pub fn close_templates(&mut self, cx: &mut Context<Self>) {
        self.templates = None;
        self.templates_parent = None;
        cx.notify();
    }

    pub fn create_database(&mut self, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        let ws = self.workspace_id.clone();
        dialog::prompt(cx, "Database name", "Untitled database", move |name, _, cx| {
            let _ = me.update(cx, |_, cx| {
                ui::spawn_api(cx, move |c| api::create_database(c, &ws, &name), |this: &mut Self, res, cx| match res {
                    Ok(db) => {
                        this.reload(cx);
                        this.go(WsView::database(db.id), cx);
                    }
                    Err(err) => toast::error(cx, err.message),
                });
            });
        });
    }

    pub fn archive_page(&mut self, page_id: String, cx: &mut Context<Self>) {
        let id = page_id.clone();
        ui::spawn_api(cx, move |c| api::archive_page(c, &id), move |this: &mut Self, res, cx| match res {
            Ok(_) => {
                toast::info(cx, "Moved to trash");
                this.reload(cx);
                if this.active_page_id() == Some(page_id.as_str()) {
                    this.go(WsView::Home, cx);
                }
            }
            Err(err) => toast::error(cx, err.message),
        });
    }

    /// Drop handler: `page` becomes a child of `parent` (None = top level).
    pub fn move_page(&mut self, page: &DraggedPage, parent: Option<String>, cx: &mut Context<Self>) {
        if parent.as_deref() == Some(page.id.as_str()) {
            return;
        }
        let current = self.pages().iter().find(|p| p.id == page.id).and_then(|p| p.parent_id.clone());
        if current == parent {
            return;
        }
        // A page can't move into its own subtree (the server rejects cycles too).
        if let Some(target) = &parent {
            let by_id: HashMap<&str, &PageSummary> = self.pages().iter().map(|p| (p.id.as_str(), p)).collect();
            let mut cursor = Some(target.clone());
            while let Some(id) = cursor {
                if id == page.id {
                    toast::error(cx, "A page can't be moved inside itself");
                    return;
                }
                cursor = by_id.get(id.as_str()).and_then(|p| p.parent_id.clone());
            }
            self.expanded.insert(target.clone(), true);
            self.persist_expanded(cx);
        }
        let id = page.id.clone();
        ui::spawn_api(cx, move |c| api::update_page(c, &id, json!({ "parentId": parent })), |this: &mut Self, res, cx| match res {
            Ok(_) => this.reload(cx),
            Err(err) => toast::error(cx, err.message),
        });
    }

    pub fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.is_some() {
            return;
        }
        let me = cx.entity().downgrade();
        let pages = self.pages().to_vec();
        let ws = self.workspace_id.clone();
        self.search = Some(cx.new(|cx| SearchModal::new(me, ws, pages, window, cx)));
        cx.notify();
    }

    pub fn close_search(&mut self, cx: &mut Context<Self>) {
        self.search = None;
        cx.notify();
    }

    // ---- rendering ---------------------------------------------------------------------------

    fn nav_item(&self, id: &'static str, icon: Icon, label: impl Into<SharedString>, active: bool, cx: &App) -> Stateful<Div> {
        let p = *cx.look();
        h_flex()
            .id(id)
            .gap(px(8.))
            .w_full()
            .min_h(px(28.))
            .px_2()
            .rounded(px(5.))
            .cursor_pointer()
            .text_size(px(14.))
            .map(|d| if active { d.bg(p.selected).text_color(p.ink).font_weight(FontWeight::MEDIUM) } else { d.text_color(p.ink_soft).hover(|s| s.bg(p.hover)) })
            .child(icon.size_4().text_color(if active { p.accent } else { p.ink_faint }))
            .child(div().flex_1().truncate().child(label.into()))
    }

    fn section_head(&self, id: &'static str, label: &'static str, cx: &App) -> Stateful<Div> {
        let p = *cx.look();
        h_flex().id(id).justify_between().px_2().pt_3().pb_1().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(p.ink_faint).child(label)
    }

    fn render_tree(&self, nodes: &[TreeNode], depth: usize, rows: &mut Vec<AnyElement>, cx: &mut Context<Self>) {
        let p = *cx.look();
        let editable = self.editable();
        let active = self.active_page_id().map(str::to_string);
        for node in nodes {
            let page = &node.page;
            let id = page.id.clone();
            let open = self.expanded.get(&id).copied().unwrap_or(false);
            let has_children = !node.children.is_empty();
            let is_active = active.as_deref() == Some(id.as_str());
            let title = if page.title.is_empty() { "Untitled".to_string() } else { page.title.clone() };
            let dragged = DraggedPage { id: id.clone(), title: page.title.clone(), icon: page.icon.clone() };
            let row_id = SharedString::from(format!("tree-{id}"));
            let toggle = {
                let id = id.clone();
                div()
                    .id(SharedString::from(format!("toggle-{id}")))
                    .flex_none()
                    .size(px(20.))
                    .rounded(px(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(p.ink_faint)
                    .hover(|s| s.bg(p.selected))
                    .map(|d| {
                        if has_children {
                            d.child(Icon::new(if open { IconName::ChevronDown } else { IconName::ChevronRight }).size_3p5())
                        } else {
                            d.child(div().size(px(4.)).rounded_full().bg(p.ink_faint))
                        }
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle(&id, cx);
                    }))
            };
            let actions = editable.then(|| {
                let (archive_id, add_id) = (id.clone(), id.clone());
                h_flex()
                    .flex_none()
                    .gap_0p5()
                    .opacity(0.)
                    .group_hover(row_id.clone(), |s| s.opacity(1.))
                    .child(ui::icon_button(SharedString::from(format!("archive-{id}")), Lucide::Trash, "Move to trash", cx).on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.archive_page(archive_id.clone(), cx);
                    })))
                    .child(ui::icon_button(SharedString::from(format!("add-{id}")), IconName::Plus, "Add a page inside", cx).on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.create_page(Some(add_id.clone()), None, cx);
                    })))
            });
            let target = id.clone();
            let open_id = id.clone();
            rows.push(
                h_flex()
                    .id(row_id.clone())
                    .group(row_id.clone())
                    .gap(px(2.))
                    .w_full()
                    .min_h(px(28.))
                    .pl(px(6. + depth as f32 * 14.))
                    .pr_1()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .text_size(px(14.))
                    .map(|d| if is_active { d.bg(p.selected).text_color(p.ink).font_weight(FontWeight::MEDIUM) } else { d.text_color(p.ink_soft).hover(|s| s.bg(p.hover)) })
                    .child(toggle)
                    .child(div().flex_none().w(px(18.)).text_center().child(page.icon.clone().unwrap_or("📄".into())))
                    .child(div().flex_1().min_w_0().pl_1().truncate().child(title))
                    .children(actions)
                    .on_click(cx.listener(move |this, _, _, cx| this.go(WsView::Page(open_id.clone()), cx)))
                    .when(editable, |d| {
                        d.on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
                            .drag_over::<DraggedPage>(move |s, _, _, _| s.bg(p.accent_soft).border_1().border_color(p.accent))
                            .on_drop(cx.listener(move |this, dragged: &DraggedPage, _, cx| this.move_page(dragged, Some(target.clone()), cx)))
                    })
                    .into_any_element(),
            );
            if has_children && open {
                self.render_tree(&node.children, depth + 1, rows, cx);
            }
        }
    }

    fn switcher_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        let email = ui::session(cx).user.map(|u| u.email).unwrap_or_default();
        let current = self.workspace_id.clone();
        deferred(
            anchored().snap_to_window_with_margin(px(8.)).child(
                ui::popover(cx)
                    .mt(px(38.))
                    .ml_1()
                    .w(px(240.))
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        this.switcher_open = false;
                        cx.notify();
                    }))
                    .child(ui::menu_label(email, cx))
                    .children(self.workspaces.iter().enumerate().map(|(ix, ws)| {
                        let id = ws.id.clone();
                        ui::menu_item(("switch-ws", ix), ws.name.clone(), cx)
                            .when(ws.id == current, |d| d.child(div().flex_1()).child(Icon::new(IconName::Check).size_3p5().text_color(p.ink_faint)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.switcher_open = false;
                                ui::navigate(cx, Route::Workspace { id: id.clone(), view: WsView::Home });
                            }))
                    }))
                    .child(ui::menu_item("ws-create", "+ Create or join workspace", cx).on_click(|_, _, cx| ui::navigate(cx, Route::Home { choose: true })))
                    .child(ui::menu_item("sign-out", "Sign out", cx).on_click(|_, _, cx| ui::with_root(cx, |app, window, cx| app.sign_out(window, cx)))),
            ),
        )
        .with_priority(2)
    }

    fn appearance(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        let look = cx.global::<crate::style::Look>();
        let (dark, accent) = (look.dark, look.accent);
        h_flex()
            .gap_2()
            .px_2()
            .pt_2()
            .child(
                div()
                    .id("mode-toggle")
                    .size(px(24.))
                    .rounded(px(5.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_color(p.ink_faint)
                    .hover(|s| s.bg(p.hover).text_color(p.ink))
                    .child(Icon::new(if dark { IconName::Sun } else { IconName::Moon }).size_3p5())
                    .on_click(move |_, _, cx| ui::with_root(cx, move |app, _, cx| app.set_look(!dark, accent, cx))),
            )
            .children((0..ACCENTS.len()).map(|ix| {
                let color = Palette::new(dark, ix).accent;
                div()
                    .id(("accent", ix))
                    .size(px(16.))
                    .rounded_full()
                    .border_2()
                    .border_color(if ix == accent { p.ink_soft } else { transparent_black() })
                    .p(px(2.))
                    .cursor_pointer()
                    .child(div().size_full().rounded_full().bg(color))
                    .on_click(move |_, _, cx| ui::with_root(cx, move |app, _, cx| app.set_look(dark, ix, cx)))
            }))
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        let editable = self.editable();
        let name = self.workspace.as_ref().map(|w| w.name.clone()).unwrap_or_default();
        let mut rows = vec![];
        let tree = build_tree(self.pages());
        self.render_tree(&tree, 0, &mut rows, cx);
        let on_home = matches!(self.view, WsView::Home);
        let on_settings = matches!(self.view, WsView::Settings(_));
        let on_trash = matches!(self.view, WsView::Trash);
        let active_db = match &self.view {
            WsView::Database { id, .. } => Some(id.clone()),
            _ => None,
        };
        v_flex()
            .id("sidebar")
            .w(px(SIDEBAR_WIDTH))
            .h_full()
            .flex_none()
            .bg(p.sidebar)
            .border_r_1()
            .border_color(p.line)
            .px(px(6.))
            .pt(px(6.))
            .pb(px(10.))
            .gap(px(6.))
            .overflow_y_scroll()
            .child(
                div()
                    .relative()
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                h_flex()
                                    .id("ws-button")
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(8.))
                                    .px_2()
                                    .py(px(6.))
                                    .rounded(px(5.))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(p.hover))
                                    .child(ui::badge(&name, 22., cx))
                                    .child(div().flex_1().min_w_0().truncate().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child(name.clone()))
                                    .child(Icon::new(IconName::ChevronsUpDown).size_3p5().text_color(p.ink_faint))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.switcher_open = !this.switcher_open;
                                        cx.notify();
                                    })),
                            )
                            .child(ui::icon_button("collapse", IconName::PanelLeftClose, "Collapse sidebar", cx).on_click(cx.listener(|this, _, _, cx| {
                                this.sidebar_open = false;
                                cx.notify();
                            }))),
                    )
                    .when(self.switcher_open, |d| d.child(self.switcher_menu(cx))),
            )
            .child(
                v_flex()
                    .gap(px(1.))
                    .child(
                        self.nav_item("nav-search", Icon::new(IconName::Search), "Search", false, cx)
                            .child(div().text_size(px(11.)).text_color(p.ink_faint).child(shortcut_label()))
                            .on_click(cx.listener(|this, _, window, cx| this.open_search(window, cx))),
                    )
                    .child(self.nav_item("nav-home", Icon::new(Lucide::House), "Home", on_home, cx).on_click(cx.listener(|this, _, _, cx| this.go(WsView::Home, cx))))
                    .child(self.nav_item("nav-settings", Icon::new(IconName::Settings), "Settings & members", on_settings, cx).on_click(cx.listener(|this, _, _, cx| this.go(WsView::Settings(None), cx)))),
            )
            .when(self.offline, |d| d.child(div().text_size(px(12.)).bg(p.warn_bg).text_color(p.warn_ink).rounded(px(4.)).px_2().py_1().child("Offline — showing cached workspace")))
            .child(
                v_flex()
                    .child(
                        self.section_head("pages-head", "Pages", cx)
                            .when(editable, |d| {
                                d.child(
                                    h_flex()
                                        .child(ui::icon_button("new-from-template", Lucide::LayoutTemplate, "New page from template", cx).on_click(cx.listener(|this, _, window, cx| this.open_templates(None, window, cx))))
                                        .child(ui::icon_button("new-page", IconName::Plus, "New page", cx).on_click(cx.listener(|this, _, _, cx| this.create_page(None, None, cx)))),
                                )
                                .drag_over::<DraggedPage>(move |s, _, _, _| s.bg(p.accent_soft).rounded(px(5.)))
                                .on_drop(cx.listener(|this, dragged: &DraggedPage, _, cx| this.move_page(dragged, None, cx)))
                            }),
                    )
                    .children(rows)
                    .when(self.loaded && self.pages().is_empty(), |d| d.child(div().px(px(10.)).py_0p5().text_size(px(13.)).text_color(p.ink_faint).child("No pages yet"))),
            )
            .child(
                v_flex()
                    .child(self.section_head("db-head", "Databases", cx).when(editable, |d| d.child(ui::icon_button("new-db", IconName::Plus, "New database", cx).on_click(cx.listener(|this, _, _, cx| this.create_database(cx))))))
                    .children(self.databases().iter().map(|db| {
                        let id = db.id.clone();
                        let label = format!("{} {}", db.icon.clone().unwrap_or("▦".into()), db.name);
                        let active = active_db.as_deref() == Some(db.id.as_str());
                        let p = *cx.look();
                        h_flex()
                            .id(SharedString::from(format!("db-{}", db.id)))
                            .w_full()
                            .min_h(px(28.))
                            .px_2()
                            .rounded(px(5.))
                            .cursor_pointer()
                            .text_size(px(14.))
                            .map(|d| if active { d.bg(p.selected).text_color(p.ink) } else { d.text_color(p.ink_soft).hover(|s| s.bg(p.hover)) })
                            .child(div().truncate().child(label))
                            .on_click(cx.listener(move |this, _, _, cx| this.go(WsView::database(id.clone()), cx)))
                    })),
            )
            .child(div().flex_1())
            .child(self.nav_item("nav-trash", Icon::new(Lucide::Trash), "Trash", on_trash, cx).on_click(cx.listener(|this, _, _, cx| this.go(WsView::Trash, cx))))
            .child(self.appearance(cx))
    }

    /// Port of routes/(app)/w/[workspaceId]/+page.svelte.
    fn home(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        let mut recent = self.pages().to_vec();
        recent.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        recent.truncate(8);
        let hour = chrono::Timelike::hour(&chrono::Local::now());
        let greeting = if hour < 12 { "Good morning" } else if hour < 18 { "Good afternoon" } else { "Good evening" };
        let name = ui::session(cx).user.and_then(|u| u.name).filter(|n| !n.is_empty());
        let h2 = |t: &'static str| div().pt_6().pb(px(10.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(p.ink_soft).child(t);
        let card = |id: SharedString, icon: String, title: String, when: Option<String>| {
            v_flex()
                .id(id)
                .w(px(170.))
                .min_h(px(110.))
                .gap(px(6.))
                .p(px(14.))
                .rounded(px(10.))
                .bg(p.sidebar)
                .border_1()
                .border_color(p.line)
                .cursor_pointer()
                .hover(|s| s.bg(p.selected))
                .child(div().text_size(px(24.)).child(icon))
                .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child(title))
                .when_some(when, |d, w| d.child(div().flex_1()).child(div().text_size(px(12.)).text_color(p.ink_faint).child(w)))
        };
        div().id("ws-home").size_full().overflow_y_scroll().child(
            v_flex()
                .max_w(px(900.))
                .mx_auto()
                .px(px(48.))
                .py(px(72.))
                .child(ui::heading(match name { Some(n) => format!("{greeting}, {n}"), None => greeting.to_string() }, 30., cx).pb(px(32.)))
                .child(h2("Recently edited"))
                .child(h_flex().flex_wrap().gap_3().map(|d| {
                    if recent.is_empty() {
                        d.child(ui::faint("No pages yet — create one from the sidebar.", cx))
                    } else {
                        d.children(recent.iter().map(|pg| {
                            let id = pg.id.clone();
                            card(format!("recent-{}", pg.id).into(), pg.icon.clone().unwrap_or("📄".into()), if pg.title.is_empty() { "Untitled".into() } else { pg.title.clone() }, Some(ui::local_date(&pg.updated_at)))
                                .on_click(cx.listener(move |this, _, _, cx| this.go(WsView::Page(id.clone()), cx)))
                        }))
                    }
                }))
                .when(!self.databases().is_empty(), |d| {
                    d.child(h2("Databases")).child(h_flex().flex_wrap().gap_3().children(self.databases().iter().map(|db| {
                        let id = db.id.clone();
                        card(format!("home-db-{}", db.id).into(), db.icon.clone().unwrap_or("▦".into()), db.name.clone(), None).on_click(cx.listener(move |this, _, _, cx| this.go(WsView::database(id.clone()), cx)))
                    })))
                }),
        )
    }
}

impl Render for WorkspaceView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        if self.not_found {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_3()
                .child(ui::heading("404", 30., cx))
                .child(ui::muted("Workspace not found", cx))
                .child(ui::button("back-home", "Back to your workspaces").on_click(|_, _, cx| ui::navigate(cx, Route::Home { choose: true })))
                .into_any_element();
        }
        let content: AnyElement = match &self.content {
            Content::Home => self.home(cx).into_any_element(),
            Content::Page(v) => v.clone().into_any_element(),
            Content::Database(v) => v.clone().into_any_element(),
            Content::Settings(v) => v.clone().into_any_element(),
            Content::Trash(v) => v.clone().into_any_element(),
        };
        h_flex()
            .size_full()
            .relative()
            .when(self.sidebar_open, |d| d.child(self.sidebar(cx)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .relative()
                    .child(content)
                    .when(!self.sidebar_open, |d| {
                        d.child(div().absolute().top(px(10.)).left(px(10.)).child(ui::icon_button("expand", IconName::PanelLeftOpen, "Show sidebar", cx).bg(p.paper).on_click(cx.listener(|this, _, _, cx| {
                            this.sidebar_open = true;
                            cx.notify();
                        }))))
                    }),
            )
            .when_some(self.search.clone(), |d, s| d.child(s))
            .when_some(self.templates.clone(), |d, t| d.child(t))
            .into_any_element()
    }
}

/// `shortcutLabel(keymap.search)`.
pub fn shortcut_label() -> &'static str {
    if cfg!(target_os = "macos") { "⌘K" } else { "Ctrl+K" }
}

// ---- lib/components/workspace.ts ---------------------------------------------------------------

pub struct TreeNode {
    pub page: PageSummary,
    pub children: Vec<TreeNode>,
}

/// Port of `buildTree`: parents first, siblings by numeric position then creation time; pages
/// whose parent is missing go to the top level; at most 32 levels.
pub fn build_tree(pages: &[PageSummary]) -> Vec<TreeNode> {
    let ids: std::collections::HashSet<&str> = pages.iter().map(|p| p.id.as_str()).collect();
    let mut by_parent: HashMap<Option<&str>, Vec<&PageSummary>> = HashMap::new();
    for page in pages {
        let key = page.parent_id.as_deref().filter(|p| ids.contains(p));
        by_parent.entry(key).or_default().push(page);
    }
    fn num(s: &str) -> f64 {
        s.trim().parse::<f64>().unwrap_or(f64::NAN)
    }
    fn build(parent: Option<&str>, depth: usize, by_parent: &HashMap<Option<&str>, Vec<&PageSummary>>) -> Vec<TreeNode> {
        if depth > 32 {
            return vec![];
        }
        let mut list = by_parent.get(&parent).cloned().unwrap_or_default();
        list.sort_by(|a, b| {
            let d = num(&a.position) - num(&b.position);
            // `Number(a) - Number(b) || a.createdAt.localeCompare(b.createdAt)`: NaN and 0 fall through.
            if d.is_nan() || d == 0. { a.created_at.cmp(&b.created_at) } else if d < 0. { std::cmp::Ordering::Less } else { std::cmp::Ordering::Greater }
        });
        list.into_iter().map(|p| TreeNode { page: p.clone(), children: build(Some(p.id.as_str()), depth + 1, by_parent) }).collect()
    }
    build(None, 0, &by_parent)
}

/// Port of `ancestors`: breadcrumb trail from the root to `page_id` (inclusive).
pub fn ancestors(pages: &[PageSummary], page_id: &str) -> Vec<PageSummary> {
    let by_id: HashMap<&str, &PageSummary> = pages.iter().map(|p| (p.id.as_str(), p)).collect();
    let mut trail = vec![];
    let mut current = by_id.get(page_id).copied();
    while let Some(page) = current {
        if trail.len() >= 32 {
            break;
        }
        trail.insert(0, page.clone());
        current = page.parent_id.as_deref().and_then(|id| by_id.get(id).copied());
    }
    trail
}

#[cfg(test)]
mod tests {
    use super::{PageSummary, ancestors, build_tree};
    use serde_json::json;

    fn page(id: &str, parent: Option<&str>, position: &str, created: &str) -> PageSummary {
        serde_json::from_value(json!({ "id": id, "workspaceId": "w", "parentId": parent, "title": id, "position": position, "createdAt": created, "updatedAt": created })).unwrap()
    }

    #[test]
    fn builds_nested_sorted_tree() {
        let pages = vec![page("b", None, "2", "1"), page("a", None, "1", "2"), page("a1", Some("a"), "1", "3"), page("orphan", Some("gone"), "0", "4")];
        let tree = build_tree(&pages);
        let top: Vec<&str> = tree.iter().map(|n| n.page.id.as_str()).collect();
        assert_eq!(top, ["orphan", "a", "b"]);
        assert_eq!(tree[1].children[0].page.id, "a1");
    }

    #[test]
    fn ancestors_from_root() {
        let pages = vec![page("a", None, "1", "1"), page("b", Some("a"), "1", "1"), page("c", Some("b"), "1", "1")];
        let trail: Vec<String> = ancestors(&pages, "c").into_iter().map(|p| p.id).collect();
        assert_eq!(trail, ["a", "b", "c"]);
    }

    #[test]
    fn numeric_positions_from_json_numbers() {
        let p: PageSummary = serde_json::from_value(json!({ "id": "x", "workspaceId": "w", "position": 1.5 })).unwrap();
        assert_eq!(p.position, "1.5");
    }
}
