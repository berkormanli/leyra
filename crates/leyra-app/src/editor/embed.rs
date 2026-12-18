//! Non-text blocks: the divider (blocks/Divider.svelte) and embeds (blocks/Embed.svelte): a link,
//! an image, a video (played inline in a webview created on play: see `player`) or an uploaded file.

use std::collections::HashMap;
use std::io::Read as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use leyra_shared::blocks::{BlockNode, props};
use serde_json::json;

use super::{Editor, player};
use crate::api;
use crate::style::LookExt as _;
use crate::ui::{self, button, toast};

const MAX_IMAGE_BYTES: u64 = 16 * 1024 * 1024;

/// Per-block UI state of an embed (the empty form).
pub struct EmbedState {
    pub draft: Entity<InputState>,
    pub error: String,
    pub uploading: bool,
    /// Fraction of the upload sent ("Uploading 42%").
    pub progress: f64,
    _sub: Subscription,
}

/// Images by source (`file:<id>` or the url), loaded once.
#[derive(Clone)]
pub enum ImageSlot {
    Loading,
    Ready(Arc<Image>),
    Failed,
}

pub type Images = HashMap<String, ImageSlot>;

/// `toEmbedUrl`: watch/share URLs that have an embeddable player (the iframe's `src`).
pub fn player_url(url: &str) -> Option<String> {
    let (host, path, query) = split_url(url)?;
    let param = |name: &str| query.split('&').find_map(|kv| kv.strip_prefix(&format!("{name}="))).filter(|v| !v.is_empty());
    if host.ends_with("youtube.com") {
        if let Some(v) = param("v") {
            return Some(format!("https://www.youtube-nocookie.com/embed/{v}"));
        }
    }
    if host == "youtu.be" && path.len() > 1 {
        return Some(format!("https://www.youtube-nocookie.com/embed{path}"));
    }
    if host.ends_with("vimeo.com") && path.len() > 1 && path[1..].starts_with(|c: char| c.is_ascii_digit()) {
        return Some(format!("https://player.vimeo.com/video{path}"));
    }
    if host.ends_with("loom.com") && path.starts_with("/share/") {
        return Some(format!("https://www.loom.com/embed/{}", &path[7..]));
    }
    None
}

/// (host, path, query) of an http(s) URL.
fn split_url(url: &str) -> Option<(String, String, String)> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    let (before_frag, _) = rest.split_once('#').unwrap_or((rest, ""));
    let (before_query, query) = before_frag.split_once('?').unwrap_or((before_frag, ""));
    let (authority, path) = match before_query.find('/') {
        Some(i) => (&before_query[..i], &before_query[i..]),
        None => (before_query, "/"),
    };
    let host = authority.rsplit('@').next().unwrap_or(authority);
    let host = host.split(':').next().unwrap_or(host).to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }
    Some((host, path.to_string(), query.to_string()))
}

pub fn host_of(url: &str) -> String {
    split_url(url).map(|(h, _, _)| h).unwrap_or_else(|| url.to_string())
}

/// `IMAGE_RE`
pub fn looks_like_image(url: &str) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or(url).to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".gif", ".webp", ".avif"].iter().any(|e| path.ends_with(e))
}

/// The embed form's `submit`: `https://` is assumed when the scheme is missing.
pub fn normalize_link(value: &str) -> Result<String, &'static str> {
    let value = value.trim();
    if value.is_empty() {
        return Err("");
    }
    let candidate = if value.starts_with("http") { value.to_string() } else { format!("https://{value}") };
    let ok = (candidate.starts_with("http://") || candidate.starts_with("https://")) && !candidate.contains(char::is_whitespace) && split_url(&candidate).is_some();
    if !ok {
        return Err("Enter a valid http(s) link");
    }
    // `new URL(..).toString()` adds the root path.
    let (_, path, _) = split_url(&candidate).unwrap_or_default();
    Ok(if path == "/" && !candidate.trim_end_matches(['?', '#']).ends_with('/') && !candidate.contains(['?', '#']) { format!("{candidate}/") } else { candidate })
}

fn sniff(bytes: &[u8]) -> Option<ImageFormat> {
    Some(match bytes {
        [0x89, b'P', b'N', b'G', ..] => ImageFormat::Png,
        [0xFF, 0xD8, 0xFF, ..] => ImageFormat::Jpeg,
        [b'G', b'I', b'F', b'8', ..] => ImageFormat::Gif,
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => ImageFormat::Webp,
        [b'B', b'M', ..] => ImageFormat::Bmp,
        _ if bytes.starts_with(b"<svg") || bytes.starts_with(b"<?xml") => ImageFormat::Svg,
        _ => return None,
    })
}

