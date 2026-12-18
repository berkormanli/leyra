//! Pure block transforms (port of lib/editor/ops.ts: insert, split, merge, move, toggle mark).
//! The editor computes the next block list with these and the collab layer reconciles it into
//! the CRDT. Text offsets are UTF-16 code units, like the web's string indices.

use leyra_shared::blocks::{BlockNode, BlockProps, BlockType, create_block, new_block_id, props};
use serde_json::{Value, json};

/// UTF-16 length.
pub fn len16(s: &str) -> usize {
    s.encode_utf16().count()
}

/// `s.slice(from, to)` in UTF-16 units (lossy at split surrogates, like JS would leave halves).
pub fn slice16(s: &str, from: usize, to: usize) -> String {
    let units: Vec<u16> = s.encode_utf16().collect();
    let to = to.min(units.len());
    let from = from.min(to);
    String::from_utf16_lossy(&units[from..to])
}

/// Byte offset of a UTF-16 offset (clamped to a char boundary).
pub fn byte_of16(s: &str, utf16: usize) -> usize {
    let mut units = 0;
    for (b, c) in s.char_indices() {
        if units >= utf16 {
            return b;
        }
        units += c.len_utf16();
    }
    s.len()
}

/// UTF-16 offset of a byte offset.
pub fn utf16_of_byte(s: &str, byte: usize) -> usize {
    let mut b = byte.min(s.len());
    while !s.is_char_boundary(b) {
        b -= 1;
    }
    len16(&s[..b])
}

fn index(blocks: &[BlockNode], id: &str) -> Option<usize> {
    blocks.iter().position(|b| b.id == id)
}

/// Where to insert: `None` = at the end, `Some(None)` = at the start, `Some(Some(id))` = after it.
pub fn insert_block(blocks: &[BlockNode], block: BlockNode, after: Option<Option<&str>>) -> Vec<BlockNode> {
    let mut next = blocks.to_vec();
    match after {
        None => next.push(block),
        Some(None) => next.insert(0, block),
        Some(Some(id)) => match index(blocks, id) {
            Some(i) => next.insert(i + 1, block),
            None => next.push(block),
        },
    }
    next
}

pub fn remove_block(blocks: &[BlockNode], id: &str) -> Vec<BlockNode> {
    blocks.iter().filter(|b| b.id != id).cloned().collect()
}

pub fn update_block_props(blocks: &[BlockNode], id: &str, update: &BlockProps) -> Vec<BlockNode> {
    blocks
        .iter()
        .map(|b| {
            let mut b = b.clone();
            if b.id == id {
                for (k, v) in update {
                    b.props.insert(k.clone(), v.clone());
                }
            }
            b
        })
        .collect()
}

pub fn set_block_text(blocks: &[BlockNode], id: &str, text: &str) -> Vec<BlockNode> {
    update_block_props(blocks, id, &props(&[("text", json!(text))]))
}

/// Changes a block's type, keeping its text where both types carry text.
pub fn change_block_type(blocks: &[BlockNode], id: &str, block_type: BlockType, extra: &BlockProps) -> Vec<BlockNode> {
    blocks
        .iter()
        .map(|b| {
            if b.id != id {
                return b.clone();
            }
            let mut p = BlockProps::new();
            if block_type.is_text() {
                p.insert("text".into(), json!(b.text()));
            }
            if block_type == BlockType::Heading {
                p.insert("level".into(), json!(1));
            }
            if block_type == BlockType::Todo {
                p.insert("done".into(), json!(false));
            }
            for (k, v) in extra {
                p.insert(k.clone(), v.clone());
            }
            BlockNode { id: b.id.clone(), block_type, props: p, children: vec![] }
        })
        .collect()
}

#[cfg(test)]
pub fn insert_divider(blocks: &[BlockNode], after: Option<Option<&str>>) -> Vec<BlockNode> {
    insert_block(blocks, create_block(BlockType::Divider, BlockProps::new()), after)
}

#[cfg(test)]
pub fn insert_embed(blocks: &[BlockNode], url: &str, after: Option<Option<&str>>) -> Vec<BlockNode> {
    insert_block(blocks, create_block(BlockType::Embed, props(&[("url", json!(url))])), after)
}

