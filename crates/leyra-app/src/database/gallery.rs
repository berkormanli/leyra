//! Gallery view (port of views/GalleryView.svelte): cards with a cover initial, the title, the
//! "Card text" property and up to three more properties.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use leyra_shared::database::{DbProperty, format_value};

use super::board::card_value;
use super::{DatabaseSurface, model};
use crate::style::LookExt as _;

pub const CARD_WIDTH: f32 = 220.;

impl DatabaseSurface {
    pub(crate) fn render_gallery(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        let read_only = !self.editable();
        let config = self.active_view().map(|v| v.config.clone()).unwrap_or_default();
        let shown: Vec<DbProperty> = model::visible_properties(self.properties(), &config).into_iter().cloned().collect();
        let description = config.description_field.as_ref().and_then(|f| shown.iter().find(|pr| &pr.id == f || &pr.name == f)).cloned();
        let others: Vec<DbProperty> = shown.iter().filter(|pr| Some(&pr.id) != description.as_ref().map(|d| &d.id)).take(3).cloned().collect();
        let cards: Vec<AnyElement> = self
            .row_entries()
            .enumerate()
            .map(|(ix, card)| {
                let id = card.id.clone();
                let initial = card.title.chars().next().unwrap_or('U').to_uppercase().to_string();
                let text = description.as_ref().map(|d| format_value(Some(d), card.values.get(&d.id))).filter(|t| !t.is_empty());
                v_flex()
                    .id(("gallery-card", ix))
                    .w(px(CARD_WIDTH))
                    .flex_none()
                    .rounded(px(10.))
                    .overflow_hidden()
                    .border_1()
                    .border_color(p.line)
                    .bg(p.surface)
                    .shadow_xs()
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover.opacity(0.6)))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_entry(&id, cx)))
                    .child(div().h(px(72.)).w_full().bg(p.accent_soft).flex().items_center().justify_center().text_size(px(28.)).font_family(p.title_font).text_color(p.ink_soft).child(initial))
                    .child(
                        v_flex()
                            .px(px(10.))
                            .pt(px(8.))
                            .pb(px(10.))
                            .gap(px(4.))
                            .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(p.ink).truncate().child(if card.title.is_empty() { "Untitled".to_string() } else { card.title.clone() }))
                            .when_some(text, |d, t| d.child(div().text_size(px(13.)).text_color(p.ink_soft).line_clamp(3).child(t)))
                            .children(others.iter().filter_map(|prop| {
                                card_value(prop, card, &p).map(|v| h_flex().gap(px(6.)).min_w_0().child(div().flex_none().text_size(px(12.)).text_color(p.ink_faint).child(prop.name.clone())).child(v))
                            })),
                    )
                    .into_any_element()
            })
            .collect();
        let empty = cards.is_empty();
        div()
            .id("gallery")
            .w_full()
            .when(!self.inline, |d| d.h_full())
            .when(self.inline, |d| d.max_h(px(520.)))
            .overflow_y_scroll()
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap_3()
                    .pb_2()
                    .children(cards)
                    .when(empty, |d| d.child(div().text_size(px(14.)).text_color(p.ink_faint).child("No cards")))
                    .when(!read_only, |d| {
                        d.child(
                            div()
                                .id("gallery-add")
                                .w(px(CARD_WIDTH))
                                .min_h(px(120.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(10.))
                                .border_1()
                                .border_dashed()
                                .border_color(p.line)
                                .text_size(px(14.))
                                .text_color(p.ink_soft)
                                .cursor_pointer()
                                .hover(|s| s.bg(p.hover).text_color(p.ink))
                                .child("+ New")
                                .on_click(cx.listener(|this, _, _, cx| this.add_entry(Default::default(), cx))),
                        )
                    }),
            )
    }
}
