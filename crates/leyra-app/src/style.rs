//! Leyra's look, in one place.
//!
//! Two layers:
//! - `Palette`: Leyra's own design tokens. Every component we write reads these.
//! - `apply`: maps the palette onto gpui-kit's theme, so the kit's own components
//!   (DataTable, Textarea, scrollbars, buttons) take the same look without being rewritten.
//!
//! Switching mode or accent rewrites both and repaints every window; nothing is restarted.

use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::*;

#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    /// window background, the page "paper"
    pub paper: Hsla,
    pub sidebar: Hsla,
    /// cards, menus, the table body
    pub surface: Hsla,
    pub ink: Hsla,
    pub ink_soft: Hsla,
    pub ink_faint: Hsla,
    pub line: Hsla,
    pub hover: Hsla,
    pub selected: Hsla,
    pub accent: Hsla,
    pub accent_ink: Hsla,
    pub accent_soft: Hsla,
    pub code_bg: Hsla,
    pub danger: Hsla,
    pub danger_soft: Hsla,
    pub success: Hsla,
    pub warn_bg: Hsla,
    pub warn_ink: Hsla,
    /// modal backdrop
    pub scrim: Hsla,
    /// app.css `--font`.
    pub ui_font: &'static str,
    /// The floating toolbar's italic button (`Georgia, serif`), the web app's one serif.
    pub serif_font: &'static str,
    /// app.css `--mono`.
    pub mono_font: &'static str,
}

/// The web app's font stacks, as a browser resolves them here: (`--font`, `Georgia, serif`,
/// `--mono`). On Linux the first family of each stack that is installed is asked of fontconfig,
/// as the browser does (Arial and Georgia usually come out as their metric-compatible stand-ins).
fn fonts() -> (&'static str, &'static str, &'static str) {
    #[cfg(windows)]
    return ("Segoe UI", "Georgia", "Consolas");
    #[cfg(target_os = "macos")]
    return (".SystemUIFont", "Georgia", "Menlo");
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        static FONTS: std::sync::OnceLock<(&'static str, &'static str, &'static str)> = std::sync::OnceLock::new();
        *FONTS.get_or_init(|| {
            let pick = |stack: &str, fallback: &'static str| -> &'static str {
                std::process::Command::new("fc-match")
                    .args(["-f", "%{family[0]}", stack])
                    .output()
                    .ok()
                    .filter(|o| o.status.success())
                    .and_then(|o| String::from_utf8(o.stdout).ok())
                    .map(|f| f.trim().to_string())
                    .filter(|f| !f.is_empty())
                    .map(|f| &*Box::leak(f.into_boxed_str()))
                    .unwrap_or(fallback)
            };
            (
                pick("Segoe UI,Helvetica,Arial,sans-serif", "DejaVu Sans"),
                pick("Georgia,serif", "DejaVu Serif"),
                // Without SFMono-Regular (Apple's): fontconfig reads `-` as the start of a size.
                pick("Menlo,Consolas,Liberation Mono,monospace", "DejaVu Sans Mono"),
            )
        })
    }
}

/// Accents the user can pick. (hue, saturation, lightness) for light mode.
pub const ACCENTS: &[(&str, f32, f32, f32)] = &[
    ("Pine", 168., 0.42, 0.32),
    ("Clay", 18., 0.58, 0.46),
    ("Ink", 222., 0.55, 0.45),
    ("Plum", 300., 0.30, 0.40),
];

fn c(h: f32, s: f32, l: f32) -> Hsla {
    hsla(h / 360., s, l, 1.)
}

