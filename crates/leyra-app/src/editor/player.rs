//! Inline video players for embed blocks. Embed.svelte plays YouTube/Vimeo/Loom in an `<iframe>`;
//! here a native child webview (wry: WebView2 on Windows) is laid over the block's 16:9 box and
//! loads a one-line page holding that same iframe.
//!
//! Memory comes first: the block shows a poster until play is pressed. Only then is a webview
//! created (that is when WebView2 starts its processes), and it is destroyed again as soon as the
//! block is not on screen (scrolled out, page changed, block deleted) or another embed starts, so
//! at most one exists at a time.
//!
//! Placement is redone every frame from three kinds of canvases:
//! - the player box (in the block) records its window bounds and the clip of its scroll containers;
//! - overlays (popovers, modals, side panels, drawers, toasts) carry an `occluder()` recording theirs;
//! - the title bar's `frame_hook()` clears both when the frame starts (its prepaint runs first) and
//!   applies them in its paint, which runs after every prepaint, deferred overlays included. The
//!   webview gets the box's bounds and a window region leaving out what is scrolled away or
//!   covered; a frame without the box destroys it. Minimizing the window hides it.
//!
//! Like the iframe it stands for, the player has 4 px rounded corners (the window region), and a
//! wheel over it scrolls the page once the player itself can't scroll: the wrapper page is
//! scrollable, so the browser chains the iframe's scroll to it, and it reports each step to the
//! app (IPC), which hands it to the page as a scroll event.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;

use gpui_kit::*;

/// What an embed block that has (or wants) a webview is doing. No entry = the poster.
#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    /// Play was pressed; the webview is being created.
    Starting,
    Playing,
    Failed(String),
}

/// Where the webview goes, in physical pixels of the window's client area.
#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    /// x, y, width, height of the whole player box (the webview's size: it never reflows).
    pub bounds: [i32; 4],
    /// Shown part, relative to `bounds` (left, top, right, bottom), minus the covered `holes`.
    /// `None` when the whole box shows.
    pub clip: Option<([i32; 4], Vec<[i32; 4]>)>,
    /// False while the window is minimized or something covers the whole visible part.
    pub visible: bool,
    /// Corner radius (Embed.svelte's iframe: 4px), physical pixels.
    pub radius: i32,
}

/// Embed.svelte: `iframe { border-radius: 4px }`.
const RADIUS: f32 = 4.;

struct Target {
    bounds: Bounds<Pixels>,
    clip: Bounds<Pixels>,
}

struct Live {
    owner: EntityId,
    block_id: String,
    generation: u64,
    view: Option<native::Webview>,
    failed: Option<String>,
    /// Set by the player box during this frame's prepaint.
    target: Option<Target>,
    applied: Option<Placement>,
}

thread_local! {
    static LIVE: RefCell<Option<Live>> = const { RefCell::new(None) };
    static OCCLUDERS: RefCell<Vec<Bounds<Pixels>>> = const { RefCell::new(Vec::new()) };
    /// Where each player box was drawn in the last frame (the self-test scrolls and checks with it).
    static BOXES: RefCell<HashMap<String, Bounds<Pixels>>> = RefCell::new(HashMap::new());
    static GENERATION: Cell<u64> = const { Cell::new(0) };
    static OBSERVING: Cell<bool> = const { Cell::new(false) };
    /// Self-test: the iframe loads a page the app serves instead of the provider (offline).
    static TEST_PAGE: Cell<bool> = const { Cell::new(false) };
    /// Wheel steps handed from the player to the page so far (the self-test counts them).
    static WHEEL_RELAYED: Cell<u64> = const { Cell::new(0) };
    /// The relayed steps' CSS px, summed (down positive), for the self-test's details.
    static WHEEL_PX: Cell<f32> = const { Cell::new(0.) };
    /// The last relayed steps (CSS px each), for the self-test's details.
    static WHEEL_LOG: std::cell::RefCell<Vec<f32>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Whether embeds can play inline here (otherwise the card opens the browser).
pub fn supported() -> bool {
    // On Linux only under X11: GPUI takes Wayland when WAYLAND_DISPLAY is set, which `main` clears
    // unless LEYRA_WAYLAND=1. Without a player, embeds open in the browser.
    native::SUPPORTED && (!cfg!(target_os = "linux") || std::env::var_os("WAYLAND_DISPLAY").is_none())
}

pub fn set_test_page(on: bool) {
    TEST_PAGE.set(on);
}

/// The iframe `src` for a player URL from `player_url`. Pressing play on the poster is the user's
/// gesture, so the providers that take it are asked to start right away (the web's iframe shows
/// the provider's own poster and needs that second click).
pub fn autoplay_src(player: &str) -> String {
    let starts = player.starts_with("https://www.youtube-nocookie.com/embed/") || player.starts_with("https://player.vimeo.com/video/");
    match (starts, player.contains('?')) {
        (false, _) => player.to_string(),
        (true, false) => format!("{player}?autoplay=1"),
        (true, true) => format!("{player}&autoplay=1"),
    }
}

pub fn phase(owner: EntityId, block_id: &str) -> Option<Phase> {
    LIVE.with(|l| {
        let l = l.borrow();
        let live = l.as_ref().filter(|l| l.owner == owner && l.block_id == block_id)?;
        Some(match (&live.view, &live.failed) {
            (_, Some(e)) => Phase::Failed(e.clone()),
            (Some(_), None) => Phase::Playing,
            (None, None) => Phase::Starting,
        })
    })
}

/// Starts `src` in a webview over `block_id`'s player box, replacing any other player.
pub fn play(owner: EntityId, block_id: &str, src: String, data_dir: Option<PathBuf>, window: &mut Window, cx: &mut App) {
    stop(cx);
    let generation = GENERATION.get() + 1;
    GENERATION.set(generation);
    let parent = raw_window_handle::HasWindowHandle::window_handle(&*window).map(|h| h.as_raw());
    let failed = parent.as_ref().err().map(|e| e.to_string());
    LIVE.set(Some(Live { owner, block_id: block_id.to_string(), generation, view: None, failed, target: None, applied: None }));
    if !OBSERVING.replace(true) {
        // Frames stop while minimized, so the hook cannot hide it then: this does.
        window
            .observe_window_visibility(|visibility, window, _| {
                if !visibility.is_visible() {
                    with_live(|live| {
                        if let Some(view) = &mut live.view {
                            view.hide();
                        }
                        live.applied = None;
                    });
                } else {
                    window.refresh();
                }
            })
            .detach();
    }
    let Ok(parent) = parent else { return };
    #[cfg(target_os = "linux")]
    if let Err(e) = native::prepare(cx) {
        with_live(|live| live.failed = Some(e));
        return;
    }
    let src = if TEST_PAGE.get() { native::TEST_SRC.to_string() } else { src };
    // Wheel steps the wrapper page reports (CSS px, down positive) become scroll events on the
    // page at the player box, as the browser scrolls the page when the iframe can't scroll. The
    // relay ends when the webview (which owns the sender) is dropped.
    let (wheel_tx, wheel_rx) = async_channel::unbounded::<f32>();
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        while let Ok(dy) = wheel_rx.recv().await {
            let at = with_live(|live| live.target.as_ref().map(|t| t.bounds.center()).or_else(|| live.applied.as_ref().map(|_| Point::default()))).flatten();
            let _ = cx.update_window(handle, |_, window, cx| {
                let position = at.filter(|p| *p != Point::default()).unwrap_or_else(|| window.mouse_position());
                let event = ScrollEvent { position, delta: ScrollDelta::Pixels(point(px(0.), px(-dy))), ..Default::default() };
                window.dispatch_event(PlatformInput::Scroll(event), cx);
                WHEEL_RELAYED.set(WHEEL_RELAYED.get() + 1);
                WHEEL_PX.set(WHEEL_PX.get() + dy);
                WHEEL_LOG.with(|l| {
                    let mut l = l.borrow_mut();
                    l.push(dy);
                    let n = l.len().saturating_sub(16);
                    l.drain(..n);
                });
            });
        }
    })
    .detach();
    cx.spawn(async move |cx| {
        // Built here, outside any update: WebView2's setup pumps window messages while it waits.
        let wanted = LIVE.with(|l| l.borrow().as_ref().is_some_and(|l| l.generation == generation));
        if !wanted {
            return;
        }
        let built = native::Webview::new(parent, &src, data_dir, wheel_tx);
        let unused = LIVE.with(|l| match l.borrow_mut().as_mut() {
            Some(live) if live.generation == generation => {
                match built {
                    Ok(view) => live.view = Some(view),
                    Err(e) => live.failed = Some(e),
                }
                None
            }
            _ => built.ok(),
        });
        drop(unused);
        cx.update(|cx| cx.refresh_windows());
    })
    .detach();
    window.refresh();
}

