//! Port of lib/components/Presence.svelte: up to five peer avatars (+N) and the sync status.
//! Fed by the page editor's sync client (status and awareness peers).

use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::style::LookExt as _;
use crate::sync::ConnectionStatus;
use leyra_shared::protocol::AwarenessState;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum SyncStatus {
    Online,
    Connecting,
    Offline,
    Denied,
}

impl From<ConnectionStatus> for SyncStatus {
    fn from(status: ConnectionStatus) -> Self {
        match status {
            ConnectionStatus::Online => SyncStatus::Online,
            ConnectionStatus::Connecting => SyncStatus::Connecting,
            ConnectionStatus::Offline => SyncStatus::Offline,
            ConnectionStatus::Denied => SyncStatus::Denied,
        }
    }
}

impl SyncStatus {
    fn title(self) -> &'static str {
        match self {
            SyncStatus::Online => "Live",
            SyncStatus::Connecting => "Connecting…",
            SyncStatus::Offline => "Offline — changes saved locally",
            SyncStatus::Denied => "No sync access",
        }
    }
    fn label(self) -> &'static str {
        match self {
            SyncStatus::Online => "Live",
            SyncStatus::Offline => "Offline",
            SyncStatus::Denied => "Read-only",
            SyncStatus::Connecting => "…",
        }
    }
}

/// An awareness peer (`AwarenessState.user`).
#[derive(Clone, Debug, PartialEq)]
pub struct Peer {
    pub id: String,
    pub name: String,
    pub color: Hsla,
}

impl From<&AwarenessState> for Peer {
    fn from(state: &AwarenessState) -> Self {
        Peer { id: state.user.id.clone(), name: state.user.name.clone(), color: hex_color(&state.user.color) }
    }
}

/// `#rrggbb` (the presence palette) to a color; anything else is grey.
pub fn hex_color(hex: &str) -> Hsla {
    u32::from_str_radix(hex.trim_start_matches('#'), 16).ok().filter(|_| hex.len() == 7).map(|v| rgb(v).into()).unwrap_or_else(|| hsla(0., 0., 0.55, 1.))
}

/// The presence tooltip: "{name} is here".
pub fn here(name: &str) -> String {
    format!("{name} is here")
}

pub fn initials(name: &str) -> String {
    let s: String = name.split(|c: char| c.is_whitespace() || "@._-".contains(c)).filter(|s| !s.is_empty()).take(2).filter_map(|s| s.chars().next()).flat_map(|c| c.to_uppercase()).collect();
    if s.is_empty() { "?".into() } else { s }
}

pub fn render(peers: &[Peer], status: SyncStatus, cx: &App) -> impl IntoElement {
    let p = *cx.look();
    let mut unique: Vec<&Peer> = vec![];
    for peer in peers {
        if !unique.iter().any(|u| u.id == peer.id) {
            unique.push(peer);
        }
    }
    let avatar = |ix: usize, bg: Hsla, text: String, title: Option<String>| {
        div()
            .id(("peer-avatar", ix))
            .size(px(26.))
            .ml(px(-6.))
            .rounded_full()
            .border_2()
            .border_color(p.paper)
            .bg(bg)
            .text_color(gpui_kit::white())
            .text_size(px(11.))
            .font_weight(FontWeight::SEMIBOLD)
            .flex()
            .items_center()
            .justify_center()
            .child(text)
            // `title="{name} is here"`
            .when_some(title, |d, title| d.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(title.clone()).build(window, cx)))
    };
    let led = match status {
        SyncStatus::Online => p.success,
        SyncStatus::Offline => hsla(28. / 360., 0.8, 0.52, 1.),
        _ => p.ink_faint,
    };
    h_flex()
        .gap_1()
        .pl(px(6.))
        .children(unique.iter().take(5).enumerate().map(|(ix, peer)| avatar(ix, peer.color, initials(&peer.name), Some(here(&peer.name)))))
        .when(unique.len() > 5, |d| d.child(avatar(5, p.ink_faint, format!("+{}", unique.len() - 5), None)))
        .child(
            h_flex()
                .id("sync-status")
                .ml(px(6.))
                .gap(px(5.))
                .text_size(px(12.))
                .text_color(p.ink_soft)
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(status.title()).build(window, cx))
                .child(div().size(px(7.)).rounded_full().bg(led))
                .child(status.label()),
        )
}

#[cfg(test)]
mod tests {
    #[test]
    fn initials_like_the_web() {
        assert_eq!(super::initials("Ada Lovelace"), "AL");
        assert_eq!(super::initials("ada@example.com"), "AE");
        assert_eq!(super::initials(""), "?");
        assert_eq!(super::hex_color("#ff0000"), gpui_kit::rgb(0xff0000).into());
    }
}
