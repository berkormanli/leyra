//! Slash-command palette (port of lib/editor/commands.ts), the floating toolbar items
//! (toolbar.ts) and the key bindings (keymap.ts).

use gpui_kit::Keystroke;
use leyra_shared::blocks::{BlockProps, BlockType, props};
use serde_json::json;

use super::ops::Mark;

pub struct Command {
    pub id: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub keywords: &'static [&'static str],
    pub block_type: BlockType,
    pub icon: &'static str,
}

impl Command {
    /// `command.props`
    pub fn props(&self) -> BlockProps {
        match self.id {
            "h1" => props(&[("level", json!(1))]),
            "h2" => props(&[("level", json!(2))]),
            "h3" => props(&[("level", json!(3))]),
            "todo" => props(&[("done", json!(false))]),
            _ => BlockProps::new(),
        }
    }
}

pub const COMMANDS: &[Command] = &[
    Command { id: "paragraph", label: "Text", description: "Plain paragraph", keywords: &["text", "paragraph", "p"], block_type: BlockType::Paragraph, icon: "¶" },
    Command { id: "h1", label: "Heading 1", description: "Big section heading", keywords: &["h1", "heading", "title"], block_type: BlockType::Heading, icon: "H1" },
    Command { id: "h2", label: "Heading 2", description: "Medium heading", keywords: &["h2", "heading", "subtitle"], block_type: BlockType::Heading, icon: "H2" },
    Command { id: "h3", label: "Heading 3", description: "Small heading", keywords: &["h3", "heading"], block_type: BlockType::Heading, icon: "H3" },
    Command { id: "todo", label: "To-do", description: "Checkbox item", keywords: &["todo", "task", "check", "checkbox"], block_type: BlockType::Todo, icon: "☐" },
    Command { id: "bulleted_list", label: "Bulleted list", description: "Simple list", keywords: &["bullet", "list", "ul"], block_type: BlockType::BulletedList, icon: "•" },
    Command { id: "numbered_list", label: "Numbered list", description: "Ordered list", keywords: &["number", "ordered", "ol", "list"], block_type: BlockType::NumberedList, icon: "1." },
    Command { id: "quote", label: "Quote", description: "Call out a quote", keywords: &["quote", "blockquote", "callout"], block_type: BlockType::Quote, icon: "❝" },
    Command { id: "code", label: "Code", description: "Code snippet", keywords: &["code", "snippet", "pre"], block_type: BlockType::Code, icon: "</>" },
    Command { id: "divider", label: "Divider", description: "Visual separator", keywords: &["divider", "hr", "line", "separator"], block_type: BlockType::Divider, icon: "—" },
    Command {
        id: "embed",
        label: "Embed / file",
        description: "Link, video or uploaded file",
        keywords: &["embed", "link", "url", "video", "file", "image", "upload"],
        block_type: BlockType::Embed,
        icon: "🔗",
    },
    Command { id: "database_view", label: "Database", description: "Inline database view", keywords: &["database", "table", "db", "board"], block_type: BlockType::DatabaseView, icon: "▦" },
];

/// The block menu's "Turn into" list.
pub const TURN_INTO: &[&str] = &["paragraph", "h1", "h2", "h3", "todo", "bulleted_list", "numbered_list", "quote", "code"];

pub fn command(id: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.id == id)
}

