//! Phase 0 / part C: GPUI prototype of the leyra desktop app.
//!
//!   gpui-editor [--view page|table] [--remote] [--dump out.json]
//!
//! Page: the 200-block fixture (spike/fixtures/large.json) in a yrs document, edited with the
//! block editor in page.rs. Table: 5,000 database entries in a sortable DataTable.
//! Ctrl+1 / Ctrl+2 switch views, Ctrl+R toggles the simulated remote peer.
//!
//! Without a keyboard (measurement and checks, see spike/run-ui.ps1):
//!   --autotype-after <s> --autotype-for <s>  type ~8 chars/s into block 2 through the input's
//!                                            platform text path (replace_text_in_range)
//!   --selftest <out.json>                    scripted editor checks, then quit

mod inline;
mod page;
mod style;
mod table;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::table::{DataTable, TableState};
use gpui_kit::component::{Icon, IconName, TitleBar, h_flex, v_flex};
use gpui_kit::*;
use gpui_kit::prelude::FluentBuilder as _;

use page::PageView;
use style::{ACCENTS, Look, LookExt as _, Palette};
use table::Entries;

const FIXTURE: &str = include_str!("../../fixtures/large.json");

/// What drives the page without a keyboard (measurement and checks).
enum Driver {
    None,
    Autotype { after: u64, secs: u64 },
    Selftest(String),
}

#[derive(Clone, Copy, PartialEq)]
enum View {
    Page,
    Table,
}

struct AppView {
    view: View,
    page: Entity<PageView>,
    table: Option<Entity<TableState<Entries>>>,
}

impl AppView {
    fn new(view: View, remote: bool, dump: Option<String>, driver: Driver, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let fixture: serde_json::Value = serde_json::from_str(FIXTURE).expect("fixture json");
        let updates: Vec<Vec<u8>> = fixture["updates"].as_array().unwrap().iter().map(|u| B64.decode(u.as_str().unwrap()).unwrap()).collect();
        let page = cx.new(|cx| {
            let mut page = PageView::new(&updates, remote, dump, window, cx);
            match driver {
                Driver::None => {}
                Driver::Autotype { after, secs } => page.start_autotype(after, secs, window, cx),
                Driver::Selftest(out) => page.start_selftest(out, window, cx),
            }
            page
        });
        cx.observe(&page, |_, _, cx| cx.notify()).detach();
        let mut this = Self { view, page, table: None };
        if view == View::Table {
            this.ensure_table(window, cx);
        }
        this
    }

    /// The table (and its 5,000 rows) is only built when first shown.
    fn ensure_table(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.table.is_none() {
            self.table = Some(cx.new(|cx| TableState::new(Entries::generate(5_000), window, cx).sortable(true).col_resizable(true)));
        }
    }

    fn show(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        if view == View::Table {
            self.ensure_table(window, cx);
        }
        self.view = view;
        cx.notify();
    }
}

