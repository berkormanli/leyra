//! HTML side of the clipboard model (port of lib/editor/clipboard.ts `htmlToBlocks` and
//! lib/editor/inline.ts `renderInline`).
//!
//! Pasted HTML is normalised to blocks: supported structure (headings, lists, todos, quotes, code,
//! hr, links, bold/italic/code/strike) is kept as block types and inline marks, everything else
//! (scripts, styles, attributes, unknown tags) is stripped. The tokenizer is the web's regex
//! tokenizer written out by hand, including its quirks (a stray `<` is dropped, `attr` matches
//! inside longer attribute names), so the same clipboard gives the same blocks.

use std::sync::LazyLock;

use leyra_shared::blocks::{BlockNode, BlockProps, BlockType, MAX_HEADING_LEVEL, create_block, props};
use regex::{Captures, Regex};
use serde_json::{Value, json};

/// JS `\s` (and what `String.prototype.trim` removes).
fn is_js_space(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}')
}

/// JS `\w` (ASCII).
fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

/// ASCII case-insensitive `starts_with`.
fn starts_with_ci(s: &str, prefix: &str) -> bool {
    s.len() >= prefix.len() && s.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

/// ASCII case-insensitive `find` from `from`.
fn find_ci(s: &str, needle: &str, from: usize) -> Option<usize> {
    let (h, n) = (s.as_bytes(), needle.as_bytes());
    (from..=h.len().checked_sub(n.len())?).find(|&i| h[i..i + n.len()].eq_ignore_ascii_case(n))
}

// ---- entities ----------------------------------------------------------------------------------

/// `decodeEntities`: `&(#x[0-9a-f]+|#\d+|[a-z]+);` (case-insensitive), named ones from `ENTITIES`.
fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match entity(after) {
            Some((decoded, len)) => {
                out.push_str(&decoded);
                rest = &after[len..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The entity at the start of `s` (after `&`): (replacement, bytes consumed incl. `;`).
fn entity(s: &str) -> Option<(String, usize)> {
    let b = s.as_bytes();
    let (body_len, code) = if b.first() == Some(&b'#') {
        let hex = b.get(1).is_some_and(|c| c.eq_ignore_ascii_case(&b'x'));
        let digits_at = if hex { 2 } else { 1 };
        let n = b[digits_at..].iter().take_while(|c| if hex { c.is_ascii_hexdigit() } else { c.is_ascii_digit() }).count();
        if n == 0 {
            // `#x;` is not hex, but `#` + digits may still match (`&#x` never has digits here).
            return None;
        }
        let digits = &s[digits_at..digits_at + n];
        let code = if hex { u32::from_str_radix(digits, 16).ok() } else { digits.parse::<u32>().ok() };
        (digits_at + n, Some(code))
    } else {
        let n = b.iter().take_while(|c| c.is_ascii_alphabetic()).count();
        if n == 0 {
            return None;
        }
        (n, None)
    };
    if b.get(body_len) != Some(&b';') {
        return None;
    }
    let whole = &s[..body_len + 1];
    let decoded = match code {
        // `String.fromCodePoint` (an out-of-range code keeps the text as it was).
        Some(code) => code.and_then(char::from_u32).map(String::from).unwrap_or_else(|| format!("&{whole}")),
        None => match s[..body_len].to_ascii_lowercase().as_str() {
            "amp" => "&".into(),
            "lt" => "<".into(),
            "gt" => ">".into(),
            "quot" => "\"".into(),
            "apos" => "'".into(),
            "nbsp" => " ".into(),
            _ => format!("&{whole}"),
        },
    };
    Some((decoded, body_len + 1))
}

// ---- tokenizer ---------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Open,
    Close,
    SelfClosing,
}

#[derive(Debug)]
enum Token {
    Tag { kind: Kind, tag: String, attrs: String },
    Text(String),
}

/// The cleaning passes before tokenizing: comments; script/style/head/title/noscript/template with
/// their content; html/body/meta/link tags.
fn clean(html: &str) -> String {
    // <!--[\s\S]*?-->
    let mut s = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(i) = rest.find("<!--") {
        match rest[i + 4..].find("-->") {
            Some(j) => {
                s.push_str(&rest[..i]);
                rest = &rest[i + 4 + j + 3..];
            }
            None => break,
        }
    }
    s.push_str(rest);

    // <(script|style|head|title|noscript|template)[\s\S]*?<\/\1>  (gi)
    const DROPPED: [&str; 6] = ["script", "style", "head", "title", "noscript", "template"];
    let mut t = String::with_capacity(s.len());
    let mut at = 0;
    let mut copied = 0;
    while let Some(i) = s[at..].find('<').map(|i| at + i) {
        let after = &s[i + 1..];
        let end = DROPPED.iter().find_map(|name| {
            if !starts_with_ci(after, name) {
                return None;
            }
            let close = format!("</{name}>");
            find_ci(&s, &close, i + 1 + name.len()).map(|j| j + close.len())
        });
        match end {
            Some(end) => {
                t.push_str(&s[copied..i]);
                copied = end;
                at = end;
            }
            None => at = i + 1,
        }
    }
    t.push_str(&s[copied..]);

    // <\/?(html|body|meta|link)[^>]*>  (gi)
    let mut u = String::with_capacity(t.len());
    let mut at = 0;
    let mut copied = 0;
    while let Some(i) = t[at..].find('<').map(|i| at + i) {
        let mut name_at = i + 1;
        if t[name_at..].starts_with('/') {
            name_at += 1;
        }
        let tail = &t[name_at..];
        let end = ["html", "body", "meta", "link"].iter().find(|n| starts_with_ci(tail, n)).and_then(|n| t[name_at + n.len()..].find('>').map(|j| name_at + n.len() + j + 1));
        match end {
            Some(end) => {
                u.push_str(&t[copied..i]);
                copied = end;
                at = end;
            }
            None => at = i + 1,
        }
    }
    u.push_str(&t[copied..]);
    u
}

/// `/<\/?([a-zA-Z][a-zA-Z0-9]*)([^>]*)>|([^<]+)/g` over the cleaned markup.
fn tokenize(html: &str) -> Vec<Token> {
    let cleaned = clean(html);
    let s = cleaned.as_str();
    let b = s.as_bytes();
    let mut tokens = vec![];
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'<' {
            let end = s[i..].find('<').map(|j| i + j).unwrap_or(s.len());
            tokens.push(Token::Text(s[i..end].to_string()));
            i = end;
            continue;
        }
        let close = b.get(i + 1) == Some(&b'/');
        let name_at = if close { i + 2 } else { i + 1 };
        if !b.get(name_at).is_some_and(u8::is_ascii_alphabetic) {
            // Neither alternative matches at a stray `<`: the regex moves past it.
            i += 1;
            continue;
        }
        let name_end = name_at + b[name_at..].iter().take_while(|c| c.is_ascii_alphanumeric()).count();
        let Some(gt) = s[name_end..].find('>').map(|j| name_end + j) else {
            i += 1;
            continue;
        };
        let tag = s[name_at..name_end].to_ascii_lowercase();
        let attrs = s[name_end..gt].to_string();
        // /\/\s*>$/ on the whole match, or a void element.
        let self_closing = s[i..gt].trim_end_matches(is_js_space).ends_with('/') || matches!(tag.as_str(), "br" | "hr" | "img" | "input");
        let kind = if close {
            Kind::Close
        } else if self_closing {
            Kind::SelfClosing
        } else {
            Kind::Open
        };
        tokens.push(Token::Tag { kind, tag, attrs });
        i = gt + 1;
    }
    tokens
}

/// `attr(attrs, name)`: `name\s*=\s*("([^"]*)"|'([^']*)'|([^\s>]+))`, first match, case-insensitive.
fn attr(attrs: &str, name: &str) -> Option<String> {
    let mut from = 0;
    while let Some(i) = find_ci(attrs, name, from) {
        from = i + 1;
        let rest = attrs[i + name.len()..].trim_start_matches(is_js_space);
        let Some(rest) = rest.strip_prefix('=') else { continue };
        let rest = rest.trim_start_matches(is_js_space);
        for q in ['"', '\''] {
            if let Some(inner) = rest.strip_prefix(q) {
                if let Some(end) = inner.find(q) {
                    return Some(inner[..end].to_string());
                }
            }
        }
        let bare: String = rest.chars().take_while(|&c| !is_js_space(c) && c != '>').collect();
        if !bare.is_empty() {
            return Some(bare);
        }
    }
    None
}

/// `/type\s*=\s*["']?checkbox/i`
fn is_checkbox(attrs: &str) -> bool {
    let mut from = 0;
    while let Some(i) = find_ci(attrs, "type", from) {
        from = i + 1;
        let rest = attrs[i + 4..].trim_start_matches(is_js_space);
        let Some(rest) = rest.strip_prefix('=') else { continue };
        let rest = rest.trim_start_matches(is_js_space);
        let rest = rest.strip_prefix(['"', '\'']).unwrap_or(rest);
        if starts_with_ci(rest, "checkbox") {
            return true;
        }
    }
    false
}

/// `/\bchecked\b/i`
fn has_checked(attrs: &str) -> bool {
    let mut from = 0;
    while let Some(i) = find_ci(attrs, "checked", from) {
        from = i + 1;
        let before = attrs[..i].chars().next_back();
        let after = attrs[i + 7..].chars().next();
        if !before.is_some_and(is_word) && !after.is_some_and(is_word) {
            return true;
        }
    }
    false
}

fn is_heading(tag: &str) -> bool {
    let b = tag.as_bytes();
    b.len() == 2 && b[0] == b'h' && (b'1'..=b'6').contains(&b[1])
}

const BLOCK_TAGS: [&str; 16] = ["p", "div", "h1", "h2", "h3", "h4", "h5", "h6", "li", "blockquote", "pre", "tr", "section", "article", "header", "footer"];

/// The inline marker an inline tag adds (on open and close alike).
fn mark_of(tag: &str) -> Option<&'static str> {
    match tag {
        "strong" | "b" => Some("**"),
        "em" | "i" => Some("_"),
        "code" => Some("`"),
        "s" | "del" | "strike" => Some("~~"),
        _ => None,
    }
}

struct Current {
    block_type: BlockType,
    level: Option<i64>,
    done: Option<bool>,
    text: String,
}

impl Current {
    fn new(block_type: BlockType) -> Self {
        Current { block_type, level: None, done: None, text: String::new() }
    }
}

/// `text.replace(/[ \t]+/g, " ").replace(/ *\n */g, "\n").trim()`
fn normalize_text(text: &str) -> String {
    let mut spaced = String::with_capacity(text.len());
    let mut in_run = false;
    for c in text.chars() {
        if c == ' ' || c == '\t' {
            if !in_run {
                spaced.push(' ');
            }
            in_run = true;
        } else {
            spaced.push(c);
            in_run = false;
        }
    }
    let lines: Vec<&str> = spaced.split('\n').collect();
    let last = lines.len() - 1;
    let joined: Vec<&str> = lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let l = if i > 0 { l.trim_start_matches(' ') } else { l };
            if i < last { l.trim_end_matches(' ') } else { l }
        })
        .collect();
    js_trim(&joined.join("\n")).to_string()
}

