//! The clipboard's HTML flavour, which GPUI doesn't expose: Windows' "HTML Format" (CF_HTML).
//!
//! - Paste reads the markup like Chromium hands it to a page's `getData("text/html")`: from
//!   `StartHTML` on (so the fragment's ancestors, which Firefox and Word put outside the fragment
//!   markers, still say "this was a list"), or the fragment alone when there is no `StartHTML`.
//! - Copy writes plain text and CF_HTML together, as a browser does for a selection.
//!
//! Elsewhere (macOS, Linux) there is no HTML flavour here: paste takes the plain-text path.

/// The CF_HTML document for an HTML fragment (UTF-8, byte offsets in the header).
pub fn cf_html_encode(fragment: &str) -> String {
    const PREFIX: &str = "<html>\r\n<body>\r\n<!--StartFragment-->";
    const SUFFIX: &str = "<!--EndFragment-->\r\n</body>\r\n</html>";
    let header = |a: usize, b: usize, c: usize, d: usize| format!("Version:0.9\r\nStartHTML:{a:010}\r\nEndHTML:{b:010}\r\nStartFragment:{c:010}\r\nEndFragment:{d:010}\r\n");
    let start_html = header(0, 0, 0, 0).len();
    let start_fragment = start_html + PREFIX.len();
    let end_fragment = start_fragment + fragment.len();
    let end_html = end_fragment + SUFFIX.len();
    format!("{}{PREFIX}{fragment}{SUFFIX}", header(start_html, end_html, start_fragment, end_fragment))
}

/// The markup in a CF_HTML document (see the module docs), with CRLF as LF.
pub fn cf_html_markup(raw: &[u8]) -> Option<String> {
    let raw = &raw[..raw.iter().position(|&b| b == 0).unwrap_or(raw.len())];
    let header_end = raw.iter().position(|&b| b == b'<').unwrap_or(raw.len());
    let header = String::from_utf8_lossy(&raw[..header_end]);
    let offset = |key: &str| -> Option<usize> {
        header.lines().find_map(|l| l.trim().strip_prefix(key)?.strip_prefix(':')?.trim().parse::<i64>().ok()).filter(|&v| v >= 0).map(|v| v as usize).filter(|&v| v <= raw.len())
    };
    let (start, end) = match (offset("StartHTML"), offset("EndHTML"), offset("StartFragment"), offset("EndFragment")) {
        (Some(s), e, _, _) => (s, e.filter(|&e| e >= s).unwrap_or(raw.len())),
        (None, _, Some(s), Some(e)) if e >= s => (s, e),
        _ if header_end < raw.len() => (header_end, raw.len()),
        _ => return None,
    };
    let markup = String::from_utf8_lossy(&raw[start..end]).replace("\r\n", "\n");
    (!markup.trim().is_empty()).then_some(markup)
}

#[cfg(windows)]
mod imp {
    use std::sync::OnceLock;

    use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
    use windows::Win32::System::Ole::CF_UNICODETEXT;

    fn html_format() -> u32 {
        static FORMAT: OnceLock<u32> = OnceLock::new();
        *FORMAT.get_or_init(|| unsafe { RegisterClipboardFormatW(windows::core::w!("HTML Format")) })
    }

    /// The clipboard, open (another process may hold it for a moment: retry briefly).
    struct Open;

    impl Open {
        fn new() -> Option<Open> {
            for _ in 0..10 {
                if unsafe { OpenClipboard(None) }.is_ok() {
                    return Some(Open);
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            None
        }
    }

    impl Drop for Open {
        fn drop(&mut self) {
            let _ = unsafe { CloseClipboard() };
        }
    }

    fn read(format: u32) -> Option<Vec<u8>> {
        let handle = unsafe { GetClipboardData(format) }.ok()?;
        let global = HGLOBAL(handle.0);
        unsafe {
            let size = GlobalSize(global);
            let ptr = GlobalLock(global);
            if ptr.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(ptr as *const u8, size).to_vec();
            let _ = GlobalUnlock(global);
            Some(bytes)
        }
    }

    fn write(format: u32, bytes: &[u8]) -> bool {
        unsafe {
            let Ok(global) = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)) else { return false };
            let ptr = GlobalLock(global);
            if ptr.is_null() {
                let _ = GlobalFree(Some(global));
                return false;
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr as *mut u8, bytes.len());
            let _ = GlobalUnlock(global);
            if SetClipboardData(format, Some(HANDLE(global.0))).is_err() {
                let _ = GlobalFree(Some(global));
                return false;
            }
            // The system owns the memory now.
            true
        }
    }

    pub fn read_html() -> Option<String> {
        if unsafe { IsClipboardFormatAvailable(html_format()) }.is_err() {
            return None;
        }
        let _open = Open::new()?;
        super::cf_html_markup(&read(html_format())?)
    }

    fn unicode_text(text: &str) -> Vec<u8> {
        let text = text.replace('\0', " ").replace("\r\n", "\n").replace('\n', "\r\n");
        text.encode_utf16().chain(Some(0)).flat_map(u16::to_ne_bytes).collect()
    }

    pub fn write_text_and_html(text: &str, html_fragment: &str) -> bool {
        let Some(_open) = Open::new() else { return false };
        if unsafe { EmptyClipboard() }.is_err() {
            return false;
        }
        let mut doc = super::cf_html_encode(html_fragment).into_bytes();
        doc.push(0);
        write(CF_UNICODETEXT.0 as u32, &unicode_text(text)) && write(html_format(), &doc)
    }

