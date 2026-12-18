//! Markdown-ish export/import (port of packages/shared/src/markdown.ts).

use std::sync::OnceLock;

use regex::Regex;
use serde_json::Value;

use crate::blocks::{BlockNode, BlockProps, BlockType, MAX_HEADING_LEVEL, create_block};

/// JS `String(value)` for prop values.
fn js_string(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => match n.as_f64() {
            Some(f) if f.fract() == 0.0 && f.abs() < 1e21 => format!("{}", f as i64),
            _ => n.to_string(),
        },
        Value::Array(items) => items.iter().map(|v| if v.is_null() { String::new() } else { js_string(v) }).collect::<Vec<_>>().join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}

/// JS `String.prototype.trim` (also strips the BOM).
fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}

/// JS truthiness.
fn js_truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// JS `Number(value)`.
fn js_number(value: &Value) -> f64 {
    match value {
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(s) if s.trim().is_empty() => 0.0,
        Value::String(s) => s.trim().parse().unwrap_or(f64::NAN),
        _ => f64::NAN,
    }
}

/// `prop ?? fallback` as a string (`String(b.props.x ?? "")`).
fn prop_or<'a>(props: &'a BlockProps, key: &str) -> Option<&'a Value> {
    props.get(key).filter(|v| !v.is_null())
}

