//! Port of routes/+page.svelte: the workspace chooser and "Create your first workspace".

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::api::{self, Workspace};
use crate::app::{Route, WsView};
use crate::style::LookExt as _;
use crate::ui::{self, button, toast};

pub struct HomeView {
    pub workspaces: Vec<Workspace>,
    pub loading: bool,
    pub name: Entity<InputState>,
    pub creating: bool,
    _subs: Vec<Subscription>,
}

impl HomeView {
    pub fn new(choose: bool, last: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = ui::input_state("Workspace name", window, cx);
        let subs = vec![
            cx.subscribe_in(&name, window, |this: &mut Self, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::PressEnter { .. } => this.create(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            }),
        ];
        // Unlike a browser, which reopens the URL it was on, the desktop always starts here: an
        // offline start lists the workspaces from the offline copy (and opens the last one).
        let cache = ui::with_cache(cx);
        let load = move |c: &crate::api::Client| match cache {
            Some(cache) => cache.with_offline("workspaces", || api::workspaces(c)).map(|(list, _)| list).unwrap_or_default(),
            None => api::workspaces(c).unwrap_or_default(),
        };
        ui::spawn_api(cx, load, move |this: &mut Self, list, cx| {
            this.workspaces = list;
            this.loading = false;
            let target = this.workspaces.iter().find(|w| Some(&w.id) == last.as_ref()).or(if this.workspaces.len() == 1 { this.workspaces.first() } else { None });
            if let (Some(target), false) = (target, choose) {
                ui::navigate(cx, Route::Workspace { id: target.id.clone(), view: WsView::Home });
            }
            cx.notify();
        });
        HomeView { workspaces: vec![], loading: true, name, creating: false, _subs: subs }
    }

    pub fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = ui::value(&self.name, cx).trim().to_string();
        if name.is_empty() || self.creating {
            return;
        }
        self.creating = true;
        cx.notify();
        ui::spawn_api_in(window, cx, move |c| api::create_workspace(c, &name), |this: &mut Self, res, _, cx| {
            this.creating = false;
            match res {
                Ok(ws) => {
                    let view = ws.default_page_id.clone().map(WsView::Page).unwrap_or(WsView::Home);
                    ui::navigate(cx, Route::Workspace { id: ws.id, view });
                }
                Err(err) => toast::error(cx, err.message),
            }
            cx.notify();
        });
    }
}

impl Render for HomeView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        let session = ui::session(cx);
        let email = session.user.as_ref().map(|u| u.email.clone()).unwrap_or_default();
        let has_name = !ui::value(&self.name, cx).trim().is_empty();
        let h2 = |text: &'static str| div().pt_5().pb_2().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(p.ink_soft).child(text);
        let body = if self.loading {
            v_flex().child(ui::faint("Loading…", cx))
        } else {
            v_flex()
                .child(
                    h_flex()
                        .gap_1()
                        .text_color(p.ink_soft)
                        .child(format!("Signed in as {email}."))
                        .child(div().id("sign-out").text_color(p.accent).cursor_pointer().hover(|s| s.underline()).child("Sign out").on_click(|_, _, cx| ui::with_root(cx, |app, window, cx| app.sign_out(window, cx)))),
                )
                .when(!self.workspaces.is_empty(), |d| {
                    d.child(h2("Your workspaces")).child(v_flex().gap_1().children(self.workspaces.iter().enumerate().map(|(ix, ws)| {
                        let id = ws.id.clone();
                        let count = ws.member_count.unwrap_or(1);
                        h_flex()
                            .id(("ws", ix))
                            .gap(px(10.))
                            .p_2()
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(|s| s.bg(p.hover))
                            .child(ui::badge(&ws.name, 28., cx))
                            .child(div().flex_1().font_weight(FontWeight::MEDIUM).truncate().child(ws.name.clone()))
                            .child(ui::faint(format!("{} · {} member{}", ws.role, count, if count == 1 { "" } else { "s" }), cx).text_size(px(13.)))
                            .on_click(move |_, _, cx| ui::navigate(cx, Route::Workspace { id: id.clone(), view: WsView::Home }))
                    })))
                })
                .child(h2(if self.workspaces.is_empty() { "Create your first workspace" } else { "Create another workspace" }))
                .child(
                    h_flex()
                        .gap_2()
                        .child(div().flex_1().child(ui::text_input(&self.name)))
                        .child(button("create-ws", "Create").primary().disabled(self.creating || !has_name).on_click(cx.listener(|this, _, window, cx| this.create(window, cx)))),
                )
        };
        div().id("home").size_full().overflow_y_scroll().bg(p.sidebar).p_6().flex().items_center().justify_center().child(
            v_flex()
                .w(px(520.))
                .p(px(30.))
                .rounded(px(12.))
                .border_1()
                .border_color(p.line)
                .bg(p.surface)
                .shadow_lg()
                .child(ui::heading("Leyra", 30., cx).pb_1())
                .child(body)
                .child(
                    h_flex()
                        .pt_5()
                        .gap_1()
                        .text_size(px(12.))
                        .text_color(p.ink_faint)
                        .child(div().truncate().child(format!("Server: {}", session.server_label)))
                        .child(div().id("change-server").text_color(p.accent).cursor_pointer().hover(|s| s.underline()).child("Change").on_click(|_, _, cx| ui::with_root(cx, |app, window, cx| app.change_server(window, cx)))),
                ),
        )
    }
}
