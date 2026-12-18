//! Automations panel (port of AutomationsPanel.svelte): list, enable/disable, delete, recent
//! runs, and the "New automation" form (one condition, one action; the API accepts several).

use std::collections::HashMap;

use gpui_kit::component::input::InputState;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit::component::Sizable as _;
use leyra_shared::automations::{AutomationAction, AutomationTrigger};
use leyra_shared::database::{DbProperty, FILTER_OPS, FilterRule, TITLE_KEY};
use serde_json::{Value, json};

use super::DatabaseSurface;
use super::controls::{self, Dropdowns, HasDropdowns, checkbox};
use super::model;
use crate::api::{self, Automation, AutomationRun, Member};
use crate::style::LookExt as _;
use crate::ui::{self, button, chrome, dialog, toast};

pub const PANEL_WIDTH: f32 = 400.;

/// What a browser says for an empty `<select required>` on submit.
const REQUIRED: &str = "Please select an item in the list.";

pub struct AutomationsPanel {
    surface: WeakEntity<DatabaseSurface>,
    db_id: String,
    pub properties: Vec<DbProperty>,
    pub editable: bool,
    pub automations: Vec<Automation>,
    pub loaded: bool,
    pub members: Vec<Member>,
    pub runs: HashMap<String, Vec<AutomationRun>>,
    pub creating: bool,
    /// The required select left empty on submit (`<select required>`): "a-prop" or "a-user".
    pub invalid: Option<&'static str>,
    dropdowns: Dropdowns,

    // form state
    pub name: Entity<InputState>,
    pub event: String,
    pub watch: String,
    pub cond_prop: String,
    pub cond_op: String,
    pub cond_value: Entity<InputState>,
    pub action_type: String,
    pub action_prop: String,
    pub action_value: Entity<InputState>,
    pub page_title: Entity<InputState>,
    pub email_user: String,
    pub email_subject: Entity<InputState>,
}

impl HasDropdowns for AutomationsPanel {
    fn dropdowns(&mut self) -> &mut Dropdowns {
        &mut self.dropdowns
    }
}

impl AutomationsPanel {
    pub fn new(surface: WeakEntity<DatabaseSurface>, db_id: String, workspace_id: String, properties: Vec<DbProperty>, editable: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = ui::input_state("e.g. Default status", window, cx);
        let cond_value = ui::input_state("value (option name, number…)", window, cx);
        let action_value = ui::input_state("value (option name, number, true/false…)", window, cx);
        let page_title = ui::input_state("Title, e.g. Follow-up: {{title}}", window, cx);
        ui::set_value(&page_title, "Follow-up: {{title}}", window, cx);
        let email_subject = ui::input_state("Subject", window, cx);
        ui::set_value(&email_subject, "{{title}} needs attention", window, cx);
        let mut this = AutomationsPanel {
            surface,
            db_id,
            properties,
            editable,
            automations: vec![],
            loaded: false,
            members: vec![],
            runs: HashMap::new(),
            creating: false,
            invalid: None,
            dropdowns: Dropdowns::default(),
            name,
            event: "entry.created".into(),
            watch: String::new(),
            cond_prop: String::new(),
            cond_op: "equals".into(),
            cond_value,
            action_type: "set_property".into(),
            action_prop: String::new(),
            action_value,
            page_title,
            email_user: String::new(),
            email_subject,
        };
        this.load(cx);
        ui::spawn_api(cx, move |c| api::members(c, &workspace_id).unwrap_or_default(), |this: &mut Self, members, cx| {
            this.members = members;
            cx.notify();
        });
        this
    }

    pub fn load(&mut self, cx: &mut Context<Self>) {
        let db = self.db_id.clone();
        ui::spawn_api(cx, move |c| api::automations(c, &db).unwrap_or_default(), |this: &mut Self, list, cx| {
            this.automations = list;
            this.loaded = true;
            cx.notify();
        });
    }

    pub fn toggle(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(a) = self.automations.iter().find(|a| a.id == id) else { return };
        let (id, enabled) = (a.id.clone(), !a.enabled);
        ui::spawn_api(cx, move |c| api::update_automation(c, &id, json!({ "enabled": enabled })), |this: &mut Self, res, cx| {
            if let Err(err) = res {
                toast::error(cx, err.message);
            }
            this.load(cx);
        });
    }

