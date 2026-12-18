//! Toasts (port of lib/components/toast.ts + Toasts.svelte): bottom-center, at most 5, click to
//! dismiss, 4 s (errors 6 s).

use gpui_kit::component::v_flex;
use gpui_kit::*;

use crate::style::LookExt as _;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Info,
    Error,
    Success,
}

#[derive(Clone, Debug)]
pub struct Toast {
    pub id: u64,
    pub kind: Kind,
    pub message: SharedString,
}

pub fn info(cx: &mut App, message: impl Into<SharedString>) {
    push(cx, Kind::Info, message.into());
}

pub fn success(cx: &mut App, message: impl Into<SharedString>) {
    push(cx, Kind::Success, message.into());
}

pub fn error(cx: &mut App, message: impl Into<SharedString>) {
    push(cx, Kind::Error, message.into());
}

fn push(cx: &mut App, kind: Kind, message: SharedString) {
    super::with_root(cx, move |app, _, cx| app.push_toast(kind, message, cx));
}

pub fn render(toasts: &[Toast], on_dismiss: impl Fn(u64, &mut App) + 'static, cx: &App) -> impl IntoElement {
    let p = *cx.look();
    let on_dismiss = std::rc::Rc::new(on_dismiss);
    deferred(
        div().absolute().bottom(px(16.)).left_0().w_full().flex().justify_center().child(v_flex().gap(px(6.)).items_center().children(toasts.iter().map(|t| {
            let (bg, fg) = match t.kind {
                Kind::Info => (if p.dark { p.selected } else { p.ink }, if p.dark { p.ink } else { p.paper }),
                Kind::Error => (p.danger, gpui_kit::white()),
                Kind::Success => (p.success, gpui_kit::white()),
            };
            let id = t.id;
            let dismiss = on_dismiss.clone();
            div()
                .id(("toast", t.id as usize))
                .max_w(px(480.))
                .px(px(14.))
                .py_2()
                .rounded(px(6.))
                .bg(bg)
                .text_color(fg)
                .text_size(px(14.))
                .shadow_lg()
                .cursor_pointer()
                .child(t.message.clone())
                .child(super::occluder())
                .on_click(move |_, _, cx| dismiss(id, cx))
        }))),
    )
    .with_priority(3)
}
