//! Port of routes/login/+page.svelte and routes/login/magic/+page.svelte.
//!
//! A desktop app can't receive the emailed link, so after "Send sign-in link" the card also offers
//! a field to paste it (or its token); the development link signs in directly, like opening
//! `/login/magic?token=…` does on the web.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::api::{self, ApiResult, TokenResponse};
use crate::style::LookExt as _;
use crate::ui::{self, button};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Login,
    Register,
    Magic,
}

pub struct LoginView {
    pub mode: Mode,
    pub email: Entity<InputState>,
    pub password: Entity<InputState>,
    pub name: Entity<InputState>,
    pub link: Entity<InputState>,
    pub error: String,
    pub info: String,
    pub dev_link: String,
    pub busy: bool,
    /// The magic-link page: "Signing you in…" or its error.
    verifying: bool,
    _subs: Vec<Subscription>,
}

/// The token of a sign-in link (`…/login/magic?token=…`), or the text itself when it is a bare token.
pub fn magic_token(link: &str) -> Option<String> {
    let link = link.trim();
    if link.is_empty() {
        return None;
    }
    if !link.contains("://") && !link.contains('?') {
        return Some(link.to_string());
    }
    let query = link.split_once('?')?.1;
    query.split('&').find_map(|kv| kv.strip_prefix("token=")).map(|t| t.split('#').next().unwrap_or(t).to_string()).filter(|t| !t.is_empty())
}

impl LoginView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let email = ui::input_state("", window, cx);
        let password = ui::password_state("", window, cx);
        let name = ui::input_state("", window, cx);
        let link = ui::input_state("Paste the sign-in link from the email", window, cx);
        let mut subs = vec![];
        for input in [&email, &password, &name] {
            subs.push(cx.subscribe_in(input, window, |this: &mut Self, _, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.submit(window, cx);
                }
            }));
        }
        subs.push(cx.subscribe_in(&link, window, |this: &mut Self, _, ev: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                this.use_pasted_link(window, cx);
            }
        }));
        email.update(cx, |s, cx| s.focus(window, cx));
        LoginView { mode: Mode::Login, email, password, name, link, error: String::new(), info: String::new(), dev_link: String::new(), busy: false, verifying: false, _subs: subs }
    }

    pub fn set_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        self.mode = mode;
        cx.notify();
    }

    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.error.clear();
        self.info.clear();
        let email = ui::value(&self.email, cx).trim().to_string();
        let password = ui::value(&self.password, cx);
        let name = ui::value(&self.name, cx);
        // The form's `required` / `minlength="8"` checks.
        if email.is_empty() {
            self.error = "Please fill in your email.".into();
            cx.notify();
            return;
        }
        if self.mode != Mode::Magic && password.chars().count() < 8 {
            self.error = if password.is_empty() { "Please fill in your password.".into() } else { "Use at least 8 characters for the password.".into() };
            cx.notify();
            return;
        }
        self.busy = true;
        cx.notify();
        let mode = self.mode;
        if mode == Mode::Magic {
            ui::spawn_api_in(window, cx, move |c| api::magic(c, &email), |this: &mut Self, res, _, cx| {
                this.busy = false;
                match res {
                    Ok(res) => {
                        this.info = "Check your inbox for a sign-in link.".into();
                        this.dev_link = res.dev_link.unwrap_or_default();
                    }
                    Err(err) => this.error = Self::message(&err),
                }
                cx.notify();
            });
            return;
        }
        ui::spawn_api_in(
            window,
            cx,
            move |c| -> ApiResult<TokenResponse> { if mode == Mode::Login { api::login(c, &email, &password) } else { api::register(c, &email, &password, Some(&name)) } },
            |this: &mut Self, res, _, cx| {
                this.busy = false;
                match res {
                    Ok(tokens) => ui::with_root(cx, move |app, window, cx| app.signed_in(tokens, window, cx)),
                    Err(err) => this.error = Self::message(&err),
                }
                cx.notify();
            },
        );
    }

    /// `err instanceof ApiError ? err.message : "Could not reach the server."`
    fn message(err: &api::ApiError) -> String {
        if err.is_network() { "Could not reach the server.".into() } else { err.message.clone() }
    }

    pub fn open_dev_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let link = self.dev_link.clone();
        self.verify(magic_token(&link), window, cx);
    }

    pub fn use_pasted_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let link = ui::value(&self.link, cx);
        self.verify(magic_token(&link), window, cx);
    }

    /// Port of the magic-link page.
    fn verify(&mut self, token: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.error.clear();
        let Some(token) = token else {
            self.error = "This sign-in link is incomplete.".into();
            cx.notify();
            return;
        };
        self.verifying = true;
        cx.notify();
        ui::spawn_api_in(window, cx, move |c| api::verify_magic(c, &token), |this: &mut Self, res, _, cx| {
            this.verifying = false;
            match res {
                Ok(tokens) => ui::with_root(cx, move |app, window, cx| app.signed_in(tokens, window, cx)),
                Err(err) => this.error = err.message,
            }
            cx.notify();
        });
    }
}

