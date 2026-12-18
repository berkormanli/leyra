//! Clipboard model (port of lib/editor/clipboard.ts + Editor.svelte's `handlePaste`).
//!
//! Like the web, a paste prefers the clipboard's HTML (`htmlToBlocks`, see html.rs; read from
//! Windows' CF_HTML by os_clipboard.rs) and otherwise takes the `text/plain` path: one line stays
//! inline, several lines become blocks via the markdown shortcuts (`markdownToBlocks`).

use leyra_shared::blocks::{BlockNode, BlockType, create_block, props};
use leyra_shared::markdown::markdown_to_blocks;
use serde_json::json;

use super::html::html_to_blocks;
use super::ops::{change_block_type, insert_block, len16, set_block_text, slice16};

/// `textToBlocks`
pub fn text_to_blocks(text: &str) -> Vec<BlockNode> {
    markdown_to_blocks(text)
}

/// `blocksToClipboard(..)["text/plain"]`
#[cfg(test)]
pub fn blocks_to_text(blocks: &[BlockNode]) -> String {
    leyra_shared::markdown::blocks_to_markdown(blocks)
}

pub enum Paste {
    /// Insert this text at the selection, in the block (a single pasted paragraph).
    Inline(String),
    /// The new block list; focus `focus` at its end.
    Blocks { blocks: Vec<BlockNode>, focus: String },
    /// Not handled: the input pastes the plain text itself.
    Default,
}

/// `handlePaste`. `html` is the clipboard's `text/html` (if any), `start`/`end` are UTF-16 offsets
/// in the block's text.
pub fn paste(blocks: &[BlockNode], block_id: &str, plain: &str, html: Option<&str>, start: usize, end: usize) -> Paste {
    let Some(block) = blocks.iter().find(|b| b.id == block_id) else { return Paste::Default };
    if block.block_type == BlockType::Code {
        return Paste::Default;
    }
    let pasted = match html.filter(|h| !h.is_empty()) {
        Some(html) => html_to_blocks(html),
        None if plain.contains('\n') => text_to_blocks(plain),
        None => vec![],
    };
    if pasted.is_empty() {
        // BlockText's fallback: single-line blocks get newlines as spaces.
        return if plain.contains('\n') { Paste::Inline(plain.replace("\r\n", " ").replace('\n', " ")) } else { Paste::Default };
    }
    if pasted.len() == 1 && pasted[0].block_type == BlockType::Paragraph {
        return Paste::Inline(pasted[0].text().to_string());
    }
    let text = block.text();
    let before = slice16(text, 0, start);
    let after = slice16(text, end, len16(text));
    let mut next = set_block_text(blocks, block_id, &before);
    let mut anchor = block_id.to_string();
    let mut insert: &[BlockNode] = &pasted;
    if before.is_empty() && block.block_type == BlockType::Paragraph && pasted[0].block_type.is_text() {
        next = change_block_type(&next, block_id, pasted[0].block_type, &pasted[0].props);
        insert = &pasted[1..];
    }
    for b in insert {
        next = insert_block(&next, b.clone(), Some(Some(&anchor)));
        anchor = b.id.clone();
    }
    if !after.is_empty() {
        let last = next.iter().find(|b| b.id == anchor).cloned();
        match last {
            Some(last) if last.block_type.is_text() => next = set_block_text(&next, &last.id, &format!("{}{after}", last.text())),
            _ => {
                let para = create_block(BlockType::Paragraph, props(&[("text", json!(after))]));
                next = insert_block(&next, para, Some(Some(&anchor)));
            }
        }
    }
    Paste::Blocks { blocks: next, focus: anchor }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn para(text: &str, id: &str) -> BlockNode {
        let mut b = create_block(BlockType::Paragraph, props(&[("text", json!(text))]));
        b.id = id.into();
        b
    }

    #[test]
    fn plain_text_becomes_blocks() {
        let types: Vec<BlockType> = text_to_blocks("# T\n- a\n[x] b").iter().map(|b| b.block_type).collect();
        assert_eq!(types, [BlockType::Heading, BlockType::BulletedList, BlockType::Todo]);
        let out = blocks_to_text(&[
            create_block(BlockType::Heading, props(&[("text", json!("Hi")), ("level", json!(1))])),
            create_block(BlockType::Todo, props(&[("text", json!("**x**")), ("done", json!(true))])),
        ]);
        assert_eq!(out, "# Hi\n[x] **x**");
    }

    #[test]
    fn pastes_into_an_empty_paragraph() {
        let blocks = [para("", "p")];
        let Paste::Blocks { blocks, focus } = paste(&blocks, "p", "## Plan\n- one\n- two", None, 0, 0) else { panic!("not blocks") };
        let types: Vec<BlockType> = blocks.iter().map(|b| b.block_type).collect();
        assert_eq!(types, [BlockType::Heading, BlockType::BulletedList, BlockType::BulletedList]);
        assert_eq!(blocks[0].id, "p");
        assert_eq!(blocks[0].text(), "Plan");
        assert_eq!(focus, blocks[2].id);
    }

    #[test]
    fn pastes_in_the_middle_keeping_the_tail() {
        let blocks = [para("headtail", "p")];
        let Paste::Blocks { blocks, .. } = paste(&blocks, "p", "- a\n- b", None, 4, 4) else { panic!("not blocks") };
        let texts: Vec<&str> = blocks.iter().map(|b| b.text()).collect();
        assert_eq!(texts, ["head", "a", "btail"]);
        assert!(matches!(paste(&[para("x", "p")], "p", "one line", None, 0, 0), Paste::Default));
        assert!(matches!(paste(&[para("x", "p")], "p", "just text\n", None, 0, 0), Paste::Inline(t) if t == "just text"));
    }

    #[test]
    fn html_wins_over_plain_text() {
        // HTML present: its blocks, even when the plain text is one line.
        let blocks = [para("", "p")];
        let Paste::Blocks { blocks, .. } = paste(&blocks, "p", "Title one", Some("<h1>Title</h1><ul><li>one</li></ul>"), 0, 0) else { panic!("not blocks") };
        assert_eq!(blocks.iter().map(|b| (b.block_type, b.text())).collect::<Vec<_>>(), [(BlockType::Heading, "Title"), (BlockType::BulletedList, "one")]);
        // A single paragraph of HTML goes in inline, with its marks.
        assert!(matches!(paste(&[para("x", "p")], "p", "a b", Some("<span>a <b>b</b></span>"), 1, 1), Paste::Inline(t) if t == "a **b**"));
        // HTML with nothing in it: the input pastes the plain text itself (the web returns false).
        assert!(matches!(paste(&[para("x", "p")], "p", "ab", Some("<meta charset=utf-8>"), 0, 0), Paste::Default));
        // Code blocks always take plain text.
        let mut code = para("", "c");
        code.block_type = BlockType::Code;
        assert!(matches!(paste(&[code], "c", "x", Some("<h1>x</h1>"), 0, 0), Paste::Default));
    }
}