impl AppView {
    /// One sidebar row. A plain div: every pixel is ours.
    fn nav_item(&self, id: &'static str, icon: IconName, label: &'static str, count: &'static str, target: View, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        let active = self.view == target;
        h_flex()
            .id(id)
            .gap_2()
            .h(px(30.))
            .px_2()
            .rounded(px(6.))
            .cursor_pointer()
            .text_size(px(14.))
            .map(|d| if active { d.bg(p.selected).text_color(p.ink).font_weight(FontWeight::MEDIUM) } else { d.text_color(p.ink_soft).hover(|s| s.bg(p.hover)) })
            .child(Icon::new(icon).size_4().text_color(if active { p.accent } else { p.ink_faint }))
            .child(div().flex_1().truncate().child(label))
            .child(div().text_size(px(12.)).text_color(p.ink_faint).child(count))
            .on_click(cx.listener(move |this, _, window, cx| this.show(target, window, cx)))
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        let look = cx.global::<Look>();
        let (dark, accent) = (look.dark, look.accent);
        let mode = |id: &'static str, icon: IconName, label: &'static str, on: bool, cx: &mut Context<Self>| {
            h_flex()
                .id(id)
                .flex_1()
                .justify_center()
                .gap_1()
                .h(px(26.))
                .rounded(px(5.))
                .cursor_pointer()
                .text_size(px(13.))
                .map(|d| if on { d.bg(p.surface).text_color(p.ink).shadow_xs() } else { d.text_color(p.ink_soft).hover(|s| s.text_color(p.ink)) })
                .child(Icon::new(icon).size_3p5())
                .child(label)
                .on_click(cx.listener(move |_, _, _, cx| style::apply(label == "Dark", accent, cx)))
        };
        let swatches = (0..ACCENTS.len()).map(|ix| {
            let color = Palette::new(dark, ix).accent;
            div()
                .id(("accent", ix))
                .size(px(20.))
                .rounded_full()
                .border_2()
                .border_color(if ix == accent { p.ink } else { gpui_kit::transparent_black() })
                .p(px(2.))
                .cursor_pointer()
                .child(div().size_full().rounded_full().bg(color))
                .on_click(cx.listener(move |_, _, _, cx| style::apply(dark, ix, cx)))
        }).collect::<Vec<_>>();
        v_flex()
            .w(px(248.))
            .h_full()
            .flex_none()
            .bg(p.sidebar)
            .border_r_1()
            .border_color(p.line)
            .px_3()
            .py_3()
            .gap_1()
            .child(
                h_flex()
                    .gap_2()
                    .px_1()
                    .pb_3()
                    .child(
                        div()
                            .size(px(26.))
                            .rounded(px(7.))
                            .bg(p.accent)
                            .text_color(p.accent_ink)
                            .font_family(p.title_font)
                            .font_weight(FontWeight::BOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child("L"),
                    )
                    .child(v_flex().child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child("Leyra")).child(div().text_size(px(12.)).text_color(p.ink_faint).child("Local workspace"))),
            )
            .child(div().px_2().pt_2().pb_1().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(p.ink_faint).child("Pages"))
            .child(self.nav_item("nav-page", IconName::FileText, "Spike page", "200", View::Page, cx))
            .child(div().px_2().pt_4().pb_1().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(p.ink_faint).child("Databases"))
            .child(self.nav_item("nav-db", IconName::LayoutDashboard, "Spike database", "5,000", View::Table, cx))
            .child(div().flex_1())
            .child(
                v_flex()
                    .gap_2()
                    .p_3()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(p.line)
                    .bg(p.paper)
                    .child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(p.ink_faint).child("Appearance"))
                    .child(
                        h_flex()
                            .p(px(2.))
                            .rounded(px(7.))
                            .bg(p.hover)
                            .child(mode("mode-light", IconName::Sun, "Light", !dark, cx))
                            .child(mode("mode-dark", IconName::Moon, "Dark", dark, cx)),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(h_flex().gap_1().children(swatches))
                            .child(div().text_size(px(12.)).text_color(p.ink_soft).child(ACCENTS[accent].0)),
                    ),
            )
    }

    fn top_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        let remote = self.page.read(cx).remote_enabled();
        let title = if self.view == View::Page { "Spike page" } else { "Spike database" };
        h_flex()
            .h(px(48.))
            .flex_none()
            .px_5()
            .gap_2()
            .text_size(px(14.))
            .child(div().text_color(p.ink_faint).child("Leyra"))
            .child(Icon::new(IconName::ChevronRight).size_3p5().text_color(p.ink_faint))
            .child(div().text_color(p.ink).child(title))
            .child(div().flex_1())
            .when(remote, |d| {
                d.child(
                    h_flex()
                        .gap_2()
                        .text_size(px(13.))
                        .text_color(p.ink_soft)
                        .child(
                            div()
                                .size(px(24.))
                                .rounded_full()
                                .border_2()
                                .border_color(p.accent)
                                .bg(p.accent_soft)
                                .text_color(p.accent)
                                .text_size(px(11.))
                                .font_weight(FontWeight::BOLD)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child("R"),
                        )
                        .child("Remote peer is editing"),
                )
            })
            // A gpui-kit Button: themed by style.rs, shape overridden on this one instance.
            .child(
                Button::new("remote")
                    .label(if remote { "Stop collaborator" } else { "Simulate collaborator" })
                    .icon(if remote { IconName::Pause } else { IconName::Play })
                    .when(remote, |b| b.primary())
                    .when(!remote, |b| b.outline())
                    .rounded_full()
                    .px_4()
                    .on_click(cx.listener(|this, _, window, cx| this.page.update(cx, |p, cx| p.toggle_remote(window, cx)))),
            )
    }
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        let status = self.page.read(cx).status();
        let content: AnyElement = match (self.view, &self.table) {
            (View::Table, Some(table)) => v_flex()
                .size_full()
                .pt(px(40.))
                .px_10()
                .pb_4()
                .gap_5()
                .child(
                    v_flex()
                        .gap_1()
                        .child(div().font_family(p.title_font).text_size(px(34.)).font_weight(FontWeight::SEMIBOLD).child("Spike database"))
                        .child(div().text_size(px(13.)).text_color(p.ink_faint).child("5,000 entries · click a column to sort, drag its edge to resize")),
                )
                .child(div().flex_1().min_h_0().child(DataTable::new(table).stripe(false).bordered(false)))
                .into_any_element(),
            _ => self.page.clone().into_any_element(),
        };
        let _ = window;
        v_flex()
            .id("app")
            .size_full()
            .bg(p.paper)
            .text_color(p.ink)
            .font_family(p.ui_font)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                let k = &ev.keystroke;
                if k.modifiers.control && k.key == "1" {
                    this.show(View::Page, window, cx);
                } else if k.modifiers.control && k.key == "2" {
                    this.show(View::Table, window, cx);
                }
            }))
            // Our own title bar (the OS one is hidden), so dark mode reaches the window edge.
            .child(
                TitleBar::new().child(
                    h_flex()
                        .gap_2()
                        .text_size(px(12.5))
                        .text_color(p.ink_soft)
                        .child(div().size(px(10.)).rounded(px(3.)).bg(p.accent))
                        .child("Leyra"),
                ),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.sidebar(cx))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(self.top_bar(cx))
                            .child(div().flex_1().min_h_0().child(content))
                            .child(div().flex_none().px_5().py_1().text_size(px(11.5)).text_color(p.ink_faint).child(status)),
                    ),
            )
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let has = |f: &str| args.iter().any(|a| a == f);
    let value = |f: &str| args.iter().position(|a| a == f).and_then(|i| args.get(i + 1)).cloned();
    let view = if value("--view").as_deref() == Some("table") { View::Table } else { View::Page };
    let remote = has("--remote");
    let accent: usize = value("--accent").and_then(|v| v.parse().ok()).unwrap_or(0);
    let dump = value("--dump");
    let driver = if let Some(out) = value("--selftest") {
        Driver::Selftest(out)
    } else if let Some(after) = value("--autotype-after") {
        Driver::Autotype { after: after.parse().unwrap_or(70), secs: value("--autotype-for").and_then(|v| v.parse().ok()).unwrap_or(60) }
    } else {
        Driver::None
    };

    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(move |cx| {
        gpui_kit::init(cx);
        style::apply(std::env::args().any(|a| a == "--dark"), accent, cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1180.), px(820.)), cx))),
            ..TitleBar::window_options()
        };
        gpui_kit::open_window(options, cx, move |window, cx| cx.new(|cx| AppView::new(view, remote, dump, driver, window, cx))).detach_and_log_err(cx);
    });
}