/// Destroys the player (if any).
pub fn stop(cx: &mut App) {
    let Some(live) = LIVE.take() else { return };
    if let Some(mut view) = live.view {
        view.hide();
        // Dropped outside the current update (closing it talks to WebView2).
        cx.spawn(async move |_| drop(view)).detach();
    }
}

fn with_live<R>(f: impl FnOnce(&mut Live) -> R) -> Option<R> {
    LIVE.with(|l| l.borrow_mut().as_mut().map(f))
}

/// Webviews alive in this process (created and not yet dropped).
pub fn alive() -> usize {
    native::alive()
}

/// Wheel steps the player has handed to the page so far.
pub fn wheel_relayed() -> u64 {
    WHEEL_RELAYED.get()
}

/// The last relayed steps, each in CSS px (down positive).
pub fn wheel_log() -> Vec<f32> {
    WHEEL_LOG.with(|l| l.borrow().clone())
}

/// The CSS px of those steps, summed (down positive).
pub fn wheel_relayed_px() -> f32 {
    WHEEL_PX.get()
}

/// Self-test: turns the mouse wheel over the playing video by `notches` (positive = toward the
/// user, i.e. scroll down), as window messages to the player's own windows (the real pointer
/// stays where it is). Returns how many of its windows took the message.
pub fn test_wheel(notches: i32) -> usize {
    let center = with_live(|live| live.applied.as_ref().map(|p| (p.bounds[0] + p.bounds[2] / 2, p.bounds[1] + p.bounds[3] / 2))).flatten();
    with_live(|live| live.view.as_ref().zip(center).map(|(v, c)| v.test_wheel(c, notches))).flatten().unwrap_or(0)
}

/// The OS's foreground window (the self-test checks that playing never takes it).
pub fn foreground_window() -> usize {
    native::foreground_window()
}

/// Where `block_id`'s player box was drawn in the last frame (window coordinates).
pub fn box_bounds(block_id: &str) -> Option<Bounds<Pixels>> {
    BOXES.with(|b| b.borrow().get(block_id).copied())
}

/// The player's state for checks: block, phase, the webview's real bounds (physical, in the
/// window's client area) and the last placement applied.
pub struct DebugState {
    pub block_id: String,
    pub phase: Phase,
    pub webview_bounds: Option<[i32; 4]>,
    pub placement: Option<Placement>,
    /// The webview's window region leaves its corners out but keeps its middle.
    pub rounded: Option<bool>,
    /// Physical width and height the page itself is laid out at (WebKitGTK sizes its widget apart
    /// from the window holding it).
    pub page_size: Option<[i32; 2]>,
}

pub fn debug_state() -> Option<DebugState> {
    LIVE.with(|l| {
        let l = l.borrow();
        let live = l.as_ref()?;
        let phase = match (&live.view, &live.failed) {
            (_, Some(e)) => Phase::Failed(e.clone()),
            (Some(_), None) => Phase::Playing,
            (None, None) => Phase::Starting,
        };
        Some(DebugState {
            block_id: live.block_id.clone(),
            phase,
            webview_bounds: live.view.as_ref().and_then(|v| v.bounds()),
            placement: live.applied.clone(),
            rounded: live.view.as_ref().and_then(|v| v.rounded()),
            page_size: live.view.as_ref().and_then(|v| v.page_size()),
        })
    })
}