pub fn toggle_todo(blocks: &[BlockNode], id: &str) -> Vec<BlockNode> {
    blocks
        .iter()
        .map(|b| {
            let mut b = b.clone();
            if b.id == id {
                let done = b.props.get("done").is_some_and(truthy);
                b.props.insert("done".into(), json!(!done));
            }
            b
        })
        .collect()
}

/// JS truthiness of a prop value.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

pub fn duplicate_block(blocks: &[BlockNode], id: &str) -> Vec<BlockNode> {
    let Some(i) = index(blocks, id) else { return blocks.to_vec() };
    let mut clone = blocks[i].clone();
    clone.id = new_block_id();
    let mut next = blocks.to_vec();
    next.insert(i + 1, clone);
    next
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Direction {
    Up,
    Down,
}

pub fn move_block(blocks: &[BlockNode], id: &str, direction: Direction) -> Vec<BlockNode> {
    let Some(i) = index(blocks, id) else { return blocks.to_vec() };
    let target = match direction {
        Direction::Up if i > 0 => i - 1,
        Direction::Down if i + 1 < blocks.len() => i + 1,
        _ => return blocks.to_vec(),
    };
    move_block_to(blocks, i, target)
}

pub fn move_block_to(blocks: &[BlockNode], from: usize, to: usize) -> Vec<BlockNode> {
    if from == to || from >= blocks.len() {
        return blocks.to_vec();
    }
    let mut next = blocks.to_vec();
    let moved = next.remove(from);
    let to = to.min(next.len());
    next.insert(to, moved);
    next
}

/// Types that continue onto the next line when Enter is pressed.
fn continuing(t: BlockType) -> bool {
    matches!(t, BlockType::BulletedList | BlockType::NumberedList | BlockType::Todo)
}

#[derive(Clone, Debug, PartialEq)]
pub struct CaretTarget {
    pub block_id: String,
    pub offset: usize,
}

/// Splits a text block at `offset`. List-like blocks continue their type; an empty list item
/// turns back into a paragraph instead (like most editors).
pub fn split_block(blocks: &[BlockNode], id: &str, offset: usize) -> (Vec<BlockNode>, CaretTarget) {
    let Some(i) = index(blocks, id) else { return (blocks.to_vec(), CaretTarget { block_id: id.into(), offset }) };
    let block = &blocks[i];
    let text = block.text().to_string();
    if continuing(block.block_type) && text.is_empty() {
        return (change_block_type(blocks, id, BlockType::Paragraph, &BlockProps::new()), CaretTarget { block_id: id.into(), offset: 0 });
    }
    let before = slice16(&text, 0, offset);
    let after = slice16(&text, offset, len16(&text));
    let next_type = if continuing(block.block_type) { block.block_type } else { BlockType::Paragraph };
    let mut p = props(&[("text", json!(after))]);
    if next_type == BlockType::Todo {
        p.insert("done".into(), json!(false));
    }
    let created = create_block(next_type, p);
    let caret = CaretTarget { block_id: created.id.clone(), offset: 0 };
    let mut next = blocks.to_vec();
    next[i].props.insert("text".into(), json!(before));
    next.insert(i + 1, created);
    (next, caret)
}

/// Merges a block into the previous text block (Backspace at offset 0). Non-text predecessors
/// (divider, embed) are removed instead.
pub fn merge_with_previous(blocks: &[BlockNode], id: &str) -> (Vec<BlockNode>, Option<CaretTarget>) {
    let Some(i) = index(blocks, id) else { return (blocks.to_vec(), None) };
    if i == 0 {
        return (blocks.to_vec(), None);
    }
    let prev = &blocks[i - 1];
    if !prev.block_type.is_text() {
        return (remove_block(blocks, &prev.id), Some(CaretTarget { block_id: id.into(), offset: 0 }));
    }
    let prev_text = prev.text().to_string();
    let joined = format!("{prev_text}{}", blocks[i].text());
    let caret = CaretTarget { block_id: prev.id.clone(), offset: len16(&prev_text) };
    let mut next = blocks.to_vec();
    next[i - 1].props.insert("text".into(), json!(joined));
    next.remove(i);
    (next, Some(caret))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mark {
    Bold,
    Italic,
    Code,
    Strike,
}

impl Mark {
    pub fn marker(self) -> &'static str {
        match self {
            Mark::Bold => "**",
            Mark::Italic => "_",
            Mark::Code => "`",
            Mark::Strike => "~~",
        }
    }
}

/// Text plus the selection covering the same characters (UTF-16 offsets).
#[derive(Clone, Debug, PartialEq)]
pub struct Marked {
    pub text: String,
    pub start: usize,
    pub end: usize,
}

/// Toggles an inline mark around [start, end) using markdown-style markers stored in the text.
pub fn toggle_mark(text: &str, start: usize, end: usize, mark: Mark) -> Marked {
    let marker = mark.marker();
    let total = len16(text);
    let from = start.min(end);
    let to = total.min(start.max(end));
    let m = len16(marker);
    // Already wrapped just outside the selection → unwrap.
    if from >= m && slice16(text, from - m, from) == marker && slice16(text, to, to + m) == marker {
        return Marked { text: format!("{}{}{}", slice16(text, 0, from - m), slice16(text, from, to), slice16(text, to + m, total)), start: from - m, end: to - m };
    }
    // Selection itself includes the markers → unwrap.
    let selected = slice16(text, from, to);
    let sel_len = len16(&selected);
    if sel_len >= 2 * m && selected.starts_with(marker) && selected.ends_with(marker) {
        return Marked {
            text: format!("{}{}{}", slice16(text, 0, from), slice16(&selected, m, sel_len - m), slice16(text, to, total)),
            start: from,
            end: to - 2 * m,
        };
    }
    Marked { text: format!("{}{marker}{selected}{marker}{}", slice16(text, 0, from), slice16(text, to, total)), start: from + m, end: to + m }
}

pub fn insert_link(text: &str, start: usize, end: usize, url: &str) -> Marked {
    let from = start.min(end);
    let to = start.max(end);
    let selected = slice16(text, from, to);
    let label = if selected.is_empty() { url.to_string() } else { selected };
    let snippet = format!("[{label}]({url})");
    let len = len16(&snippet);
    Marked { text: format!("{}{snippet}{}", slice16(text, 0, from), slice16(text, to, len16(text))), start: from, end: from + len }
}

/// `listOrdinals`: ordinal for numbered list items (counts consecutive numbered blocks).
pub fn list_ordinals(blocks: &[BlockNode]) -> Vec<usize> {
    let mut n = 0;
    blocks
        .iter()
        .map(|b| {
            if b.block_type == BlockType::NumberedList {
                n += 1;
                n
            } else {
                n = 0;
                0
            }
        })
        .collect()
}

/// `placeholderFor`
pub fn placeholder_for(block_type: BlockType, level: i64) -> String {
    match block_type {
        BlockType::Heading => format!("Heading {level}"),
        BlockType::Todo => "To-do".into(),
        BlockType::BulletedList | BlockType::NumberedList => "List".into(),
        BlockType::Quote => "Quote".into(),
        BlockType::Code => "Code".into(),
        _ => "Type '/' for commands".into(),
    }
}

/// A markdown shortcut typed at the start of a paragraph (`detectShortcut`).
#[derive(Clone, Debug, PartialEq)]
pub struct Shortcut {
    pub block_type: BlockType,
    pub props: BlockProps,
    /// Remaining text after the trigger is removed.
    pub text: String,
}

/// `# ` heading, `- `/`* `/`+ ` bullet, `1. ` numbered, `[] `/`[x] ` todo, `> ` quote, "```"
/// code, `---` divider.
pub fn detect_shortcut(text: &str) -> Option<Shortcut> {
    let mk = |block_type, props: BlockProps, text: &str| Some(Shortcut { block_type, props, text: text.to_string() });
    let hashes = text.chars().take_while(|c| *c == '#').count();
    if (1..=3).contains(&hashes) {
        if let Some(rest) = text[hashes..].strip_prefix(' ') {
            return mk(BlockType::Heading, props(&[("level", json!(hashes))]), rest);
        }
    }
    for p in ["- ", "* ", "+ "] {
        if let Some(rest) = text.strip_prefix(p) {
            return mk(BlockType::BulletedList, BlockProps::new(), rest);
        }
    }
    for p in ["1. ", "1) "] {
        if let Some(rest) = text.strip_prefix(p) {
            return mk(BlockType::NumberedList, BlockProps::new(), rest);
        }
    }
    for (p, done) in [("[] ", false), ("[ ] ", false), ("[x] ", true), ("[X] ", true)] {
        if let Some(rest) = text.strip_prefix(p) {
            return mk(BlockType::Todo, props(&[("done", json!(done))]), rest);
        }
    }
    if let Some(rest) = text.strip_prefix("> ") {
        return mk(BlockType::Quote, BlockProps::new(), rest);
    }
    if let Some(lang) = text.strip_prefix("```") {
        if lang.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            let p = if lang.is_empty() { BlockProps::new() } else { props(&[("language", json!(lang))]) };
            return mk(BlockType::Code, p, "");
        }
    }
    if text == "---" || text == "***" {
        return mk(BlockType::Divider, BlockProps::new(), "");
    }
    None
}