    /// What was on the clipboard: every format held in global memory (text, HTML, DIB images,
    /// files, app formats); GDI handles (bitmap, metafile, palette) are rebuilt by Windows from
    /// those or skipped.
    pub struct Saved {
        formats: Vec<(u32, Vec<u8>)>,
        /// The clipboard's sequence number after our own write, see [`restore`].
        ours: Option<u32>,
    }

    pub fn save() -> Saved {
        let mut formats = vec![];
        if let Some(_open) = Open::new() {
            let mut format = 0;
            loop {
                format = unsafe { EnumClipboardFormats(format) };
                if format == 0 {
                    break;
                }
                // CF_BITMAP, CF_METAFILEPICT, CF_PALETTE, CF_ENHMETAFILE, owner-display and the
                // DSP variants, private and GDI-object ranges: not global memory.
                let gdi = matches!(format, 2 | 3 | 9 | 14 | 0x80 | 0x82 | 0x83 | 0x8e) || (0x200..=0x3ff).contains(&format);
                if !gdi {
                    if let Some(bytes) = read(format) {
                        formats.push((format, bytes));
                    }
                }
            }
        }
        Saved { formats, ours: None }
    }

    impl Saved {
        /// The CF_UNICODETEXT bytes, if there were any.
        pub fn text(&self) -> Option<&[u8]> {
            self.formats.iter().find(|(f, _)| *f == CF_UNICODETEXT.0 as u32).map(|(_, b)| b.as_slice())
        }

        /// Marks the clipboard as ours from now on (call after writing to it).
        pub fn mark_ours(&mut self) {
            self.ours = Some(unsafe { GetClipboardSequenceNumber() });
        }
    }

    /// Puts the saved contents back, unless something else wrote to the clipboard since
    /// [`Saved::mark_ours`] (the user copied meanwhile: theirs wins).
    pub fn restore(saved: Saved) -> bool {
        if saved.ours.is_some_and(|n| n != unsafe { GetClipboardSequenceNumber() }) {
            return false;
        }
        let Some(_open) = Open::new() else { return false };
        if unsafe { EmptyClipboard() }.is_err() {
            return false;
        }
        saved.formats.iter().all(|(format, bytes)| write(*format, bytes))
    }
}

#[cfg(windows)]
pub use imp::{read_html, restore, save, write_text_and_html};

#[cfg(not(windows))]
pub fn read_html() -> Option<String> {
    None
}

#[cfg(not(windows))]
pub fn write_text_and_html(_text: &str, _html_fragment: &str) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cf_html_round_trip() {
        let doc = cf_html_encode("<p>héllo <b>x</b></p>");
        assert!(doc.starts_with("Version:0.9\r\nStartHTML:0000000105\r\n"));
        let offset = |k: &str| doc.lines().find_map(|l| l.strip_prefix(k)).unwrap().parse::<usize>().unwrap();
        assert_eq!(&doc[offset("StartFragment:")..offset("EndFragment:")], "<p>héllo <b>x</b></p>");
        assert_eq!(&doc[offset("StartHTML:")..offset("EndHTML:")], "<html>\r\n<body>\r\n<!--StartFragment--><p>héllo <b>x</b></p><!--EndFragment-->\r\n</body>\r\n</html>");
        let markup = cf_html_markup(doc.as_bytes()).unwrap();
        assert_eq!(markup, "<html>\n<body>\n<!--StartFragment--><p>héllo <b>x</b></p><!--EndFragment-->\n</body>\n</html>");
    }

    #[test]
    fn cf_html_from_other_apps() {
        // Firefox: the list is context outside the fragment markers; NUL-terminated.
        let frag = "<li>a</li><li>b</li>";
        let html = format!("<html><body>\r\n<ol><!--StartFragment-->{frag}<!--EndFragment--></ol>\r\n</body>\r\n</html>");
        let head = "Version:0.9\r\nStartHTML:00000000\r\nEndHTML:00000000\r\nStartFragment:00000000\r\nEndFragment:00000000\r\n";
        let doc = format!("Version:0.9\r\nStartHTML:{:08}\r\nEndHTML:{:08}\r\nStartFragment:{:08}\r\nEndFragment:{:08}\r\n{html}\0", head.len(), head.len() + html.len(), head.len() + html.find(frag).unwrap(), head.len() + html.find(frag).unwrap() + frag.len());
        let markup = cf_html_markup(doc.as_bytes()).unwrap();
        assert!(markup.starts_with("<html><body>\n<ol>"));
        let types: Vec<_> = crate::editor::html::html_to_blocks(&markup).iter().map(|b| b.block_type.as_str()).collect();
        assert_eq!(types, ["numbered_list", "numbered_list"]);
        // No StartHTML (-1): the fragment.
        let doc = "Version:1.0\r\nStartHTML:-1\r\nEndHTML:-1\r\nStartFragment:0000000080\r\nEndFragment:0000000088\r\n<b>bold</b>";
        let start = doc.find("<b>").unwrap();
        let doc = doc.replace("0000000080", &format!("{start:010}")).replace("0000000088", &format!("{:010}", start + 11));
        assert_eq!(cf_html_markup(doc.as_bytes()).as_deref(), Some("<b>bold</b>"));
        assert_eq!(cf_html_markup(b"garbage"), None);
    }
}
