//! Small controls the database surface draws itself: a compact select (the web's `<select
//! class="input">`), a checkbox, option tags. Stateless: the owning view keeps which select is open.

use std::time::{Duration, Instant};

use gpui_kit::component::{Icon, IconName, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::style::{LookExt as _, Palette};
use crate::ui;

/// Which select of a view is open. A click outside closes it; the same click landing on its own
/// trigger must not reopen it, hence `closed`.
#[derive(Default)]
pub struct Dropdowns {
    pub open: Option<SharedString>,
    closed: Option<(SharedString, Instant)>,
}

impl Dropdowns {
    pub fn is_open(&self, key: &str) -> bool {
        self.open.as_deref() == Some(key)
    }

    pub fn toggle(&mut self, key: SharedString) {
        if let Some((k, at)) = self.closed.take() {
            if k == key && at.elapsed() < Duration::from_millis(400) {
                return;
            }
        }
        self.open = if self.open.as_ref() == Some(&key) { None } else { Some(key) };
    }

    pub fn close_from_outside(&mut self) {
        if let Some(k) = self.open.take() {
            self.closed = Some((k, Instant::now()));
        }
    }

    pub fn close(&mut self) {
        self.open = None;
    }
}

pub trait HasDropdowns: Sized + 'static {
    fn dropdowns(&mut self) -> &mut Dropdowns;
}

/// A compact select: the trigger shows the current option's label; picking calls `on_pick`.
pub fn select_box<V: HasDropdowns>(
    key: impl Into<SharedString>,
    current: &str,
    options: Vec<(String, String)>,
    disabled: bool,
    open: bool,
    on_pick: impl Fn(&mut V, String, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> Div {
    let p = *cx.look();
    let key: SharedString = key.into();
    let label = options.iter().find(|(v, _)| v == current).map(|(_, l)| l.clone()).unwrap_or_else(|| if current.is_empty() { "—".into() } else { current.to_string() });
    let toggle_key = key.clone();
    let on_pick = std::rc::Rc::new(on_pick);
    div()
        .relative()
        .flex_none()
        .child(
            h_flex()
                .id(ElementId::Name(format!("{key}-trigger").into()))
                .gap_1()
                .h(px(28.))
                .px(px(8.))
                .rounded(px(6.))
                .border_1()
                .border_color(p.line)
                .bg(p.surface)
                .text_size(px(13.))
                .text_color(p.ink)
                .when(disabled, |d| d.opacity(0.6))
                .when(!disabled, |d| {
                    d.cursor_pointer().hover(|s| s.bg(p.hover)).on_click(cx.listener(move |this: &mut V, _, _, cx| {
                        this.dropdowns().toggle(toggle_key.clone());
                        cx.notify();
                    }))
                })
                .child(div().max_w(px(220.)).truncate().child(label))
                .child(Icon::new(IconName::ChevronDown).size_3().text_color(p.ink_faint)),
        )
        .when(open && !disabled, |d| {
            let current = current.to_string();
            d.child(deferred(
                anchored().snap_to_window_with_margin(px(8.)).child(
                    ui::popover(cx)
                        .id(ElementId::Name(format!("{key}-list").into()))
                        .mt(px(30.))
                        .min_w(px(160.))
                        .max_h(px(320.))
                        .overflow_y_scroll()
                        .on_mouse_down_out(cx.listener(|this: &mut V, _, _, cx| {
                            this.dropdowns().close_from_outside();
                            cx.notify();
                        }))
                        .children(options.into_iter().enumerate().map(|(ix, (value, label))| {
                            let pick = on_pick.clone();
                            let on = value == current;
                            ui::menu_item(ElementId::NamedInteger(key.clone(), ix as u64), label, cx).text_size(px(13.)).min_h(px(28.)).when(on, |d| d.font_weight(FontWeight::MEDIUM)).on_click(cx.listener(
                                move |this: &mut V, _, window, cx| {
                                    this.dropdowns().close();
                                    pick(this, value.clone(), window, cx);
                                    cx.notify();
                                },
                            ))
                        })),
                ),
            ))
        })
}

/// A 16 px checkbox drawn in the palette.
pub fn checkbox(checked: bool, p: &Palette) -> Div {
    div()
        .flex_none()
        .size(px(16.))
        .rounded(px(4.))
        .border_1()
        .flex()
        .items_center()
        .justify_center()
        .map(|d| if checked { d.bg(p.accent).border_color(p.accent) } else { d.border_color(p.ink_faint).bg(p.surface) })
        .when(checked, |d| d.child(Icon::new(IconName::Check).size_3().text_color(p.accent_ink)))
}

/// Background and text color of an option tag. Light mode uses the stored color as the web does;
/// dark mode keeps the hue on a dark background.
pub fn option_colors(hex: &str, p: &Palette) -> (Hsla, Hsla) {
    let Some((r, g, b)) = super::model::parse_hex(hex) else { return (p.hover, p.ink_soft) };
    let base: Hsla = Rgba { r, g, b, a: 1. }.into();
    if p.dark {
        (hsla(base.h, base.s * 0.45, 0.24, 1.), hsla(base.h, (base.s * 0.8).min(0.7), 0.82, 1.))
    } else {
        let dark_text = super::model::tag_text_is_dark(hex).unwrap_or(true);
        (base, if dark_text { hsla(45. / 360., 0.08, 0.2, 1.) } else { white() })
    }
}

/// `.tag` with an option color (status pill look from the approved table prototype).
pub fn option_tag(name: impl Into<SharedString>, hex: &str, p: &Palette) -> Div {
    let (bg, fg) = option_colors(hex, p);
    h_flex()
        .flex_none()
        .gap(px(5.))
        .px(px(7.))
        .h(px(21.))
        .rounded(px(5.))
        .bg(bg)
        .text_color(fg)
        .text_size(px(12.5))
        .font_weight(FontWeight::MEDIUM)
        .child(div().max_w(px(180.)).truncate().child(name.into()))
}

/// A neutral `.tag`.
pub fn plain_tag(text: impl Into<SharedString>, p: &Palette) -> Div {
    h_flex().flex_none().px(px(6.)).h(px(21.)).rounded(px(5.)).bg(p.hover).text_size(px(12.5)).text_color(p.ink_soft).child(div().max_w(px(200.)).truncate().child(text.into()))
}

/// The round initial of a person (avatars of the approved table look).
pub fn avatar(name: &str, p: &Palette) -> Div {
    let hash = name.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
    let hue = (hash % 360) as f32 / 360.;
    let (bg, fg) = if p.dark { (hsla(hue, 0.35, 0.28, 1.), hsla(hue, 0.6, 0.85, 1.)) } else { (hsla(hue, 0.55, 0.88, 1.), hsla(hue, 0.5, 0.30, 1.)) };
    div()
        .flex_none()
        .size(px(20.))
        .rounded_full()
        .bg(bg)
        .text_color(fg)
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .flex()
        .items_center()
        .justify_center()
        .child(name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default())
}