/// `htmlToBlocks`
pub fn html_to_blocks(html: &str) -> Vec<BlockNode> {
    let tokens = tokenize(html);
    let mut blocks: Vec<BlockNode> = vec![];
    let mut list_stack: Vec<&'static str> = vec![];
    let mut current: Option<Current> = None;
    let mut in_pre = 0u32;
    let mut in_quote = 0u32;
    let mut link_href: Option<String> = None;

    fn flush(current: &mut Option<Current>, blocks: &mut Vec<BlockNode>) {
        let Some(c) = current.take() else { return };
        let text = if c.block_type == BlockType::Code { c.text.strip_suffix('\n').unwrap_or(&c.text).to_string() } else { normalize_text(&c.text) };
        if !text.is_empty() || c.block_type == BlockType::Todo {
            let mut p = props(&[("text", json!(text))]);
            if c.block_type == BlockType::Heading {
                p.insert("level".into(), json!(c.level.unwrap_or(1)));
            }
            if c.block_type == BlockType::Todo {
                p.insert("done".into(), json!(c.done.unwrap_or(false)));
            }
            blocks.push(create_block(c.block_type, p));
        }
    }
    fn ensure(current: &mut Option<Current>, in_quote: u32) -> &mut Current {
        current.get_or_insert_with(|| Current::new(if in_quote > 0 { BlockType::Quote } else { BlockType::Paragraph }))
    }

    for token in tokens {
        let (kind, tag, attrs) = match token {
            Token::Text(raw) => {
                let text = decode_entities(&raw);
                if in_pre == 0 && current.is_none() && js_trim(&text).is_empty() {
                    continue;
                }
                let c = ensure(&mut current, in_quote);
                if in_pre > 0 {
                    c.text.push_str(&text);
                } else {
                    collapse_into(&mut c.text, &text);
                }
                continue;
            }
            Token::Tag { kind, tag, attrs } => (kind, tag, attrs),
        };
        let tag = tag.as_str();
        match kind {
            Kind::SelfClosing => {
                if tag == "br" {
                    ensure(&mut current, in_quote).text.push('\n');
                }
                if tag == "hr" {
                    flush(&mut current, &mut blocks);
                    blocks.push(create_block(BlockType::Divider, BlockProps::new()));
                }
                if tag == "input" && is_checkbox(&attrs) {
                    if let Some(c) = current.as_mut() {
                        c.block_type = BlockType::Todo;
                        c.done = Some(has_checked(&attrs));
                    }
                }
                if tag == "img" {
                    if let Some(src) = attr(&attrs, "src").filter(|s| starts_with_ci(s, "http:") || starts_with_ci(s, "https:")) {
                        flush(&mut current, &mut blocks);
                        blocks.push(create_block(BlockType::Embed, props(&[("url", json!(src))])));
                    }
                }
            }
            Kind::Open => {
                if tag == "ul" || tag == "ol" {
                    flush(&mut current, &mut blocks);
                    list_stack.push(if tag == "ul" { "ul" } else { "ol" });
                } else if tag == "pre" {
                    flush(&mut current, &mut blocks);
                    in_pre += 1;
                    current = Some(Current::new(BlockType::Code));
                } else if tag == "blockquote" {
                    flush(&mut current, &mut blocks);
                    in_quote += 1;
                } else if is_heading(tag) {
                    flush(&mut current, &mut blocks);
                    let n = (tag.as_bytes()[1] - b'0') as i64;
                    current = Some(Current { level: Some(n.min(MAX_HEADING_LEVEL)), ..Current::new(BlockType::Heading) });
                } else if tag == "li" {
                    flush(&mut current, &mut blocks);
                    current = Some(Current::new(if list_stack.last() == Some(&"ol") { BlockType::NumberedList } else { BlockType::BulletedList }));
                } else if BLOCK_TAGS.contains(&tag) {
                    if in_pre == 0 {
                        flush(&mut current, &mut blocks);
                    }
                } else if in_pre == 0 {
                    let c = ensure(&mut current, in_quote);
                    if let Some(mark) = mark_of(tag) {
                        c.text.push_str(mark);
                    } else if tag == "a" {
                        link_href = attr(&attrs, "href").filter(|h| starts_with_ci(h, "http:") || starts_with_ci(h, "https:") || starts_with_ci(h, "mailto:"));
                        if link_href.is_some() {
                            c.text.push('[');
                        }
                    }
                }
            }
            Kind::Close => {
                if tag == "ul" || tag == "ol" {
                    flush(&mut current, &mut blocks);
                    list_stack.pop();
                } else if tag == "pre" {
                    flush(&mut current, &mut blocks);
                    in_pre = in_pre.saturating_sub(1);
                } else if tag == "blockquote" {
                    flush(&mut current, &mut blocks);
                    in_quote = in_quote.saturating_sub(1);
                } else if BLOCK_TAGS.contains(&tag) || is_heading(tag) {
                    if in_pre == 0 {
                        flush(&mut current, &mut blocks);
                    }
                } else if in_pre == 0 {
                    if let Some(c) = current.as_mut() {
                        if let Some(mark) = mark_of(tag) {
                            c.text.push_str(mark);
                        } else if tag == "a" {
                            if let Some(href) = link_href.take() {
                                c.text.push_str(&format!("]({href})"));
                            }
                        }
                    }
                }
            }
        }
    }
    flush(&mut current, &mut blocks);
    // Clean up empty mark pairs produced by whitespace-only formatting.
    for b in &mut blocks {
        if let Some(Value::String(text)) = b.props.get_mut("text") {
            *text = drop_empty_marks(text);
        }
    }
    blocks
}

