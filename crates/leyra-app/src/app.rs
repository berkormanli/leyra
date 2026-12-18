//! The app root: which screen is up (the SvelteKit routes), the session (stores/session.ts), and
//! the overlays every screen shares (toasts, confirm/prompt dialogs).
//!
//! Routes, as in apps/frontend/src/routes:
//!   /login, /login/magic      → `Route::Login` (`screens::login`)
//!   /                         → `Route::Home` (`screens::home`, workspace chooser and creation)
//!   /w/:id/...                → `Route::Workspace` (`screens::workspace` shell + its views)
//! plus the connect screen (`screens::connect`), the desktop's choice of server.

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::api::{self, Client, Refresh, TokenResponse, User};
use crate::connection::{self, Mode, Paths};
use crate::screens::connect::ConnectView;
use crate::screens::home::HomeView;
use crate::screens::login::LoginView;
use crate::screens::settings::Tab as SettingsTab;
use crate::screens::workspace::WorkspaceView;
use crate::store::{Cache, Prefs};
use crate::style::{self, LookExt as _};
use crate::ui::dialog::{self, Dialog};
use crate::ui::toast::{self, Toast};
use crate::ui::{self, Api};

#[derive(Clone, Debug, PartialEq)]
pub enum WsView {
    Home,
    Page(String),
    /// `/db/:id?viewId=…&entry=…`: the view to show and an entry to open in the drawer.
    Database { id: String, view: Option<String>, entry: Option<String> },
    Settings(Option<SettingsTab>),
    Trash,
}

