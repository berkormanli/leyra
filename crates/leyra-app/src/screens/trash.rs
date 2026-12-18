//! Port of routes/(app)/w/[workspaceId]/trash/+page.svelte.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::api::{self, PageSummary};
use crate::screens::workspace::WorkspaceView;
use crate::style::LookExt as _;
use crate::ui::{self, button, dialog, toast};

pub struct TrashView {
    shell: WeakEntity<WorkspaceView>,
    workspace_id: String,
    pub items: Vec<PageSummary>,
    pub loading: bool,
}

impl TrashView {
    pub fn new(shell: WeakEntity<WorkspaceView>, workspace_id: String, cx: &mut Context<Self>) -> Self {
        let mut this = TrashView { shell, workspace_id, items: vec![], loading: true };
        this.load(cx);
        this
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let ws = self.workspace_id.clone();
        ui::spawn_api(cx, move |c| api::trash(c, &ws).unwrap_or_default(), |this: &mut Self, items, cx| {
            this.items = items;
            this.loading = false;
            cx.notify();
        });
    }

    fn restore(&mut self, p: &PageSummary, cx: &mut Context<Self>) {
        let (id, title) = (p.id.clone(), p.title.clone());
        ui::spawn_api(cx, move |c| api::restore_page(c, &id), move |this: &mut Self, res, cx| {
            if let Err(err) = res {
                toast::error(cx, err.message);
            }
            toast::success(cx, format!("Restored “{title}”"));
            this.load(cx);
            let shell = this.shell.clone();
            cx.defer(move |cx| {
                let _ = shell.update(cx, |s, cx| s.reload(cx));
            });
        });
    }

    fn destroy(&mut self, p: &PageSummary, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        let id = p.id.clone();
        dialog::confirm(cx, format!("Permanently delete “{}” and its subpages? This cannot be undone.", p.title), "Delete forever", true, move |_, cx| {
            let _ = me.update(cx, |_, cx| {
                ui::spawn_api(cx, move |c| api::destroy_page(c, &id), |this: &mut Self, res, cx| {
                    if let Err(err) = res {
                        toast::error(cx, err.message);
                    }
                    this.load(cx);
                });
            });
        });
    }
}

impl Render for TrashView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        let items = self.items.clone();
        div().id("trash-scroll").size_full().overflow_y_scroll().child(
            v_flex()
                .max_w(px(760.))
                .mx_auto()
                .px(px(48.))
                .py(px(56.))
                .child(ui::heading("Trash", 30., cx))
                .child(ui::muted("Pages moved to the trash, including their subpages.", cx).mt_2().mb_4())
                .map(|d| {
                    if self.loading {
                        d.child(ui::faint("Loading…", cx))
                    } else if items.is_empty() {
                        d.child(ui::faint("Trash is empty.", cx).py_2())
                    } else {
                        d.children(items.into_iter().enumerate().map(|(ix, pg)| {
                            let (a, b) = (pg.clone(), pg.clone());
                            h_flex()
                                .gap(px(10.))
                                .py_2()
                                .border_b_1()
                                .border_color(p.line)
                                .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(format!("{} {}", pg.icon.clone().unwrap_or("📄".into()), if pg.title.is_empty() { "Untitled" } else { &pg.title })))
                                .child(ui::faint(format!("deleted {}", pg.archived_at.as_deref().map(ui::local_datetime).unwrap_or_default()), cx).text_size(px(13.)))
                                .child(button(("restore", ix), "Restore").small().on_click(cx.listener(move |this, _, _, cx| this.restore(&a, cx))))
                                .child(button(("destroy", ix), "Delete forever").small().danger().on_click(cx.listener(move |this, _, _, cx| this.destroy(&b, cx))))
                        }))
                    }
                }),
        )
    }
}