impl Render for LoginView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        let mode = self.mode;
        if self.verifying {
            return div().size_full().flex().items_center().justify_center().text_color(p.ink_soft).child("Signing you in…").into_any_element();
        }
        let submit_label = if self.busy {
            "Please wait…"
        } else {
            match mode {
                Mode::Login => "Sign in",
                Mode::Register => "Create account",
                Mode::Magic => "Send sign-in link",
            }
        };
        let tabs = ui::segmented("login-tab", &[(Mode::Login, "Password"), (Mode::Magic, "Email link"), (Mode::Register, "Sign up")], mode, {
            let this = cx.entity().downgrade();
            move |m, _, cx| {
                let _ = this.update(cx, |this, cx| this.set_mode(m, cx));
            }
        }, cx);
        let server = ui::session(cx).server_label;
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(p.sidebar)
            .p_6()
            .child(
                v_flex()
                    .w(px(380.))
                    .gap_3()
                    .p(px(28.))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(p.line)
                    .bg(p.surface)
                    .shadow_lg()
                    .child(ui::badge("L", 40., cx).font_family(p.title_font))
                    .child(div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).child(if mode == Mode::Register { "Create your account" } else { "Sign in to Leyra" }))
                    .child(tabs)
                    .when(mode == Mode::Register, |d| d.child(ui::field("Name", ui::text_input(&self.name), cx)))
                    .child(ui::field("Email", ui::text_input(&self.email), cx))
                    .when(mode != Mode::Magic, |d| d.child(ui::field("Password", ui::text_input(&self.password).mask_toggle(), cx)))
                    .when(!self.error.is_empty(), |d| d.child(ui::error_text(self.error.clone(), cx)))
                    .when(!self.info.is_empty(), |d| d.child(div().text_size(px(14.)).text_color(p.success).child(self.info.clone())))
                    .when(!self.dev_link.is_empty(), |d| {
                        d.child(
                            h_flex()
                                .gap_1()
                                .text_size(px(12.))
                                .text_color(p.ink_faint)
                                .child("Development link:")
                                .child(div().id("dev-link").text_color(p.accent).cursor_pointer().hover(|s| s.underline()).child("open sign-in link").on_click(cx.listener(|this, _, window, cx| this.open_dev_link(window, cx)))),
                        )
                    })
                    .child(button("submit", submit_label).primary().full().disabled(self.busy).on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))))
                    .when(mode == Mode::Magic && !self.info.is_empty(), |d| {
                        d.child(
                            v_flex()
                                .gap_2()
                                .pt_2()
                                .border_t_1()
                                .border_color(p.line)
                                .child(ui::text_input(&self.link))
                                .child(button("use-link", "Sign in with link").full().on_click(cx.listener(|this, _, window, cx| this.use_pasted_link(window, cx)))),
                        )
                    })
                    .child(
                        h_flex()
                            .pt_1()
                            .gap_1()
                            .text_size(px(12.))
                            .text_color(p.ink_faint)
                            .child(div().truncate().child(format!("Server: {server}")))
                            .child(div().id("change-server").text_color(p.accent).cursor_pointer().hover(|s| s.underline()).child("Change").on_click(|_, _, cx| ui::with_root(cx, |app, window, cx| app.change_server(window, cx)))),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::magic_token;

    #[test]
    fn reads_token_from_link() {
        assert_eq!(magic_token("http://localhost:5173/login/magic?token=abc123").as_deref(), Some("abc123"));
        assert_eq!(magic_token("https://x/login/magic?a=1&token=t-9#x").as_deref(), Some("t-9"));
        assert_eq!(magic_token("  rawtoken ").as_deref(), Some("rawtoken"));
        assert_eq!(magic_token("http://x/login/magic").as_deref(), None);
        assert_eq!(magic_token("").as_deref(), None);
    }
}