/// `/query` while the slash menu can open: `^/\S*$`.
pub fn slash_query(text: &str) -> Option<&str> {
    let q = text.strip_prefix('/')?;
    if q.chars().any(char::is_whitespace) { None } else { Some(q) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn para(text: &str, id: &str) -> BlockNode {
        let mut b = create_block(BlockType::Paragraph, props(&[("text", json!(text))]));
        b.id = id.into();
        b
    }
    fn ids(b: &[BlockNode]) -> Vec<&str> {
        b.iter().map(|b| b.id.as_str()).collect()
    }
    fn texts(b: &[BlockNode]) -> Vec<&str> {
        b.iter().map(|b| b.text()).collect()
    }

    #[test]
    fn inserts_removes_updates() {
        let (a, b) = (para("a", "a"), para("b", "b"));
        let inserted = insert_block(&[a.clone(), b.clone()], para("x", "x"), Some(Some("a")));
        assert_eq!(ids(&inserted), ["a", "x", "b"]);
        assert_eq!(ids(&insert_block(std::slice::from_ref(&a), para("y", "y"), Some(None))), ["y", "a"]);
        assert_eq!(ids(&remove_block(&inserted, "x")), ["a", "b"]);
        assert_eq!(set_block_text(&[a], "a", "Hello")[0].text(), "Hello");
    }

    #[test]
    fn dividers_embeds_todos() {
        let d = insert_divider(&[], None);
        assert_eq!(d[0].block_type, BlockType::Divider);
        assert_eq!(insert_embed(&d, "https://example.com", None)[1].props["url"], json!("https://example.com"));
        let todo = create_block(BlockType::Todo, props(&[("text", json!("Task")), ("done", json!(false))]));
        assert_eq!(toggle_todo(std::slice::from_ref(&todo), &todo.id)[0].props["done"], json!(true));
    }

    #[test]
    fn duplicates_and_moves() {
        let block = create_block(BlockType::Paragraph, BlockProps::new());
        let dup = duplicate_block(std::slice::from_ref(&block), &block.id);
        assert_eq!(dup.len(), 2);
        assert_ne!(dup[1].id, block.id);
        let (a, b, c) = (para("a", "a"), para("b", "b"), para("c", "c"));
        assert_eq!(ids(&move_block(&[a.clone(), b.clone()], "a", Direction::Down)), ["b", "a"]);
        assert_eq!(ids(&move_block(&[a.clone(), b.clone()], "a", Direction::Up)), ["a", "b"]);
        assert_eq!(ids(&move_block_to(&[a, b, c], 0, 2)), ["b", "c", "a"]);
    }

    #[test]
    fn splits_and_continues_lists() {
        let (blocks, caret) = split_block(&[para("hello world", "p")], "p", 5);
        assert_eq!(texts(&blocks), ["hello", " world"]);
        assert_eq!(caret, CaretTarget { block_id: blocks[1].id.clone(), offset: 0 });
        let mut li = create_block(BlockType::BulletedList, props(&[("text", json!("one"))]));
        li.id = "li".into();
        assert_eq!(split_block(&[li], "li", 3).0[1].block_type, BlockType::BulletedList);
        let mut h = create_block(BlockType::Heading, props(&[("text", json!("Title")), ("level", json!(1))]));
        h.id = "h".into();
        assert_eq!(split_block(&[h], "h", 5).0[1].block_type, BlockType::Paragraph);
        let mut t = create_block(BlockType::Todo, BlockProps::new());
        t.id = "t".into();
        let (exited, _) = split_block(&[t], "t", 0);
        assert_eq!(exited.len(), 1);
        assert_eq!(exited[0].block_type, BlockType::Paragraph);
        // UTF-16 offsets
        let (e, _) = split_block(&[para("a😀b", "e")], "e", 3);
        assert_eq!(texts(&e), ["a😀", "b"]);
    }

    #[test]
    fn merges() {
        let (a, b) = (para("foo", "a"), para("bar", "b"));
        let (merged, caret) = merge_with_previous(&[a.clone(), b.clone()], "b");
        assert_eq!(texts(&merged), ["foobar"]);
        assert_eq!(caret, Some(CaretTarget { block_id: "a".into(), offset: 3 }));
        let mut d = create_block(BlockType::Divider, BlockProps::new());
        d.id = "d".into();
        assert_eq!(ids(&merge_with_previous(&[d, b], "b").0), ["b"]);
        assert_eq!(merge_with_previous(&[a], "a").1, None);
    }

    #[test]
    fn changes_type_keeping_text() {
        let h = change_block_type(&[para("Some text", "p")], "p", BlockType::Heading, &BlockProps::new());
        assert_eq!(h[0].block_type, BlockType::Heading);
        assert_eq!(h[0].props, *json!({ "text": "Some text", "level": 1 }).as_object().unwrap());
        assert!(change_block_type(&h, "p", BlockType::Divider, &BlockProps::new())[0].props.is_empty());
    }

    #[test]
    fn marks_and_links() {
        assert_eq!(toggle_mark("make it bold", 8, 12, Mark::Bold), Marked { text: "make it **bold**".into(), start: 10, end: 14 });
        assert_eq!(toggle_mark("make it **bold**", 10, 14, Mark::Bold), Marked { text: "make it bold".into(), start: 8, end: 12 });
        assert_eq!(toggle_mark("make it **bold**", 8, 16, Mark::Bold), Marked { text: "make it bold".into(), start: 8, end: 12 });
        assert_eq!(toggle_mark("x", 0, 1, Mark::Code).text, "`x`");
        assert_eq!(insert_link("see docs", 4, 8, "https://x.dev").text, "see [docs](https://x.dev)");
    }

    #[test]
    fn shortcuts() {
        let s = detect_shortcut("## Title").unwrap();
        assert_eq!((s.block_type, s.props["level"].clone(), s.text.as_str()), (BlockType::Heading, json!(2), "Title"));
        assert_eq!(detect_shortcut("- item").unwrap().block_type, BlockType::BulletedList);
        assert_eq!(detect_shortcut("1. item").unwrap().block_type, BlockType::NumberedList);
        let t = detect_shortcut("[] task").unwrap();
        assert_eq!((t.block_type, t.props["done"].clone(), t.text.as_str()), (BlockType::Todo, json!(false), "task"));
        assert_eq!(detect_shortcut("[x] done").unwrap().props["done"], json!(true));
        assert_eq!(detect_shortcut("> quote").unwrap().block_type, BlockType::Quote);
        let c = detect_shortcut("```ts").unwrap();
        assert_eq!((c.block_type, c.props["language"].clone()), (BlockType::Code, json!("ts")));
        assert_eq!(detect_shortcut("---").unwrap().block_type, BlockType::Divider);
        assert!(detect_shortcut("plain text").is_none());
        assert!(detect_shortcut("#hashtag").is_none());
        assert_eq!(slash_query("/he"), Some("he"));
        assert_eq!(slash_query("/he llo"), None);
    }

    #[test]
    fn ordinals() {
        let n = |t: &str| create_block(BlockType::NumberedList, props(&[("text", json!(t))]));
        let blocks = [n("a"), n("b"), create_block(BlockType::Paragraph, BlockProps::new()), n("c")];
        assert_eq!(list_ordinals(&blocks), [1, 2, 0, 1]);
    }
}