/// `filterCommands`: label prefix beats keyword prefix beats substring; stable within a score.
pub fn filter_commands(query: &str) -> Vec<&'static Command> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return COMMANDS.iter().collect();
    }
    let mut scored: Vec<(u8, &'static Command)> = COMMANDS
        .iter()
        .filter_map(|c| {
            let label = c.label.to_lowercase();
            let score = if label.starts_with(&q) {
                3
            } else if c.keywords.iter().any(|k| k.starts_with(&q)) {
                2
            } else if label.contains(&q) || c.keywords.iter().any(|k| k.contains(&q)) {
                1
            } else {
                0
            };
            (score > 0).then_some((score, c))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    scored.into_iter().map(|(_, c)| c).collect()
}

// ---- toolbar.ts ------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ToolbarAction {
    Mark(Mark),
    Link,
}

pub struct ToolbarItem {
    pub action: ToolbarAction,
    pub label: &'static str,
    pub title: &'static str,
    pub shortcut: &'static str,
}

pub const TOOLBAR: &[ToolbarItem] = &[
    ToolbarItem { action: ToolbarAction::Mark(Mark::Bold), label: "B", title: "Bold", shortcut: keymap::BOLD },
    ToolbarItem { action: ToolbarAction::Mark(Mark::Italic), label: "I", title: "Italic", shortcut: keymap::ITALIC },
    ToolbarItem { action: ToolbarAction::Mark(Mark::Strike), label: "S", title: "Strikethrough", shortcut: keymap::STRIKE },
    ToolbarItem { action: ToolbarAction::Mark(Mark::Code), label: "</>", title: "Inline code", shortcut: keymap::CODE },
    ToolbarItem { action: ToolbarAction::Link, label: "🔗", title: "Link", shortcut: keymap::LINK },
];

// ---- keymap.ts -------------------------------------------------------------------------------

/// Editor key bindings (§6 Command system / Undo-redo). "Mod" is Cmd on macOS and Ctrl elsewhere.
pub mod keymap {
    use super::Keystroke;

    pub const BOLD: &str = "Mod+b";
    pub const ITALIC: &str = "Mod+i";
    pub const CODE: &str = "Mod+e";
    pub const STRIKE: &str = "Mod+Shift+x";
    pub const LINK: &str = "Mod+k";
    pub const UNDO: &str = "Mod+z";
    pub const REDO: &str = "Mod+Shift+z";
    pub const REDO_ALT: &str = "Mod+y";
    pub const DUPLICATE: &str = "Mod+d";
    pub const MOVE_UP: &str = "Mod+Shift+ArrowUp";
    pub const MOVE_DOWN: &str = "Mod+Shift+ArrowDown";

    pub const fn is_mac() -> bool {
        cfg!(target_os = "macos")
    }

    /// GPUI key names for the web's `event.key` values used in bindings.
    fn gpui_key(key: &str) -> String {
        match key {
            "ArrowUp" => "up".into(),
            "ArrowDown" => "down".into(),
            "ArrowLeft" => "left".into(),
            "ArrowRight" => "right".into(),
            "Enter" => "enter".into(),
            "Escape" => "escape".into(),
            "Backspace" => "backspace".into(),
            "Delete" => "delete".into(),
            "Tab" => "tab".into(),
            k => k.to_lowercase(),
        }
    }

    /// `matchKey`: matches a keystroke against a binding such as "Mod+Shift+z".
    pub fn matches(k: &Keystroke, binding: &str, mac: bool) -> bool {
        let mut parts: Vec<&str> = binding.split('+').collect();
        let key = parts.pop().unwrap_or_default();
        let m = &k.modifiers;
        let mod_down = if mac { m.platform } else { m.control };
        parts.contains(&"Mod") == mod_down && parts.contains(&"Shift") == m.shift && parts.contains(&"Alt") == m.alt && k.key.eq_ignore_ascii_case(&gpui_key(key))
    }

    /// `shortcutLabel`
    pub fn label(binding: &str, mac: bool) -> String {
        let s = binding.replace("Mod", if mac { "⌘" } else { "Ctrl" }).replace("Shift", if mac { "⇧" } else { "Shift" }).replace("ArrowUp", "↑").replace("ArrowDown", "↓");
        let mut s = if mac { s.replace('+', "") } else { s };
        if let Some(last) = s.pop() {
            s.push(last.to_ascii_uppercase());
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters() {
        assert_eq!(filter_commands("todo")[0].id, "todo");
        assert_eq!(filter_commands("h2")[0].id, "h2");
        assert!(filter_commands("table").iter().any(|c| c.id == "database_view"));
        assert!(filter_commands("zzz").is_empty());
        assert!(filter_commands("").len() > 10);
    }

    #[test]
    fn keys() {
        let ks = |s: &'static str| Keystroke::parse(s).unwrap();
        assert!(keymap::matches(&ks("cmd-b"), "Mod+b", true));
        assert!(!keymap::matches(&ks("cmd-b"), "Mod+b", false));
        assert!(keymap::matches(&ks("ctrl-b"), "Mod+b", false));
        assert!(keymap::matches(&ks("cmd-shift-z"), "Mod+Shift+z", true));
        assert!(!keymap::matches(&ks("cmd-shift-z"), "Mod+z", true));
        assert!(keymap::matches(&ks("ctrl-shift-up"), keymap::MOVE_UP, false));
        assert_eq!(keymap::label("Mod+Shift+z", true), "⌘⇧Z");
        assert_eq!(keymap::label("Mod+b", false), "Ctrl+B");
    }
}
