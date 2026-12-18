//! Desktop-only first screen: run Leyra on this computer (embedded server) or connect to a
//! server. The web app has no equivalent (its server is the page's origin).

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::connection::{Mode, normalize_url};
use crate::style::LookExt as _;
use crate::ui::icons::Lucide;
use crate::ui::{self, button};

pub struct ConnectView {
    pub url: Entity<InputState>,
    error: Option<String>,
    busy: bool,
    _subs: Vec<Subscription>,
}

impl ConnectView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let url = ui::input_state("https://leyra.example.com", window, cx);
        let subs = vec![cx.subscribe_in(&url, window, |this: &mut Self, _, ev: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                this.connect_remote(window, cx);
            }
        })];
        ConnectView { url, error: None, busy: false, _subs: subs }
    }

    pub fn use_local(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        ui::with_root(cx, |app, window, cx| app.connect(Mode::Local, window, cx));
    }

    /// Checks `/health` before switching, so a typo doesn't land on a broken sign-in screen.
    pub fn connect_remote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        let Some(url) = normalize_url(&ui::value(&self.url, cx)) else {
            self.error = Some("Enter the server address, for example https://leyra.example.com".into());
            cx.notify();
            return;
        };
        self.busy = true;
        cx.notify();
        let target = url.clone();
        let task = cx.background_spawn(async move {
            let agent = ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(8)).build();
            match agent.get(&format!("{target}/health")).call() {
                Ok(_) => Ok(()),
                // 503 is still a Leyra server answering (a check is down).
                Err(ureq::Error::Status(503, _)) => Ok(()),
                Err(ureq::Error::Status(code, _)) => Err(format!("{target} answered with HTTP {code}; is it a Leyra server?")),
                Err(ureq::Error::Transport(t)) => Err(format!("Could not reach {target} ({t})")),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, _, cx| {
                this.busy = false;
                match result {
                    Ok(()) => ui::with_root(cx, move |app, window, cx| app.connect(Mode::Remote { url }, window, cx)),
                    Err(e) => this.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for ConnectView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        let option = |icon: Lucide, title: &'static str, text: &'static str| {
            h_flex()
                .gap_3()
                .items_start()
                .child(div().flex_none().size(px(34.)).rounded(px(8.)).bg(p.accent_soft).flex().items_center().justify_center().child(Icon::new(icon).size_4().text_color(p.accent)))
                .child(v_flex().gap_0p5().child(div().font_weight(FontWeight::SEMIBOLD).child(title)).child(div().text_size(px(13.)).text_color(p.ink_soft).child(text)))
        };
        div().size_full().flex().items_center().justify_center().bg(p.sidebar).p_6().child(
            v_flex()
                .w(px(460.))
                .gap_4()
                .p(px(28.))
                .rounded(px(12.))
                .border_1()
                .border_color(p.line)
                .bg(p.surface)
                .shadow_lg()
                .child(ui::badge("L", 40., cx).font_family(p.title_font))
                .child(div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).child("Where is your workspace?"))
                .child(
                    v_flex()
                        .gap_3()
                        .p_4()
                        .rounded(px(10.))
                        .border_1()
                        .border_color(p.line)
                        .child(option(Lucide::Laptop, "On this computer", "Leyra runs here, with its data in your app folder. No server needed."))
                        .child(button("use-local", "Use this computer").primary().full().on_click(cx.listener(|this, _, window, cx| this.use_local(window, cx)))),
                )
                .child(
                    v_flex()
                        .gap_3()
                        .p_4()
                        .rounded(px(10.))
                        .border_1()
                        .border_color(p.line)
                        .child(option(Lucide::Server, "On a server", "Sign in to a Leyra server your team runs."))
                        .child(ui::text_input(&self.url))
                        .when_some(self.error.clone(), |d, e| d.child(ui::error_text(e, cx)))
                        .child(
                            button("connect", if self.busy { "Connecting…" } else { "Connect" })
                                .full()
                                .disabled(self.busy)
                                .on_click(cx.listener(|this, _, window, cx| this.connect_remote(window, cx))),
                        ),
                ),
        )
    }
}