    pub fn remove(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(a) = self.automations.iter().find(|a| a.id == id) else { return };
        let me = cx.entity().downgrade();
        let id = a.id.clone();
        dialog::confirm(cx, format!("Delete automation “{}”?", a.name), "Delete", true, move |_, cx| {
            let _ = me.update(cx, |_, cx| {
                ui::spawn_api(cx, move |c| api::remove_automation(c, &id), |this: &mut Self, res, cx| {
                    if let Err(err) = res {
                        toast::error(cx, err.message);
                    }
                    this.load(cx);
                });
            });
        });
    }

    pub fn show_runs(&mut self, id: &str, cx: &mut Context<Self>) {
        let id = id.to_string();
        let key = id.clone();
        ui::spawn_api(cx, move |c| api::automation_runs(c, &id).unwrap_or_default(), move |this: &mut Self, runs, cx| {
            this.runs.insert(key, runs);
            cx.notify();
        });
    }

    /// The form as the request body parts (`create` in AutomationsPanel.svelte).
    pub fn form(&self, cx: &App) -> (String, AutomationTrigger, AutomationAction) {
        let action = match self.action_type.as_str() {
            "set_property" => AutomationAction::SetProperty { property_id: self.action_prop.clone(), value: model::action_value(&ui::value(&self.action_value, cx)) },
            "create_page" => AutomationAction::CreatePage { title: ui::value(&self.page_title, cx), parent_id: None },
            _ => AutomationAction::SendEmail { user_id: self.email_user.clone(), subject: ui::value(&self.email_subject, cx), body: None },
        };
        let trigger = AutomationTrigger {
            event: self.event.clone(),
            watch: (self.event == "entry.updated" && !self.watch.is_empty()).then(|| vec![self.watch.clone()]),
            conditions: (!self.cond_prop.is_empty()).then(|| vec![FilterRule { property_id: self.cond_prop.clone(), op: self.cond_op.clone(), value: Some(Value::String(ui::value(&self.cond_value, cx))) }]),
        };
        let name = ui::value(&self.name, cx);
        (if name.is_empty() { "Automation".into() } else { name }, trigger, action)
    }

    /// The form's own validation: the action's property / member select is `required`.
    pub fn missing_field(&self) -> Option<&'static str> {
        match self.action_type.as_str() {
            "set_property" if self.action_prop.is_empty() => Some("a-prop"),
            "send_email" if self.email_user.is_empty() => Some("a-user"),
            _ => None,
        }
    }

    pub fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.invalid = self.missing_field();
        if self.invalid.is_some() {
            cx.notify();
            return;
        }
        let (name, trigger, action) = self.form(cx);
        let db = self.db_id.clone();
        ui::spawn_api_in(window, cx, move |c| api::create_automation(c, &db, &name, &trigger, &[action], None), |this: &mut Self, res, window, cx| match res {
            Ok(_) => {
                this.creating = false;
                ui::set_value(&this.name, "", window, cx);
                this.load(cx);
                toast::success(cx, "Automation created");
            }
            Err(err) => {
                let details = err.details.as_ref().and_then(|d| d.as_array()).map(|l| l.iter().map(leyra_shared::database::js::value_to_string).collect::<Vec<_>>().join("; "));
                toast::error(cx, details.unwrap_or(err.message));
            }
        });
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        let surface = self.surface.clone();
        cx.defer(move |cx| {
            let _ = surface.update(cx, |s, cx| s.close_automations(cx));
        });
    }
}

/// The panel on the right edge of the window (`.panel`, position fixed in the web app).
pub fn panel_frame(panel: Entity<AutomationsPanel>, window: &mut Window, _: &mut App) -> impl IntoElement {
    let viewport = window.viewport_size();
    let top = px(chrome::BAR_HEIGHT);
    let width = px(PANEL_WIDTH).min(viewport.width);
    deferred(anchored().position_mode(AnchoredPositionMode::Window).position(point(viewport.width - width, top)).child(div().w(width).h(viewport.height - top).child(ui::occluder()).child(panel))).with_priority(2)
}

