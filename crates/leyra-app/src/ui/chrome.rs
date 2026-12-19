//! The window's own title bar (the OS caption is hidden: `TitleBar::window_options()` sets a
//! transparent titlebar, which on Windows removes the native caption while GPUI keeps the resize
//! edges). The bar continues the layout instead of being a separate strip: over the sidebar it
//! has the sidebar's color, over the page the page's.
//!
//! On macOS the system's traffic lights stay (GPUI places them in the bar): the bar leaves them
//! room and draws no window buttons of its own.
//!
//! Windows behaviour comes from the hit-test areas: `Drag` answers HTCAPTION (move, Aero Snap,
//! double-click maximize/restore), `Min`/`Max`/`Close` answer the caption-button codes (Max gives
//! Windows 11 Snap Layouts on hover). Interactive elements inside the bar occlude the drag area
//! and stop the mouse-down, so a click on them never starts a window move.

use gpui_kit::component::{Icon, IconName, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::style::LookExt as _;

pub const BAR_HEIGHT: f32 = 34.;
/// Width of each caption button (the Windows 11 size).
pub const CONTROL_WIDTH: f32 = 46.;
/// Room for the content at the bar's left: macOS keeps its traffic lights there.
const LEAD: f32 = if cfg!(target_os = "macos") { 80. } else { 14. };
/// Whether the bar draws its own minimize/maximize/close buttons.
const OWN_CONTROLS: bool = !cfg!(target_os = "macos");

/// A segment of the bar that moves the window.
fn drag_area(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .h_full()
        .window_control_area(WindowControlArea::Drag)
        // Windows handles move and double-click itself (HTCAPTION); elsewhere we do.
        .when(!cfg!(target_os = "windows"), |d| {
            d.on_mouse_down(MouseButton::Left, |ev, window, _| if ev.click_count == 2 { window.zoom_window() } else { window.start_window_move() })
        })
}

/// Wraps an interactive element that sits in the bar: it takes the press instead of the drag area.
pub fn interactive(el: impl IntoElement) -> Div {
    div().occlude().on_mouse_down(MouseButton::Left, |_, window, cx| {
        window.prevent_default();
        cx.stop_propagation();
    })
    .child(el)
}

#[derive(Clone, Copy)]
enum Control {
    Min,
    Max,
    Close,
}

fn control(kind: Control, window: &Window, cx: &App) -> impl IntoElement {
    let p = *cx.look();
    let (id, icon, area) = match kind {
        Control::Min => ("win-min", IconName::WindowMinimize, WindowControlArea::Min),
        Control::Max => ("win-max", if window.is_maximized() { IconName::WindowRestore } else { IconName::WindowMaximize }, WindowControlArea::Max),
        Control::Close => ("win-close", IconName::WindowClose, WindowControlArea::Close),
    };
    let is_close = matches!(kind, Control::Close);
    let close_red = hsla(355. / 360., 0.86, 0.47, 1.); // the Windows close-button red
    div()
        .id(id)
        .w(px(CONTROL_WIDTH))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .flex_none()
        .text_color(p.ink_soft)
        .window_control_area(area)
        .map(|d| {
            if is_close {
                d.hover(move |s| s.bg(close_red).text_color(gpui_kit::white())).active(move |s| s.bg(close_red.opacity(0.8)).text_color(gpui_kit::white()))
            } else {
                d.hover(|s| s.bg(p.hover).text_color(p.ink)).active(|s| s.bg(p.selected))
            }
        })
        // On Windows the OS runs these (the caption-button hit codes); elsewhere we do.
        .when(!cfg!(target_os = "windows"), |d| {
            d.on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click(move |_, window, _| match kind {
                Control::Min => window.minimize_window(),
                Control::Max => window.zoom_window(),
                Control::Close => window.remove_window(),
            })
        })
        .child(Icon::new(icon).size(px(14.)))
}

/// The bar. `sidebar` is the width of the sidebar column under it (workspace screen), so the
/// bar's left part takes the sidebar's color and border; `title` is shown faint in the middle;
/// `tools` are interactive elements placed before the window buttons (wrap them in
/// [`interactive`]).
pub fn title_bar(sidebar: Option<f32>, title: SharedString, tools: Option<AnyElement>, window: &Window, cx: &App) -> AnyElement {
    let p = *cx.look();
    let mark = h_flex().gap_2().text_size(px(12.5)).text_color(p.ink_soft).child(div().size(px(10.)).rounded(px(3.)).bg(p.accent)).child("Leyra");
    h_flex()
        .id("title-bar")
        .w_full()
        .h(px(BAR_HEIGHT))
        .flex_none()
        .bg(p.paper)
        // Starts and ends each frame for the inline video player (editor/player.rs).
        .child(crate::editor::player::frame_hook())
        .map(|bar| match sidebar {
            Some(w) => bar.child(drag_area("bar-sidebar").w(px(w)).flex_none().flex().items_center().pl(px(LEAD)).bg(p.sidebar).border_r_1().border_color(p.line).child(mark)),
            None => bar.child(drag_area("bar-mark").flex_none().flex().items_center().pl(px(LEAD)).pr(px(12.)).child(mark)),
        })
        .child(
            drag_area("bar-drag")
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .px(px(14.))
                .text_size(px(12.5))
                .text_color(p.ink_faint)
                .child(div().truncate().child(title)),
        )
        .when_some(tools, |bar, tools| bar.child(drag_area("bar-tools").flex_none().flex().items_center().pr(px(8.)).child(tools)))
        .when(OWN_CONTROLS, |bar| bar.child(control(Control::Min, window, cx)).child(control(Control::Max, window, cx)).child(control(Control::Close, window, cx)))
        .when(!OWN_CONTROLS, |bar| bar.child(div().w(px(6.)).flex_none()))
        .into_any_element()
}