impl Palette {
    pub fn new(dark: bool, accent: usize) -> Self {
        let (_, h, s, l) = ACCENTS[accent % ACCENTS.len()];
        let fonts = fonts();
        if dark {
            Self {
                dark,
                paper: c(40., 0.06, 0.105),
                sidebar: c(40., 0.06, 0.13),
                surface: c(40., 0.06, 0.125),
                ink: c(40., 0.12, 0.90),
                ink_soft: c(40., 0.06, 0.66),
                ink_faint: c(40., 0.05, 0.45),
                line: c(40., 0.06, 0.20),
                hover: c(40., 0.06, 0.17),
                selected: c(40., 0.07, 0.20),
                accent: c(h, s * 0.85, (l + 0.30).min(0.72)),
                accent_ink: c(40., 0.06, 0.10),
                accent_soft: c(h, s * 0.6, 0.20),
                code_bg: c(40., 0.06, 0.16),
                danger: c(2., 0.70, 0.62),
                danger_soft: c(2., 0.40, 0.20),
                success: c(168., 0.45, 0.50),
                warn_bg: c(40., 0.45, 0.22),
                warn_ink: c(42., 0.80, 0.78),
                scrim: hsla(0., 0., 0., 0.55),
                ui_font: fonts.0,
                serif_font: fonts.1,
                mono_font: fonts.2,
            }
        } else {
            Self {
                dark,
                paper: c(42., 0.33, 0.985),
                sidebar: c(40., 0.20, 0.955),
                surface: c(0., 0., 1.),
                ink: c(30., 0.08, 0.14),
                ink_soft: c(30., 0.05, 0.40),
                ink_faint: c(30., 0.04, 0.60),
                line: c(38., 0.16, 0.89),
                hover: c(38., 0.20, 0.925),
                selected: c(38., 0.22, 0.90),
                accent: c(h, s, l),
                accent_ink: c(0., 0., 1.),
                accent_soft: c(h, s * 0.7, 0.93),
                code_bg: c(38., 0.25, 0.93),
                danger: c(2., 0.66, 0.50),
                danger_soft: c(2., 0.70, 0.95),
                success: c(168., 0.75, 0.27),
                warn_bg: c(42., 0.88, 0.89),
                warn_ink: c(42., 1.0, 0.21),
                scrim: hsla(30. / 360., 0.1, 0.08, 0.45),
                ui_font: fonts.0,
                serif_font: fonts.1,
                mono_font: fonts.2,
            }
        }
    }

}

/// The current look, readable from any view with `cx.global::<Look>()`.
pub struct Look {
    pub dark: bool,
    pub accent: usize,
    pub p: Palette,
}

impl Global for Look {}

pub trait LookExt {
    fn look(&self) -> &Palette;
}

impl LookExt for App {
    fn look(&self) -> &Palette {
        &self.global::<Look>().p
    }
}

/// Install (or switch) the look: our palette plus the kit theme derived from it.
pub fn apply(dark: bool, accent: usize, cx: &mut App) {
    let p = Palette::new(dark, accent);
    cx.set_global(Look { dark, accent, p });
    // Switching mode reloads the kit's built-in colors, so it goes first; our colors go on top.
    Theme::change(if dark { ThemeMode::Dark } else { ThemeMode::Light }, None, cx);
    Theme::update(cx, |t| {
        let k = &mut t.colors;
        k.background = p.paper;
        k.foreground = p.ink;
        k.border = p.line;
        k.muted = p.hover;
        k.muted_foreground = p.ink_soft;
        k.accent = p.hover;
        k.accent_foreground = p.ink;
        k.primary = p.accent;
        k.primary_hover = p.accent.opacity(0.9);
        k.primary_active = p.accent.opacity(0.8);
        k.primary_foreground = p.accent_ink;
        k.secondary = p.hover;
        k.secondary_hover = p.selected;
        k.secondary_foreground = p.ink;
        k.button = p.surface;
        k.button_hover = p.hover;
        k.button_foreground = p.ink;
        k.input = p.line;
        k.ring = p.accent;
        k.caret = p.accent;
        k.selection = p.accent.opacity(0.22);
        k.link = p.accent;
        k.link_hover = p.accent;
        k.popover = p.surface;
        k.popover_foreground = p.ink;
        k.scrollbar = gpui_kit::transparent_black();
        k.scrollbar_thumb = p.ink_faint.opacity(0.35);
        k.scrollbar_thumb_hover = p.ink_faint.opacity(0.6);
        k.table = p.paper;
        k.table_head = p.paper;
        k.table_head_foreground = p.ink_soft;
        k.table_even = p.paper;
        k.table_hover = p.hover;
        k.table_active = p.accent_soft;
        k.table_active_border = p.accent;
        k.table_row_border = p.line;
        k.list = p.paper;
        k.list_hover = p.hover;
        k.list_active = p.accent_soft;
        k.list_active_border = p.accent;
        k.sidebar = p.sidebar;
        k.sidebar_foreground = p.ink;
        k.sidebar_border = p.line;
        k.title_bar = p.sidebar;
        k.title_bar_border = p.line;
        t.font_family = p.ui_font.into();
        t.font_size = px(15.);
        t.mono_font_family = p.mono_font.into();
        t.radius = px(6.);
        t.radius_lg = px(10.);
        t.shadow = false;
    });
}
