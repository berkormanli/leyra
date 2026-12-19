//! Shared building blocks: the API runner, Leyra-styled controls (drawn with our palette on plain
//! divs, except text inputs which are the kit's `Input` themed by `style::apply`), and the global
//! handles views use to reach the app root (navigation, toasts, dialogs).

pub mod chrome;
pub mod dialog;
pub mod icons;
pub mod toast;

use std::sync::Arc;

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::api::Client;
use crate::app::{LeyraApp, Route};
use crate::style::LookExt as _;

/// The API client for the current server, readable from any view.
pub struct Api(pub Arc<Client>);
impl Global for Api {}

/// A handle to the app root, so views can navigate, toast and open dialogs.
pub struct Shell(pub WeakEntity<LeyraApp>);
impl Global for Shell {}

/// What views read about the session: the signed-in user and the server. Kept up to date by the
/// root (`LeyraApp::sync_session_info`).
#[derive(Default, Clone)]
pub struct SessionInfo {
    pub user: Option<crate::api::User>,
    pub offline: bool,
    pub server_label: String,
}
impl Global for SessionInfo {}

pub fn session(cx: &App) -> SessionInfo {
    cx.try_global::<SessionInfo>().cloned().unwrap_or_default()
}

/// The offline cache of the current server.
pub struct CacheHandle(pub Arc<crate::store::Cache>);
impl Global for CacheHandle {}

pub fn with_cache(cx: &App) -> Option<Arc<crate::store::Cache>> {
    cx.try_global::<CacheHandle>().map(|c| c.0.clone())
}

pub fn client(cx: &App) -> Arc<Client> {
    cx.global::<Api>().0.clone()
}

/// Runs `f` on the root after the current update (views call this from their own listeners, so
/// the root is never updated re-entrantly).
pub fn with_root(cx: &mut App, f: impl FnOnce(&mut LeyraApp, &mut Window, &mut Context<LeyraApp>) + 'static) {
    let root = cx.global::<Shell>().0.clone();
    cx.defer(move |cx| {
        let Some(root) = root.upgrade() else { return };
        let Some(window) = root.read(cx).window else { return };
        let _ = window.update(cx, |_, window, cx| root.update(cx, |app, cx| f(app, window, cx)));
    });
}

pub fn navigate(cx: &mut App, route: Route) {
    with_root(cx, move |app, window, cx| app.navigate(route, window, cx));
}

/// Port of the client's `onUnauthorized`: back to the sign-in screen.
fn check_unauthorized(api: &Client, cx: &mut App) {
    if api.take_unauthorized() {
        with_root(cx, |app, window, cx| app.session_expired(window, cx));
    }
}

/// Runs a blocking API call on the background executor, then `done` on the view.
pub fn spawn_api<V: 'static, T: Send + 'static>(
    cx: &mut Context<V>,
    f: impl FnOnce(&Client) -> T + Send + 'static,
    done: impl FnOnce(&mut V, T, &mut Context<V>) + 'static,
) {
    let api = client(cx);
    cx.spawn(async move |this, cx| {
        let bg = api.clone();
        let result = cx.background_spawn(async move { f(&bg) }).await;
        let _ = this.update(cx, |view, cx| {
            check_unauthorized(&api, cx);
            done(view, result, cx);
        });
    })
    .detach();
}

/// Same as [`spawn_api`], with the window (to focus inputs, open dialogs, set text).
pub fn spawn_api_in<V: 'static, T: Send + 'static>(
    window: &mut Window,
    cx: &mut Context<V>,
    f: impl FnOnce(&Client) -> T + Send + 'static,
    done: impl FnOnce(&mut V, T, &mut Window, &mut Context<V>) + 'static,
) {
    let api = client(cx);
    cx.spawn_in(window, async move |this, cx| {
        let bg = api.clone();
        let result = cx.background_spawn(async move { f(&bg) }).await;
        let _ = this.update_in(cx, |view, window, cx| {
            check_unauthorized(&api, cx);
            done(view, result, window, cx);
        });
    })
    .detach();
}

// ---- inputs --------------------------------------------------------------------------------

pub fn input_state(placeholder: &str, window: &mut Window, cx: &mut App) -> Entity<InputState> {
    let placeholder = placeholder.to_string();
    cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
}

pub fn password_state(placeholder: &str, window: &mut Window, cx: &mut App) -> Entity<InputState> {
    let placeholder = placeholder.to_string();
    cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).masked(true))
}

pub fn value(state: &Entity<InputState>, cx: &App) -> String {
    state.read(cx).value().to_string()
}

pub fn set_value(state: &Entity<InputState>, text: &str, window: &mut Window, cx: &mut App) {
    let text = text.to_string();
    state.update(cx, |s, cx| s.set_value(text, window, cx));
}