impl Render for AutomationsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        let props = self.properties.clone();
        let small = |text: String| div().text_size(px(13.)).text_color(p.ink).child(text);
        let prop_choices = |with_name: bool| {
            let mut o: Vec<(String, String)> = vec![];
            if with_name {
                o.push((TITLE_KEY.to_string(), "Name".to_string()));
            }
            o.extend(props.iter().map(|pr| (pr.id.clone(), pr.name.clone())));
            o
        };
        let list = self.automations.iter().enumerate().map(|(ix, a)| {
            let (toggle_id, runs_id, remove_id) = (a.id.clone(), a.id.clone(), a.id.clone());
            let runs = self.runs.get(&a.id);
            v_flex()
                .id(("automation", ix))
                .gap_1()
                .px(px(10.))
                .py(px(8.))
                .rounded(px(8.))
                .border_1()
                .border_color(p.line)
                .when(!a.enabled, |d| d.opacity(0.6))
                .child(
                    h_flex()
                        .justify_between()
                        .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child(a.name.clone()))
                        .when(self.editable, |d| {
                            d.child(
                                h_flex()
                                    .id(("toggle", ix))
                                    .gap_1()
                                    .text_size(px(12.))
                                    .cursor_pointer()
                                    .child(checkbox(a.enabled, &p))
                                    .child("on")
                                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(&toggle_id, cx))),
                            )
                        }),
                )
                .child(small(model::describe_trigger(&a.trigger, &props)))
                .child(v_flex().pl(px(18.)).children(a.actions.iter().map(|action| small(format!("• {}", model::describe_action(action, &props, &self.members))))))
                .child(
                    h_flex()
                        .justify_between()
                        .child(button(("runs", ix), "Recent runs").small().ghost().on_click(cx.listener(move |this, _, _, cx| this.show_runs(&runs_id, cx))))
                        .when(self.editable, |d| d.child(button(("remove", ix), "Delete").small().ghost().danger().on_click(cx.listener(move |this, _, _, cx| this.remove(&remove_id, cx))))),
                )
                .when_some(runs, |d, runs| {
                    d.child(
                        v_flex()
                            .pl(px(18.))
                            .when(runs.is_empty(), |d| d.child(div().text_size(px(13.)).text_color(p.ink_faint).child("No runs yet")))
                            .children(runs.iter().map(|r| {
                                let text = format!("{} · {}{}", ui::local_datetime(&r.created_at), r.status, r.error.as_ref().map(|e| format!(" — {e}")).unwrap_or_default());
                                div().text_size(px(13.)).text_color(if r.status == "error" { p.danger } else { p.ink }).child(text)
                            })),
                    )
                })
        }).collect::<Vec<_>>();

        let form = self.editable.then(|| {
            if !self.creating {
                return div().child(button("new-automation", "+ New automation").small().on_click(cx.listener(|this, _, _, cx| {
                    this.creating = true;
                    cx.notify();
                })));
            }
            let dd = &self.dropdowns;
            let label = |text: &'static str| div().text_size(px(13.)).text_color(p.ink_soft).child(text);
            let fieldset = |legend: &'static str| v_flex().gap(px(6.)).p_2().rounded(px(8.)).border_1().border_color(p.line).child(div().text_size(px(12.)).text_color(p.ink_soft).child(legend));
            let mut watch_options = vec![(String::new(), "any property".to_string())];
            watch_options.extend(prop_choices(true));
            let mut cond_options = vec![(String::new(), "always".to_string())];
            cond_options.extend(prop_choices(true));
            let mut action_props = vec![(String::new(), "Property…".to_string())];
            action_props.extend(prop_choices(false));
            let mut member_options = vec![(String::new(), "Member…".to_string())];
            member_options.extend(self.members.iter().map(|m| (m.user_id.clone(), m.name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| m.email.clone()))));
            v_flex()
                .gap_2()
                .child(v_flex().gap_0p5().child(label("Name")).child(ui::text_input(&self.name).small()))
                .child(
                    v_flex().gap_0p5().child(label("When")).child(controls::select_box(
                        "a-event",
                        &self.event,
                        vec![("entry.created".into(), "an entry is created".into()), ("entry.updated".into(), "an entry is updated".into())],
                        false,
                        dd.is_open("a-event"),
                        |this: &mut Self, v, _, _| this.event = v,
                        cx,
                    )),
                )
                .when(self.event == "entry.updated", |d| {
                    d.child(v_flex().gap_0p5().child(label("Only when this changes")).child(controls::select_box("a-watch", &self.watch, watch_options, false, dd.is_open("a-watch"), |this: &mut Self, v, _, _| this.watch = v, cx)))
                })
                .child(
                    fieldset("If (optional)")
                        .child(controls::select_box("a-cond", &self.cond_prop, cond_options, false, dd.is_open("a-cond"), |this: &mut Self, v, _, _| this.cond_prop = v, cx))
                        .when(!self.cond_prop.is_empty(), |d| {
                            d.child(controls::select_box(
                                "a-op",
                                &self.cond_op,
                                FILTER_OPS.iter().map(|op| (op.to_string(), model::op_words(op))).collect(),
                                false,
                                dd.is_open("a-op"),
                                |this: &mut Self, v, _, _| this.cond_op = v,
                                cx,
                            ))
                            .child(ui::text_input(&self.cond_value).small())
                        }),
                )
                .child(
                    fieldset("Then")
                        .child(controls::select_box(
                            "a-action",
                            &self.action_type,
                            vec![("set_property".into(), "Set a property".into()), ("create_page".into(), "Create a page".into()), ("send_email".into(), "Email a member".into())],
                            false,
                            dd.is_open("a-action"),
                            |this: &mut Self, v, _, _| {
                                this.action_type = v;
                                this.invalid = None;
                            },
                            cx,
                        ))
                        .map(|d| match self.action_type.as_str() {
                            "set_property" => d
                                .child(controls::select_box("a-prop", &self.action_prop, action_props, false, dd.is_open("a-prop"), |this: &mut Self, v, _, _| {
                                    this.action_prop = v;
                                    this.invalid = None;
                                }, cx))
                                .when(self.invalid == Some("a-prop"), |d| d.child(ui::error_text(REQUIRED, cx).text_size(px(13.))))
                                .child(ui::text_input(&self.action_value).small()),
                            "create_page" => d.child(ui::text_input(&self.page_title).small()),
                            _ => d
                                .child(controls::select_box("a-user", &self.email_user, member_options, false, dd.is_open("a-user"), |this: &mut Self, v, _, _| {
                                    this.email_user = v;
                                    this.invalid = None;
                                }, cx))
                                .when(self.invalid == Some("a-user"), |d| d.child(ui::error_text(REQUIRED, cx).text_size(px(13.))))
                                .child(ui::text_input(&self.email_subject).small()),
                        })
                        .child(div().text_size(px(13.)).text_color(p.ink_faint).child("Use {{title}} or {{Property name}} in text.")),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(button("create-automation", "Create automation").small().primary().on_click(cx.listener(|this, _, window, cx| this.create(window, cx))))
                        .child(button("cancel-automation", "Cancel").small().on_click(cx.listener(|this, _, _, cx| {
                            this.creating = false;
                            cx.notify();
                        }))),
                )
        });

        v_flex()
            .id("automations-panel")
            .size_full()
            .occlude()
            .bg(p.surface)
            .border_l_1()
            .border_t_1()
            .border_color(p.line)
            .shadow_xl()
            .px_4()
            .py_3()
            .gap(px(10.))
            .overflow_y_scroll()
            .text_color(p.ink)
            .child(
                h_flex()
                    .justify_between()
                    .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child("⚡ Automations"))
                    .child(ui::icon_button("close-automations", gpui_kit::component::IconName::Close, "Close", cx).on_click(cx.listener(|this, _, _, cx| this.close(cx)))),
            )
            .child(div().text_size(px(13.)).text_color(p.ink_faint).child("Run actions automatically when entries are created or change."))
            .children(list)
            .when(self.loaded && self.automations.is_empty(), |d| d.child(div().text_size(px(14.)).text_color(p.ink_faint).child("No automations yet.")))
            .children(form)
    }
}
