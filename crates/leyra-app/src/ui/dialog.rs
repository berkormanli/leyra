//! `confirm()` and `prompt()` from the web app, as in-window dialogs.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{button, text_input};
use crate::app::LeyraApp;
use crate::style::LookExt as _;

type OnOk = Box<dyn FnOnce(String, &mut Window, &mut App) + 'static>;
type OnCancel = Box<dyn FnOnce(&mut Window, &mut App) + 'static>;

pub struct Dialog {
    pub message: String,
    pub input: Option<Entity<InputState>>,
    pub ok_label: &'static str,
    pub danger: bool,
    pub on_ok: Option<OnOk>,
    /// Runs on Cancel / Escape / click outside (`prompt()` returning null).
    pub on_cancel: Option<OnCancel>,
    _sub: Option<Subscription>,
}

/// `confirm(message)`: `on_ok` runs when the user confirms.
pub fn confirm(cx: &mut App, message: impl Into<String>, ok_label: &'static str, danger: bool, on_ok: impl FnOnce(&mut Window, &mut App) + 'static) {
    let message = message.into();
    super::with_root(cx, move |app, _, cx| {
        app.dialog = Some(Dialog { message, input: None, ok_label, danger, on_ok: Some(Box::new(move |_, w, cx| on_ok(w, cx))), on_cancel: None, _sub: None });
        cx.notify();
    });
}

/// `prompt(message, default)`: `on_ok` gets the text (possibly empty); cancel does nothing.
pub fn prompt(cx: &mut App, message: impl Into<String>, default: impl Into<String>, on_ok: impl FnOnce(String, &mut Window, &mut App) + 'static) {
    prompt_with(cx, message, default, on_ok, None);
}

/// `prompt()` whose `null` (Cancel) matters too: `on_answer` gets `Some(text)` or `None`.
pub fn prompt_or_cancel(cx: &mut App, message: impl Into<String>, default: impl Into<String>, on_answer: impl FnOnce(Option<String>, &mut Window, &mut App) + 'static) {
    let answer = std::rc::Rc::new(std::cell::RefCell::new(Some(on_answer)));
    let cancel = answer.clone();
    prompt_with(
        cx,
        message,
        default,
        move |text, w, cx| {
            if let Some(f) = answer.borrow_mut().take() {
                f(Some(text), w, cx);
            }
        },
        Some(Box::new(move |w, cx| {
            if let Some(f) = cancel.borrow_mut().take() {
                f(None, w, cx);
            }
        })),
    );
}

fn prompt_with(cx: &mut App, message: impl Into<String>, default: impl Into<String>, on_ok: impl FnOnce(String, &mut Window, &mut App) + 'static, on_cancel: Option<OnCancel>) {
    let (message, default) = (message.into(), default.into());
    super::with_root(cx, move |app, window, cx| {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(default));
        input.update(cx, |s, cx| {
            s.focus(window, cx);
            s.select_all(window, cx);
        });
        let sub = cx.subscribe_in(&input, window, |app: &mut LeyraApp, _, ev: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                app.close_dialog(true, window, cx);
            }
        });
        app.dialog = Some(Dialog { message, input: Some(input), ok_label: "OK", danger: false, on_ok: Some(Box::new(on_ok)), on_cancel, _sub: Some(sub) });
        cx.notify();
    });
}

pub fn render(d: &Dialog, cx: &mut Context<LeyraApp>) -> AnyElement {
    let p = *cx.look();
    let content = v_flex()
        .p_5()
        .gap_4()
        .on_key_down(cx.listener(|app, ev: &KeyDownEvent, window, cx| {
            if ev.keystroke.key == "escape" {
                app.close_dialog(false, window, cx);
            }
        }))
        .child(div().text_size(px(15.)).text_color(p.ink).child(d.message.clone()))
        .when_some(d.input.as_ref(), |v, input| v.child(text_input(input)))
        .child(
            h_flex()
                .justify_end()
                .gap_2()
                .child(button("dialog-cancel", "Cancel").on_click(cx.listener(|app, _, window, cx| app.close_dialog(false, window, cx))))
                .child(
                    button("dialog-ok", d.ok_label)
                        .map(|b| if d.danger { b.danger() } else { b.primary() })
                        .on_click(cx.listener(|app, _, window, cx| app.close_dialog(true, window, cx))),
                ),
        );
    let close = cx.listener(|app: &mut LeyraApp, _: &(), window, cx| app.close_dialog(false, window, cx));
    super::modal("dialog", 440., Some(140.), move |w, cx| close(&(), w, cx), content, cx)
}