impl WsView {
    /// `/db/:id` without query parameters.
    pub fn database(id: impl Into<String>) -> Self {
        WsView::Database { id: id.into(), view: None, entry: None }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Route {
    Login,
    /// `/` (`choose`: `/?choose=1`, don't jump to the last workspace)
    Home { choose: bool },
    Workspace { id: String, view: WsView },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Status {
    Unknown,
    Authenticated,
    Anonymous,
}

/// Port of `SessionState`.
#[derive(Clone, Debug)]
pub struct Session {
    pub user: Option<User>,
    pub status: Status,
    /// True when the server was unreachable and we're running from the cached session.
    pub offline: bool,
}

pub enum Screen {
    Starting(SharedString),
    Connect(Entity<ConnectView>),
    Login(Entity<LoginView>),
    Home(Entity<HomeView>),
    Workspace(Entity<WorkspaceView>),
}

pub struct LeyraApp {
    pub window: Option<AnyWindowHandle>,
    pub paths: Paths,
    pub mode: Option<Mode>,
    pub session: Session,
    pub prefs: Prefs,
    pub cache: Option<Arc<Cache>>,
    pub screen: Screen,
    pub dialog: Option<Dialog>,
    toasts: Vec<Toast>,
    next_toast: u64,
    refresh_task: Option<Task<()>>,
    /// Offline with a cached session: retries `restore_session` with backoff (the browser waits
    /// for its `online` event).
    online_retry: Option<Task<()>>,
    online_attempts: u32,
    /// `/login?next=…`: where the session ended (and whose it was), to go back after sign-in.
    pub next_route: Option<(Option<String>, Route)>,
    window_title: String,
}

const REFRESH_MARGIN_S: i64 = 60;
/// Offline retries: 2 s, 4 s, 8 s … up to 30 s between attempts.
const ONLINE_RETRY_BASE_MS: u64 = 2_000;
const ONLINE_RETRY_MAX_MS: u64 = 30_000;

impl LeyraApp {
    pub fn new(paths: Paths, prefs: Prefs, mode: Option<Mode>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.set_global(ui::Shell(cx.entity().downgrade()));
        let mut this = LeyraApp {
            window: Some(window.window_handle()),
            paths,
            mode: None,
            session: Session { user: None, status: Status::Unknown, offline: false },
            prefs,
            cache: None,
            screen: Screen::Starting("Starting…".into()),
            dialog: None,
            toasts: vec![],
            next_toast: 1,
            refresh_task: None,
            online_retry: None,
            online_attempts: 0,
            next_route: None,
            window_title: String::new(),
        };
        match mode {
            Some(mode) => this.connect(mode, window, cx),
            None => this.screen = Screen::Connect(cx.new(|cx| ConnectView::new(window, cx))),
        }
        this
    }

    // ---- connection --------------------------------------------------------------------------

    /// Starts (local) or targets (remote) the server, then restores the session.
    pub fn connect(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        self.screen = Screen::Starting(match &mode { Mode::Local => "Starting the local server…".into(), Mode::Remote { url } => format!("Connecting to {url}…").into() });
        cx.notify();
        let dir = self.paths.local_server_dir();
        let m = mode.clone();
        let task = cx.background_spawn(async move {
            match m {
                Mode::Local => connection::start_local(dir),
                Mode::Remote { url } => Ok(url),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let base = task.await;
            let _ = this.update_in(cx, |app, window, cx| match base {
                Ok(base) => {
                    let client = Arc::new(Client::new(&base, Some(app.paths.session_file(&mode))));
                    cx.set_global(Api(client));
                    let cache = Arc::new(Cache::new(app.paths.cache_file(&mode)));
                    cx.set_global(ui::CacheHandle(cache.clone()));
                    app.cache = Some(cache);
                    connection::save_mode(&app.paths, Some(&mode));
                    app.mode = Some(mode);
                    app.restore_session(false, window, cx);
                }
                Err(err) => {
                    toast::error(cx, format!("Could not start the local server: {err}"));
                    app.screen = Screen::Connect(cx.new(|cx| ConnectView::new(window, cx)));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Forget the server choice (the "Change" link): back to the connect screen.
    pub fn change_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        connection::save_mode(&self.paths, None);
        self.mode = None;
        self.refresh_task = None;
        self.online_retry = None;
        self.next_route = None;
        self.session = Session { user: None, status: Status::Unknown, offline: false };
        self.screen = Screen::Connect(cx.new(|cx| ConnectView::new(window, cx)));
        cx.notify();
    }

    pub fn server_label(&self) -> String {
        self.mode.as_ref().map(Mode::label).unwrap_or_default()
    }

    pub fn server_key(&self) -> String {
        self.mode.as_ref().map(Mode::key).unwrap_or_default()
    }

    // ---- session (stores/session.ts) ---------------------------------------------------------

    /// Port of `applyTokens`.
    pub fn apply_tokens(&mut self, tokens: &TokenResponse, cx: &mut Context<Self>) {
        ui::client(cx).apply_tokens(tokens);
        let was_offline = self.session.offline;
        self.session = Session { user: Some(tokens.user.clone()), status: Status::Authenticated, offline: false };
        self.online_retry = None;
        self.online_attempts = 0;
        if was_offline {
            // Back online: sync rooms waiting out their backoff reconnect now (`online` event).
            crate::sync::reconnect_all();
        }
        self.schedule_refresh(tokens.expires_in, cx);
        cx.notify();
    }

    /// Offline-first: keep working from the cached session and retry the refresh with backoff
    /// until the server answers (the web retries on the browser's `online` event).
    fn schedule_online_retry(&mut self, cx: &mut Context<Self>) {
        let wait = Duration::from_millis((ONLINE_RETRY_BASE_MS << self.online_attempts.min(4)).min(ONLINE_RETRY_MAX_MS));
        self.online_attempts += 1;
        let window = self.window;
        self.online_retry = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            if let Some(window) = window {
                let _ = window.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |app, cx| {
                        if app.session.offline {
                            app.restore_session(true, window, cx);
                        }
                    });
                });
            }
        }));
    }

    fn schedule_refresh(&mut self, expires_in: i64, cx: &mut Context<Self>) {
        if expires_in <= 0 {
            return;
        }
        let wait = Duration::from_secs((expires_in - REFRESH_MARGIN_S).max(5) as u64);
        let window = self.window;
        self.refresh_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            if let Some(window) = window {
                let _ = window.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |app, cx| app.restore_session(true, window, cx));
                });
            }
        }));
    }

    /// Port of `restoreSession`: refresh with the stored token; offline with a cached user keeps
    /// working; otherwise anonymous. Routes to the right screen when it is the first restore.
    pub fn restore_session(&mut self, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        let api = ui::client(cx);
        if !force && self.session.status == Status::Authenticated && api.has_access_token() {
            return;
        }
        let first = self.session.status == Status::Unknown;
        ui::spawn_api_in(window, cx, |c| c.refresh(), move |app: &mut Self, refreshed, window, cx| {
            match refreshed {
                Refresh::Ok(tokens) => app.apply_tokens(&tokens, cx),
                Refresh::Offline if api.cached_user().is_some() => {
                    app.session = Session { user: api.cached_user(), status: Status::Authenticated, offline: true };
                    app.schedule_online_retry(cx);
                }
                _ => {
                    api.clear_tokens();
                    app.online_retry = None;
                    if !first {
                        app.remember_route(cx);
                    }
                    app.session = Session { user: None, status: Status::Anonymous, offline: false };
                }
            }
            if first || app.session.status == Status::Anonymous {
                let route = if app.session.status == Status::Authenticated { Route::Home { choose: false } } else { Route::Login };
                app.navigate(route, window, cx);
            }
            cx.notify();
        });
    }

    /// Signed in from the login screen (or a magic link): back where the session ended
    /// (`goto(next())`), else home. Another account starts at home.
    pub fn signed_in(&mut self, tokens: TokenResponse, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_tokens(&tokens, cx);
        let route = match self.next_route.take() {
            Some((user, route)) if user.is_none() || user.as_deref() == Some(tokens.user.id.as_str()) => route,
            _ => Route::Home { choose: false },
        };
        self.navigate(route, window, cx);
    }

    /// The route on screen, as `location.pathname + search` would give it for `?next=`.
    pub fn current_route(&self, cx: &App) -> Option<Route> {
        match &self.screen {
            Screen::Workspace(ws) => {
                let ws = ws.read(cx);
                let view = match (&ws.view, &ws.content) {
                    // The view tab the surface is on now (`onViewChange` keeps `?viewId=` current).
                    (WsView::Database { id, entry, .. }, crate::screens::workspace::Content::Database(db)) => {
                        WsView::Database { id: id.clone(), view: db.read(cx).surface.read(cx).active_view_id.clone(), entry: entry.clone() }
                    }
                    (view, _) => view.clone(),
                };
                Some(Route::Workspace { id: ws.workspace_id.clone(), view })
            }
            Screen::Home(_) => Some(Route::Home { choose: false }),
            _ => None,
        }
    }

    /// Keeps the current route (and whose session it was) for after sign-in.
    fn remember_route(&mut self, cx: &App) {
        if let Some(route) = self.current_route(cx) {
            let user = self.session.user.as_ref().map(|u| u.id.clone());
            self.next_route = Some((user, route));
        }
    }

    /// Port of `logout`, then `goto("/login")`.
    pub fn sign_out(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let refresh_token = ui::client(cx).refresh_token();
        ui::spawn_api_in(window, cx, move |c| api::logout(c, refresh_token), |app: &mut Self, _, window, cx| {
            ui::client(cx).clear_tokens();
            // Unlike the browser, a desktop may be shared: drop this server's offline copy.
            if let Some(cache) = ui::with_cache(cx) {
                cache.clear();
            }
            app.refresh_task = None;
            app.online_retry = None;
            app.next_route = None;
            app.session = Session { user: None, status: Status::Anonymous, offline: false };
            app.navigate(Route::Login, window, cx);
        });
    }

    /// The API said 401 and the refresh failed: back to sign-in (`/login?next=<this route>`).
    pub fn session_expired(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.screen, Screen::Login(_) | Screen::Connect(_)) {
            return;
        }
        self.remember_route(cx);
        self.refresh_task = None;
        self.online_retry = None;
        self.session = Session { user: None, status: Status::Anonymous, offline: false };
        self.navigate(Route::Login, window, cx);
    }

    pub fn set_user(&mut self, user: User, cx: &mut Context<Self>) {
        ui::client(cx).set_user(&user);
        self.session.user = Some(user);
        cx.notify();
    }

    // ---- navigation --------------------------------------------------------------------------

    pub fn navigate(&mut self, route: Route, window: &mut Window, cx: &mut Context<Self>) {
        // Auth guard of the (app) layout: workspace routes need a session.
        let route = match route {
            Route::Workspace { .. } | Route::Home { .. } if self.session.status != Status::Authenticated => {
                if matches!(route, Route::Workspace { .. }) {
                    self.next_route = Some((None, route));
                }
                Route::Login
            }
            r => r,
        };
        match route {
            Route::Login => self.screen = Screen::Login(cx.new(|cx| LoginView::new(window, cx))),
            Route::Home { choose } => {
                let last = self.prefs.last_workspace.get(&self.server_key()).cloned();
                self.screen = Screen::Home(cx.new(|cx| HomeView::new(choose, last, window, cx)));
            }
            Route::Workspace { id, view } => {
                self.prefs.last_workspace.insert(self.server_key(), id.clone());
                self.prefs.save();
                if let Screen::Workspace(ws) = &self.screen {
                    if ws.read(cx).workspace_id == id {
                        ws.update(cx, |ws, cx| ws.show(view, window, cx));
                        cx.notify();
                        return;
                    }
                }
                let expanded = self.prefs.tree.get(&id).cloned().unwrap_or_default();
                self.screen = Screen::Workspace(cx.new(|cx| WorkspaceView::new(id, view, expanded, window, cx)));
            }
        }
        cx.notify();
    }

    pub fn save_tree_state(&mut self, workspace_id: &str, expanded: std::collections::BTreeMap<String, bool>) {
        self.prefs.tree.insert(workspace_id.to_string(), expanded);
        self.prefs.save();
    }

    pub fn forget_last_workspace(&mut self) {
        self.prefs.last_workspace.remove(&self.server_key());
        self.prefs.save();
    }

    pub fn set_look(&mut self, dark: bool, accent: usize, cx: &mut Context<Self>) {
        style::apply(dark, accent, cx);
        self.prefs.dark = dark;
        self.prefs.accent = accent;
        self.prefs.save();
        cx.notify();
    }

    // ---- overlays ----------------------------------------------------------------------------

    pub fn push_toast(&mut self, kind: toast::Kind, message: SharedString, cx: &mut Context<Self>) {
        let id = self.next_toast;
        self.next_toast += 1;
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
        self.toasts.push(Toast { id, kind, message });
        let ttl = if kind == toast::Kind::Error { 6000 } else { 4000 };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(ttl)).await;
            let _ = this.update(cx, |app, cx| app.dismiss_toast(id, cx));
        })
        .detach();
        cx.notify();
    }

    pub fn dismiss_toast(&mut self, id: u64, cx: &mut Context<Self>) {
        self.toasts.retain(|t| t.id != id);
        cx.notify();
    }

    pub fn close_dialog(&mut self, ok: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut d) = self.dialog.take() else { return };
        cx.notify();
        if ok {
            let text = d.input.as_ref().map(|i| ui::value(i, cx)).unwrap_or_default();
            if let Some(f) = d.on_ok.take() {
                f(text, window, cx);
            }
        } else if let Some(f) = d.on_cancel.take() {
            f(window, cx);
        }
    }

    /// Publishes the session for views (`ui::session`).
    fn sync_session_info(&self, cx: &mut Context<Self>) {
        let info = ui::SessionInfo { user: self.session.user.clone(), offline: self.session.offline, server_label: self.server_label() };
        let current = cx.try_global::<ui::SessionInfo>();
        if current.map(|c| c.user != info.user || c.offline != info.offline || c.server_label != info.server_label).unwrap_or(true) {
            cx.set_global(info);
        }
    }

    fn title(&self, cx: &App) -> String {
        match &self.screen {
            Screen::Login(_) => "Sign in · Leyra".into(),
            Screen::Workspace(ws) => ws.read(cx).window_title(cx),
            _ => "Leyra".into(),
        }
    }

    /// The window's own title bar: lined up with the sidebar on the workspace screen, with the
    /// search button there (it does what Mod+K does).
    fn title_bar(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.look();
        let (sidebar, tools) = match &self.screen {
            Screen::Workspace(ws) => {
                let ws = ws.downgrade();
                let search = h_flex()
                    .id("bar-search")
                    .w(px(220.))
                    .h(px(24.))
                    .px_2()
                    .gap_2()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(p.line)
                    .bg(p.sidebar)
                    .text_size(px(12.5))
                    .text_color(p.ink_faint)
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .child(gpui_kit::component::Icon::new(gpui_kit::component::IconName::Search).size(px(13.)))
                    .child(div().flex_1().child("Search"))
                    .child(div().text_size(px(11.)).child(crate::screens::workspace::shortcut_label()))
                    .on_click(move |_, window, cx| {
                        let _ = ws.update(cx, |ws, cx| ws.open_search(window, cx));
                    });
                (Some(crate::screens::workspace::SIDEBAR_WIDTH), Some(ui::chrome::interactive(search).into_any_element()))
            }
            _ => (None, None),
        };
        let title = self.title(cx);
        ui::chrome::title_bar(sidebar, title.into(), tools, window, cx)
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        // keymap.search = "Mod+k" (not when the editor used it to link a selection)
        if k.modifiers.secondary(cx) && !k.modifiers.shift && !k.modifiers.alt && k.key == "k" && !crate::editor::take_mod_k() {
            if let Screen::Workspace(ws) = &self.screen {
                ws.update(cx, |ws, cx| ws.open_search(window, cx));
                cx.stop_propagation();
            }
        }
    }
}