/// The canvas inside a player box (absolute, filling it): records where the box is this frame.
pub fn player_box(owner: EntityId, block_id: &str) -> impl IntoElement {
    let id = block_id.to_string();
    canvas(
        move |bounds, window, _| {
            let clip = window.content_mask().bounds;
            BOXES.with(|b| b.borrow_mut().insert(id.clone(), bounds));
            with_live(|live| {
                if live.owner == owner && live.block_id == id {
                    live.target = Some(Target { bounds, clip });
                }
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Put inside an overlay (absolute, filling it): the player is cut out where the overlay is.
pub fn occluder() -> impl IntoElement {
    canvas(
        |bounds, window, _| {
            if LIVE.with(|l| l.borrow().is_some()) {
                // In a scrolled overlay (a long menu) this canvas moves with the content, but the
                // overlay's own clip, which has its size, stays: use that.
                let mask = window.content_mask().bounds;
                let mut at = bounds;
                if (mask.size.height - bounds.size.height).abs() < px(0.5) {
                    at.origin.y = mask.origin.y;
                }
                if (mask.size.width - bounds.size.width).abs() < px(0.5) {
                    at.origin.x = mask.origin.x;
                }
                OCCLUDERS.with(|o| o.borrow_mut().push(at));
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// In the title bar, which is the first thing drawn on every screen: starts and ends the frame.
pub fn frame_hook() -> impl IntoElement {
    canvas(
        |_, _, _| {
            OCCLUDERS.with(|o| o.borrow_mut().clear());
            BOXES.with(|b| b.borrow_mut().clear());
            with_live(|live| live.target = None);
        },
        |_, _, window, cx| apply_frame(window, cx),
    )
    .absolute()
    .top_0()
    .left_0()
    .size_0()
}

fn apply_frame(window: &mut Window, cx: &mut App) {
    let occluders = OCCLUDERS.with(|o| o.borrow().clone());
    let scale = window.scale_factor();
    let shown = window.is_visible();
    // None: keep it; Some(true): the box is gone or scrolled out, destroy.
    let verdict = with_live(|live| {
        let Some(target) = &live.target else { return true };
        let visible = target.bounds.intersect(&target.clip);
        if visible.size.width <= px(0.) || visible.size.height <= px(0.) {
            return true;
        }
        let Some(view) = &mut live.view else { return false };
        let placement = placement(target, &occluders, scale, shown);
        if live.applied.as_ref() != Some(&placement) {
            view.apply(&placement);
            live.applied = Some(placement);
        }
        false
    });
    match verdict {
        Some(true) => stop(cx),
        Some(false) => {
            // A click anywhere in the app takes the keyboard back from the webview.
            window.on_mouse_event(|_: &MouseDownEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    cx.spawn(async move |_| with_live(|live| live.view.as_ref().map(|v| v.focus_parent()))).detach();
                }
            });
        }
        None => {}
    }
}

fn placement(target: &Target, occluders: &[Bounds<Pixels>], scale: f32, window_visible: bool) -> Placement {
    let px = |v: Pixels| (v.as_f32() * scale).round() as i32;
    let b = target.bounds;
    let (x, y) = (px(b.left()), px(b.top()));
    let (w, h) = (px(b.right()) - x, px(b.bottom()) - y);
    let local = |r: Bounds<Pixels>| [px(r.left()) - x, px(r.top()) - y, px(r.right()) - x, px(r.bottom()) - y];
    let visible = b.intersect(&target.clip);
    let shown = local(visible);
    let holes: Vec<[i32; 4]> = occluders.iter().filter(|o| o.intersects(&visible)).map(|o| local(o.intersect(&visible))).filter(|r| r[2] > r[0] && r[3] > r[1]).collect();
    let covered = holes.iter().any(|r| r[0] <= shown[0] && r[1] <= shown[1] && r[2] >= shown[2] && r[3] >= shown[3]);
    let whole = shown == [0, 0, w, h] && holes.is_empty();
    Placement { bounds: [x, y, w, h], clip: (!whole).then_some((shown, holes)), visible: window_visible && !covered && w > 0 && h > 0, radius: (RADIUS * scale).round() as i32 }
}

/// The window region as rectangles (the X Shape extension takes these): the rounded box, cut to
/// the shown part, minus the holes; rows with the same spans are merged.
#[cfg_attr(not(any(target_os = "linux", target_os = "macos")), allow(dead_code))]
fn region_rects(p: &Placement) -> Vec<x11_rect::Rectangle> {
    let [_, _, w, h] = p.bounds;
    let r = p.radius.min(w / 2).min(h / 2).max(0);
    let (shown, holes) = match &p.clip {
        Some((shown, holes)) => (*shown, holes.as_slice()),
        None => ([0, 0, w, h], &[][..]),
    };
    // How far the rounded corner pulls row `y` in from each side.
    let inset = |y: i32| -> i32 {
        let d = if y < r { r - y } else if y >= h - r { y - (h - r) + 1 } else { 0 };
        if d == 0 { 0 } else { r - (((r * r - (d - 1) * (d - 1)) as f32).max(0.).sqrt().round() as i32).min(r) }
    };
    let spans = |y: i32| -> Vec<(i32, i32)> {
        let i = inset(y);
        let mut spans = vec![(i.max(shown[0]), (w - i).min(shown[2]))];
        for hole in holes.iter().filter(|o| y >= o[1] && y < o[3]) {
            spans = spans.into_iter().flat_map(|(a, b)| [(a, b.min(hole[0])), (a.max(hole[2]), b)]).collect();
        }
        spans.into_iter().filter(|(a, b)| b > a).collect()
    };
    let (top, bottom) = (shown[1].max(0), shown[3].min(h));
    let mut out = vec![];
    let mut run: Option<(i32, Vec<(i32, i32)>)> = None;
    for y in top..=bottom {
        let row = if y < bottom { spans(y) } else { vec![] };
        if run.as_ref().is_some_and(|(_, prev)| *prev == row) {
            continue;
        }
        if let Some((start, prev)) = run.take() {
            out.extend(prev.iter().map(|&(a, b)| x11_rect::Rectangle { x: a as i16, y: start as i16, width: (b - a) as u16, height: (y - start) as u16 }));
        }
        run = Some((y, row));
    }
    out
}

/// The rectangle `region_rects` returns: X's own on Linux, the same fields elsewhere (tests).
mod x11_rect {
    #[cfg(target_os = "linux")]
    pub use x11rb::protocol::xproto::Rectangle;
    #[cfg(not(target_os = "linux"))]
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Rectangle {
        pub x: i16,
        pub y: i16,
        pub width: u16,
        pub height: u16,
    }
}


/// The page the webview opens: the web's iframe, filling the view.
///
/// With `chained` (WebView2) the document itself is a tall scroller held in the middle: a wheel the
/// iframe doesn't use chains to it (as it would to the web page), and each change is posted to the
/// app as it happens (smooth or not); once scrolling has been idle for a moment it is moved back to
/// the middle. WebKitGTK doesn't chain a wheel out of a frame that listens for wheels itself
/// (YouTube's player does), so there the page doesn't scroll and every frame reports the wheels
/// it leaves unused instead (`FORWARD_WHEEL_JS`).
fn wrapper_html(src: &str, chained: bool) -> String {
    let src = src.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;");
    if !chained {
        return format!(
            "<!doctype html><html><head><meta charset=\"utf-8\"><title>Embedded media</title><style>html,body{{margin:0;height:100%;overflow:hidden;\
             background:#000}}iframe{{display:block;width:100%;height:100%;border:none}}</style></head><body><iframe title=\"Embedded media\" \
             src=\"{src}\" allow=\"autoplay; encrypted-media; picture-in-picture; fullscreen\" allowfullscreen></iframe></body></html>"
        );
    }
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>Embedded media</title><style>html{{scrollbar-width:none;overflow-x:hidden;\
         overscroll-behavior:none;background:#000}}body{{margin:0;height:20000px}}iframe{{position:fixed;inset:0;display:block;width:100%;height:100%;\
         border:none}}</style></head><body><iframe title=\"Embedded media\" src=\"{src}\" \
         allow=\"autoplay; encrypted-media; picture-in-picture; fullscreen\" allowfullscreen></iframe><script>const MID=10000;scrollTo(0,MID);\
         let last=MID;addEventListener('scroll',()=>{{const d=scrollY-last;last=scrollY;if(d&&window.ipc)window.ipc.postMessage('wheel:'+d);\
         if(Math.abs(scrollY-MID)>MID/2){{scrollTo(0,MID);last=MID}}}},{{passive:true}});</script></body></html>"
    )
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
/// Run in every frame (the provider's too): a wheel that the frame neither cancels nor can
/// scroll with is reported to the app, which scrolls the page (what chaining does in a browser).
/// WebKit also hands such a wheel to the parent frame, aimed at the `<iframe>`: that copy is
/// the inner frame's to report, so it is left alone.
const FORWARD_WHEEL_JS: &str = "(()=>{const h=window.webkit&&window.webkit.messageHandlers&&window.webkit.messageHandlers.ipc;if(!h)return;\
    const off=o=>o==='hidden'||o==='clip';\
    const room=(el,dy)=>dy>0?el.scrollTop+el.clientHeight<el.scrollHeight-1:el.scrollTop>0;\
    const can=(t,dy)=>{const d=document.documentElement,b=document.body;\
    for(let el=t&&t.nodeType===1?t:t&&t.parentElement;el&&el!==d&&el!==b;el=el.parentElement){const o=getComputedStyle(el).overflowY;\
    if((o==='auto'||o==='scroll')&&el.scrollHeight>el.clientHeight&&room(el,dy))return true}\
    const ro=getComputedStyle(d).overflowY,bo=b?getComputedStyle(b).overflowY:'visible';\
    const v=document.scrollingElement;return!!v&&!off(ro)&&!(ro==='visible'&&off(bo))&&room(v,dy)};\
    addEventListener('wheel',e=>{if(e.defaultPrevented||e.ctrlKey||!e.deltaY||(e.target&&e.target.tagName==='IFRAME')||can(e.target,e.deltaY))return;\
    const dy=e.deltaMode===1?e.deltaY*40:e.deltaMode===2?e.deltaY*innerHeight:e.deltaY;h.postMessage('wheel:'+dy)},{passive:true})})()";

#[cfg(any(target_os = "linux", target_os = "macos"))]
/// `scheme://host[:port]` of an http(s) URL.
fn origin_of(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://").map(|r| ("https", r)).or_else(|| url.strip_prefix("http://").map(|r| ("http", r)))?;
    let host = rest.1.split(['/', '?', '#']).next().filter(|h| !h.is_empty())?;
    Some(format!("{}://{}", rest.0, host.to_ascii_lowercase()))
}

/// The self-test's stand-in for a provider's player: a moving bar, no network.
const TEST_PLAYER_HTML: &str = "<!doctype html><html><head><meta charset=\"utf-8\"><style>html,body{margin:0;height:100%;overflow:hidden;\
     font:600 22px system-ui,sans-serif;color:#fff;background:linear-gradient(135deg,#1d3557,#457b9d)}main{height:100%;display:flex;\
     flex-direction:column;align-items:center;justify-content:center;gap:8px}small{font-size:14px;font-weight:400;opacity:.8}\
     #bar{position:absolute;left:0;bottom:0;height:8px;background:#e63946;animation:p 4s linear infinite}@keyframes p{from{width:0}to{width:100%}}\
     </style></head><body><main><div>&#9654; Leyra test player</div><small>served by the app, offline</small></main><div id=\"bar\"></div></body></html>";

#[cfg(windows)]
mod native {
    //! WebView2 through wry. The webview sits in a child window (wry's container), so a window
    //! region clips it to the visible part of the block.

    use std::borrow::Cow;
    use std::ffi::c_void;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, WindowHandle};
    use wry::dpi::{PhysicalPosition, PhysicalSize};
    use wry::http::{Request, Response};
    use wry::{NewWindowResponse, Rect, WebViewBuilder, WebViewBuilderExtWindows as _, WebViewExtWindows as _};

    use super::Placement;

    pub const SUPPORTED: bool = true;
    /// Pages the app serves to its webview (custom protocol `leyra`, `https://leyra.<path>` here).
    const ORIGIN: &str = "https://leyra.localhost/";
    pub const TEST_SRC: &str = "https://leyra.localhost/test-player";

    static ALIVE: AtomicUsize = AtomicUsize::new(0);

    /// wry's own defaults (no mini menu, no SmartScreen), autoplay (play was clicked in the app) and
    /// no smooth scrolling (each wheel step reaches the wrapper as one scroll, which it relays).
    /// Site isolation stays on, as in a browser: the provider's iframe gets its own renderer.
    const BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --disable-smooth-scrolling --autoplay-policy=no-user-gesture-required";

    pub fn alive() -> usize {
        ALIVE.load(Ordering::SeqCst)
    }

    pub fn foreground_window() -> usize {
        // SAFETY: no arguments; returns a handle or null.
        unsafe { ffi::GetForegroundWindow() as usize }
    }

    #[allow(non_snake_case)]
    mod ffi {
        use std::ffi::c_void;
        #[link(name = "gdi32")]
        unsafe extern "system" {
            pub fn CreateRectRgn(left: i32, top: i32, right: i32, bottom: i32) -> *mut c_void;
            pub fn CreateRoundRectRgn(left: i32, top: i32, right: i32, bottom: i32, w: i32, h: i32) -> *mut c_void;
            pub fn PtInRegion(region: *mut c_void, x: i32, y: i32) -> i32;
            pub fn CombineRgn(dst: *mut c_void, a: *mut c_void, b: *mut c_void, mode: i32) -> i32;
            pub fn DeleteObject(object: *mut c_void) -> i32;
        }
        #[link(name = "user32")]
        unsafe extern "system" {
            pub fn SetWindowRgn(hwnd: *mut c_void, region: *mut c_void, redraw: i32) -> i32;
            pub fn GetForegroundWindow() -> *mut c_void;
            pub fn GetWindowRgn(hwnd: *mut c_void, region: *mut c_void) -> i32;
            pub fn EnumChildWindows(parent: *mut c_void, f: unsafe extern "system" fn(*mut c_void, isize) -> i32, data: isize) -> i32;
            pub fn GetClassNameW(hwnd: *mut c_void, name: *mut u16, len: i32) -> i32;
            pub fn PostMessageW(hwnd: *mut c_void, msg: u32, w: usize, l: isize) -> i32;
            pub fn ClientToScreen(hwnd: *mut c_void, p: *mut [i32; 2]) -> i32;
            pub fn GetParent(hwnd: *mut c_void) -> *mut c_void;
        }
        #[link(name = "shell32")]
        unsafe extern "system" {
            pub fn ShellExecuteW(hwnd: *mut c_void, op: *const u16, file: *const u16, params: *const u16, dir: *const u16, show: i32) -> *mut c_void;
        }
        pub const RGN_AND: i32 = 1;
        pub const RGN_DIFF: i32 = 4;
        pub const WM_MOUSEWHEEL: u32 = 0x020A;
        pub const SW_SHOWNORMAL: i32 = 1;
    }

    /// The GPUI window, by its raw handle (taken while the window was borrowed).
    struct Parent(RawWindowHandle);
    impl HasWindowHandle for Parent {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            // SAFETY: the window outlives this call (the webview is built right away, on its thread).
            Ok(unsafe { WindowHandle::borrow_raw(self.0) })
        }
    }

    pub struct Webview {
        view: wry::WebView,
        shown: bool,
    }

    impl Webview {
        pub fn new(parent: RawWindowHandle, src: &str, data_dir: Option<PathBuf>, wheel: async_channel::Sender<f32>) -> Result<Self, String> {
            let page = super::wrapper_html(src, true);
            let mut context = wry::WebContext::new(data_dir);
            let view = WebViewBuilder::new_with_web_context(&mut context)
                .with_https_scheme(true)
                .with_additional_browser_args(BROWSER_ARGS)
                .with_custom_protocol("leyra".into(), move |_, request: Request<Vec<u8>>| {
                    let body = match request.uri().path() {
                        "/player" => page.clone(),
                        "/test-player" => super::TEST_PLAYER_HTML.to_string(),
                        _ => String::new(),
                    };
                    let status = if body.is_empty() { 404 } else { 200 };
                    Response::builder().status(status).header("Content-Type", "text/html; charset=utf-8").body(Cow::Owned(body.into_bytes())).unwrap_or_default()
                })
                .with_ipc_handler(move |request: Request<String>| {
                    if let Some(dy) = request.body().strip_prefix("wheel:").and_then(|d| d.parse::<f32>().ok()).filter(|d| d.is_finite()).map(|d| d.clamp(-2000., 2000.)) {
                        let _ = wheel.try_send(dy);
                    }
                })
                .with_url(format!("{ORIGIN}player"))
                .with_visible(false)
                .with_focused(false)
                .with_bounds(Rect { position: PhysicalPosition::new(0, 0).into(), size: PhysicalSize::new(1u32, 1u32).into() })
                .with_background_color((0, 0, 0, 255))
                .with_autoplay(true)
                .with_default_context_menus(false)
                .with_browser_accelerator_keys(false)
                // The page only holds the iframe: anything that leaves it goes to the browser.
                .with_navigation_handler(|url| {
                    let ours = url.starts_with(ORIGIN);
                    if !ours {
                        open_external(&url);
                    }
                    ours
                })
                .with_new_window_req_handler(|url, _| {
                    open_external(&url);
                    NewWindowResponse::Deny
                })
                .build_as_child(&Parent(parent))
                .map_err(|e| format!("The video player could not start ({e})"))?;
            ALIVE.fetch_add(1, Ordering::SeqCst);
            Ok(Webview { view, shown: false })
        }

        pub fn apply(&mut self, p: &Placement) {
            if !p.visible {
                self.hide();
                return;
            }
            let [x, y, w, h] = p.bounds;
            let _ = self.view.set_bounds(Rect { position: PhysicalPosition::new(x, y).into(), size: PhysicalSize::new(w.max(1) as u32, h.max(1) as u32).into() });
            let (w, h) = (w.max(1), h.max(1));
            let hwnd = self.view.hwnd().0 as *mut c_void;
            // SAFETY: plain GDI/USER calls on our own child window; the system owns a region once set.
            unsafe {
                // The rounded box (CreateRoundRectRgn excludes its right/bottom edge, hence +1;
                // its ellipse size is the diameter), cut to the shown part, minus the holes.
                let d = p.radius * 2;
                let region = if d > 0 { ffi::CreateRoundRectRgn(0, 0, w + 1, h + 1, d, d) } else { ffi::CreateRectRgn(0, 0, w, h) };
                if let Some((shown, holes)) = &p.clip {
                    let part = ffi::CreateRectRgn(shown[0], shown[1], shown[2], shown[3]);
                    ffi::CombineRgn(region, region, part, ffi::RGN_AND);
                    ffi::DeleteObject(part);
                    for r in holes {
                        let hole = ffi::CreateRectRgn(r[0], r[1], r[2], r[3]);
                        ffi::CombineRgn(region, region, hole, ffi::RGN_DIFF);
                        ffi::DeleteObject(hole);
                    }
                }
                if ffi::SetWindowRgn(hwnd, region, 1) == 0 {
                    ffi::DeleteObject(region);
                }
            }
            if !self.shown {
                let _ = self.view.set_visible(true);
                self.shown = true;
            }
        }

        pub fn hide(&mut self) {
            if self.shown {
                let _ = self.view.set_visible(false);
                self.shown = false;
            }
        }

        pub fn focus_parent(&self) {
            let _ = self.view.focus_parent();
        }

        /// Whether the window region leaves the corners out and keeps the middle.
        /// WebView2 lays the page out at the controller's bounds.
        pub fn page_size(&self) -> Option<[i32; 2]> {
            self.bounds().map(|[_, _, w, h]| [w, h])
        }

        pub fn rounded(&self) -> Option<bool> {
            let [_, _, w, h] = self.bounds()?;
            let hwnd = self.view.hwnd().0 as *mut c_void;
            // SAFETY: a scratch region we own and delete; GetWindowRgn copies into it.
            unsafe {
                let region = ffi::CreateRectRgn(0, 0, 0, 0);
                let kind = ffi::GetWindowRgn(hwnd, region);
                let corners = [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)].iter().all(|&(x, y)| ffi::PtInRegion(region, x, y) == 0);
                let middle = ffi::PtInRegion(region, w / 2, h / 2) != 0;
                ffi::DeleteObject(region);
                (kind > 1).then_some(corners && middle)
            }
        }

        /// Posts a wheel turn at `at` (client coordinates of the app window) to the webview's input
        /// windows. Returns how many took it.
        pub fn test_wheel(&self, at: (i32, i32), notches: i32) -> usize {
            unsafe extern "system" fn collect(hwnd: *mut c_void, data: isize) -> i32 {
                let mut name = [0u16; 64];
                // SAFETY: a buffer of the given length; `data` is the Vec below.
                unsafe {
                    let n = ffi::GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32).max(0) as usize;
                    if String::from_utf16_lossy(&name[..n]) == "Chrome_RenderWidgetHostHWND" {
                        (*(data as *mut Vec<usize>)).push(hwnd as usize);
                    }
                }
                1
            }
            let container = self.view.hwnd().0 as *mut c_void;
            let mut found: Vec<usize> = Vec::new();
            // SAFETY: enumeration over our own child windows with a callback that only reads class
            // names; the messages carry plain values.
            unsafe {
                ffi::EnumChildWindows(container, collect, &mut found as *mut Vec<usize> as isize);
                let mut screen = [at.0, at.1];
                ffi::ClientToScreen(ffi::GetParent(container), &mut screen);
                let delta = (-notches * 120) as i16 as u16 as usize;
                let l = ((screen[1] as i16 as u16 as isize) << 16) | (screen[0] as i16 as u16 as isize);
                found.iter().filter(|&&h| ffi::PostMessageW(h as *mut c_void, ffi::WM_MOUSEWHEEL, delta << 16, l) != 0).count()
            }
        }

        /// Physical x, y, width, height in the parent's client area.
        pub fn bounds(&self) -> Option<[i32; 4]> {
            let b = self.view.bounds().ok()?;
            let p = b.position.to_physical::<i32>(1.);
            let s = b.size.to_physical::<i32>(1.);
            Some([p.x, p.y, s.width, s.height])
        }
    }

    impl Drop for Webview {
        fn drop(&mut self) {
            ALIVE.fetch_sub(1, Ordering::SeqCst);
        }
    }

    fn open_external(url: &str) {
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return;
        }
        let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
        let (op, file) = (wide("open"), wide(url));
        // SAFETY: null-terminated UTF-16 strings that live across the call.
        unsafe {
            ffi::ShellExecuteW(std::ptr::null_mut(), op.as_ptr(), file.as_ptr(), std::ptr::null(), std::ptr::null(), ffi::SW_SHOWNORMAL);
        }
    }
}

#[cfg(target_os = "linux")]
mod native {
    //! WebKitGTK through wry, on X11: wry makes a plain X child window of ours and runs a GTK
    //! window inside it, so GTK is started on first play and its loop is run alongside GPUI's while
    //! a player exists. The child window is clipped with the X Shape extension (rounded corners,
    //! the scrolled-away part, overlays). Under Wayland GPUI's surface can't hold another client's
    //! window; `main` prefers X11 (XWayland) when both are there.

    use std::borrow::Cow;
    use std::cell::Cell;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use gpui_kit::App;
    use raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, WindowHandle, XlibWindowHandle};
    use gtk::prelude::{Cast as _, GtkWindowExt as _, WidgetExt as _};
    use webkit2gtk::{SettingsExt as _, WebContextExt as _, WebViewExt};
    use wry::dpi::{PhysicalPosition, PhysicalSize};
    use wry::http::{Request, Response};
    use wry::{NewWindowResponse, Rect, WebViewBuilder, WebViewExtUnix as _};
    use x11rb::connection::Connection as _;
    use x11rb::protocol::shape::{self, ConnectionExt as _};
    use x11rb::protocol::xproto::{ClipOrdering, ConnectionExt as _, Rectangle};
    use x11rb::rust_connection::RustConnection;

    use super::Placement;

    pub const SUPPORTED: bool = true;
    /// The app's own scheme: the offline test page.
    const SCHEME: &str = "leyra://localhost/";
    pub const TEST_SRC: &str = "leyra://localhost/test-player";
    /// The player page's address. As on Windows it is https: YouTube refuses to play (error 153)
    /// in a page that sends no referrer, and a `leyra:` page sends none. WebKit is handed the page
    /// itself (`load_html` with this as its base), so nothing is fetched from it.
    const PAGE: &str = "https://leyra.localhost/player";

    static ALIVE: AtomicUsize = AtomicUsize::new(0);

    thread_local! {
        static GTK: Cell<Option<bool>> = const { Cell::new(None) };
        static PUMPING: Cell<bool> = const { Cell::new(false) };
    }

    pub fn alive() -> usize {
        ALIVE.load(Ordering::SeqCst)
    }

    pub fn foreground_window() -> usize {
        x11rb::connect(None).ok().and_then(|(c, _)| c.get_input_focus().ok()?.reply().ok()).map(|f| f.focus as usize).unwrap_or(0)
    }

    /// Starts GTK (once) and runs its loop alongside GPUI's while a player exists.
    pub fn prepare(cx: &mut App) -> Result<(), String> {
        let ok = GTK.with(|g| match g.get() {
            Some(ok) => ok,
            None => {
                let ok = gtk::init().is_ok();
                g.set(Some(ok));
                ok
            }
        });
        if !ok {
            return Err("The video player could not start (GTK)".into());
        }
        if !PUMPING.replace(true) {
            cx.spawn(async move |cx| {
                let timer = cx.background_executor().clone();
                loop {
                    let mut n = 0;
                    while gtk::events_pending() && n < 200 {
                        gtk::main_iteration_do(false);
                        n += 1;
                    }
                    if alive() == 0 && !super::LIVE.with(|l| l.borrow().is_some()) {
                        PUMPING.set(false);
                        break;
                    }
                    timer.timer(Duration::from_millis(8)).await;
                }
            })
            .detach();
        }
        Ok(())
    }

    /// GPUI's X11 window, as the Xlib handle wry asks for (the same X window id).
    struct Parent(u32);
    impl HasWindowHandle for Parent {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            let raw = RawWindowHandle::Xlib(XlibWindowHandle::new(self.0 as _));
            // SAFETY: the window outlives this call (the webview is built right away, on its thread).
            Ok(unsafe { WindowHandle::borrow_raw(raw) })
        }
    }

    pub struct Webview {
        view: wry::WebView,
        conn: RustConnection,
        /// wry's X child window (the one that is shaped).
        child: u32,
        shown: bool,
    }

    fn children(conn: &RustConnection, window: u32) -> Vec<u32> {
        conn.query_tree(window).ok().and_then(|c| c.reply().ok()).map(|t| t.children).unwrap_or_default()
    }

    impl Webview {
        pub fn new(parent: RawWindowHandle, src: &str, data_dir: Option<PathBuf>, wheel: async_channel::Sender<f32>) -> Result<Self, String> {
            let parent = match parent {
                RawWindowHandle::Xcb(h) => h.window.get(),
                RawWindowHandle::Xlib(h) => h.window as u32,
                _ => return Err("Inline video needs X11 (the app runs under Wayland)".into()),
            };
            let (conn, _) = x11rb::connect(None).map_err(|e| format!("The video player could not start ({e})"))?;
            let before = children(&conn, parent);
            // WebKitGTK asks about the iframe's navigations too (WebView2 only the page's): the
            // provider's own pages stay in the player.
            let provider = super::origin_of(src);
            let page = super::wrapper_html(src, false);
            let mut context = wry::WebContext::new(data_dir);
            let view = WebViewBuilder::new_with_web_context(&mut context)
                .with_custom_protocol("leyra".into(), move |_, request: Request<Vec<u8>>| {
                    let body = match request.uri().path() {
                        "/test-player" => super::TEST_PLAYER_HTML.to_string(),
                        _ => String::new(),
                    };
                    let status = if body.is_empty() { 404 } else { 200 };
                    Response::builder().status(status).header("Content-Type", "text/html; charset=utf-8").body(Cow::Owned(body.into_bytes())).unwrap_or_default()
                })
                .with_initialization_script_for_main_only(super::FORWARD_WHEEL_JS, false)
                .with_ipc_handler(move |request: Request<String>| {
                    if let Some(dy) = request.body().strip_prefix("wheel:").and_then(|d| d.parse::<f32>().ok()).filter(|d| d.is_finite()).map(|d| d.clamp(-2000., 2000.)) {
                        let _ = wheel.try_send(dy);
                    }
                })
                .with_visible(false)
                .with_focused(false)
                .with_bounds(Rect { position: PhysicalPosition::new(0, 0).into(), size: PhysicalSize::new(1u32, 1u32).into() })
                .with_background_color((0, 0, 0, 255))
                .with_autoplay(true)
                .with_navigation_handler(move |url| {
                    let ours = url == PAGE || url.starts_with(SCHEME) || url == "about:blank" || provider.as_deref().is_some_and(|p| super::origin_of(&url).as_deref() == Some(p));
                    if !ours {
                        open_external(&url);
                    }
                    ours
                })
                .with_new_window_req_handler(|url, _| {
                    open_external(&url);
                    NewWindowResponse::Deny
                })
                .build_as_child(&Parent(parent))
                .map_err(|e| format!("The video player could not start ({e})"))?;
            // Each wheel step reaches the wrapper as one scroll, which it relays (as on Windows).
            if let Some(settings) = WebViewExt::settings(&view.webview()) {
                settings.set_enable_smooth_scrolling(false);
                // With LEYRA_LOG set, the player's console (and the provider's) goes to stdout.
                settings.set_enable_write_console_messages_to_stdout(std::env::var_os("LEYRA_LOG").is_some());
            }
            // One video at a time and no back/forward: WebKit's page and process caches would only
            // keep its processes (and memory) around after the player is gone.
            if let Some(context) = WebViewExt::context(&view.webview()) {
                context.set_cache_model(webkit2gtk::CacheModel::DocumentViewer);
            }
            view.webview().load_html(&page, Some(PAGE));
            let child = children(&conn, parent).into_iter().find(|w| !before.contains(w)).unwrap_or(0);
            ALIVE.fetch_add(1, Ordering::SeqCst);
            Ok(Webview { view, conn, child, shown: false })
        }

        pub fn apply(&mut self, p: &Placement) {
            if !p.visible {
                self.hide();
                return;
            }
            // Shown first: showing queues a GTK layout, which sizes the GTK window from its own
            // requested size, so that is set too (or the page keeps GTK's first 1x1 and paints nothing).
            if !self.shown {
                let _ = self.view.set_visible(true);
                self.shown = true;
            }
            let [x, y, w, h] = p.bounds;
            let _ = self.view.set_bounds(Rect { position: PhysicalPosition::new(x, y).into(), size: PhysicalSize::new(w.max(1) as u32, h.max(1) as u32).into() });
            let webview = self.view.webview();
            if let Some(window) = webview.toplevel().and_then(|t| t.downcast::<gtk::Window>().ok()) {
                let scale = webview.scale_factor().max(1);
                window.resize((w / scale).max(1), (h / scale).max(1));
            }
            if self.child != 0 {
                let rects = super::region_rects(p);
                let _ = self.conn.shape_rectangles(shape::SO::SET, shape::SK::BOUNDING, ClipOrdering::UNSORTED, self.child, 0, 0, &rects);
                let _ = self.conn.flush();
            }
        }

        pub fn hide(&mut self) {
            if self.shown {
                let _ = self.view.set_visible(false);
                self.shown = false;
            }
        }

        pub fn focus_parent(&self) {
            let _ = self.view.focus_parent();
        }

        /// Physical x, y, width, height in the parent's client area.
        pub fn bounds(&self) -> Option<[i32; 4]> {
            let b = self.view.bounds().ok()?;
            let p = b.position.to_physical::<i32>(1.);
            let s = b.size.to_physical::<i32>(1.);
            Some([p.x, p.y, s.width, s.height])
        }

        /// Whether the child's shape leaves the corners out and keeps the middle.
        /// The WebKit widget's allocation (it stays 1x1, and paints nothing, until GTK lays it out).
        pub fn page_size(&self) -> Option<[i32; 2]> {
            let webview = self.view.webview();
            let scale = webview.scale_factor().max(1);
            Some([webview.allocated_width() * scale, webview.allocated_height() * scale])
        }

        pub fn rounded(&self) -> Option<bool> {
            let [_, _, w, h] = self.bounds()?;
            let rects = self.conn.shape_get_rectangles(self.child, shape::SK::BOUNDING).ok()?.reply().ok()?.rectangles;
            let inside = |x: i32, y: i32| rects.iter().any(|r: &Rectangle| x >= r.x as i32 && y >= r.y as i32 && x < r.x as i32 + r.width as i32 && y < r.y as i32 + r.height as i32);
            let corners = [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)].iter().all(|&(x, y)| !inside(x, y));
            Some(corners && inside(w / 2, h / 2))
        }

        /// Self-test on a virtual display only (LEYRA_SELFTEST_XTEST=1): moves the X pointer over
        /// `at` (client coordinates of the app window) and turns the wheel with XTest.
        pub fn test_wheel(&self, at: (i32, i32), notches: i32) -> usize {
            use x11rb::protocol::xproto::{BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT, MOTION_NOTIFY_EVENT};
            use x11rb::protocol::xtest::ConnectionExt as _;
            if std::env::var("LEYRA_SELFTEST_XTEST").as_deref() != Ok("1") || self.child == 0 {
                return 0;
            }
            let conn = &self.conn;
            let Some(tree) = conn.query_tree(self.child).ok().and_then(|c| c.reply().ok()) else { return 0 };
            let Some(t) = conn.translate_coordinates(tree.parent, tree.root, at.0 as i16, at.1 as i16).ok().and_then(|c| c.reply().ok()) else { return 0 };
            let _ = conn.xtest_fake_input(MOTION_NOTIFY_EVENT, 0, 0, tree.root, t.dst_x, t.dst_y, 0);
            let button = if notches > 0 { 5 } else { 4 };
            for _ in 0..notches.unsigned_abs() {
                let _ = conn.xtest_fake_input(BUTTON_PRESS_EVENT, button, 0, tree.root, 0, 0, 0);
                let _ = conn.xtest_fake_input(BUTTON_RELEASE_EVENT, button, 0, tree.root, 0, 0, 0);
            }
            let _ = conn.flush();
            1
        }
    }

    impl Drop for Webview {
        fn drop(&mut self) {
            ALIVE.fetch_sub(1, Ordering::SeqCst);
        }
    }

    fn open_external(url: &str) {
        if url.starts_with("https://") || url.starts_with("http://") {
            let _ = std::process::Command::new("xdg-open").arg(url).spawn();
        }
    }

}