pub fn text_input(state: &Entity<InputState>) -> Input {
    Input::new(state)
}

/// A labelled field, like the web's `<label>Name <input/></label>`.
pub fn field(label: impl Into<SharedString>, input: impl IntoElement, cx: &App) -> Div {
    let p = cx.look();
    v_flex().gap_1().child(div().text_size(px(13.)).text_color(p.ink_soft).child(label.into())).child(input)
}

// ---- buttons -------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
pub enum Variant {
    Default,
    Primary,
    Ghost,
    Danger,
    GhostDanger,
}

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// `.btn` from app.css, in our palette.
#[derive(IntoElement)]
pub struct Btn {
    id: ElementId,
    label: SharedString,
    icon: Option<Icon>,
    variant: Variant,
    small: bool,
    disabled: bool,
    full: bool,
    tooltip: Option<SharedString>,
    on_click: Option<ClickHandler>,
}

pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Btn {
    Btn { id: id.into(), label: label.into(), icon: None, variant: Variant::Default, small: false, disabled: false, full: false, tooltip: None, on_click: None }
}

impl Btn {
    pub fn primary(mut self) -> Self {
        self.variant = Variant::Primary;
        self
    }
    pub fn ghost(mut self) -> Self {
        self.variant = Variant::Ghost;
        self
    }
    pub fn danger(mut self) -> Self {
        self.variant = if self.variant == Variant::Ghost { Variant::GhostDanger } else { Variant::Danger };
        self
    }
    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }
    pub fn full(mut self) -> Self {
        self.full = true;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    /// The web's `title=` on the button.
    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(f));
        self
    }
}

impl RenderOnce for Btn {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = *cx.look();
        let (bg, fg, border, hover) = match self.variant {
            Variant::Default => (p.surface, p.ink, p.line, p.hover),
            Variant::Primary => (p.accent, p.accent_ink, p.accent, p.accent.opacity(0.88)),
            Variant::Ghost => (transparent_black(), p.ink_soft, transparent_black(), p.hover),
            Variant::Danger => (p.surface, p.danger, p.danger.opacity(0.35), p.danger_soft),
            Variant::GhostDanger => (transparent_black(), p.danger, transparent_black(), p.danger_soft),
        };
        let disabled = self.disabled;
        h_flex()
            .id(self.id)
            .flex_none()
            .gap_1p5()
            .justify_center()
            .h(px(if self.small { 26. } else { 32. }))
            .px(px(if self.small { 9. } else { 13. }))
            .rounded(px(6.))
            .border_1()
            .border_color(border)
            .bg(bg)
            .text_color(fg)
            .text_size(px(if self.small { 13. } else { 14. }))
            .font_weight(if self.variant == Variant::Primary { FontWeight::MEDIUM } else { FontWeight::NORMAL })
            .when(self.full, |d| d.w_full())
            .when(disabled, |d| d.opacity(0.5))
            .when(!disabled, |d| d.cursor_pointer().hover(move |s| s.bg(hover)))
            .when_some(self.icon, |d, i| d.child(i.size_3p5()))
            .when(!self.label.is_empty(), |d| d.child(self.label))
            .when_some(self.tooltip, |d, tip| d.tooltip(move |window, cx| crate::ui::tip_view(tip.clone(), window, cx)))
            .when_some(self.on_click.filter(|_| !disabled), |d, f| d.on_click(move |e, w, cx| f(e, w, cx)))
    }
}

