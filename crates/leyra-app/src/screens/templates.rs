//! Port of lib/components/TemplatePicker.svelte: built-in and workspace templates; workspace ones
//! can be deleted by editors.

use gpui_kit::component::{Icon, IconName, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::api::{self, Template};
use crate::screens::workspace::WorkspaceView;
use crate::style::LookExt as _;
use crate::ui::{self, button, dialog, toast};

pub struct TemplatePicker {
    shell: WeakEntity<WorkspaceView>,
    workspace_id: String,
    can_edit: bool,
    pub templates: Vec<Template>,
    pub loading: bool,
    focus: FocusHandle,
}

impl TemplatePicker {
    pub fn new(shell: WeakEntity<WorkspaceView>, workspace_id: String, can_edit: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let ws = workspace_id.clone();
        ui::spawn_api(cx, move |c| api::templates(c, &ws).unwrap_or_default(), |this: &mut Self, t, cx| {
            this.templates = t;
            this.loading = false;
            cx.notify();
        });
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        TemplatePicker { shell, workspace_id, can_edit, templates: vec![], loading: true, focus }
    }

    fn close(&self, cx: &mut App) {
        let shell = self.shell.clone();
        cx.defer(move |cx| {
            let _ = shell.update(cx, |s, cx| s.close_templates(cx));
        });
    }

    pub fn pick(&self, t: Template, cx: &mut App) {
        let shell = self.shell.clone();
        cx.defer(move |cx| {
            let _ = shell.update(cx, |s, cx| s.pick_template(t, cx));
        });
    }

    fn remove(&mut self, t: &Template, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        let (ws, id) = (self.workspace_id.clone(), t.id.clone());
        dialog::confirm(cx, format!("Delete template \"{}\"?", t.name), "Delete", true, move |_, cx| {
            let _ = me.update(cx, |_, cx| {
                let removed = id.clone();
                ui::spawn_api(cx, move |c| api::delete_template(c, &ws, &id), move |this: &mut Self, res, cx| {
                    if let Err(err) = res {
                        toast::error(cx, err.message);
                    }
                    this.templates.retain(|x| x.id != removed);
                    cx.notify();
                });
            });
        });
    }
}

impl Render for TemplatePicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        let templates = self.templates.clone();
        let content = v_flex()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    this.close(cx);
                }
            }))
            .px_5()
            .pt_4()
            .pb_5()
            .child(
                h_flex()
                    .justify_between()
                    .child(div().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).child("New page from template"))
                    .child(button("close-templates", "").icon(Icon::new(IconName::Close)).ghost().on_click(cx.listener(|this, _, _, cx| this.close(cx)))),
            )
            .map(|d| {
                if self.loading {
                    d.child(ui::faint("Loading templates…", cx).pt_3())
                } else {
                    d.child(h_flex().id("template-grid").flex_wrap().gap(px(10.)).mt_3().max_h(px(520.)).overflow_y_scroll().children(templates.into_iter().enumerate().map(|(ix, t)| {
                        let pick = t.clone();
                        let rm = t.clone();
                        let desc = if t.description.is_empty() { format!("{} blocks", t.block_count) } else { t.description.clone() };
                        div()
                            .relative()
                            .w(px(214.))
                            .child(
                                v_flex()
                                    .id(("template", ix))
                                    .h_full()
                                    .min_h(px(110.))
                                    .gap_1()
                                    .p_3()
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(p.line)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(p.hover))
                                    .child(div().text_size(px(24.)).child(t.icon.clone().unwrap_or("📄".into())))
                                    .child(div().font_weight(FontWeight::SEMIBOLD).child(t.name.clone()))
                                    .child(div().text_size(px(13.)).text_color(p.ink_soft).child(desc))
                                    .on_click(cx.listener(move |this, _, _, cx| this.pick(pick.clone(), cx))),
                            )
                            .when(!t.builtin && self.can_edit, |d| {
                                d.child(div().absolute().top_1().right_1().child(button(("rm-template", ix), "").icon(Icon::new(IconName::Close)).ghost().small().on_click(cx.listener(move |this, _, _, cx| this.remove(&rm, cx)))))
                            })
                            .when(!t.builtin, |d| d.child(div().absolute().bottom_2().right_2().child(ui::tag("Workspace", cx).text_size(px(11.)))))
                    })))
                }
            });
        let me = cx.entity().downgrade();
        ui::modal(
            "templates",
            720.,
            None,
            move |_, cx| {
                let _ = me.update(cx, |this, cx| this.close(cx));
            },
            content,
            cx,
        )
    }
}