#[cfg(target_os = "macos")]
mod native {
    //! WKWebView through wry (its child web view), moved into a clipping view over GPUI's view:
    //! the clip view is the shown part (so the scrolled-away part neither draws nor takes clicks),
    //! and a layer mask rounds the corners and cuts out overlays, as WebView2's window region and
    //! X11's shape do on the other platforms. As with WebKitGTK, the page doesn't scroll and
    //! every frame reports the wheels it leaves unused (`FORWARD_WHEEL_JS`).

    use std::borrow::Cow;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use objc2::MainThreadMarker;
    use objc2::rc::Retained;
    use objc2_app_kit::{NSEvent, NSScreen, NSView, NSWorkspace};
    use objc2_core_foundation::{CGPoint, CGRect, CGSize};
    use objc2_core_graphics::{CGEvent, CGMutablePath, CGScrollEventUnit};
    use objc2_foundation::{NSString, NSURL};
    use objc2_quartz_core::CAShapeLayer;
    use raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, WindowHandle};
    use wry::dpi::{PhysicalPosition, PhysicalSize};
    use wry::http::{Request, Response};
    use wry::{NewWindowResponse, Rect, WebViewBuilder, WebViewExtMacOS as _};

    use super::Placement;
    use super::x11_rect::Rectangle;

    pub const SUPPORTED: bool = true;
    /// The app's own scheme: the offline test page.
    const SCHEME: &str = "leyra://localhost/";
    pub const TEST_SRC: &str = "leyra://localhost/test-player";
    /// The player page's address: https, as on the other platforms (YouTube refuses to play in a
    /// page that sends no referrer). WebKit is handed the page itself, so nothing is fetched.
    const PAGE: &str = "https://leyra.localhost/player";

    static ALIVE: AtomicUsize = AtomicUsize::new(0);

    pub fn alive() -> usize {
        ALIVE.load(Ordering::SeqCst)
    }

    /// The frontmost app's process id (starting a player must not bring Leyra forward).
    pub fn foreground_window() -> usize {
        NSWorkspace::sharedWorkspace().frontmostApplication().map(|a| a.processIdentifier() as usize).unwrap_or(0)
    }

    /// GPUI's view, by its raw handle (taken while the window was borrowed).
    struct Parent(RawWindowHandle);
    impl HasWindowHandle for Parent {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            // SAFETY: the view outlives this call (the web view is built right away, on its thread).
            Ok(unsafe { WindowHandle::borrow_raw(self.0) })
        }
    }

    pub struct Webview {
        view: wry::WebView,
        /// GPUI's view, and the view clipping the web view to its shown part (inside GPUI's).
        host: Retained<NSView>,
        clip: Retained<NSView>,
        shown: bool,
        /// The mask's rectangles (physical pixels, top-left origin), for the self-test.
        region: Vec<Rectangle>,
    }

    fn scale(view: &NSView) -> f64 {
        view.window().map(|w| w.backingScaleFactor()).unwrap_or(1.)
    }

    impl Webview {
        pub fn new(parent: RawWindowHandle, src: &str, data_dir: Option<PathBuf>, wheel: async_channel::Sender<f32>) -> Result<Self, String> {
            let RawWindowHandle::AppKit(handle) = parent else {
                return Err("The video player could not start (no AppKit view)".into());
            };
            let mtm = MainThreadMarker::new().ok_or("The video player must start on the main thread")?;
            // SAFETY: GPUI's live NSView, retained here for the player's life.
            let host = unsafe { Retained::retain(handle.ns_view.as_ptr().cast::<NSView>()) }.ok_or("The video player could not start (no AppKit view)")?;
            let provider = super::origin_of(src);
            let page = super::wrapper_html(src, false);
            let mut context = wry::WebContext::new(data_dir);
            let view = WebViewBuilder::new_with_web_context(&mut context)
                .with_custom_protocol("leyra".into(), move |_, request: Request<Vec<u8>>| {
                    let body = match request.uri().path() {
                        "/test-player" => super::TEST_PLAYER_HTML.to_string(),
                        _ => String::new(),
                    };
                    let status = if body.is_empty() { 404 } else { 200 };
                    Response::builder().status(status).header("Content-Type", "text/html; charset=utf-8").body(Cow::Owned(body.into_bytes())).unwrap_or_default()
                })
                .with_initialization_script_for_main_only(super::FORWARD_WHEEL_JS, false)
                .with_ipc_handler(move |request: Request<String>| {
                    if let Some(dy) = request.body().strip_prefix("wheel:").and_then(|d| d.parse::<f32>().ok()).filter(|d| d.is_finite()).map(|d| d.clamp(-2000., 2000.)) {
                        let _ = wheel.try_send(dy);
                    }
                })
                .with_visible(false)
                .with_focused(false)
                .with_bounds(Rect { position: PhysicalPosition::new(0, 0).into(), size: PhysicalSize::new(1u32, 1u32).into() })
                .with_autoplay(true)
                .with_navigation_handler(move |url| {
                    // The page, the app's scheme, and the provider's own pages (WebKit asks about
                    // the iframe's navigations too); anything else goes to the browser.
                    let ours = url == PAGE || url.starts_with(SCHEME) || url == "about:blank" || url == "about:srcdoc" || provider.as_deref().is_some_and(|p| super::origin_of(&url).as_deref() == Some(p));
                    if !ours {
                        open_external(&url);
                    }
                    ours
                })
                .with_new_window_req_handler(|url, _| {
                    open_external(&url);
                    NewWindowResponse::Deny
                })
                .build_as_child(&Parent(parent))
                .map_err(|e| format!("The video player could not start ({e})"))?;
            let web = view.webview();
            web.setWantsLayer(true);
            let clip = NSView::initWithFrame(mtm.alloc(), CGRect::new(CGPoint::new(0., 0.), CGSize::new(1., 1.)));
            clip.setWantsLayer(true);
            if let Some(layer) = clip.layer() {
                layer.setMasksToBounds(true);
            }
            clip.setHidden(true);
            host.addSubview(&clip);
            web.removeFromSuperview();
            clip.addSubview(&web);
            // The offline test player is the app's own scheme: WebKit won't load it in an https page.
            let base = NSURL::URLWithString(&NSString::from_str(if src.starts_with(SCHEME) { "leyra://localhost/player" } else { PAGE }));
            // SAFETY: a WKWebView we own, on the main thread.
            unsafe { web.loadHTMLString_baseURL(&NSString::from_str(&page), base.as_deref()) };
            ALIVE.fetch_add(1, Ordering::SeqCst);
            Ok(Webview { view, host, clip, shown: false, region: Vec::new() })
        }

        pub fn apply(&mut self, p: &Placement) {
            if !p.visible {
                self.hide();
                return;
            }
            let [x, y, w, h] = p.bounds;
            let [l, t, r, b] = p.clip.as_ref().map_or([0, 0, w, h], |(shown, _)| *shown);
            // The clip view: the shown part, in GPUI's view (points; AppKit's y is up unless flipped).
            let s = scale(&self.host);
            let (cw, ch) = ((r - l).max(1) as f64 / s, (b - t).max(1) as f64 / s);
            let top = (y + t) as f64 / s;
            let cy = if self.host.isFlipped() { top } else { self.host.frame().size.height - top - ch };
            self.clip.setFrame(CGRect::new(CGPoint::new((x + l) as f64 / s, cy), CGSize::new(cw, ch)));
            // The web view keeps the whole box's size, placed in the clip view.
            let _ = self.view.set_bounds(Rect { position: PhysicalPosition::new(-l, -t).into(), size: PhysicalSize::new(w.max(1) as u32, h.max(1) as u32).into() });
            let web = self.view.webview();
            self.region = super::region_rects(p);
            if let Some(layer) = web.layer() {
                let s = scale(&web);
                let flipped = web.isFlipped();
                let path = CGMutablePath::new();
                for r in &self.region {
                    let top = if flipped { r.y as f64 } else { h as f64 - r.y as f64 - r.height as f64 };
                    let rect = CGRect::new(CGPoint::new(r.x as f64 / s, top / s), CGSize::new(r.width as f64 / s, r.height as f64 / s));
                    // SAFETY: no transform (null), a path we own.
                    unsafe { CGMutablePath::add_rect(Some(&path), std::ptr::null(), rect) };
                }
                let mask = CAShapeLayer::new();
                mask.setFrame(layer.bounds());
                mask.setPath(Some(&path));
                // SAFETY: a mask layer we own, set on the web view's own layer.
                unsafe { layer.setMask(Some(&mask)) };
            }
            if !self.shown {
                self.clip.setHidden(false);
                let _ = self.view.set_visible(true);
                self.shown = true;
            }
        }

        pub fn hide(&mut self) {
            if self.shown {
                self.clip.setHidden(true);
                self.shown = false;
            }
        }

        pub fn focus_parent(&self) {
            let _ = self.view.focus_parent();
        }

        /// Physical x, y, width, height in GPUI's view (top-left origin).
        pub fn bounds(&self) -> Option<[i32; 4]> {
            let web = self.view.webview();
            let f = web.convertRect_toView(web.bounds(), Some(&self.host));
            let s = scale(&self.host);
            let top = if self.host.isFlipped() { f.origin.y } else { self.host.frame().size.height - f.origin.y - f.size.height };
            Some([(f.origin.x * s).round() as i32, (top * s).round() as i32, (f.size.width * s).round() as i32, (f.size.height * s).round() as i32])
        }

        /// WebKit lays the page out at the web view's frame.
        pub fn page_size(&self) -> Option<[i32; 2]> {
            let web = self.view.webview();
            let s = scale(&web);
            let f = web.frame();
            Some([(f.size.width * s).round() as i32, (f.size.height * s).round() as i32])
        }

        /// Whether the mask leaves the corners out and keeps the middle.
        pub fn rounded(&self) -> Option<bool> {
            let [_, _, w, h] = self.bounds()?;
            self.view.webview().layer()?.mask()?;
            let inside = |x: i32, y: i32| self.region.iter().any(|r| x >= r.x as i32 && y >= r.y as i32 && x < r.x as i32 + r.width as i32 && y < r.y as i32 + r.height as i32);
            let corners = [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)].iter().all(|&(x, y)| !inside(x, y));
            Some(corners && inside(w / 2, h / 2))
        }

        /// Self-test: a wheel event made with Core Graphics at `at` (GPUI view coordinates,
        /// physical), handed straight to the web view (nothing is posted to the system).
        pub fn test_wheel(&self, at: (i32, i32), notches: i32) -> usize {
            let web = self.view.webview();
            let Some(window) = web.window() else { return 0 };
            let parent = &self.host;
            let s = scale(&web);
            let local = if parent.isFlipped() { CGPoint::new(at.0 as f64 / s, at.1 as f64 / s) } else { CGPoint::new(at.0 as f64 / s, parent.frame().size.height - at.1 as f64 / s) };
            let in_window = parent.convertPoint_toView(local, None);
            let on_screen = window.convertPointToScreen(in_window);
            // Core Graphics' global space has its origin at the top left of the main screen.
            let Some(mtm) = MainThreadMarker::new() else { return 0 };
            let main_height = NSScreen::screens(mtm).firstObject().map(|m| m.frame().size.height).unwrap_or(0.);
            let global = CGPoint::new(on_screen.x, main_height - on_screen.y);
            let mut sent = 0;
            for _ in 0..notches.unsigned_abs() {
                let Some(event) = CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Line, 1, if notches > 0 { -1 } else { 1 }, 0, 0) else { break };
                CGEvent::set_location(Some(&event), global);
                let Some(mut ns) = NSEvent::eventWithCGEvent(&event) else { break };
                // An event with no window may give its screen point as its window point: correct
                // the location so the web view sees the point it was aimed at.
                let got = ns.locationInWindow();
                let (dx, dy) = (got.x - in_window.x, got.y - in_window.y);
                if dx.abs() > 0.5 || dy.abs() > 0.5 {
                    CGEvent::set_location(Some(&event), CGPoint::new(global.x - dx, global.y + dy));
                    let Some(fixed) = NSEvent::eventWithCGEvent(&event) else { break };
                    ns = fixed;
                }
                web.scrollWheel(&ns);
                sent = 1;
            }
            sent
        }
    }

    impl Drop for Webview {
        fn drop(&mut self) {
            self.clip.removeFromSuperview();
            ALIVE.fetch_sub(1, Ordering::SeqCst);
        }
    }

    fn open_external(url: &str) {
        if url.starts_with("https://") || url.starts_with("http://") {
            let _ = std::process::Command::new("open").arg(url).spawn();
        }
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod native {
    //! No inline player on this platform yet: embeds open in the browser.

    use std::path::PathBuf;

    use super::Placement;

    pub const SUPPORTED: bool = false;
    pub const TEST_SRC: &str = "";

    pub fn alive() -> usize {
        0
    }

    pub fn foreground_window() -> usize {
        0
    }

    pub struct Webview;

    impl Webview {
        pub fn new(_: raw_window_handle::RawWindowHandle, _: &str, _: Option<PathBuf>, _: async_channel::Sender<f32>) -> Result<Self, String> {
            Err("Inline video is not available on this platform".into())
        }
        pub fn rounded(&self) -> Option<bool> {
            None
        }
        pub fn page_size(&self) -> Option<[i32; 2]> {
            None
        }
        pub fn test_wheel(&self, _: (i32, i32), _: i32) -> usize {
            0
        }
        pub fn apply(&mut self, _: &Placement) {}
        pub fn hide(&mut self) {}
        pub fn focus_parent(&self) {}
        pub fn bounds(&self) -> Option<[i32; 4]> {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Placement, Target, autoplay_src, placement, wrapper_html};
    use gpui_kit::{Bounds, Pixels, point, px, size};

    fn b(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
    }

    #[test]
    fn autoplay_only_where_the_provider_takes_it() {
        assert_eq!(autoplay_src("https://www.youtube-nocookie.com/embed/abc"), "https://www.youtube-nocookie.com/embed/abc?autoplay=1");
        assert_eq!(autoplay_src("https://player.vimeo.com/video/1?h=2"), "https://player.vimeo.com/video/1?h=2&autoplay=1");
        assert_eq!(autoplay_src("https://www.loom.com/embed/xyz"), "https://www.loom.com/embed/xyz");
    }

    #[test]
    fn placement_clips_scroll_and_overlays() {
        // Whole box on screen at scale 2: no region.
        let t = Target { bounds: b(10., 20., 100., 50.), clip: b(0., 0., 500., 500.) };
        let p = placement(&t, &[], 2., true);
        assert_eq!(p, Placement { bounds: [20, 40, 200, 100], clip: None, visible: true, radius: 8 });
        // Top 20 px scrolled under the bar; a popover over the right side.
        let t = Target { bounds: b(10., 20., 100., 50.), clip: b(0., 40., 500., 460.) };
        let p = placement(&t, &[b(90., 0., 50., 300.), b(400., 400., 10., 10.)], 1., true);
        assert_eq!(p.clip, Some(([0, 20, 100, 50], vec![[80, 20, 100, 50]])));
        assert!(p.visible);
        // A modal over everything hides it; so does a minimized window.
        assert!(!placement(&t, &[b(0., 0., 500., 500.)], 1., true).visible);
        assert!(!placement(&t, &[], 1., false).visible);
    }

    #[test]
    fn region_rects_round_the_corners_and_cut_holes() {
        let inside = |rects: &[super::x11_rect::Rectangle], x: i32, y: i32| {
            rects.iter().any(|r| x >= r.x as i32 && y >= r.y as i32 && x < r.x as i32 + r.width as i32 && y < r.y as i32 + r.height as i32)
        };
        let whole = Placement { bounds: [0, 0, 100, 50], clip: None, visible: true, radius: 4 };
        let rects = super::region_rects(&whole);
        assert!(!inside(&rects, 0, 0) && !inside(&rects, 99, 49) && inside(&rects, 50, 25) && inside(&rects, 0, 25) && inside(&rects, 4, 0));
        let area: i32 = rects.iter().map(|r| r.width as i32 * r.height as i32).sum();
        assert!(area > 100 * 50 - 30 && area < 100 * 50, "{area}");
        // Top 10 px scrolled away, a popover over the middle.
        let cut = Placement { clip: Some(([0, 10, 100, 50], vec![[20, 20, 40, 30]])), ..whole };
        let rects = super::region_rects(&cut);
        assert!(!inside(&rects, 50, 5) && !inside(&rects, 30, 25) && inside(&rects, 50, 25) && inside(&rects, 10, 25));
    }


    #[test]
    fn wrapper_escapes_the_src() {
        for chained in [true, false] {
            let html = wrapper_html("https://x.dev/a?b=1&c=\"><script>", chained);
            assert!(html.contains("src=\"https://x.dev/a?b=1&amp;c=&quot;&gt;&lt;script&gt;\""));
            assert!(html.contains("allowfullscreen"));
        }
    }
}
