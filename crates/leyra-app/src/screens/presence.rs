//! Port of lib/components/Presence.svelte: up to five peer avatars (+N) and the sync status.
//! Static until the sync client lands (PHASE 2 feeds it from the editor's awareness).

use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::style::LookExt as _;

/// Online/Offline/Denied are set by the sync client (PHASE 2); until then pages show Connecting.
#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum SyncStatus {
    Online,
    Connecting,
    Offline,
    Denied,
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
    let avatar = |bg: Hsla, text: String| {
        div()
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
    };
    let led = match status {
        SyncStatus::Online => p.success,
        SyncStatus::Offline => hsla(28. / 360., 0.8, 0.52, 1.),
        _ => p.ink_faint,
    };
    h_flex()
        .gap_1()
        .pl(px(6.))
        .children(unique.iter().take(5).map(|peer| avatar(peer.color, initials(&peer.name))))
        .when(unique.len() > 5, |d| d.child(avatar(p.ink_faint, format!("+{}", unique.len() - 5))))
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
    }
}