/// Appends `text` with `/\s+/g` → `" "`.
fn collapse_into(out: &mut String, text: &str) {
    let mut in_run = false;
    for c in text.chars() {
        if is_js_space(c) {
            if !in_run {
                out.push(' ');
            }
            in_run = true;
        } else {
            out.push(c);
            in_run = false;
        }
    }
}

/// `.replace(/\*\*\*\*|__|``|~~~~/g, "")`
fn drop_empty_marks(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(p) = ["****", "__", "``", "~~~~"].iter().find(|p| rest.starts_with(**p)) {
            rest = &rest[p.len()..];
            continue;
        }
        let c = rest.chars().next().unwrap_or_default();
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

// ---- renderInline (copy) -----------------------------------------------------------------------

fn escape_html(value: &str) -> String {
    value.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

/// `replace(re, f)` where `re` ends in a lookahead: `next_ok` checks the char after the match.
fn replace_with_lookahead(s: &str, re: &Regex, next_ok: impl Fn(Option<char>) -> bool, f: impl Fn(&Captures) -> String) -> String {
    let mut out = String::with_capacity(s.len());
    let (mut copied, mut at) = (0, 0);
    while at <= s.len() {
        let Some(caps) = re.captures_at(s, at) else { break };
        let m = caps.get(0).expect("match");
        if !next_ok(s[m.end()..].chars().next()) {
            at = m.start() + s[m.start()..].chars().next().map(char::len_utf8).unwrap_or(1);
            continue;
        }
        out.push_str(&s[copied..m.start()]);
        out.push_str(&f(&caps));
        copied = m.end();
        at = m.end();
    }
    out.push_str(&s[copied..]);
    out
}

/// `renderInline`: the markdown-ish inline marks of block text as HTML (input escaped first; only
/// http(s)/mailto links are emitted).
pub fn render_inline(text: &str) -> String {
    static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`([^`\n]+)`").expect("re"));
    static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[([^\]\n]+)\]\(([^)\s]+)\)").expect("re"));
    static BOLD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\*\*([^*\n]+)\*\*").expect("re"));
    static STRIKE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"~~([^~\n]+)~~").expect("re"));
    static EM_UNDERSCORE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(^|[^A-Za-z0-9_])_([^_\n]+)_").expect("re"));
    static EM_STAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(^|[^*])\*([^*\n]+)\*").expect("re"));
    static SLOT: LazyLock<Regex> = LazyLock::new(|| Regex::new("\u{0}(\\d+)\u{0}").expect("re"));

    let mut code_spans: Vec<String> = vec![];
    let html = CODE
        .replace_all(&escape_html(text), |c: &Captures| {
            code_spans.push(format!("<code>{}</code>", &c[1]));
            format!("\u{0}{}\u{0}", code_spans.len() - 1)
        })
        .into_owned();
    let html = LINK
        .replace_all(&html, |c: &Captures| {
            let (label, href) = (&c[1], &c[2]);
            if super::inline::is_safe_url(&href.replace("&amp;", "&")) { format!(r#"<a href="{href}" target="_blank" rel="noopener noreferrer">{label}</a>"#) } else { label.to_string() }
        })
        .into_owned();
    let html = BOLD.replace_all(&html, "<strong>$1</strong>").into_owned();
    let html = STRIKE.replace_all(&html, "<s>$1</s>").into_owned();
    let html = replace_with_lookahead(&html, &EM_UNDERSCORE, |n| n.is_none_or(|c| !is_word(c)), |c| format!("{}<em>{}</em>", &c[1], &c[2]));
    let html = replace_with_lookahead(&html, &EM_STAR, |n| n != Some('*'), |c| format!("{}<em>{}</em>", &c[1], &c[2]));
    SLOT.replace_all(&html, |c: &Captures| c[1].parse::<usize>().ok().and_then(|i| code_spans.get(i).cloned()).unwrap_or_default()).replace('\n', "<br>")
}

/// `blocksToClipboard(..)["text/html"]`
#[cfg(test)]
pub fn blocks_to_html(blocks: &[BlockNode]) -> String {
    blocks
        .iter()
        .map(|b| {
            let text = render_inline(b.text());
            let level = b.props.get("level").cloned().unwrap_or(json!(1));
            match b.block_type {
                BlockType::Heading => format!("<h{level}>{text}</h{level}>"),
                BlockType::BulletedList => format!("<ul><li>{text}</li></ul>"),
                BlockType::NumberedList => format!("<ol><li>{text}</li></ol>"),
                BlockType::Todo => format!(r#"<ul><li><input type="checkbox"{}> {text}</li></ul>"#, if b.props.get("done").is_some_and(|d| d == &json!(true)) { " checked" } else { "" }),
                BlockType::Quote => format!("<blockquote>{text}</blockquote>"),
                BlockType::Code => format!("<pre><code>{}</code></pre>", text.replace("<br>", "\n")),
                BlockType::Divider => "<hr>".into(),
                BlockType::Embed => match b.prop_str("url") {
                    Some(url) if !url.is_empty() => format!(r#"<p><a href="{}">{url}</a></p>"#, url.replace('"', "&quot;")),
                    _ => String::new(),
                },
                _ => format!("<p>{text}</p>"),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn types(blocks: &[BlockNode]) -> Vec<&'static str> {
        blocks.iter().map(|b| b.block_type.as_str()).collect()
    }

    // The web's tests (apps/frontend/tests/editor-clipboard.test.ts).
    #[test]
    fn maps_pasted_html_structure_to_blocks_and_inline_marks() {
        let html = r#"
      <meta charset="utf-8"><h2>Plan</h2>
      <p>Ship <b>fast</b> and <em>safe</em>, see <a href="https://x.dev">docs</a>.</p>
      <ul><li>one</li><li><input type="checkbox" checked> done item</li></ul>
      <ol><li>first</li></ol>
      <blockquote>quoted</blockquote>
      <pre><code>const a = 1;
const b = 2;</code></pre>
      <hr>"#;
        let blocks = html_to_blocks(html);
        assert_eq!(types(&blocks), ["heading", "paragraph", "bulleted_list", "todo", "numbered_list", "quote", "code", "divider"]);
        assert_eq!(blocks[0].text(), "Plan");
        assert_eq!(blocks[0].props["level"], 2);
        assert_eq!(blocks[1].text(), "Ship **fast** and _safe_, see [docs](https://x.dev).");
        assert_eq!(blocks[3].text(), "done item");
        assert_eq!(blocks[3].props["done"], true);
        assert_eq!(blocks[6].text(), "const a = 1;\nconst b = 2;");
    }

    #[test]
    fn strips_scripts_styles_attributes_and_unsafe_links() {
        let blocks = html_to_blocks(r#"<style>p{}</style><script>alert(1)</script><p onclick="x()">hi <a href="javascript:evil()">there</a> &amp; &lt;b&gt;</p>"#);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].text(), "hi there & <b>");
    }

    #[test]
    fn produces_html_for_copy_that_pastes_back() {
        let blocks = [
            create_block(BlockType::Heading, props(&[("text", json!("Hi")), ("level", json!(1))])),
            create_block(BlockType::Todo, props(&[("text", json!("**x**")), ("done", json!(true))])),
        ];
        let html = blocks_to_html(&blocks);
        assert_eq!(html, r#"<h1>Hi</h1><ul><li><input type="checkbox" checked> <strong>x</strong></li></ul>"#);
        assert_eq!(types(&html_to_blocks(&html)), ["heading", "todo"]);
    }

    /// `[type, props]` per block, as the web's `JSON.stringify` prints them.
    fn shape(blocks: &[BlockNode]) -> Value {
        blocks.iter().map(|b| json!([b.block_type.as_str(), Value::Object(b.props.clone())])).collect()
    }

    // Clipboards of browsers, Word and Google Docs plus the tokenizer's quirks. The expected
    // values are what the web's `htmlToBlocks` returns for the same input (run with bun).
    #[test]
    fn same_blocks_as_the_web() {
        let cases: [(&str, &str); 12] = [
            // Chrome on Windows: CF_HTML markup with the fragment comments and inline styles.
            ("<html>\n<body>\n<!--StartFragment--><h1 style=\"color: red\">Title</h1><p>A <strong>b</strong> <i>c</i> <code>d</code> <s>e</s></p><!--EndFragment-->\n</body>\n</html>",
             r#"[["heading",{"text":"Title","level":1}],["paragraph",{"text":"A **b** _c_ `d` ~~e~~"}]]"#),
            // Google Docs: a <b id="docs-internal-guid"> wrapper; <p> inside <li> ends the item.
            (r#"<meta charset="utf-8"><b style="font-weight:normal;" id="docs-internal-guid-1"><p dir="ltr"><span>One</span></p><ol><li dir="ltr"><p><span>first</span></p></li></ol></b>"#,
             r#"[["paragraph",{"text":"**"}],["paragraph",{"text":"One"}],["paragraph",{"text":"first"}]]"#),
            // Word: head with styles, namespaced tags.
            ("<html xmlns:o=\"urn:schemas-microsoft-com:office:office\"><head><style>p.MsoNormal{margin:0}</style></head><body lang=EN-US><!--StartFragment--><p class=MsoNormal>Hello <b>world</b><o:p></o:p></p><!--EndFragment--></body></html>",
             r#"[["paragraph",{"text":"Hello **world**"}]]"#),
            ("<ol><li>a<ul><li>b</li></ul></li><li>c</li></ol>",
             r#"[["numbered_list",{"text":"a"}],["bulleted_list",{"text":"b"}],["numbered_list",{"text":"c"}]]"#),
            // A stray `<` is dropped; entities decode, unknown ones stay.
            ("<p>a < b &copy; &#x41;&#66;</p>", r#"[["paragraph",{"text":"a b &copy; AB"}]]"#),
            ("<p><b> </b>x<br>y</p>", r#"[["paragraph",{"text":"** **x\ny"}]]"#),
            (r#"<p>pic</p><img src="data:image/png;base64,AA"><img alt=x SRC='https://e.x/i.png'>"#,
             r#"[["paragraph",{"text":"pic"}],["embed",{"url":"https://e.x/i.png"}]]"#),
            (r#"<ul><li><input type=checkbox> a</li><li><input type="checkbox"></li></ul>"#,
             r#"[["todo",{"text":"a","done":false}],["todo",{"text":"","done":false}]]"#),
            ("<h5>deep</h5><blockquote><p>q1</p><p>q2</p></blockquote>",
             r#"[["heading",{"text":"deep","level":3}],["quote",{"text":"q1"}],["quote",{"text":"q2"}]]"#),
            ("<pre>  a\n<b>b</b>\n</pre>", r#"[["code",{"text":"  a\nb"}]]"#),
            (r#"<a href="mailto:a@b.c">mail</a>"#, r#"[["paragraph",{"text":"[mail](mailto:a@b.c)"}]]"#),
            ("<p>Hello <b>bold</b> and <i>it</i></p><ul><li>one</li><li>two</li></ul><h2>Sub</h2>",
             r#"[["paragraph",{"text":"Hello **bold** and _it_"}],["bulleted_list",{"text":"one"}],["bulleted_list",{"text":"two"}],["heading",{"text":"Sub","level":2}]]"#),
        ];
        for (html, want) in cases {
            assert_eq!(shape(&html_to_blocks(html)), serde_json::from_str::<Value>(want).unwrap(), "{html}");
        }
    }

    #[test]
    fn render_inline_matches_the_web() {
        assert_eq!(render_inline("**b** _i_ `c<` ~~s~~ [l](https://x?a=1&b=2)"), r#"<strong>b</strong> <em>i</em> <code>c&lt;</code> <s>s</s> <a href="https://x?a=1&amp;b=2" target="_blank" rel="noopener noreferrer">l</a>"#);
        assert_eq!(render_inline("snake_case_name and *one*"), "snake_case_name and <em>one</em>");
        assert_eq!(render_inline("[x](javascript:1)\nnext"), "x<br>next");
    }
}
