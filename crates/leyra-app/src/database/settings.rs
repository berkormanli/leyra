//! The view bar (tabs, add view, Filter / Sort, Automations, New) and the view settings panel
//! (layout, sort, group by, card text, filters, visible properties) of DatabaseSurface.svelte.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit::component::Sizable as _;
use leyra_shared::database::{FILTER_OPS, PropertyType, SortDirection, SortRule, TITLE_KEY, VIEW_TYPES};
use serde_json::Value;

use super::controls::{self, checkbox};
use super::{DatabaseSurface, model};
use crate::style::LookExt as _;
use crate::ui::{self, button};

impl DatabaseSurface {
    pub(crate) fn render_view_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        let editable = self.editable();
        let active = self.active_view().map(|v| v.id.clone());
        let filters = self.active_view().and_then(|v| v.config.filters.as_ref()).map(|f| f.len()).unwrap_or(0);
        h_flex()
            .w_full()
            .flex_none()
            .flex_wrap()
            .justify_between()
            .gap_2()
            .border_b_1()
            .border_color(p.line)
            .mb_2()
            .child(
                h_flex()
                    .gap(px(2.))
                    .flex_wrap()
                    .children(self.views().iter().enumerate().map(|(ix, view)| {
                        if self.renaming_view.as_ref() == Some(&view.id) {
                            return div().w(px(150.)).py_1().child(ui::text_input(&self.view_name).small()).into_any_element();
                        }
                        let on = active.as_ref() == Some(&view.id);
                        let id = view.id.clone();
                        h_flex()
                            .id(("view-tab", ix))
                            .gap(px(6.))
                            .px(px(8.))
                            .py(px(6.))
                            .border_b_2()
                            .text_size(px(14.))
                            .cursor_pointer()
                            .map(|d| if on { d.border_color(p.ink).text_color(p.ink).font_weight(FontWeight::MEDIUM) } else { d.border_color(transparent_black()).text_color(p.ink_soft).hover(|s| s.text_color(p.ink)) })
                            .child(div().text_color(p.ink_faint).child(model::view_icon(&view.kind)))
                            .child(view.name.clone())
                            .children(self.view_peers.iter().filter(|peer| peer.view_id == view.id).map(|peer| {
                                let color = model::parse_hex(&peer.color).map(|(r, g, b)| Hsla::from(Rgba { r, g, b, a: 1. })).unwrap_or(p.accent);
                                let title = crate::screens::presence::here(&peer.name);
                                div()
                                    .id(SharedString::from(format!("view-peer-{}", peer.client_id)))
                                    .size(px(8.))
                                    .rounded_full()
                                    .bg(color)
                                    .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(title.clone()).build(window, cx))
                            }))
                            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                                if ev.click_count() >= 2 {
                                    this.start_rename_view(&id, window, cx);
                                } else {
                                    this.select_view(&id, cx);
                                }
                            }))
                            .into_any_element()
                    }))
                    .when(editable, |d| {
                        d.child(h_flex().gap_1().children(VIEW_TYPES.iter().map(|kind| {
                            let kind = kind.to_string();
                            button(SharedString::from(format!("add-view-{kind}")), format!("+ {kind}"))
                                .small()
                                .ghost()
                                .tooltip(format!("Add {kind} view"))
                                .on_click(cx.listener(move |this, _, _, cx| this.add_view(&kind, cx)))
                        })))
                    }),
            )
            .child(
                h_flex()
                    .gap(px(6.))
                    .pb_1()
                    .when(self.offline, |d| d.child(ui::tag("Offline copy", cx)))
                    .child(
                        button("filter-sort", if filters > 0 { format!("Filter · {filters} / Sort") } else { "Filter / Sort".to_string() })
                            .small()
                            .ghost()
                            .map(|b| if self.show_settings { b.primary() } else { b })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_settings = !this.show_settings;
                                cx.notify();
                            })),
                    )
                    .when(!self.inline, |d| d.child(button("automations", "⚡ Automations").small().ghost().on_click(cx.listener(|this, _, window, cx| this.open_automations(window, cx)))))
                    .when(editable, |d| d.child(button("new-entry", "New").small().primary().on_click(cx.listener(|this, _, _, cx| this.add_entry(Default::default(), cx))))),
            )
    }

    pub(crate) fn render_settings(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        let editable = self.editable();
        let Some(view) = self.active_view().cloned() else { return div().into_any_element() };
        let config = view.config.clone();
        let props = self.properties().to_vec();
        let label = |text: &'static str| div().w(px(80.)).flex_none().text_size(px(13.)).text_color(p.ink_soft).child(text);
        let row = || h_flex().gap_2().flex_wrap().items_center();
        let prop_options = |with_name: bool| {
            let mut o: Vec<(String, String)> = vec![];
            if with_name {
                o.push((TITLE_KEY.to_string(), "Name".to_string()));
            }
            o.extend(props.iter().map(|pr| (pr.id.clone(), pr.name.clone())));
            o
        };
        let dd = &self.dropdowns;

        // Layout
        let layout = row()
            .child(label("Layout"))
            .child(controls::select_box(
                "set-layout",
                &view.kind,
                VIEW_TYPES.iter().map(|t| (t.to_string(), t.to_string())).collect(),
                !editable,
                dd.is_open("set-layout"),
                |this: &mut Self, kind, _, cx| this.change_view_type(&kind, cx),
                cx,
            ))
            .when(editable, |d| {
                let (rename_id, delete_id) = (view.id.clone(), view.id.clone());
                d.child(button("rename-view", "Rename").small().on_click(cx.listener(move |this, _, window, cx| this.start_rename_view(&rename_id, window, cx))))
                    .child(button("delete-view", "Delete view").small().danger().disabled(self.views().len() <= 1).on_click(cx.listener(move |this, _, _, cx| this.delete_view(&delete_id, cx))))
            });

        // Sort
        let first_sort = config.sorts.as_ref().and_then(|s| s.first()).cloned();
        let mut sort_options = vec![(String::new(), "Manual".to_string())];
        sort_options.extend(prop_options(true));
        let sort = row()
            .child(label("Sort"))
            .child(controls::select_box(
                "set-sort",
                first_sort.as_ref().map(|s| s.property_id.as_str()).unwrap_or(""),
                sort_options,
                false,
                dd.is_open("set-sort"),
                |this: &mut Self, id, _, cx| {
                    let direction = this.active_view().and_then(|v| v.config.sorts.as_ref()).and_then(|s| s.first()).map(|s| s.direction).unwrap_or_default();
                    this.patch_config(
                        move |c| {
                            c.sorts = Some(if id.is_empty() { vec![] } else { vec![SortRule { property_id: id, direction }] });
                            c.sort_by = None;
                        },
                        cx,
                    );
                },
                cx,
            ))
            .when_some(first_sort, |d, s| {
                d.child(controls::select_box(
                    "set-dir",
                    if s.direction == SortDirection::Desc { "desc" } else { "asc" },
                    vec![("asc".into(), "Ascending".into()), ("desc".into(), "Descending".into())],
                    false,
                    dd.is_open("set-dir"),
                    |this: &mut Self, dir, _, cx| {
                        this.patch_config(
                            move |c| {
                                if let Some(first) = c.sorts.as_mut().and_then(|s| s.first_mut()) {
                                    first.direction = if dir == "desc" { SortDirection::Desc } else { SortDirection::Asc };
                                }
                            },
                            cx,
                        )
                    },
                    cx,
                ))
            });

        // Group by (board) / card text (gallery)
        let group_row = (view.kind == "board").then(|| {
            let current = self.group_prop().map(|g| g.id.clone()).unwrap_or_default();
            row().child(label("Group by")).child(controls::select_box(
                "set-group",
                &current,
                props.iter().filter(|pr| model::can_group_by(pr.kind)).map(|pr| (pr.id.clone(), pr.name.clone())).collect(),
                false,
                dd.is_open("set-group"),
                |this: &mut Self, id, _, cx| this.patch_config(move |c| c.group_by = Some(id), cx),
                cx,
            ))
        });
        let card_row = (view.kind == "gallery").then(|| {
            let mut options = vec![(String::new(), "None".to_string())];
            options.extend(prop_options(false));
            row().child(label("Card text")).child(controls::select_box(
                "set-card",
                config.description_field.as_deref().unwrap_or(""),
                options,
                false,
                dd.is_open("set-card"),
                |this: &mut Self, id, _, cx| this.patch_config(move |c| c.description_field = Some(id).filter(|s| !s.is_empty()), cx),
                cx,
            ))
        });

        // Filters
        let rules = config.filters.clone().unwrap_or_default();
        let filter_list = v_flex()
            .gap(px(6.))
            .children(rules.iter().enumerate().map(|(i, rule)| {
                let prop = props.iter().find(|pr| pr.id == rule.property_id);
                let value_el: Option<AnyElement> = model::op_takes_value(&rule.op).then(|| match prop {
                    Some(pr) if matches!(pr.kind, PropertyType::Select | PropertyType::MultiSelect) => {
                        let mut options = vec![(String::new(), "—".to_string())];
                        options.extend(pr.config.options().iter().map(|o| (o.id.clone(), o.name.clone())));
                        let current = match &rule.value {
                            Some(Value::String(s)) => s.clone(),
                            _ => String::new(),
                        };
                        let key = format!("f-val-{i}");
                        let open = dd.is_open(&key);
                        controls::select_box(key, &current, options, false, open, move |this: &mut Self, v, _, cx| this.update_filter(i, |r| r.value = Some(Value::String(v)), cx), cx).into_any_element()
                    }
                    _ => match self.filter_inputs.get(i) {
                        Some(input) => div().w(px(180.)).child(ui::text_input(input).small()).into_any_element(),
                        None => div().into_any_element(),
                    },
                });
                let (pk, ok) = (format!("f-prop-{i}"), format!("f-op-{i}"));
                let (p_open, o_open) = (dd.is_open(&pk), dd.is_open(&ok));
                h_flex()
                    .gap(px(6.))
                    .child(controls::select_box(pk, &rule.property_id, prop_options(true), false, p_open, move |this: &mut Self, id, _, cx| this.update_filter(i, |r| r.property_id = id, cx), cx))
                    .child(controls::select_box(
                        ok,
                        &rule.op,
                        FILTER_OPS.iter().map(|op| (op.to_string(), model::op_label(op).to_string())).collect(),
                        false,
                        o_open,
                        move |this: &mut Self, op, _, cx| this.update_filter(i, |r| r.op = op, cx),
                        cx,
                    ))
                    .children(value_el)
                    .child(ui::icon_button(("rm-filter", i), gpui_kit::component::IconName::Close, "Remove filter", cx).on_click(cx.listener(move |this, _, _, cx| this.remove_filter(i, cx))))
            }))
            .child(h_flex().child(button("add-filter", "+ Add filter").small().on_click(cx.listener(|this, _, _, cx| this.add_filter(cx)))));
        let filters = h_flex().gap_2().items_start().child(label("Filters").pt(px(5.))).child(filter_list);

        // Visible properties
        let shown: Vec<String> = model::visible_properties(&props, &config).iter().map(|pr| pr.id.clone()).collect();
        let chips = row().child(label("Properties")).child(h_flex().flex_wrap().gap_3().children(props.iter().enumerate().map(|(ix, pr)| {
            let on = shown.contains(&pr.id);
            let id = pr.id.clone();
            h_flex()
                .id(("prop-chip", ix))
                .gap_1()
                .text_size(px(13.))
                .text_color(p.ink)
                .cursor_pointer()
                .child(checkbox(on, &p))
                .child(pr.name.clone())
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_visible(&id, !on, cx)))
        })));

        v_flex()
            .flex_none()
            .w_full()
            .gap_2()
            .px(px(12.))
            .py(px(10.))
            .mb(px(10.))
            .rounded(px(8.))
            .bg(p.sidebar)
            .child(layout)
            .child(sort)
            .children(group_row)
            .children(card_row)
            .child(filters)
            .child(chips)
            .into_any_element()
    }
}
