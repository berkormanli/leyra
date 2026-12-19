//! Leyra desktop app (port of apps/frontend to GPUI).
//!
//!   leyra [--local | --server <url>] [--data-dir <dir>] [--dark]
//!   leyra --selftest <out.json> [--stay]
//!
//! Module layout:
//! - `api`        REST client (lib/api): token + refresh rotation, typed calls
//! - `connection` local (embedded leyra-server) or remote server; app-data paths
//! - `store`      prefs (localStorage) and the offline cache (withOfflineCache)
//! - `style`      Leyra's palette mapped onto the kit theme (from the spike)
//! - `ui`         shared controls, toasts, confirm/prompt dialogs, the API runner
//! - `app`        root view: routes, session (stores/session.ts), overlays
//! - `screens`    one module per route/component; PHASE 2 slot: `page::editor_slot`
//! - `database`   the database surface (table/board/gallery, cell editors, automations)
//! - `selftest`   in-app driver for `--selftest` (no OS input, no focus stealing)

// The full TS client surface; the editor/database phase uses the calls not wired yet.
#[allow(dead_code)]
mod api;
mod app;
mod connection;
mod database;
mod editor;
mod os_clipboard;
mod screens;
mod selftest;
mod store;
mod style;
mod sync;
mod ui;

use std::path::PathBuf;

use gpui_kit::component::TitleBar;
use gpui_kit::*;

use app::LeyraApp;
use connection::{Mode, Paths};
use store::Prefs;

fn main() {
    #[cfg(target_os = "linux")]
    prefer_x11();
    StderrLog::install();
    let args: Vec<String> = std::env::args().collect();
    let has = |f: &str| args.iter().any(|a| a == f);
    let value = |f: &str| args.iter().position(|a| a == f).and_then(|i| args.get(i + 1)).cloned();

    let selftest = value("--selftest");
    let stay = has("--stay");
    // The self-test never touches the user's data: a fresh folder unless one is given.
    let data_dir = value("--data-dir").map(PathBuf::from).or_else(|| selftest.as_ref().map(|_| std::env::temp_dir().join(format!("leyra-selftest-{}", uuid::Uuid::new_v4().simple()))));
    let paths = Paths::new(data_dir);
    let mut prefs = Prefs::load(paths.prefs_file());
    if has("--dark") {
        prefs.dark = true;
    }
    let forced = if has("--local") || selftest.is_some() { Some(Mode::Local) } else { value("--server").and_then(|u| connection::normalize_url(&u)).map(|url| Mode::Remote { url }) };
    let mode = forced.or_else(|| connection::load_mode(&paths));

    gpui_kit::application().with_assets(ui::icons::AppAssets).run(move |cx| {
        gpui_kit::init(cx);
        style::apply(prefs.dark, prefs.accent, cx);
        // Stop the embedded server cleanly (it flushes sync rooms) when the app quits.
        cx.on_app_quit(|_| async { connection::stop_local() }).detach();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1180.), px(820.)), cx))),
            // A scripted run must not take focus from whatever the user is doing.
            focus: selftest.is_none(),
            ..TitleBar::window_options()
        };
        gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| {
                let app = LeyraApp::new(paths, prefs, mode, window, cx);
                if let Some(out) = selftest {
                    selftest::start(out, stay, window, cx);
                }
                app
            })
        })
        .detach_and_log_err(cx);
    });
    connection::stop_local();
}

/// Inline videos (editor/player.rs) put a WebKitGTK view inside the app's window, which X11 allows
/// and Wayland doesn't (one client can't place its surface in another's). So on a Wayland desktop
/// that also offers X11 (XWayland, as GNOME and KDE do) the app runs on X11, and so does GTK.
/// `LEYRA_WAYLAND=1` keeps Wayland (embeds then open in the browser).
#[cfg(target_os = "linux")]
fn prefer_x11() {
    let wayland_wanted = std::env::var("LEYRA_WAYLAND").as_deref() == Ok("1");
    if !wayland_wanted && std::env::var_os("DISPLAY").is_some() {
        // SAFETY: the first thing `main` does, before any other thread exists.
        unsafe {
            std::env::remove_var("WAYLAND_DISPLAY");
            std::env::set_var("GDK_BACKEND", "x11");
        }
    }
}

/// GPUI's own messages (renderer, platform) on stderr when `LEYRA_LOG` names a level (`info`,
/// `debug`, ...); off otherwise.
struct StderrLog(log::LevelFilter);

impl StderrLog {
    fn install() {
        let Some(level) = std::env::var("LEYRA_LOG").ok().and_then(|l| l.parse::<log::LevelFilter>().ok()) else { return };
        if log::set_boxed_logger(Box::new(StderrLog(level))).is_ok() {
            log::set_max_level(level);
        }
    }
}

impl log::Log for StderrLog {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= self.0
    }
    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            eprintln!("[{} {}] {}", record.level(), record.target(), record.args());
        }
    }
    fn flush(&self) {}
}