/// Small square icon button (`.mini`, `.act`, `.collapse`).
pub fn icon_button(id: impl Into<ElementId>, icon: impl Into<Icon>, tooltip: &'static str, cx: &App) -> Stateful<Div> {
    let p = cx.look();
    div()
        .id(id.into())
        .flex_none()
        .size(px(24.))
        .rounded(px(5.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_color(p.ink_faint)
        .hover(|s| s.bg(p.selected).text_color(p.ink))
        .tooltip(move |window, cx| crate::ui::tip_view(tooltip, window, cx))
        .child(icon.into().size_3p5())
}

// ---- small pieces --------------------------------------------------------------------------

/// `.tag`: a small rounded label.
pub fn tag(text: impl Into<SharedString>, cx: &App) -> Div {
    let p = cx.look();
    div().flex_none().px(px(6.)).py(px(1.)).rounded(px(4.)).bg(p.hover).text_size(px(12.)).text_color(p.ink_soft).child(text.into())
}

/// `.badge`: the workspace initial.
pub fn badge(name: &str, size: f32, cx: &App) -> Div {
    let p = cx.look();
    let initial = name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
    div()
        .flex_none()
        .size(px(size))
        .rounded(px(size * 0.24))
        .bg(p.accent)
        .text_color(p.accent_ink)
        .text_size(px(size * 0.52))
        .font_weight(FontWeight::BOLD)
        .flex()
        .items_center()
        .justify_center()
        .child(initial)
}

pub fn faint(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_color(cx.look().ink_faint).child(text.into())
}

pub fn muted(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_color(cx.look().ink_soft).child(text.into())
}

pub fn error_text(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_size(px(14.)).text_color(cx.look().danger).child(text.into())
}

pub fn heading(text: impl Into<SharedString>, size: f32, cx: &App) -> Div {
    let p = cx.look();
    div().font_family(p.title_font).text_size(px(size)).font_weight(FontWeight::SEMIBOLD).text_color(p.ink).child(text.into())
}

/// `.popover`: a floating surface (menus).
pub fn popover(cx: &App) -> Div {
    let p = cx.look();
    v_flex().p_1().rounded(px(8.)).border_1().border_color(p.line).bg(p.surface).shadow_lg().text_size(px(14.)).text_color(p.ink).child(occluder())
}

/// Marks an overlay for the inline video player, which is a native view drawn above the app: it
/// is cut out wherever an overlay with this inside is.
/// A tooltip (the web's `title=`) that a playing video doesn't cover, as a browser draws its
/// tooltip over an iframe: the tooltip view, wrapped with an occluder.
pub fn tip_view(text: impl Into<SharedString>, window: &mut Window, cx: &mut App) -> AnyView {
    let inner = gpui_kit::component::tooltip::Tooltip::new(text.into()).build(window, cx);
    cx.new(|_| Tip(inner)).into()
}

struct Tip(AnyView);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // gpui-component draws the tooltip box inside a `m_3` margin of its view: cut out the box only.
        let m = rems(0.75);
        div().relative().child(self.0.clone()).child(div().absolute().top(m).left(m).right(m).bottom(m).child(occluder()))
    }
}

pub fn occluder() -> impl IntoElement {
    crate::editor::player::occluder()
}

/// `.menu-item`.
pub fn menu_item(id: impl Into<ElementId>, label: impl Into<SharedString>, cx: &App) -> Stateful<Div> {
    let p = cx.look();
    h_flex().id(id.into()).gap_2().w_full().min_h(px(30.)).px_2().rounded(px(5.)).cursor_pointer().text_color(p.ink).hover(|s| s.bg(p.hover)).child(label.into())
}

/// `.menu-label`.
pub fn menu_label(text: impl Into<SharedString>, cx: &App) -> Div {
    let p = cx.look();
    div().px_2().pt_1().pb_1().text_size(px(12.)).text_color(p.ink_faint).truncate().child(text.into())
}

/// A modal frame over the whole window: scrim, centered card, click outside to close.
pub fn modal(id: &'static str, width: f32, top: Option<f32>, on_close: impl Fn(&mut Window, &mut App) + 'static, content: impl IntoElement, cx: &App) -> AnyElement {
    let p = *cx.look();
    let on_close = std::rc::Rc::new(on_close);
    let close = on_close.clone();
    deferred(
        div()
            .id(id)
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .bg(p.scrim)
            .child(occluder())
            .flex()
            .justify_center()
            .map(|d| match top {
                Some(t) => d.items_start().pt(px(t)),
                None => d.items_center(),
            })
            .on_mouse_down(MouseButton::Left, move |_, w, cx| close(w, cx))
            .child(
                div()
                    .id((id, 1usize))
                    .w(px(width))
                    .max_w(relative(0.92))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(p.line)
                    .bg(p.surface)
                    .shadow_xl()
                    .text_color(p.ink)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(content),
            ),
    )
    .with_priority(1)
    .into_any_element()
}

/// A right-hand side panel (`.panel` on the page route: history, share).
pub fn side_panel(id: &'static str, content: impl IntoElement, cx: &App) -> AnyElement {
    let p = *cx.look();
    deferred(
        v_flex()
            .id(id)
            .absolute()
            .top_0()
            .right_0()
            .h_full()
            .w(px(380.))
            .occlude()
            .bg(p.surface)
            .border_l_1()
            .border_color(p.line)
            .shadow_xl()
            .px_4()
            .py_3()
            .gap(px(10.))
            .overflow_y_scroll()
            .child(occluder())
            .child(content),
    )
    .into_any_element()
}

/// A table header cell / row for the settings tables.
pub fn th(text: &'static str, cx: &App) -> Div {
    let p = cx.look();
    div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).text_color(p.ink_soft).child(text)
}

pub fn row_line(cx: &App) -> Div {
    let p = cx.look();
    h_flex().w_full().gap_3().px_1().py_2().border_b_1().border_color(p.line).text_size(px(14.))
}

