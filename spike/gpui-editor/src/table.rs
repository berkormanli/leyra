//! A leyra database view: 5,000 entries in a virtualized, sortable DataTable.

use gpui_kit::component::table::{Column, ColumnSort, TableDelegate, TableState};
use gpui_kit::component::{Icon, IconName, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::style::LookExt as _;

const MONTHS: &[&str] = &["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

fn nice_date(iso: &str) -> String {
    let parts: Vec<u32> = iso.split('-').filter_map(|p| p.parse().ok()).collect();
    match parts.as_slice() {
        [y, m, d] => format!("{} {}, {}", MONTHS[(*m as usize).saturating_sub(1) % 12], d, y),
        _ => iso.to_string(),
    }
}

const STATUSES: &[&str] = &["Backlog", "Todo", "In progress", "Review", "Done"];
const OWNERS: &[&str] = &["Berk", "Ada", "Linus", "Grace", "Ken", "Barbara"];

#[derive(Clone)]
pub struct Entry {
    title: String,
    status: &'static str,
    priority: u32,
    estimate: f32,
    owner: &'static str,
    due: String,
    done: bool,
}

pub struct Entries {
    rows: Vec<Entry>,
}

impl Entries {
    pub fn generate(count: usize) -> Self {
        let mut seed: u64 = 0x5eed;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let rows = (0..count)
            .map(|i| {
                let r = next();
                Entry {
                    title: format!("Entry {} — {}", i + 1, ["sync", "offline", "search", "files", "views", "mcp"][(r % 6) as usize]),
                    status: STATUSES[(r >> 8) as usize % STATUSES.len()],
                    priority: (r >> 16) as u32 % 5 + 1,
                    estimate: ((r >> 24) % 400) as f32 / 10.0,
                    owner: OWNERS[(r >> 32) as usize % OWNERS.len()],
                    due: format!("2027-{:02}-{:02}", (r >> 40) % 12 + 1, (r >> 48) % 28 + 1),
                    done: (r >> 56) % 3 == 0,
                }
            })
            .collect();
        Self { rows }
    }

    fn cell(&self, row: usize, col: usize) -> String {
        let e = &self.rows[row];
        match col {
            0 => e.title.clone(),
            1 => e.status.to_string(),
            2 => e.priority.to_string(),
            3 => format!("{:.1}", e.estimate),
            4 => e.owner.to_string(),
            5 => e.due.clone(),
            _ => if e.done { "✓".into() } else { String::new() },
        }
    }
}

impl TableDelegate for Entries {
    fn columns_count(&self, _: &App) -> usize {
        7
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        let (key, name, width) = [
            ("title", "Title", 230.),
            ("status", "Status", 140.),
            ("priority", "Priority", 90.),
            ("estimate", "Estimate", 100.),
            ("owner", "Owner", 130.),
            ("due", "Due", 130.),
            ("done", "Done", 70.),
        ][col_ix];
        Column::new(key, name).width(px(width)).sortable()
    }

    fn perform_sort(&mut self, col_ix: usize, sort: ColumnSort, _: &mut Window, _: &mut Context<TableState<Self>>) {
        let rows = &mut self.rows;
        match col_ix {
            0 => rows.sort_by(|a, b| a.title.cmp(&b.title)),
            1 => rows.sort_by(|a, b| a.status.cmp(b.status)),
            2 => rows.sort_by_key(|e| e.priority),
            3 => rows.sort_by(|a, b| a.estimate.total_cmp(&b.estimate)),
            4 => rows.sort_by(|a, b| a.owner.cmp(b.owner)),
            5 => rows.sort_by(|a, b| a.due.cmp(&b.due)),
            _ => rows.sort_by_key(|e| e.done),
        }
        if matches!(sort, ColumnSort::Descending) {
            rows.reverse();
        }
    }

    fn render_th(&mut self, col_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let p = *cx.look();
        let name = self.column(col_ix, cx).name;
        div().w_full().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(p.ink_soft).child(name)
    }

    /// Each column is drawn by our own small components; the kit only does layout,
    /// virtualization, sorting and resizing.
    fn render_td(&mut self, row_ix: usize, col_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let p = *cx.look();
        let e = &self.rows[row_ix];
        let cell = h_flex().w_full().h_full().items_center().text_size(px(14.));
        match col_ix {
            0 => cell.text_color(p.ink).font_weight(FontWeight::MEDIUM).child(div().truncate().child(e.title.clone())),
            1 => {
                let ix = STATUSES.iter().position(|s| *s == e.status).unwrap_or(0);
                let (bg, fg) = p.tag(ix);
                cell.child(
                    h_flex()
                        .gap(px(6.))
                        .px_2()
                        .h(px(22.))
                        .rounded_full()
                        .bg(bg)
                        .text_color(fg)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .child(div().size(px(6.)).rounded_full().bg(fg))
                        .child(e.status),
                )
            }
            2 => cell.gap(px(3.)).children((1..=5).map(|i| {
                div().w(px(4.)).h(px(4. + i as f32 * 2.)).rounded(px(1.)).bg(if i <= e.priority { p.accent } else { p.line })
            })),
            3 => cell.justify_end().pr_3().text_color(p.ink_soft).child(format!("{:.1} h", e.estimate)),
            4 => {
                let ix = OWNERS.iter().position(|o| *o == e.owner).unwrap_or(0);
                let hue = (ix as f32 * 57. + 20.) % 360. / 360.;
                let (bg, fg) = if p.dark { (hsla(hue, 0.35, 0.28, 1.), hsla(hue, 0.6, 0.85, 1.)) } else { (hsla(hue, 0.55, 0.88, 1.), hsla(hue, 0.5, 0.30, 1.)) };
                cell.gap_2()
                    .child(
                        div()
                            .size(px(22.))
                            .rounded_full()
                            .bg(bg)
                            .text_color(fg)
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(e.owner[..1].to_string()),
                    )
                    .child(div().text_color(p.ink).child(e.owner))
            }
            5 => cell.text_color(p.ink_soft).child(nice_date(&e.due)),
            _ => cell.child(
                div()
                    .size(px(16.))
                    .rounded(px(4.))
                    .border_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .map(|d| if e.done { d.bg(p.accent).border_color(p.accent) } else { d.border_color(p.ink_faint) })
                    .when(e.done, |d| d.child(Icon::new(IconName::Check).size_3().text_color(p.accent_ink))),
            ),
        }
    }

    fn cell_label(&self, row_ix: usize, col_ix: usize, _: &App) -> Option<SharedString> {
        Some(self.cell(row_ix, col_ix).into())
    }
}
