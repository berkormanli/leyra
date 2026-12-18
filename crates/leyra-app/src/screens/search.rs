//! Port of lib/components/SearchModal.svelte: instant title matches from the sidebar's pages
//! (work offline) merged with full-text hits from `/search` (debounced 180 ms). Arrow keys move,
//! Enter opens, Escape closes.

use std::time::Duration;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::api::{self, PageSummary, SearchHit};
use crate::app::{Route, WsView};
use crate::screens::workspace::WorkspaceView;
use crate::style::LookExt as _;
use crate::ui;

pub struct SearchModal {
    shell: WeakEntity<WorkspaceView>,
    workspace_id: String,
    pages: Vec<PageSummary>,
    pub query: Entity<InputState>,
    pub hits: Vec<SearchHit>,
    pub active: usize,
    pub loading: bool,
    error: String,
    request_id: u64,
    timer: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl SearchModal {
    pub fn new(shell: WeakEntity<WorkspaceView>, workspace_id: String, pages: Vec<PageSummary>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = ui::input_state("Search pages and databases…", window, cx);
        let subs = vec![cx.subscribe_in(&query, window, |this: &mut Self, _, ev: &InputEvent, window, cx| match ev {
            InputEvent::Change => this.run(cx),
            InputEvent::PressEnter { .. } => this.open_active(window, cx),
            _ => {}
        })];
        query.update(cx, |s, cx| s.focus(window, cx));
        SearchModal { shell, workspace_id, pages, query, hits: vec![], active: 0, loading: false, error: String::new(), request_id: 0, timer: None, _subs: subs }
    }

    fn query_text(&self, cx: &App) -> String {
        ui::value(&self.query, cx)
    }

    fn to_hit(&self, p: &PageSummary) -> SearchHit {
        SearchHit { id: p.id.clone(), kind: "page".into(), title: p.title.clone(), snippet: None, workspace_id: self.workspace_id.clone(), db_id: None, db_name: None, icon: p.icon.clone() }
    }

    /// `localHits` + server hits not already listed.
    pub fn merged(&self, cx: &App) -> Vec<SearchHit> {
        let q = self.query_text(cx).trim().to_lowercase();
        let local: Vec<SearchHit> = if q.is_empty() {
            self.pages.iter().take(6).map(|p| self.to_hit(p)).collect()
        } else {
            self.pages.iter().filter(|p| p.title.to_lowercase().contains(&q)).take(5).map(|p| self.to_hit(p)).collect()
        };
        let mut merged = local.clone();
        merged.extend(self.hits.iter().filter(|h| !local.iter().any(|l| l.id == h.id)).cloned());
        merged
    }

    fn run(&mut self, cx: &mut Context<Self>) {
        let value = self.query_text(cx);
        self.timer = None;
        self.active = 0;
        if value.trim().is_empty() {
            self.hits.clear();
            cx.notify();
            return;
        }
        self.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(180)).await;
            let _ = this.update(cx, |this, cx| {
                this.request_id += 1;
                let id = this.request_id;
                this.loading = true;
                let ws = this.workspace_id.clone();
                ui::spawn_api(cx, move |c| api::search(c, &value, Some(&ws)), move |this: &mut Self, res, cx| {
                    if id != this.request_id {
                        return;
                    }
                    this.loading = false;
                    match res {
                        Ok(res) => {
                            this.error = if res.error.is_some() { "Full-text search is unavailable right now; showing title matches.".into() } else { String::new() };
                            this.hits = res.hits;
                        }
                        Err(_) => this.error = "Search is unavailable offline; showing title matches.".into(),
                    }
                    cx.notify();
                });
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        let shell = self.shell.clone();
        cx.defer(move |cx| {
            let _ = shell.update(cx, |s, cx| s.close_search(cx));
        });
    }

    pub fn open(&mut self, hit: &SearchHit, cx: &mut Context<Self>) {
        self.close(cx);
        // An entry opens its database with the entry in the drawer (`/db/<dbId>?entry=<id>`).
        let view = if hit.kind == "page" { WsView::Page(hit.id.clone()) } else { WsView::Database { id: hit.db_id.clone().unwrap_or_default(), view: None, entry: Some(hit.id.clone()) } };
        ui::navigate(cx, Route::Workspace { id: hit.workspace_id.clone(), view });
    }

    fn open_active(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(hit) = self.merged(cx).get(self.active).cloned() {
            self.open(&hit, cx);
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let n = self.merged(cx).len().max(1);
        match ev.keystroke.key.as_str() {
            "escape" => self.close(cx),
            "down" => {
                self.active = (self.active + 1) % n;
                cx.stop_propagation();
            }
            "up" => {
                self.active = (self.active + n - 1) % n;
                cx.stop_propagation();
            }
            _ => return,
        }
        cx.notify();
    }
}

/// The snippet without Meilisearch's `<mark>` tags, plus the highlighted ranges.
fn snippet_runs(s: &str) -> (String, Vec<std::ops::Range<usize>>) {
    let mut text = String::new();
    let mut marks = vec![];
    let mut rest = s;
    while let Some(start) = rest.find("<mark>") {
        text.push_str(&rest[..start]);
        rest = &rest[start + 6..];
        let end = rest.find("</mark>").unwrap_or(rest.len());
        let from = text.len();
        text.push_str(&rest[..end]);
        marks.push(from..text.len());
        rest = rest.get(end + 7..).unwrap_or("");
    }
    text.push_str(rest);
    (text, marks)
}

impl Render for SearchModal {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        let q = self.query_text(cx);
        let merged = self.merged(cx);
        if self.active >= merged.len() {
            self.active = 0;
        }
        let results = v_flex()
            .id("search-results")
            .max_h(px(420.))
            .overflow_y_scroll()
            .p(px(6.))
            .when(q.trim().is_empty(), |d| d.child(ui::menu_label("Recent pages", cx)))
            .children(merged.iter().enumerate().map(|(i, hit)| {
                let h = hit.clone();
                let on = i == self.active;
                let icon = if hit.kind == "page" { hit.icon.clone().unwrap_or("📄".into()) } else { "▦".into() };
                h_flex()
                    .id(("hit", i))
                    .items_start()
                    .gap_2()
                    .px_2()
                    .py_1p5()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .when(on, |d| d.bg(p.hover))
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered && this.active != i {
                            this.active = i;
                            cx.notify();
                        }
                    }))
                    .child(div().flex_none().w(px(20.)).child(icon))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().font_weight(FontWeight::MEDIUM).child(if hit.title.is_empty() { "Untitled".to_string() } else { hit.title.clone() }))
                            .when_some(hit.snippet.clone(), |d, s| {
                                let (text, marks) = snippet_runs(&s);
                                let hl: Vec<_> = marks.into_iter().map(|r| (r, HighlightStyle { background_color: Some(p.accent_soft), color: Some(p.ink), ..Default::default() })).collect();
                                d.child(div().text_size(px(12.)).text_color(p.ink_soft).truncate().child(StyledText::new(text).with_highlights(hl)))
                            }),
                    )
                    .when(hit.kind == "entry", |d| d.child(ui::tag(hit.db_name.clone().unwrap_or("Database".into()), cx)))
                    .on_click(cx.listener(move |this, _, _, cx| this.open(&h, cx)))
            }))
            .when(merged.is_empty() && !q.trim().is_empty() && !self.loading, |d| d.child(ui::faint(format!("No results for “{q}”."), cx).p_2().text_size(px(14.))))
            .when(self.loading, |d| d.child(ui::faint("Searching…", cx).p_2().text_size(px(14.))))
            .when(!self.error.is_empty(), |d| d.child(ui::faint(self.error.clone(), cx).p_2().text_size(px(14.))));
        let content = v_flex()
            .on_key_down(cx.listener(Self::on_key))
            .child(div().p_2().border_b_1().border_color(p.line).child(ui::text_input(&self.query).appearance(false).text_size(px(17.)).line_height(px(24.)).h(px(34.))))
            .child(results);
        let me = cx.entity().downgrade();
        ui::modal(
            "search",
            620.,
            Some(110.),
            move |_, cx| {
                let _ = me.update(cx, |this, cx| this.close(cx));
            },
            content,
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn strips_marks() {
        let (t, m) = super::snippet_runs("a <mark>plan</mark> b");
        assert_eq!(t, "a plan b");
        assert_eq!(m, vec![2..6]);
    }
}