fn fetch_image(url: &str) -> Option<Arc<Image>> {
    let response = ureq::get(url).timeout(std::time::Duration::from_secs(30)).call().ok()?;
    let mut bytes = vec![];
    response.into_reader().take(MAX_IMAGE_BYTES).read_to_end(&mut bytes).ok()?;
    let format = sniff(&bytes)?;
    Some(Arc::new(Image::from_bytes(format, bytes)))
}

pub fn mime_for(name: &str) -> &'static str {
    let ext = name.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "txt" => "text/plain",
        "md" => "text/markdown",
        "csv" => "text/csv",
        "json" => "application/json",
        "zip" => "application/zip",
        "mp4" => "video/mp4",
        "mp3" => "audio/mpeg",
        _ => "application/octet-stream",
    }
}

impl Editor {
    fn embed_state(&mut self, block_id: &str, window: &mut Window, cx: &mut Context<Self>) -> &mut EmbedState {
        if !self.embeds.contains_key(block_id) {
            let draft = ui::input_state("Paste a link (YouTube, image, website)…", window, cx);
            let id = block_id.to_string();
            let sub = cx.subscribe_in(&draft, window, move |this: &mut Self, _, ev: &InputEvent, _, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.submit_embed(&id, cx);
                }
            });
            self.embeds.insert(block_id.to_string(), EmbedState { draft, error: String::new(), uploading: false, progress: 0., _sub: sub });
        }
        self.embeds.get_mut(block_id).expect("just inserted")
    }

    pub(super) fn submit_embed(&mut self, block_id: &str, cx: &mut Context<Self>) {
        let Some(state) = self.embeds.get_mut(block_id) else { return };
        let value = ui::value(&state.draft, cx);
        match normalize_link(&value) {
            Ok(url) => {
                state.error.clear();
                self.update_props(block_id, props(&[("url", json!(url))]), cx);
            }
            Err("") => {}
            Err(e) => state.error = e.to_string(),
        }
        cx.notify();
    }

    fn upload_embed(&mut self, block_id: &str, cx: &mut Context<Self>) {
        if self.workspace_id.is_empty() {
            return;
        }
        let paths = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: None });
        let id = block_id.to_string();
        let ws = self.workspace_id.clone();
        let api = ui::client(cx);
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let _ = this.update(cx, |this, cx| {
                if let Some(s) = this.embeds.get_mut(&id) {
                    s.uploading = true;
                    s.error.clear();
                }
                cx.notify();
            });
            // The PUT reports how much it sent; the button shows it while the upload runs.
            let sent = Arc::new(AtomicU64::new(0));
            let done = Arc::new(AtomicBool::new(false));
            let (report, finished) = (sent.clone(), done.clone());
            let upload = cx.background_spawn(async move {
                let result = std::fs::read(&path).map_err(|e| e.to_string()).and_then(|bytes| {
                    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "file".into());
                    api::upload_file(&api, &ws, &name, mime_for(&name), &bytes, &|p| report.store(p.to_bits(), Ordering::Relaxed)).map_err(|e| e.message)
                });
                finished.store(true, Ordering::SeqCst);
                result
            });
            while !done.load(Ordering::SeqCst) {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                let progress = f64::from_bits(sent.load(Ordering::Relaxed));
                let _ = this.update(cx, |this, cx| {
                    if let Some(s) = this.embeds.get_mut(&id) {
                        if s.progress != progress {
                            s.progress = progress;
                            cx.notify();
                        }
                    }
                });
            }
            let result = upload.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(s) = this.embeds.get_mut(&id) {
                    s.uploading = false;
                    s.progress = 0.;
                    if let Err(e) = &result {
                        s.error = e.clone();
                    }
                }
                if let Ok(record) = result {
                    this.update_props(&id, props(&[("fileId", json!(record.id)), ("name", json!(record.name)), ("mime", json!(record.mime))]), cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Starts loading an image once; the slot says how far it is.
    fn image(&mut self, key: &str, file_id: Option<&str>, url: &str, cx: &mut Context<Self>) -> ImageSlot {
        if let Some(slot) = self.images.get(key) {
            return slot.clone();
        }
        self.images.insert(key.to_string(), ImageSlot::Loading);
        let api = ui::client(cx);
        let (key, file_id, url) = (key.to_string(), file_id.map(str::to_string), url.to_string());
        cx.spawn(async move |this, cx| {
            let image = cx
                .background_spawn(async move {
                    let url = match file_id {
                        Some(id) => api.url(&api::download_file(&api, &id).ok()?.url),
                        None => url,
                    };
                    fetch_image(&url)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.images.insert(key, image.map(ImageSlot::Ready).unwrap_or(ImageSlot::Failed));
                cx.notify();
            });
        })
        .detach();
        ImageSlot::Loading
    }

    fn open_file(&mut self, file_id: String, cx: &mut Context<Self>) {
        ui::spawn_api(cx, move |c| api::download_file(c, &file_id).map(|s| c.url(&s.url)), |_: &mut Self, res, cx| match res {
            Ok(url) => cx.open_url(&url),
            Err(err) => toast::error(cx, err.message),
        });
    }

    /// Plays the block's video inline (the poster's play button; also the self-test).
    pub fn play_embed(&mut self, block_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(src) = self.blocks.iter().find(|b| b.id == block_id).and_then(|b| player_url(b.prop_str("url").unwrap_or_default())) else { return };
        // WebView2's profile lives with the app's data (the self-test's stays in its temp folder).
        let data_dir = ui::with_cache(cx).and_then(|c| c.docs_dir().parent()?.parent().map(|root| root.join("webview")));
        player::play(cx.entity_id(), block_id, player::autoplay_src(&src), data_dir, window, cx);
        cx.notify();
    }

    /// The iframe's place (16:9, like `iframe { aspect-ratio: 16 / 9 }`): a poster with a play
    /// button until played, then the webview laid over it.
    fn render_player(&mut self, id: &str, url: &str, host: &str, src: &str, cx: &mut Context<Self>) -> AnyElement {
        let phase = player::phase(cx.entity_id(), id);
        let open = url.to_string();
        let open_link = div()
            .id(SharedString::from(format!("player-open-{id}")))
            .absolute()
            .top(px(8.))
            .right(px(8.))
            .px(px(8.))
            .py(px(3.))
            .rounded(px(4.))
            .text_size(px(12.))
            .text_color(rgba(0xffffffcc))
            .bg(rgba(0x00000066))
            .cursor_pointer()
            .hover(|s| s.bg(rgba(0x000000aa)))
            .child("Open in browser ↗")
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                cx.open_url(&open);
            });
        let centered = || v_flex().absolute().top_0().left_0().size_full().items_center().justify_center().gap(px(6.)).px_4().text_color(rgba(0xffffffdd)).text_size(px(13.));
        let frame = div()
            .id(SharedString::from(format!("player-{id}")))
            .relative()
            .w_full()
            .aspect_ratio(16. / 9.)
            .rounded(px(4.))
            .overflow_hidden()
            .bg(rgb(0x111214))
            .child(player::player_box(cx.entity_id(), id));
        match phase {
            None => {
                let play_id = id.to_string();
                frame
                    .cursor_pointer()
                    .child(
                        centered()
                            .child(div().size(px(64.)).rounded_full().bg(rgba(0xffffffe6)).text_color(rgb(0x111214)).text_size(px(24.)).flex().items_center().justify_center().pl(px(4.)).child("▶"))
                            .child(div().mt(px(6.)).text_size(px(15.)).text_color(gpui_kit::white()).child(format!("Video on {host}")))
                            .child(div().max_w_full().truncate().text_color(rgba(0xffffff99)).text_size(px(12.)).child(src.to_string())),
                    )
                    .child(open_link)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.play_embed(&play_id, window, cx);
                    }))
                    .into_any_element()
            }
            Some(player::Phase::Starting) => frame.child(centered().child("Loading the player…")).into_any_element(),
            Some(player::Phase::Playing) => frame.into_any_element(),
            Some(player::Phase::Failed(error)) => frame.child(centered().child(error)).child(open_link).into_any_element(),
        }
    }

    pub(super) fn render_embed(&mut self, block: &BlockNode, locked: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.look();
        let id = block.id.clone();
        let url = block.prop_str("url").unwrap_or_default().to_string();
        let file_id = block.prop_str("fileId").unwrap_or_default().to_string();
        let mime = block.prop_str("mime").unwrap_or_default().to_string();
        let name = block.prop_str("name").unwrap_or("File").to_string();
        let card = |eid: SharedString| {
            h_flex()
                .id(eid)
                .w_full()
                .gap(px(10.))
                .px(px(12.))
                .py(px(10.))
                .rounded(px(8.))
                .border_1()
                .border_color(p.line)
                .bg(p.surface)
                .cursor_pointer()
                .hover(|s| s.bg(p.hover))
        };
        let image = |slot: ImageSlot| -> AnyElement {
            match slot {
                ImageSlot::Ready(image) => img(image).max_w_full().rounded(px(4.)).into_any_element(),
                ImageSlot::Loading => div().h(px(120.)).w_full().rounded(px(4.)).bg(p.hover).into_any_element(),
                ImageSlot::Failed => div().text_color(p.ink_faint).text_size(px(13.)).child("Image could not be loaded").into_any_element(),
            }
        };
        let error = self.embeds.get(&id).map(|s| s.error.clone()).unwrap_or_default();
        let body: AnyElement = if !file_id.is_empty() {
            if mime.starts_with("image/") {
                let slot = self.image(&format!("file:{file_id}"), Some(&file_id), "", cx);
                image(slot)
            } else {
                card(format!("file-{id}").into())
                    .child(div().text_size(px(18.)).child("📎"))
                    .child(div().child(name))
                    .child(div().text_color(p.ink_faint).text_size(px(13.)).child(mime))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_file(file_id.clone(), cx)))
                    .into_any_element()
            }
        } else if !url.is_empty() {
            let host = host_of(&url);
            if let Some(player) = player_url(&url) {
                if player::supported() {
                    self.render_player(&id, &url, &host, &player, cx)
                } else {
                    let open = url.clone();
                    card(format!("player-{id}").into())
                        .child(div().size(px(36.)).rounded(px(6.)).bg(p.ink).text_color(p.paper).flex().items_center().justify_center().child("▶"))
                        .child(v_flex().min_w_0().child(div().child(format!("Video on {host}"))).child(div().text_size(px(12.)).text_color(p.ink_faint).truncate().child(player)))
                        .on_click(move |_, _, cx| cx.open_url(&open))
                        .into_any_element()
                }
            } else if looks_like_image(&url) {
                let slot = self.image(&url, None, &url, cx);
                image(slot)
            } else {
                let open = url.clone();
                card(format!("link-{id}").into())
                    .child(div().text_size(px(18.)).child("🔗"))
                    .child(v_flex().min_w_0().child(div().child(host)).child(div().text_size(px(12.)).text_color(p.ink_faint).truncate().child(url.clone())))
                    .on_click(move |_, _, cx| cx.open_url(&open))
                    .into_any_element()
            }
        } else if !locked {
            let state = self.embed_state(&id, window, cx);
            let uploading = state.uploading;
            let percent = (state.progress * 100.).round() as i64;
            let draft = state.draft.clone();
            let (submit_id, upload_id) = (id.clone(), id.clone());
            h_flex()
                .w_full()
                .gap_2()
                .p(px(10.))
                .rounded(px(8.))
                .bg(p.sidebar)
                .child(div().flex_1().min_w_0().child(ui::text_input(&draft)))
                .child(button(SharedString::from(format!("embed-{id}")), "Embed").on_click(cx.listener(move |this, _, _, cx| this.submit_embed(&submit_id, cx))))
                .child(div().text_color(p.ink_faint).child("or"))
                .child(
                    button(SharedString::from(format!("upload-{id}")), if uploading { format!("Uploading {percent}%") } else { "Upload file".into() })
                        .disabled(uploading || self.workspace_id.is_empty())
                        .on_click(cx.listener(move |this, _, _, cx| this.upload_embed(&upload_id, cx))),
                )
                .into_any_element()
        } else {
            div().text_color(p.ink_faint).child("Empty embed").into_any_element()
        };
        v_flex().w_full().py_1().gap_1().child(body).when(!error.is_empty(), |d| d.child(ui::error_text(error, cx))).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{host_of, looks_like_image, normalize_link, player_url};

    #[test]
    fn players_and_links() {
        assert_eq!(player_url("https://www.youtube.com/watch?v=abc123&t=1").as_deref(), Some("https://www.youtube-nocookie.com/embed/abc123"));
        assert_eq!(player_url("https://youtu.be/abc").as_deref(), Some("https://www.youtube-nocookie.com/embed/abc"));
        assert_eq!(player_url("https://vimeo.com/12345").as_deref(), Some("https://player.vimeo.com/video/12345"));
        assert_eq!(player_url("https://www.loom.com/share/xyz").as_deref(), Some("https://www.loom.com/embed/xyz"));
        assert_eq!(player_url("https://example.com/page"), None);
        assert!(looks_like_image("https://x.dev/a.PNG?w=1"));
        assert!(!looks_like_image("https://x.dev/a.html"));
        assert_eq!(host_of("https://docs.x.dev:8443/a"), "docs.x.dev");
        assert_eq!(normalize_link("example.com").as_deref(), Ok("https://example.com/"));
        assert_eq!(normalize_link("https://example.com/a?b").as_deref(), Ok("https://example.com/a?b"));
        assert_eq!(normalize_link("ftp nope"), Err("Enter a valid http(s) link"));
    }
}