impl Render for LeyraApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_session_info(cx);
        let p = *cx.look();
        let title = self.title(cx);
        if title != self.window_title {
            window.set_window_title(&title);
            self.window_title = title;
        }
        let body: AnyElement = match &self.screen {
            Screen::Starting(msg) => div().size_full().flex().items_center().justify_center().text_color(p.ink_soft).child(msg.clone()).into_any_element(),
            Screen::Connect(v) => v.clone().into_any_element(),
            Screen::Login(v) => v.clone().into_any_element(),
            Screen::Home(v) => v.clone().into_any_element(),
            Screen::Workspace(v) => v.clone().into_any_element(),
        };
        let bar = self.title_bar(window, cx);
        let dialog = self.dialog.as_ref().map(|d| dialog::render(d, cx));
        let toasts = toast::render(&self.toasts, |id, cx| ui::with_root(cx, move |app, _, cx| app.dismiss_toast(id, cx)), cx);
        v_flex()
            .id("leyra")
            .size_full()
            .relative()
            .bg(p.paper)
            .text_color(p.ink)
            .font_family(p.ui_font)
            .text_size(px(15.))
            .capture_key_down(cx.listener(Self::on_key))
            // Our own title bar (the OS caption is hidden), continuous with the sidebar and page.
            .child(bar)
            .child(div().flex_1().min_h_0().child(body))
            .when_some(dialog, |d, dialog| d.child(dialog))
            .child(toasts)
    }
}
