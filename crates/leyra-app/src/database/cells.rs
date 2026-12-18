//! Cells (port of fields/CellEditor.svelte): how each property type is shown, the inline text
//! editor and the pickers (select, multi-select, relation, person, file), plus the entry drawer
//! and the "New property" form that both the table and the drawer open.

use gpui_kit::component::{Icon, IconName, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit::component::Sizable as _;
use leyra_shared::database::{DbEntry, DbProperty, PROPERTY_TYPES, PropertyType, TITLE_KEY, format_value};
use serde_json::Value;

use super::controls::{self, avatar, checkbox, option_tag, plain_tag};
use super::{DatabaseSurface, Editing, Menu, Place, model, selected_ids};
use crate::style::{LookExt as _, Palette};
use crate::ui::{self, button, chrome};

pub const DRAWER_WIDTH: f32 = 460.;

impl DatabaseSurface {
    /// One cell: the editor when it is open, else the display (click to edit, checkboxes toggle).
    pub(crate) fn render_cell(&self, place: Place, id: impl Into<ElementId>, entry: &DbEntry, prop: &DbProperty, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.look();
        let read_only = !self.editable();
        let editing = self.editing.as_ref().filter(|e| e.place == place && e.entry_id == entry.id && e.prop_id == prop.id).cloned();
        let value = entry.values.get(&prop.id);
        let base = h_flex().id(id).w_full().h_full().min_h(px(30.)).px_2().gap_1().items_center().overflow_hidden().text_size(px(14.)).text_color(p.ink);

        if prop.kind == PropertyType::Checkbox {
            let checked = value == Some(&Value::Bool(true));
            let (entry_id, prop_id) = (entry.id.clone(), prop.id.clone());
            return base
                .child(checkbox(checked, &p))
                .when(!read_only, |d| d.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| this.commit_value(&entry_id, &prop_id, Value::Bool(!checked), cx))))
                .into_any_element();
        }

        if let Some(editing) = editing {
            if !self.is_picker(&editing) {
                return self.text_editor(base, cx).into_any_element();
            }
            let display = self.cell_display(entry, prop, &p);
            return div().relative().w_full().h_full().child(base.child(display)).child(self.picker(&editing, entry, prop, cx)).into_any_element();
        }

        let (entry_id, prop_id) = (entry.id.clone(), prop.id.clone());
        base.child(self.cell_display(entry, prop, &p))
            .when(!read_only, |d| d.cursor_text().on_click(cx.listener(move |this, _, window, cx| this.start_edit(place, &entry_id, &prop_id, window, cx))))
            .into_any_element()
    }

    /// The editable name cell of the table (`.title-btn` / inline input).
    pub(crate) fn render_title_cell(&self, entry: &DbEntry, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.look();
        let base = h_flex().id("title").w_full().h_full().px_2().items_center().overflow_hidden();
        let editing = self.editing.as_ref().is_some_and(|e| e.place == Place::Table && e.entry_id == entry.id && e.prop_id == TITLE_KEY);
        if editing {
            return self.text_editor(base, cx).into_any_element();
        }
        let read_only = !self.editable();
        let entry_id = entry.id.clone();
        let (open_id, delete_id) = (entry.id.clone(), entry.id.clone());
        base.gap_1()
            .child(
                div()
                    .id("title-text")
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .map(|d| if entry.title.is_empty() { d.text_color(p.ink_faint).child("Untitled") } else { d.text_color(p.ink).child(entry.title.clone()) })
                    .when(!read_only, |d| d.cursor_text().on_click(cx.listener(move |this, _, window, cx| this.start_edit(Place::Table, &entry_id, TITLE_KEY, window, cx)))),
            )
            .child(
                h_flex()
                    .gap_1()
                    .invisible()
                    .group_hover("db-row", |s| s.visible())
                    .child(button("open", "Open").small().on_click(cx.listener(move |this, _, _, cx| this.open_entry(&open_id, cx))))
                    .when(!read_only, |d| d.child(ui::icon_button("delete", IconName::Close, "Delete row", cx).on_click(cx.listener(move |this, _, _, cx| this.delete_entry(&delete_id, cx))))),
            )
            .into_any_element()
    }

    /// The shared text input in a cell: Enter or a click elsewhere saves, Escape cancels.
    fn text_editor(&self, base: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = *cx.look();
        base.px_0()
            .border_1()
            .border_color(p.accent)
            .bg(p.surface)
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    this.cancel_edit(cx);
                    cx.stop_propagation();
                }
            }))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.commit_edit(cx)))
            .child(ui::text_input(&self.cell_input).appearance(false).w_full().text_size(px(14.)))
    }

    /// What a cell shows when it isn't being edited.
    pub(crate) fn cell_display(&self, entry: &DbEntry, prop: &DbProperty, p: &Palette) -> AnyElement {
        let value = entry.values.get(&prop.id);
        let row = h_flex().gap_1().min_w_0().overflow_hidden();
        match prop.kind {
            PropertyType::Select | PropertyType::MultiSelect => {
                let options = prop.config.options();
                row.children(selected_ids(value).into_iter().filter_map(|id| {
                    let ix = options.iter().position(|o| o.id == id)?;
                    let o = &options[ix];
                    Some(option_tag(o.name.clone(), &model::option_color(o.color.as_deref(), ix), p))
                }))
                .into_any_element()
            }
            PropertyType::Url => match value.and_then(Value::as_str).filter(|s| !s.is_empty()) {
                Some(url) => {
                    let target = url.to_string();
                    row.child(
                        div()
                            .id("url")
                            .truncate()
                            .text_color(p.ink)
                            .underline()
                            .cursor_pointer()
                            .child(url.to_string())
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                cx.open_url(&target);
                            }),
                    )
                    .into_any_element()
                }
                None => row.into_any_element(),
            },
            PropertyType::Relation => row
                .children(selected_ids(value).into_iter().map(|id| plain_tag(format!("↗ {}", self.relation_title(prop, &id).unwrap_or_else(|| "…".into())), p)))
                .into_any_element(),
            PropertyType::User => {
                let id = value.and_then(Value::as_str).unwrap_or_default();
                match self.members.iter().find(|m| m.user_id == id) {
                    Some(m) => {
                        let name = m.name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| m.email.clone());
                        row.gap(px(6.)).child(avatar(&name, p)).child(div().truncate().child(name)).into_any_element()
                    }
                    None => row.into_any_element(),
                }
            }
            PropertyType::File => {
                let id = value.and_then(Value::as_str).unwrap_or_default();
                if id.is_empty() {
                    return row.into_any_element();
                }
                let name = self.files.iter().find(|f| f.id == id).map(|f| f.name.clone()).unwrap_or_else(|| id.to_string());
                row.child(plain_tag(format!("📎 {name}"), p)).into_any_element()
            }
            PropertyType::Date => row.child(div().truncate().text_color(p.ink_soft).child(model::nice_date(&format_value(Some(prop), value)))).into_any_element(),
            PropertyType::Number => row.child(div().truncate().child(format_value(Some(prop), value))).into_any_element(),
            _ => row.child(div().truncate().child(format_value(Some(prop), value))).into_any_element(),
        }
    }

    /// The popover of a picker cell (`.popover.options`).
    fn picker(&self, editing: &Editing, entry: &DbEntry, prop: &DbProperty, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.look();
        let query = ui::value(&self.option_query, cx).to_lowercase();
        let selected = selected_ids(entry.values.get(&prop.id));
        let mut items: Vec<AnyElement> = vec![];
        let check = |on: bool| div().ml_auto().when(on, |d| d.child(Icon::new(IconName::Check).size_3p5().text_color(p.accent)));
        match prop.kind {
            PropertyType::Select | PropertyType::MultiSelect => {
                let options = prop.config.options();
                for (ix, o) in options.iter().enumerate().filter(|(_, o)| o.name.to_lowercase().contains(&query)) {
                    let (target, id) = (editing.clone(), o.id.clone());
                    items.push(
                        ui::menu_item(("opt", ix), "", cx)
                            .child(option_tag(o.name.clone(), &model::option_color(o.color.as_deref(), ix), &p))
                            .child(check(selected.contains(&o.id)))
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle_option(&target, &id, cx)))
                            .into_any_element(),
                    );
                }
                let typed = ui::value(&self.option_query, cx).trim().to_string();
                if !typed.is_empty() && !options.iter().any(|o| o.name.to_lowercase() == typed.to_lowercase()) {
                    let prop_id = prop.id.clone();
                    let name = typed.clone();
                    items.push(
                        ui::menu_item("create-opt", "Create", cx)
                            .child(plain_tag(typed, &p))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                ui::set_value(&this.option_query, "", window, cx);
                                this.add_option(&prop_id, name.clone(), true, cx);
                            }))
                            .into_any_element(),
                    );
                }
            }
            PropertyType::Relation => {
                let choices: Vec<(String, String)> = self.relation_choices(prop).into_iter().filter(|(_, t)| t.to_lowercase().contains(&query)).take(30).collect();
                if choices.is_empty() {
                    items.push(div().px_2().py_1p5().text_size(px(13.)).text_color(p.ink_faint).child("No entries").into_any_element());
                }
                for (ix, (id, title)) in choices.into_iter().enumerate() {
                    let target = editing.clone();
                    let on = selected.contains(&id);
                    items.push(
                        ui::menu_item(("rel", ix), if title.is_empty() { "Untitled".to_string() } else { title }, cx)
                            .child(check(on))
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle_option(&target, &id, cx)))
                            .into_any_element(),
                    );
                }
            }
            PropertyType::Date => return self.date_picker(editing, entry, prop, cx).into_any_element(),
            PropertyType::User => {
                let current = entry.values.get(&prop.id).and_then(Value::as_str).unwrap_or_default().to_string();
                let none = editing.clone();
                items.push(ui::menu_item("user-none", "—", cx).on_click(cx.listener(move |this, _, _, cx| this.toggle_option(&none, "", cx))).into_any_element());
                for (ix, m) in self.members.iter().enumerate() {
                    let name = m.name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| m.email.clone());
                    if !name.to_lowercase().contains(&query) && !m.email.to_lowercase().contains(&query) {
                        continue;
                    }
                    let (target, id) = (editing.clone(), m.user_id.clone());
                    items.push(
                        ui::menu_item(("user", ix), "", cx)
                            .child(avatar(&name, &p))
                            .child(name)
                            .child(check(m.user_id == current))
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle_option(&target, &id, cx)))
                            .into_any_element(),
                    );
                }
            }
            _ => {
                let current = entry.values.get(&prop.id).and_then(Value::as_str).unwrap_or_default().to_string();
                let none = editing.clone();
                items.push(ui::menu_item("file-none", "—", cx).on_click(cx.listener(move |this, _, _, cx| this.toggle_option(&none, "", cx))).into_any_element());
                if self.files.is_empty() {
                    items.push(div().px_2().py_1p5().text_size(px(13.)).text_color(p.ink_faint).child("No files in this workspace").into_any_element());
                }
                for (ix, f) in self.files.iter().enumerate().filter(|(_, f)| f.name.to_lowercase().contains(&query)) {
                    let (target, id) = (editing.clone(), f.id.clone());
                    items.push(
                        ui::menu_item(("file", ix), format!("📎 {}", f.name), cx)
                            .child(check(f.id == current))
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle_option(&target, &id, cx)))
                            .into_any_element(),
                    );
                }
            }
        }
        deferred(
            anchored().snap_to_window_with_margin(px(8.)).child(
                ui::popover(cx)
                    .id("picker")
                    .w(px(260.))
                    .max_h(px(320.))
                    .overflow_y_scroll()
                    .gap(px(2.))
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| this.cancel_edit(cx)))
                    .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                        if ev.keystroke.key == "escape" {
                            this.cancel_edit(cx);
                            cx.stop_propagation();
                        }
                    }))
                    .child(div().mb_1().child(ui::text_input(&self.option_query).small()))
                    .children(items)
                    .child(ui::menu_item("done", "Done", cx).text_color(p.ink_faint).on_click(cx.listener(|this, _, _, cx| this.cancel_edit(cx)))),
            ),
        )
        .with_priority(2)
        .into_any_element()
    }

    /// The date popover (the web's `<input type="date">`): a typed YYYY-MM-DD field (Enter saves)
    /// and a month calendar; Today and Clear below.
    fn date_picker(&self, editing: &Editing, entry: &DbEntry, prop: &DbProperty, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        let (year, month) = self.date_month;
        let current = entry.values.get(&prop.id).and_then(Value::as_str).and_then(model::parse_day);
        let today = model::today();
        let nav = |id: &'static str, icon: IconName, delta: i32, cx: &mut Context<Self>| {
            div()
                .id(id)
                .size(px(26.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .cursor_pointer()
                .hover(|s| s.bg(p.hover))
                .child(Icon::new(icon).size_3p5().text_color(p.ink_soft))
                .on_click(cx.listener(move |this, _, _, cx| this.shift_date_month(delta, cx)))
        };
        let header = h_flex()
            .items_center()
            .justify_between()
            .child(nav("prev-month", IconName::ChevronLeft, -1, cx))
            .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(p.ink).child(model::month_title(year, month)))
            .child(nav("next-month", IconName::ChevronRight, 1, cx));
        let weekdays = h_flex().children(["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"].map(|d| {
            div().w(px(32.)).text_center().text_size(px(11.)).text_color(p.ink_faint).child(d)
        }));
        let weeks = self.month_weeks(year, month, current, today, editing, &p, cx);
        let (today_target, clear_target) = (editing.clone(), editing.clone());
        let today_str = today.format("%Y-%m-%d").to_string();
        deferred(
            anchored().snap_to_window_with_margin(px(8.)).child(
                ui::popover(cx)
                    .id("date-picker")
                    .w(px(252.))
                    .gap(px(4.))
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| this.cancel_edit(cx)))
                    .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| match ev.keystroke.key.as_str() {
                        "escape" => {
                            this.cancel_edit(cx);
                            cx.stop_propagation();
                        }
                        "enter" => {
                            if let Some(editing) = this.editing.clone() {
                                let typed = ui::value(&this.option_query, cx);
                                this.commit_date(&editing, &typed, cx);
                            }
                            cx.stop_propagation();
                        }
                        _ => {}
                    }))
                    .child(div().mb_1().child(ui::text_input(&self.option_query).small()))
                    .child(header)
                    .child(weekdays)
                    .children(weeks)
                    .child(
                        h_flex()
                            .mt_1()
                            .justify_between()
                            .child(ui::menu_item("date-today", "Today", cx).w_auto().on_click(cx.listener(move |this, _, _, cx| this.commit_date(&today_target, &today_str, cx))))
                            .child(ui::menu_item("date-clear", "Clear", cx).w_auto().text_color(p.ink_faint).on_click(cx.listener(move |this, _, _, cx| this.commit_date(&clear_target, "", cx)))),
                    ),
            ),
        )
        .with_priority(2)
    }

    #[allow(clippy::too_many_arguments)]
    fn month_weeks(&self, year: i32, month: u32, current: Option<(i32, u32, u32)>, today: chrono::NaiveDate, editing: &Editing, p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        use chrono::Datelike as _;
        model::month_grid(year, month)
            .into_iter()
            .enumerate()
            .map(|(w, week)| {
                h_flex()
                    .children(week.into_iter().enumerate().map(|(d, day)| {
                        let in_month = day.month() == month;
                        let selected = current == Some((day.year(), day.month(), day.day()));
                        let target = editing.clone();
                        let value = day.format("%Y-%m-%d").to_string();
                        div()
                            .id(("day", w * 7 + d))
                            .size(px(32.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .cursor_pointer()
                            .text_size(px(13.))
                            .map(|s| match (selected, in_month) {
                                (true, _) => s.bg(p.accent).text_color(p.accent_ink).font_weight(FontWeight::MEDIUM),
                                (false, true) => s.text_color(p.ink).hover(|h| h.bg(p.hover)),
                                (false, false) => s.text_color(p.ink_faint).hover(|h| h.bg(p.hover)),
                            })
                            .when(day == today && !selected, |s| s.border_1().border_color(p.accent))
                            .child(day.day().to_string())
                            .on_click(cx.listener(move |this, _, _, cx| this.commit_date(&target, &value, cx)))
                    }))
                    .into_any_element()
            })
            .collect()
    }

    // ---- "New property" ------------------------------------------------------------------------

    pub(crate) fn render_add_property(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let type_open = self.dropdowns.is_open("new-prop-type");
        let options: Vec<(String, String)> = PROPERTY_TYPES.iter().map(|t| (t.to_string(), model::property_label_str(t).to_string())).collect();
        ui::popover(cx)
            .id("add-prop")
            .w(px(240.))
            .p_2()
            .gap(px(6.))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                if this.dropdowns.open.is_none() {
                    this.menu = None;
                    cx.notify();
                }
            }))
            .child(ui::menu_label("New property", cx).px_0())
            .child(ui::text_input(&self.new_prop_name).small())
            .child(controls::select_box("new-prop-type", &self.new_prop_type, options, false, type_open, |this: &mut Self, v, _, _| this.new_prop_type = v, cx))
            .child(button("add-prop-submit", "Add property").primary().full().on_click(cx.listener(|this, _, _, cx| this.create_property(cx))))
    }

    // ---- entry drawer --------------------------------------------------------------------------

    pub(crate) fn render_drawer(&self, entry_id: &str, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        let editable = self.editable();
        let viewport = window.viewport_size();
        let top = px(chrome::BAR_HEIGHT);
        let width = px(DRAWER_WIDTH).min(viewport.width);
        let entry = self.entry(entry_id).cloned().unwrap_or_default();
        let delete_id = entry.id.clone();
        let add_open = self.menu == Some(Menu::AddProperty(Place::Drawer));
        deferred(
            anchored().position_mode(AnchoredPositionMode::Window).position(point(viewport.width - width, top)).child(
                v_flex()
                    .id("entry-drawer")
                    .w(width)
                    .h(viewport.height - top)
                    .occlude()
                    .child(ui::occluder())
                    .bg(p.surface)
                    .border_l_1()
                    .border_t_1()
                    .border_color(p.line)
                    .shadow_xl()
                    .px(px(24.))
                    .py(px(12.))
                    .overflow_y_scroll()
                    .child(
                        h_flex()
                            .justify_between()
                            .child(ui::icon_button("drawer-close", IconName::Close, "Close", cx).on_click(cx.listener(|this, _, _, cx| this.close_entry(cx))))
                            .when(editable, |d| d.child(button("drawer-delete", "Delete").small().danger().on_click(cx.listener(move |this, _, _, cx| this.delete_entry(&delete_id, cx))))),
                    )
                    .child(
                        div().my(px(12.)).child(
                            ui::text_input(&self.entry_title).appearance(false).disabled(!editable).text_size(px(28.)).line_height(px(38.)).h(px(44.)).font_weight(FontWeight::BOLD).font_family(p.title_font),
                        ),
                    )
                    .child(v_flex().gap(px(2.)).children(self.properties().iter().enumerate().map(|(ix, prop)| {
                        h_flex()
                            .gap_2()
                            .min_h(px(34.))
                            .child(div().w(px(120.)).flex_none().truncate().text_size(px(14.)).text_color(p.ink_soft).child(prop.name.clone()))
                            .child(div().flex_1().min_w_0().rounded(px(4.)).hover(|s| s.bg(p.hover)).child(self.render_cell(Place::Drawer, ("drawer-cell", ix), &entry, prop, cx)))
                    })))
                    .when(editable, |d| {
                        d.child(
                            h_flex()
                                .relative()
                                .mt_3()
                                .child(button("drawer-add-prop", "+ Add a property").small().on_click(cx.listener(|this, _, window, cx| this.open_add_property(Place::Drawer, window, cx))))
                                .when(add_open, |d| d.child(deferred(anchored().snap_to_window_with_margin(px(8.)).child(div().mt(px(30.)).child(self.render_add_property(cx)))).with_priority(3))),
                        )
                    }),
            ),
        )
        .with_priority(2)
    }
}