/// `blocksToMarkdown`
pub fn blocks_to_markdown(blocks: &[BlockNode]) -> String {
    let mut ordinal = 0;
    blocks
        .iter()
        .map(|b| {
            let text = b.text();
            if b.block_type == BlockType::NumberedList {
                ordinal += 1;
            } else {
                ordinal = 0;
            }
            match b.block_type {
                BlockType::Heading => {
                    let level = prop_or(&b.props, "level").map(js_number).unwrap_or(1.0);
                    let level = level.max(1.0).min(MAX_HEADING_LEVEL as f64);
                    let count = if level.is_nan() { 0 } else { level.floor() as usize };
                    format!("{} {text}", "#".repeat(count))
                }
                BlockType::BulletedList => format!("- {text}"),
                BlockType::NumberedList => format!("{ordinal}. {text}"),
                BlockType::Todo => format!("{} {text}", if js_truthy(b.props.get("done")) { "[x]" } else { "[ ]" }),
                BlockType::Quote => text.split('\n').map(|line| format!("> {line}")).collect::<Vec<_>>().join("\n"),
                BlockType::Code => {
                    let language = prop_or(&b.props, "language").map(js_string).unwrap_or_default();
                    format!("```{language}\n{text}\n```")
                }
                BlockType::Divider => "---".into(),
                BlockType::Embed => {
                    if js_truthy(b.props.get("url")) {
                        js_string(&b.props["url"])
                    } else if js_truthy(b.props.get("name")) {
                        let file_id = prop_or(&b.props, "fileId").map(js_string).unwrap_or_default();
                        format!("[{}](file:{file_id})", js_string(&b.props["name"]))
                    } else {
                        String::new()
                    }
                }
                BlockType::DatabaseView => {
                    let db_id = prop_or(&b.props, "dbId").map(js_string).unwrap_or_default();
                    let view = if js_truthy(b.props.get("viewId")) { format!(":{}", js_string(&b.props["viewId"])) } else { String::new() };
                    format!("<!-- database:{db_id}{view} -->")
                }
                _ => text.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

struct Patterns {
    divider: Regex,
    heading: Regex,
    todo: Regex,
    bullet: Regex,
    numbered: Regex,
    quote_prefix: Regex,
    db_comment: Regex,
    url_only: Regex,
}

fn patterns() -> &'static Patterns {
    static P: OnceLock<Patterns> = OnceLock::new();
    P.get_or_init(|| Patterns {
        divider: Regex::new(r"^(-{3,}|\*{3,}|_{3,})$").unwrap(),
        heading: Regex::new(r"^(#{1,6})\s+(.*)$").unwrap(),
        todo: Regex::new(r"^(?:[-*]\s+)?\[( |x|X)\]\s?(.*)$").unwrap(),
        bullet: Regex::new(r"^[-*+]\s+(.*)$").unwrap(),
        // JS `\d` is ASCII only.
        numbered: Regex::new(r"^[0-9]+[.)]\s+(.*)$").unwrap(),
        quote_prefix: Regex::new(r"^>\s?").unwrap(),
        db_comment: Regex::new(r"^<!--\s*database:([0-9a-zA-Z-]+)(?::([0-9a-zA-Z-]+))?\s*-->$").unwrap(),
        url_only: Regex::new(r"^https?://\S+$").unwrap(),
    })
}

fn p(pairs: &[(&str, Value)]) -> BlockProps {
    pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
}

/// `markdownToBlocks`
pub fn markdown_to_blocks(markdown: &str) -> Vec<BlockNode> {
    let pt = patterns();
    let normalized = markdown.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let mut blocks = vec![];
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let trimmed = js_trim(line);
        if let Some(rest) = trimmed.strip_prefix("```") {
            let language = js_trim(rest).to_string();
            let mut body: Vec<&str> = vec![];
            i += 1;
            while i < lines.len() && !js_trim(lines[i]).starts_with("```") {
                body.push(lines[i]);
                i += 1;
            }
            i += 1; // closing fence (or EOF)
            let mut props = p(&[("text", Value::String(body.join("\n")))]);
            if !language.is_empty() {
                props.insert("language".into(), Value::String(language));
            }
            blocks.push(create_block(BlockType::Code, props));
            continue;
        }
        i += 1;
        if trimmed.is_empty() {
            continue;
        }
        if pt.divider.is_match(trimmed) {
            blocks.push(create_block(BlockType::Divider, BlockProps::new()));
            continue;
        }
        if let Some(c) = pt.heading.captures(trimmed) {
            let level = (c[1].len() as i64).min(MAX_HEADING_LEVEL);
            blocks.push(create_block(BlockType::Heading, p(&[("text", Value::String(c[2].to_string())), ("level", Value::from(level))])));
            continue;
        }
        if let Some(c) = pt.todo.captures(trimmed) {
            let done = c[1].eq_ignore_ascii_case("x");
            blocks.push(create_block(BlockType::Todo, p(&[("text", Value::String(c[2].to_string())), ("done", Value::Bool(done))])));
            continue;
        }
        if let Some(c) = pt.bullet.captures(trimmed) {
            blocks.push(create_block(BlockType::BulletedList, p(&[("text", Value::String(c[1].to_string()))])));
            continue;
        }
        if let Some(c) = pt.numbered.captures(trimmed) {
            blocks.push(create_block(BlockType::NumberedList, p(&[("text", Value::String(c[1].to_string()))])));
            continue;
        }
        if trimmed.starts_with('>') {
            let mut quote_lines = vec![pt.quote_prefix.replace(trimmed, "").into_owned()];
            while i < lines.len() && js_trim(lines[i]).starts_with('>') {
                quote_lines.push(pt.quote_prefix.replace(js_trim(lines[i]), "").into_owned());
                i += 1;
            }
            blocks.push(create_block(BlockType::Quote, p(&[("text", Value::String(quote_lines.join("\n")))])));
            continue;
        }
        if let Some(c) = pt.db_comment.captures(trimmed) {
            let mut props = p(&[("dbId", Value::String(c[1].to_string()))]);
            if let Some(view) = c.get(2) {
                props.insert("viewId".into(), Value::String(view.as_str().to_string()));
            }
            blocks.push(create_block(BlockType::DatabaseView, props));
            continue;
        }
        if pt.url_only.is_match(trimmed) {
            blocks.push(create_block(BlockType::Embed, p(&[("url", Value::String(trimmed.to_string()))])));
            continue;
        }
        blocks.push(create_block(BlockType::Paragraph, p(&[("text", Value::String(line.to_string()))])));
    }
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn types(blocks: &[BlockNode]) -> Vec<&'static str> {
        blocks.iter().map(|b| b.block_type.as_str()).collect()
    }

    #[test]
    fn parses_markdown() {
        let md = "# Hi\n- one\n* two\n1. first\n2) second\n[x] done\n- [ ] open\n> a\n> b\n---\n```ts\nlet x;\n```\nhttps://example.com\n<!-- database:abc-1:v-2 -->\n  plain  \n";
        let blocks = markdown_to_blocks(md);
        assert_eq!(
            types(&blocks),
            vec!["heading", "bulleted_list", "bulleted_list", "numbered_list", "numbered_list", "todo", "todo", "quote", "divider", "code", "embed", "database_view", "paragraph"]
        );
        assert_eq!(blocks[0].props["level"], json!(1));
        assert_eq!(blocks[5].props["done"], json!(true));
        assert_eq!(blocks[6].props["done"], json!(false));
        assert_eq!(blocks[7].text(), "a\nb");
        assert_eq!(blocks[9].props["language"], json!("ts"));
        assert_eq!(blocks[9].text(), "let x;");
        assert_eq!(blocks[11].props["viewId"], json!("v-2"));
        assert_eq!(blocks[12].text(), "  plain  ");
        assert_eq!(markdown_to_blocks("#### deep")[0].props["level"], json!(3));
    }

    #[test]
    fn exports_markdown() {
        let blocks = markdown_to_blocks("# Only\n[x] done\n1. a\n2. b\n- c\n1. d\n> q\n---\n```\ncode\n```");
        assert_eq!(blocks_to_markdown(&blocks), "# Only\n[x] done\n1. a\n2. b\n- c\n1. d\n> q\n---\n```\ncode\n```");
        let embed = create_block(BlockType::Embed, p(&[("name", json!("f.png")), ("fileId", json!("id1"))]));
        let view = create_block(BlockType::DatabaseView, p(&[("dbId", json!("d1"))]));
        assert_eq!(blocks_to_markdown(&[embed, view]), "[f.png](file:id1)\n<!-- database:d1 -->");
    }
}
