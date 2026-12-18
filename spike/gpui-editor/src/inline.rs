//! Inline marks for blocks that are not being edited.
//!
//! Leyra stores bold/italic/code/strike/links as markdown markers inside the block text
//! (TECHNICAL_SOURCE_OF_TRUTH.md §2): `**b**`, `_i_`, `` `c` ``, `~~s~~`, `[label](url)`.
//! The focused block shows the raw text in the input; every other block is drawn from
//! `render_inline`: markers removed, styles applied as highlight ranges.

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Bold,
    Italic,
    Code,
    Strike,
    Link,
}

pub struct Inline {
    pub text: String,
    pub marks: Vec<(Range<usize>, Mark)>,
}

fn find_from(s: &str, from: usize, pat: &str) -> Option<usize> {
    s.get(from..)?.find(pat).map(|i| i + from)
}

pub fn render_inline(src: &str) -> Inline {
    let mut text = String::with_capacity(src.len());
    let mut marks = Vec::new();
    let mut i = 0;
    while i < src.len() {
        let rest = &src[i..];
        let wrapped = |open: &str, close: &str, mark: Mark, text: &mut String, marks: &mut Vec<(Range<usize>, Mark)>| -> Option<usize> {
            let start = i + open.len();
            let end = find_from(src, start, close)?;
            if end == start {
                return None;
            }
            let at = text.len();
            text.push_str(&src[start..end]);
            marks.push((at..text.len(), mark));
            Some(end + close.len())
        };
        let next = if rest.starts_with("**") {
            wrapped("**", "**", Mark::Bold, &mut text, &mut marks)
        } else if rest.starts_with("~~") {
            wrapped("~~", "~~", Mark::Strike, &mut text, &mut marks)
        } else if rest.starts_with('`') {
            wrapped("`", "`", Mark::Code, &mut text, &mut marks)
        } else if rest.starts_with('_') {
            wrapped("_", "_", Mark::Italic, &mut text, &mut marks)
        } else if rest.starts_with('[') {
            // [label](url)
            find_from(src, i + 1, "](").and_then(|close| {
                let url_end = find_from(src, close + 2, ")")?;
                let at = text.len();
                text.push_str(&src[i + 1..close]);
                marks.push((at..text.len(), Mark::Link));
                Some(url_end + 1)
            })
        } else {
            None
        };
        match next {
            Some(n) => i = n,
            None => {
                let ch = rest.chars().next().unwrap();
                text.push(ch);
                i += ch.len_utf8();
            }
        }
    }
    Inline { text, marks }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_markers() {
        let r = render_inline("a **b** _i_ `c` ~~s~~ [l](https://x) 👍🏽");
        assert_eq!(r.text, "a b i c s l 👍🏽");
        assert_eq!(r.marks.len(), 5);
        assert_eq!(&r.text[r.marks[0].0.clone()], "b");
        assert_eq!(&r.text[r.marks[4].0.clone()], "l");
    }

    #[test]
    fn unclosed_markers_stay_text() {
        assert_eq!(render_inline("2 ** 3 and _x").text, "2 ** 3 and _x");
    }
}
