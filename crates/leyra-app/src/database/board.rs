//! Board view (port of views/BoardView.svelte): one column per group of the grouping property;
//! drag a card onto a column to change its group, or onto a card to put it before that card.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use leyra_shared::database::{DbEntry, DbProperty, PropertyType, format_value, group_entries, value_for_group};
use serde_json::Map;

use super::controls::{option_tag, plain_tag};
use super::{DatabaseSurface, model, selected_ids};
use crate::style::{LookExt as _, Palette};

pub const COLUMN_WIDTH: f32 = 264.;

/// A board card being dragged.
#[derive(Clone)]
pub struct DraggedCard {
    pub id: String,
    pub title: String,
}

impl Render for DraggedCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        div()
            .w(px(COLUMN_WIDTH - 16.))
            .px(px(10.))
            .py(px(8.))
            .rounded(px(8.))
            .bg(p.surface)
            .border_1()
            .border_color(p.accent)
            .shadow_lg()
            .text_size(px(14.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(p.ink)
            .child(if self.title.is_empty() { "Untitled".to_string() } else { self.title.clone() })
            .relative()
            .child(crate::ui::occluder())
    }
}

/// A property value on a card: option tags for selects, text otherwise.
pub(crate) fn card_value(prop: &DbProperty, entry: &DbEntry, p: &Palette) -> Option<AnyElement> {
    let value = entry.values.get(&prop.id);
    match prop.kind {
        PropertyType::Select | PropertyType::MultiSelect => {
            let options = prop.config.options();
            let tags: Vec<Div> = selected_ids(value)
                .into_iter()
                .filter_map(|id| {
                    let ix = options.iter().position(|o| o.id == id)?;
                    Some(option_tag(options[ix].name.clone(), &model::option_color(options[ix].color.as_deref(), ix), p))
                })
                .collect();
            (!tags.is_empty()).then(|| h_flex().flex_wrap().gap_1().children(tags).into_any_element())
        }
        _ => {
            let text = format_value(Some(prop), value);
            let text = if prop.kind == PropertyType::Date { model::nice_date(&text) } else { text };
            (!text.is_empty()).then(|| div().text_size(px(12.)).text_color(p.ink).truncate().child(text).into_any_element())
        }
    }
}

impl DatabaseSurface {
    pub(crate) fn render_board(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        let read_only = !self.editable();
        let group = self.group_prop().cloned();
        let rows: Vec<DbEntry> = self.row_entries().cloned().collect();
        let columns = group_entries(&rows, group.as_ref());
        let config = self.active_view().map(|v| v.config.clone()).unwrap_or_default();
        let card_props: Vec<DbProperty> = model::visible_properties(self.properties(), &config).into_iter().filter(|pr| Some(&pr.id) != group.as_ref().map(|g| &g.id)).take(3).cloned().collect();
        let inline = self.inline;
        v_flex()
            .w_full()
            .when(!inline, |d| d.h_full())
            .gap_2()
            .when(group.is_none(), |d| d.child(div().text_size(px(14.)).text_color(p.ink_faint).child("Add a select or checkbox property to group cards.")))
            .child(
                h_flex()
                    .id("board")
                    .w_full()
                    .when(!inline, |d| d.flex_1().min_h_0())
                    .when(inline, |d| d.max_h(px(480.)))
                    .items_start()
                    .gap_3()
                    .pb_2()
                    .overflow_x_scroll()
                    .children(columns.into_iter().enumerate().map(|(cix, column)| {
                        let key = column.key.clone();
                        let drop_key = key.clone();
                        let add_key = key.clone();
                        let add_group = group.clone();
                        v_flex()
                            .id(("column", cix))
                            .flex_none()
                            .w(px(COLUMN_WIDTH))
                            .max_h_full()
                            .min_h(px(80.))
                            .p_2()
                            .gap(px(6.))
                            .rounded(px(10.))
                            .bg(p.sidebar)
                            .border_1()
                            .border_color(p.line.opacity(0.5))
                            .overflow_y_scroll()
                            .drag_over::<DraggedCard>(move |s, _, _, _| s.border_color(p.accent).bg(p.accent_soft))
                            .on_drop(cx.listener(move |this, dragged: &DraggedCard, _, cx| {
                                this.move_card(&dragged.id, &drop_key, cx);
                            }))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .px_0p5()
                                    .pb_1()
                                    .child(match &column.color {
                                        Some(c) => option_tag(column.label.clone(), c, &p),
                                        None => plain_tag(column.label.clone(), &p),
                                    })
                                    .child(div().text_size(px(13.)).text_color(p.ink_faint).child(column.entries.len().to_string())),
                            )
                            .children(column.entries.iter().enumerate().map(|(ix, entry)| {
                                let (open_id, target_id, target_key) = (entry.id.clone(), entry.id.clone(), key.clone());
                                v_flex()
                                    .id(("card", ix))
                                    .flex_none()
                                    .px(px(10.))
                                    .py(px(8.))
                                    .gap(px(4.))
                                    .rounded(px(8.))
                                    .bg(p.surface)
                                    .border_1()
                                    .border_color(p.line)
                                    .shadow_xs()
                                    .cursor_pointer()
                                    .hover(|s| s.border_color(p.ink_faint.opacity(0.5)))
                                    .when(!read_only, |d| {
                                        d.on_drag(DraggedCard { id: entry.id.clone(), title: entry.title.clone() }, |d, _, _, cx| cx.new(|_| d.clone()))
                                            .drag_over::<DraggedCard>(move |s, _, _, _| s.border_t_2().border_color(p.accent))
                                            .on_drop(cx.listener(move |this, dragged: &DraggedCard, _, cx| {
                                                cx.stop_propagation();
                                                this.reorder_card(&dragged.id, &target_id, &target_key, cx);
                                            }))
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| this.open_entry(&open_id, cx)))
                                    .child(
                                        div()
                                            .text_size(px(14.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .map(|d| if entry.title.is_empty() { d.text_color(p.ink_faint).child("Untitled") } else { d.text_color(p.ink).child(entry.title.clone()) }),
                                    )
                                    .children(card_props.iter().filter_map(|prop| {
                                        card_value(prop, entry, &p).map(|v| h_flex().gap(px(6.)).min_w_0().child(div().flex_none().text_size(px(12.)).text_color(p.ink_faint).child(prop.name.clone())).child(v))
                                    }))
                            }))
                            .when(!read_only, |d| {
                                d.child(
                                    div()
                                        .id("add-card")
                                        .px_1()
                                        .py_1()
                                        .rounded(px(4.))
                                        .text_size(px(14.))
                                        .text_color(p.ink_soft)
                                        .cursor_pointer()
                                        .hover(|s| s.bg(p.hover).text_color(p.ink))
                                        .child("+ New")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(g) = &add_group {
                                                let mut values = Map::new();
                                                values.insert(g.id.clone(), value_for_group(g, &add_key));
                                                this.add_entry(values, cx);
                                            }
                                        })),
                                )
                            })
                    })),
            )
    }
}
