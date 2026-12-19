//! Inline marks stored as markdown markers in block text (port of lib/editor/inline.ts):
//! `**bold**`, `_italic_`, `` `code` ``, `~~strike~~`, `[label](url)`.
//!
//! The focused block shows the raw text; every other block is drawn from [`highlight`]: the same
//! matches as the web's `highlightInline` (`MARK_RE`), markers hidden, styles as ranges, plus a
//! map from shown offsets back to raw offsets (a click lands the caret where it was clicked).

use std::ops::Range;

#[derive(Clone, Debug, PartialEq)]
pub enum Style {
    Bold,
    Italic,
    Code,
    Strike,
    /// The href when it is safe (http(s)/mailto); unsafe links render as plain labels.
    Link(Option<String>),
}

#[derive(Debug, Default)]
pub struct Inline {
    /// The text without markers.
    pub text: String,
    /// Styled byte ranges of `text`.
    pub spans: Vec<(Range<usize>, Style)>,
    /// (shown byte, raw byte) at the start of each verbatim run.
    runs: Vec<(usize, usize)>,
}

impl Inline {
    /// Raw byte offset for a byte offset in the shown text.
    pub fn raw_offset(&self, shown: usize) -> usize {
        match self.runs.iter().rev().find(|(s, _)| *s <= shown) {
            Some((s, r)) => r + (shown - s),
            None => shown,
        }
    }
}

/// `SAFE_URL`
pub fn is_safe_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")
}

/// JS `\w` (ASCII without the `u` flag).
fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// `open inner close` where `inner` is one or more chars outside `forbidden` and not '\n'.
/// Returns (inner range, end) in bytes.
fn delimited(s: &str, at: usize, open: &str, close: &str, forbidden: char) -> Option<(Range<usize>, usize)> {
    let start = at + open.len();
    let rest = s.get(start..)?;
    let mut end = start;
    for c in rest.chars() {
        if c == forbidden || c == '\n' {
            break;
        }
        end += c.len_utf8();
    }
    if end == start || !s[end..].starts_with(close) {
        return None;
    }
    Some((start..end, end + close.len()))
}

fn link(s: &str, at: usize) -> Option<(Range<usize>, String, usize)> {
    let (label, after) = delimited(s, at, "[", "](", ']')?;
    let url_start = after;
    let mut end = url_start;
    for c in s[url_start..].chars() {
        if c == ')' || c.is_whitespace() {
            break;
        }
        end += c.len_utf8();
    }
    if end == url_start || !s[end..].starts_with(')') {
        return None;
    }
    Some((label, s[url_start..end].to_string(), end + 1))
}

/// The display model of a block's raw text.
pub fn highlight(raw: &str) -> Inline {
    let mut out = Inline::default();
    let mut verbatim_from: Option<usize> = None;
    let mut i = 0;
    let mut prev: Option<char> = None;
    while i < raw.len() {
        let c = raw[i..].chars().next().unwrap_or_default();
        let matched: Option<(Range<usize>, Style, usize)> = match c {
            '`' => delimited(raw, i, "`", "`", '`').map(|(r, end)| (r, Style::Code, end)),
            '[' => link(raw, i).map(|(r, url, end)| (r, Style::Link(is_safe_url(&url).then_some(url)), end)),
            '*' if raw[i..].starts_with("**") => delimited(raw, i, "**", "**", '*').map(|(r, end)| (r, Style::Bold, end)),
            '~' if raw[i..].starts_with("~~") => delimited(raw, i, "~~", "~~", '~').map(|(r, end)| (r, Style::Strike, end)),
            '_' if prev.is_none_or(|p| !is_word(p)) => delimited(raw, i, "_", "_", '_').filter(|(_, end)| raw[*end..].chars().next().is_none_or(|n| !is_word(n))).map(|(r, end)| (r, Style::Italic, end)),
            _ => None,
        };
        match matched {
            Some((inner, style, end)) => {
                verbatim_from = None;
                let at = out.text.len();
                out.runs.push((at, inner.start));
                out.text.push_str(&raw[inner.clone()]);
                out.spans.push((at..out.text.len(), style));
                prev = raw[..end].chars().next_back();
                i = end;
            }
            None => {
                if verbatim_from.is_none() {
                    verbatim_from = Some(i);
                    out.runs.push((out.text.len(), i));
                }
                out.text.push(c);
                prev = Some(c);
                i += c.len_utf8();
            }
        }
    }
    out
}

/// The safe href of the `[label](url)` link around raw byte `at` (the focused block shows the raw
/// text: Ctrl/Cmd+click there opens the link under the caret, as the web's does).
pub fn link_at_raw(raw: &str, at: usize) -> Option<String> {
    let model = highlight(raw);
    model.spans.iter().find_map(|(r, style)| {
        let Style::Link(Some(href)) = style else { return None };
        // The label's raw start; the link itself starts at its `[`.
        let start = model.raw_offset(r.start).checked_sub(1)?;
        let (_, _, end) = link(raw, start)?;
        (start <= at && at < end).then(|| href.clone())
    })
}

/// `stripInline`: plain text without mark syntax.
#[cfg(test)]
pub fn strip(raw: &str) -> String {
    highlight(raw).text
}

#[cfg(test)]
mod tests {

    #[test]
    fn finds_the_link_under_a_raw_offset() {
        let raw = "see **bold** and [docs](https://leyra.dev/docs) or [bad](javascript:x)";
        let at = raw.find("docs").unwrap();
        assert_eq!(link_at_raw(raw, at).as_deref(), Some("https://leyra.dev/docs"));
        assert_eq!(link_at_raw(raw, raw.find("leyra.dev").unwrap()).as_deref(), Some("https://leyra.dev/docs"));
        assert_eq!(link_at_raw(raw, raw.find('[').unwrap()).as_deref(), Some("https://leyra.dev/docs"));
        assert_eq!(link_at_raw(raw, 0), None);
        assert_eq!(link_at_raw(raw, raw.find("bad").unwrap()), None);
    }

    use super::*;

    #[test]
    fn hides_markers_and_styles() {
        let r = highlight("a **b** _i_ `c` ~~s~~ [l](https://x) 👍🏽");
        assert_eq!(r.text, "a b i c s l 👍🏽");
        let styles: Vec<&Style> = r.spans.iter().map(|(_, s)| s).collect();
        assert_eq!(styles, [&Style::Bold, &Style::Italic, &Style::Code, &Style::Strike, &Style::Link(Some("https://x".into()))]);
        assert_eq!(&r.text[r.spans[0].0.clone()], "b");
        assert_eq!(&r.text[r.spans[4].0.clone()], "l");
    }

    #[test]
    fn web_rules() {
        assert_eq!(strip("2 ** 3 and _x"), "2 ** 3 and _x");
        assert_eq!(strip("snake_case_name"), "snake_case_name");
        assert_eq!(strip("**a** [b](https://c) `d`"), "a b d");
        assert_eq!(highlight("[x](javascript:1)").spans[0].1, Style::Link(None));
        assert_eq!(strip("`a\nb`"), "`a\nb`");
    }

    #[test]
    fn maps_shown_offsets_to_raw() {
        let raw = "ab **cd** ef";
        let r = highlight(raw);
        assert_eq!(r.text, "ab cd ef");
        assert_eq!(r.raw_offset(0), 0);
        assert_eq!(r.raw_offset(3), 5); // 'c'
        assert_eq!(r.raw_offset(5), 9); // ' ' after the closing marker
        assert_eq!(&raw[r.raw_offset(6)..], "ef");
    }
}