/// A tab strip (`.tabs` in settings and on the login card).
pub fn segmented<T: Copy + PartialEq + 'static>(
    id: &'static str,
    items: &[(T, &'static str)],
    active: T,
    on_pick: impl Fn(T, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Div {
    let p = *cx.look();
    let on_pick = std::rc::Rc::new(on_pick);
    h_flex().gap_1().p(px(3.)).rounded(px(7.)).bg(p.hover).children(items.iter().enumerate().map(|(ix, (value, label))| {
        let value = *value;
        let on = value == active;
        let pick = on_pick.clone();
        div()
            .id((id, ix))
            .flex_1()
            .h(px(26.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(5.))
            .text_size(px(13.))
            .cursor_pointer()
            .map(|d| if on { d.bg(p.surface).text_color(p.ink).shadow_xs() } else { d.text_color(p.ink_soft).hover(|s| s.text_color(p.ink)) })
            .child(*label)
            .on_click(move |_, w, cx| pick(value, w, cx))
    }))
}

/// Underlined tabs (settings).
pub fn tabs<T: Copy + PartialEq + 'static>(
    id: &'static str,
    items: &[(T, &'static str)],
    active: T,
    on_pick: impl Fn(T, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Div {
    let p = *cx.look();
    let on_pick = std::rc::Rc::new(on_pick);
    h_flex().gap_1().border_b_1().border_color(p.line).children(items.iter().enumerate().map(|(ix, (value, label))| {
        let value = *value;
        let on = value == active;
        let pick = on_pick.clone();
        div()
            .id((id, ix))
            .px(px(10.))
            .py_2()
            .border_b_2()
            .text_size(px(14.))
            .cursor_pointer()
            .map(|d| if on { d.border_color(p.accent).text_color(p.ink).font_weight(FontWeight::MEDIUM) } else { d.border_color(transparent_black()).text_color(p.ink_soft).hover(|s| s.text_color(p.ink)) })
            .child(*label)
            .on_click(move |_, w, cx| pick(value, w, cx))
    }))
}

/// A dropdown: the trigger shows the current value; the list opens below it. The caller keeps
/// which dropdown is open (`open`) and gets `on_pick` with the chosen value.
pub fn dropdown(
    id: impl Into<SharedString>,
    current: &str,
    options: Vec<(String, String)>,
    open: bool,
    on_toggle: impl Fn(&mut Window, &mut App) + 'static,
    on_pick: impl Fn(String, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Div {
    let p = *cx.look();
    let id: SharedString = id.into();
    let label = options.iter().find(|(v, _)| v == current).map(|(_, l)| l.clone()).unwrap_or_else(|| current.to_string());
    let on_pick = std::rc::Rc::new(on_pick);
    div()
        .relative()
        .flex_none()
        .child(
            h_flex()
                .id(ElementId::Name(format!("{id}-trigger").into()))
                .gap_1()
                .h(px(32.))
                .px(px(10.))
                .rounded(px(6.))
                .border_1()
                .border_color(p.line)
                .bg(p.surface)
                .text_size(px(14.))
                .cursor_pointer()
                .hover(|s| s.bg(p.hover))
                .child(label)
                .child(Icon::new(gpui_kit::component::IconName::ChevronDown).size_3p5().text_color(p.ink_faint))
                .on_click(move |_, w, cx| on_toggle(w, cx)),
        )
        .when(open, |d| {
            d.child(deferred(
                anchored().snap_to_window_with_margin(px(8.)).child(
                    popover(cx).mt(px(34.)).min_w(px(140.)).children(options.into_iter().enumerate().map(|(ix, (value, label))| {
                        let pick = on_pick.clone();
                        let on = value == current;
                        menu_item(ElementId::NamedInteger(id.clone(), ix as u64), label, cx)
                            .when(on, |d| d.font_weight(FontWeight::MEDIUM))
                            .on_click(move |_, w, cx| pick(value.clone(), w, cx))
                    })),
                ),
            ))
        })
}

/// `new Date(iso).toLocaleDateString()` / `toLocaleString()` equivalents, in local time.
pub fn local_date(iso: &str) -> String {
    parse_time(iso).map(|t| t.format("%-d.%-m.%Y").to_string()).unwrap_or_default()
}

pub fn local_datetime(iso: &str) -> String {
    parse_time(iso).map(|t| t.format("%-d.%-m.%Y, %H:%M:%S").to_string()).unwrap_or_default()
}

fn parse_time(iso: &str) -> Option<chrono::DateTime<chrono::Local>> {
    chrono::DateTime::parse_from_rfc3339(iso).ok().map(|t| t.with_timezone(&chrono::Local))
}
