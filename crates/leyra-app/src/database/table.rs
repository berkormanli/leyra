//! Table view (port of views/TableView.svelte): a header with the column menus, a virtualized body
//! (`uniform_list`, only the visible rows are drawn), "+ New" at the end. Columns can be dragged
//! to reorder them.

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit::component::Sizable as _;
use leyra_shared::database::{DbProperty, PROPERTY_TYPES, PropertyType, SortDirection, TITLE_KEY};

use super::controls;
use super::{DatabaseSurface, Menu, Place, model};
use crate::style::LookExt as _;
use crate::ui;

pub const ROW_HEIGHT: f32 = 36.;
const HEAD_HEIGHT: f32 = 34.;
const TITLE_WIDTH: f32 = 280.;
const ADD_WIDTH: f32 = 44.;
/// Rows an inline (embedded) table shows before it scrolls.
const INLINE_ROWS: usize = 10;

pub fn column_width(kind: PropertyType, compact: bool) -> f32 {
    let w: f32 = match kind {
        PropertyType::Checkbox => 110.,
        PropertyType::Number => 130.,
        PropertyType::Date => 150.,
        PropertyType::Url | PropertyType::Relation | PropertyType::MultiSelect => 210.,
        _ => 180.,
    };
    if compact { w.min(150.) } else { w }
}

/// A column header being dragged.
#[derive(Clone)]
pub struct DraggedColumn {
    pub id: String,
    pub name: String,
}

impl Render for DraggedColumn {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        div().px_2().py_1().rounded(px(6.)).bg(p.surface).border_1().border_color(p.line).shadow_md().text_size(px(13.)).text_color(p.ink).child(self.name.clone()).relative().child(crate::ui::occluder())
    }
}

impl DatabaseSurface {
    fn shown_props(&self) -> Vec<DbProperty> {
        let config = self.active_view().map(|v| v.config.clone()).unwrap_or_default();
        model::visible_properties(self.properties(), &config).into_iter().cloned().collect()
    }

    pub(crate) fn render_table(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        let editable = self.editable();
        let props = self.shown_props();
        let compact = self.inline;
        let total = TITLE_WIDTH + props.iter().map(|pr| column_width(pr.kind, compact)).sum::<f32>() + if editable { ADD_WIDTH } else { 0. };
        let count = self.rows.len() + 1;
        let list = uniform_list("db-rows", count, cx.processor(|this, range: std::ops::Range<usize>, _, cx| this.render_rows(range, cx))).track_scroll(&self.scroll).w_full();
        let body_height = (count.min(INLINE_ROWS) as f32) * ROW_HEIGHT;
        let inline = self.inline;
        div()
            .id("db-table")
            .relative()
            .w_full()
            .when(!inline, |d| d.h_full())
            .child(
                div()
                    .id("db-table-x")
                    .size_full()
                    .child(
                        v_flex()
                            .w(px(total))
                            .min_w_full()
                            .when(!inline, |d| d.h_full())
                            .border_t_1()
                            .border_color(p.line)
                            .child(self.render_head(&props, editable, compact, cx))
                            .child(list.map(|l| if inline { l.h(px(body_height)) } else { l.flex_1() })),
                    )
                    .overflow_x_scrollbar(),
            )
            .vertical_scrollbar(&self.scroll)
    }

    fn render_head(&self, props: &[DbProperty], editable: bool, compact: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        let head_cell = |id: ElementId, width: f32| {
            h_flex()
                .id(id)
                .relative()
                .flex_none()
                .w(px(width))
                .h_full()
                .px_2()
                .gap(px(6.))
                .border_r_1()
                .border_color(p.line)
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.ink_soft)
                .cursor_pointer()
                .hover(|s| s.bg(p.hover))
        };
        let glyph = |text: &str| div().flex_none().w(px(16.)).text_size(px(11.)).text_color(p.ink_faint).child(text.to_string());
        let title_menu = self.menu == Some(Menu::Header(None));
        h_flex()
            .flex_none()
            .h(px(HEAD_HEIGHT))
            .w_full()
            .border_b_1()
            .border_color(p.line)
            .child(
                head_cell("th-title".into(), TITLE_WIDTH)
                    .child(glyph("Aa"))
                    .child("Name")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.menu = if this.menu == Some(Menu::Header(None)) { None } else { Some(Menu::Header(None)) };
                        cx.notify();
                    }))
                    .when(title_menu, |d| d.child(self.header_menu(None, cx))),
            )
            .children(props.iter().enumerate().map(|(ix, prop)| {
                let id = prop.id.clone();
                let open = self.menu == Some(Menu::Header(Some(prop.id.clone())));
                let target = prop.id.clone();
                let label = model::property_label(prop.kind);
                head_cell(("th", ix).into(), column_width(prop.kind, compact))
                    .child(glyph(&label[..1]))
                    .child(div().truncate().child(prop.name.clone()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let m = Some(Menu::Header(Some(id.clone())));
                        this.menu = if this.menu == m { None } else { m };
                        cx.notify();
                    }))
                    .on_drag(DraggedColumn { id: prop.id.clone(), name: prop.name.clone() }, |d, _, _, cx| cx.new(|_| d.clone()))
                    .drag_over::<DraggedColumn>(move |s, _, _, _| s.border_l_2().border_color(p.accent))
                    .on_drop(cx.listener(move |this, dragged: &DraggedColumn, _, cx| this.move_property(&dragged.id, Some(&target), cx)))
                    .when(open, |d| d.child(self.header_menu(Some(prop), cx)))
            }))
            .when(editable, |d| {
                let add_open = self.menu == Some(Menu::AddProperty(Place::Table));
                d.child(
                    head_cell("th-add".into(), ADD_WIDTH)
                        .border_r_0()
                        .justify_center()
                        .text_size(px(16.))
                        .child("+")
                        .on_click(cx.listener(|this, _, window, cx| this.open_add_property(Place::Table, window, cx)))
                        .drag_over::<DraggedColumn>(move |s, _, _, _| s.border_l_2().border_color(p.accent))
                        .on_drop(cx.listener(|this, dragged: &DraggedColumn, _, cx| this.move_property(&dragged.id, None, cx)))
                        .when(add_open, |d| d.child(deferred(anchored().snap_to_window_with_margin(px(8.)).child(div().mt(px(HEAD_HEIGHT)).child(self.render_add_property(cx)))).with_priority(3))),
                )
            })
    }

    /// The column menu (`headerMenu` popover).
    fn header_menu(&self, prop: Option<&DbProperty>, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        let editable = self.editable();
        let menu = ui::popover(cx)
            .id("header-menu")
            .mt(px(HEAD_HEIGHT))
            .w(px(240.))
            .text_size(px(14.))
            .font_weight(FontWeight::NORMAL)
            .cursor_default()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                if this.dropdowns.open.is_none() {
                    this.menu = None;
                    cx.notify();
                }
            }));
        let content = match prop {
            None => menu
                .child(ui::menu_item("sort-asc", "Sort ascending", cx).on_click(cx.listener(|this, _, _, cx| this.sort_by(TITLE_KEY, SortDirection::Asc, cx))))
                .child(ui::menu_item("sort-desc", "Sort descending", cx).on_click(cx.listener(|this, _, _, cx| this.sort_by(TITLE_KEY, SortDirection::Desc, cx)))),
            Some(prop) => {
                let (rename_id, asc_id, desc_id, hide_id, delete_id) = (prop.id.clone(), prop.id.clone(), prop.id.clone(), prop.id.clone(), prop.id.clone());
                let type_id = prop.id.clone();
                let type_open = self.dropdowns.is_open("prop-type");
                let types: Vec<(String, String)> = PROPERTY_TYPES.iter().map(|t| (t.to_string(), model::property_label_str(t).to_string())).collect();
                let has_options = matches!(prop.kind, PropertyType::Select | PropertyType::MultiSelect);
                menu.child(ui::menu_label(format!("{} · {}", prop.name, model::property_label(prop.kind)), cx))
                    .when(editable, |d| {
                        d.child(ui::menu_item("rename", "Rename", cx).on_click(cx.listener(move |this, _, _, cx| this.rename_property(&rename_id, cx))))
                            .child(ui::menu_label("Type", cx))
                            .child(div().px_2().pb_1p5().child(controls::select_box(
                                "prop-type",
                                prop.kind.as_str(),
                                types,
                                false,
                                type_open,
                                move |this: &mut Self, kind, _, cx| this.change_property_type(&type_id, &kind, cx),
                                cx,
                            )))
                    })
                    .when(editable && has_options, |d| d.child(self.options_editor(prop, cx)))
                    .child(ui::menu_item("sort-asc", "Sort ascending", cx).on_click(cx.listener(move |this, _, _, cx| this.sort_by(&asc_id, SortDirection::Asc, cx))))
                    .child(ui::menu_item("sort-desc", "Sort descending", cx).on_click(cx.listener(move |this, _, _, cx| this.sort_by(&desc_id, SortDirection::Desc, cx))))
                    .child(ui::menu_item("hide", "Hide in view", cx).on_click(cx.listener(move |this, _, _, cx| this.hide_property(&hide_id, cx))))
                    .when(editable, |d| d.child(ui::menu_item("delete", "Delete property", cx).text_color(p.danger).on_click(cx.listener(move |this, _, _, cx| this.delete_property(&delete_id, cx)))))
            }
        };
        deferred(anchored().snap_to_window_with_margin(px(8.)).child(content)).with_priority(3)
    }

    /// Options of a select property: remove, and add by name.
    fn options_editor(&self, prop: &DbProperty, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        v_flex()
            .px_2()
            .pb_1p5()
            .gap_1()
            .child(div().text_size(px(12.)).text_color(p.ink_faint).child("Options"))
            .children(prop.config.options().iter().enumerate().map(|(ix, o)| {
                let (prop_id, option_id) = (prop.id.clone(), o.id.clone());
                h_flex()
                    .gap_1()
                    .child(controls::option_tag(o.name.clone(), &model::option_color(o.color.as_deref(), ix), &p))
                    .child(div().flex_1())
                    .child(ui::icon_button(("rm-opt", ix), gpui_kit::component::IconName::Close, "Remove option", cx).on_click(cx.listener(move |this, _, _, cx| this.remove_option(&prop_id, &option_id, cx))))
            }))
            .child(ui::text_input(&self.new_option).small())
    }

    /// Rows `range` of the virtual list (the last item is the footer).
    fn render_rows(&mut self, range: std::ops::Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = *cx.look();
        let props = self.shown_props();
        let editable = self.editable();
        let compact = self.inline;
        range
            .map(|ix| {
                let Some(entry) = self.rows.get(ix).and_then(|&i| self.entries.get(i)).cloned() else {
                    return self.render_footer(cx);
                };
                h_flex()
                    .id(("row", ix))
                    .group("db-row")
                    .h(px(ROW_HEIGHT))
                    .w_full()
                    .border_b_1()
                    .border_color(p.line)
                    .hover(|s| s.bg(p.hover.opacity(0.5)))
                    .child(div().flex_none().w(px(TITLE_WIDTH)).h_full().border_r_1().border_color(p.line).child(self.render_title_cell(&entry, cx)))
                    .children(props.iter().enumerate().map(|(c, prop)| {
                        div().flex_none().w(px(column_width(prop.kind, compact))).h_full().border_r_1().border_color(p.line).child(self.render_cell(Place::Table, ("cell", c), &entry, prop, cx))
                    }))
                    .when(editable, |d| d.child(div().flex_none().w(px(ADD_WIDTH))))
                    .into_any_element()
            })
            .collect()
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.look();
        h_flex()
            .id("footer")
            .h(px(ROW_HEIGHT))
            .w_full()
            .gap_3()
            .when(self.editable(), |d| {
                d.child(
                    div()
                        .id("add-row")
                        .h_full()
                        .flex()
                        .items_center()
                        .px_2()
                        .text_size(px(14.))
                        .text_color(p.ink_soft)
                        .cursor_pointer()
                        .rounded(px(4.))
                        .hover(|s| s.bg(p.hover).text_color(p.ink))
                        .child("+ New")
                        .on_click(cx.listener(|this, _, _, cx| this.add_entry(Default::default(), cx))),
                )
            })
            .when(self.rows.is_empty(), |d| d.child(div().text_size(px(14.)).text_color(p.ink_faint).child("No entries match this view.")))
            .into_any_element()
    }
}
