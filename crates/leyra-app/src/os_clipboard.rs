//! The clipboard's HTML flavour, which GPUI doesn't expose: Windows' "HTML Format" (CF_HTML).
//!
//! - Paste reads the markup like Chromium hands it to a page's `getData("text/html")`: from
//!   `StartHTML` on (so the fragment's ancestors, which Firefox and Word put outside the fragment
//!   markers, still say "this was a list"), or the fragment alone when there is no `StartHTML`.
//! - Copy writes plain text and CF_HTML together, as a browser does for a selection.
//!
//! On Linux the same goes through the X11 CLIPBOARD selection's `text/html` target (what browsers
//! and office apps offer there); Wayland desktops bridge it through XWayland. Copy owns the
//! selection from a small thread that serves the text and HTML targets until another app copies.
//! On macOS it is the general pasteboard's `public.html` type, next to its plain text.

/// The CF_HTML document for an HTML fragment (UTF-8, byte offsets in the header).
#[cfg_attr(not(windows), allow(dead_code))]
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
#[cfg_attr(not(windows), allow(dead_code))]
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

/// The HTML document copy puts on the Linux clipboard: the CF_HTML body (fragment markers kept,
/// so both platforms paste and test the same markup).
#[cfg_attr(not(any(target_os = "linux", target_os = "macos")), allow(dead_code))]
fn html_document(fragment: &str) -> String {
    format!("<html>\n<body>\n<!--StartFragment-->{fragment}<!--EndFragment-->\n</body>\n</html>")
}

/// Text in a `text/html` selection: UTF-8, or UTF-16 with a byte-order mark (Firefox).
#[cfg_attr(not(any(target_os = "linux", target_os = "macos")), allow(dead_code))]
fn decode_html(bytes: &[u8]) -> Option<String> {
    let text = match bytes {
        [0xff, 0xfe, rest @ ..] => String::from_utf16_lossy(&rest.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()),
        [0xfe, 0xff, rest @ ..] => String::from_utf16_lossy(&rest.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<_>>()),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    };
    let text = text.trim_end_matches('\0').replace("\r\n", "\n");
    (!text.trim().is_empty()).then_some(text)
}

#[cfg(target_os = "linux")]
mod imp {
    //! X11 CLIPBOARD: read a target with ConvertSelection on a hidden window (INCR for large
    //! data); write by owning the selection from a thread that answers SelectionRequest.

    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    use x11rb::connection::Connection;
    use x11rb::protocol::Event;
    use x11rb::protocol::xproto::{
        Atom, AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, CreateWindowAux, EventMask, PropMode, SELECTION_NOTIFY_EVENT, SelectionNotifyEvent, Window, WindowClass,
    };
    use x11rb::rust_connection::RustConnection;
    use x11rb::wrapper::ConnectionExt as _;
    use x11rb::{COPY_DEPTH_FROM_PARENT, CURRENT_TIME, NONE};

    /// Bumped each time we take the selection and each time we lose it.
    static GENERATION: AtomicU64 = AtomicU64::new(0);
    /// What our owner thread serves: (text, html).
    static SERVED: Mutex<Option<(String, String)>> = Mutex::new(None);

    struct Atoms {
        clipboard: Atom,
        targets: Atom,
        utf8: Atom,
        text_plain: Atom,
        text: Atom,
        html: Atom,
        incr: Atom,
        prop: Atom,
    }

    fn atoms(conn: &RustConnection) -> Option<Atoms> {
        let a = |name: &str| conn.intern_atom(false, name.as_bytes()).ok()?.reply().ok().map(|r| r.atom);
        Some(Atoms {
            clipboard: a("CLIPBOARD")?,
            targets: a("TARGETS")?,
            utf8: a("UTF8_STRING")?,
            text_plain: a("text/plain;charset=utf-8")?,
            text: a("TEXT")?,
            html: a("text/html")?,
            incr: a("INCR")?,
            prop: a("LEYRA_CLIPBOARD")?,
        })
    }

    fn connect() -> Option<(RustConnection, Window, Atoms)> {
        std::env::var_os("DISPLAY")?;
        let (conn, screen) = x11rb::connect(None).ok()?;
        let root = conn.setup().roots.get(screen)?.root;
        let window = conn.generate_id().ok()?;
        conn.create_window(COPY_DEPTH_FROM_PARENT, window, root, 0, 0, 1, 1, 0, WindowClass::INPUT_OUTPUT, 0, &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE)).ok()?;
        let atoms = atoms(&conn)?;
        conn.flush().ok()?;
        Some((conn, window, atoms))
    }

    fn wait(conn: &RustConnection, until: Instant, mut f: impl FnMut(&Event) -> bool) -> bool {
        while Instant::now() < until {
            match conn.poll_for_event() {
                Ok(Some(e)) if f(&e) => return true,
                Ok(Some(_)) => {}
                Ok(None) => std::thread::sleep(Duration::from_millis(2)),
                Err(_) => return false,
            }
        }
        false
    }

    /// The selection's `target`, as bytes (None: no owner, not offered, or timeout).
    fn read_target(target: &str) -> Option<Vec<u8>> {
        let (conn, window, atoms) = connect()?;
        let target = conn.intern_atom(false, target.as_bytes()).ok()?.reply().ok()?.atom;
        if conn.get_selection_owner(atoms.clipboard).ok()?.reply().ok()?.owner == NONE {
            return None;
        }
        conn.convert_selection(window, atoms.clipboard, target, atoms.prop, CURRENT_TIME).ok()?;
        conn.flush().ok()?;
        let until = Instant::now() + Duration::from_millis(1500);
        let mut property = NONE;
        if !wait(&conn, until, |e| match e {
            Event::SelectionNotify(n) if n.requestor == window => {
                property = n.property;
                true
            }
            _ => false,
        }) || property == NONE
        {
            return None;
        }
        let reply = conn.get_property(true, window, atoms.prop, AtomEnum::ANY, 0, u32::MAX / 4).ok()?.reply().ok()?;
        if reply.type_ != atoms.incr {
            conn.flush().ok()?;
            return Some(reply.value);
        }
        // INCR: chunks arrive as new values of the property until an empty one.
        let mut data = Vec::new();
        loop {
            let mut got = false;
            if !wait(&conn, Instant::now() + Duration::from_millis(1500), |e| {
                matches!(e, Event::PropertyNotify(p) if p.window == window && p.atom == atoms.prop && p.state == x11rb::protocol::xproto::Property::NEW_VALUE)
            }) {
                return None;
            }
            let chunk = conn.get_property(true, window, atoms.prop, AtomEnum::ANY, 0, u32::MAX / 4).ok()?.reply().ok()?;
            got |= !chunk.value.is_empty();
            data.extend_from_slice(&chunk.value);
            if !got {
                return Some(data);
            }
        }
    }

    pub fn read_html() -> Option<String> {
        super::decode_html(&read_target("text/html")?)
    }

    /// Owns CLIPBOARD and serves `text` and `html` from a thread until another client takes it.
    fn own(text: String, html: String) -> bool {
        let Some((conn, window, atoms)) = connect() else { return false };
        *SERVED.lock().unwrap_or_else(|e| e.into_inner()) = Some((text, html));
        if conn.set_selection_owner(window, atoms.clipboard, CURRENT_TIME).is_err() || conn.flush().is_err() {
            return false;
        }
        let owned = conn.get_selection_owner(atoms.clipboard).ok().and_then(|c| c.reply().ok()).is_some_and(|r| r.owner == window);
        if !owned {
            return false;
        }
        let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
        std::thread::spawn(move || serve(conn, window, atoms, generation));
        true
    }

    fn serve(conn: RustConnection, window: Window, atoms: Atoms, generation: u64) {
        let _ = conn.change_window_attributes(window, &ChangeWindowAttributesAux::new());
        loop {
            let Ok(event) = conn.wait_for_event() else { return };
            match event {
                Event::SelectionClear(c) if c.selection == atoms.clipboard => {
                    let _ = GENERATION.compare_exchange(generation, generation + 1, Ordering::SeqCst, Ordering::SeqCst);
                    return;
                }
                Event::SelectionRequest(r) if r.selection == atoms.clipboard => {
                    let served = SERVED.lock().unwrap_or_else(|e| e.into_inner()).clone();
                    let property = if r.property == NONE { r.target } else { r.property };
                    let ok = match (served, r.target) {
                        (_, t) if t == atoms.targets => {
                            let list = [atoms.targets, atoms.utf8, atoms.text_plain, atoms.text, AtomEnum::STRING.into(), atoms.html];
                            conn.change_property32(PropMode::REPLACE, r.requestor, property, AtomEnum::ATOM, &list).is_ok()
                        }
                        (Some((text, _)), t) if t == atoms.utf8 || t == atoms.text_plain || t == atoms.text || t == u32::from(AtomEnum::STRING) => {
                            conn.change_property8(PropMode::REPLACE, r.requestor, property, t, text.as_bytes()).is_ok()
                        }
                        (Some((_, html)), t) if t == atoms.html => conn.change_property8(PropMode::REPLACE, r.requestor, property, t, html.as_bytes()).is_ok(),
                        _ => false,
                    };
                    let notify = SelectionNotifyEvent {
                        response_type: SELECTION_NOTIFY_EVENT,
                        sequence: 0,
                        time: r.time,
                        requestor: r.requestor,
                        selection: r.selection,
                        target: r.target,
                        property: if ok { property } else { NONE },
                    };
                    let _ = conn.send_event(false, r.requestor, EventMask::NO_EVENT, notify);
                    let _ = conn.flush();
                }
                _ => {}
            }
        }
    }

    pub fn write_text_and_html(text: &str, html_fragment: &str) -> bool {
        own(text.to_string(), super::html_document(html_fragment))
    }

    /// What was on the clipboard: its text and HTML targets.
    pub struct Saved {
        text: Option<Vec<u8>>,
        html: Option<String>,
        ours: Option<u64>,
    }

    pub fn save() -> Saved {
        Saved { text: read_target("UTF8_STRING"), html: read_html(), ours: None }
    }

    impl Saved {
        pub fn text(&self) -> Option<&[u8]> {
            self.text.as_deref()
        }

        pub fn mark_ours(&mut self) {
            self.ours = Some(GENERATION.load(Ordering::SeqCst));
        }
    }

    /// Puts the saved text (and HTML) back, unless another app copied since [`Saved::mark_ours`].
    pub fn restore(saved: Saved) -> bool {
        if saved.ours.is_some_and(|g| g != GENERATION.load(Ordering::SeqCst)) {
            return false;
        }
        match saved.text {
            Some(text) => own(String::from_utf8_lossy(&text).into_owned(), saved.html.unwrap_or_default()),
            // It was empty: leave it empty (whoever owns it now is told to let go).
            None => connect().is_some_and(|(conn, _, atoms)| conn.set_selection_owner(NONE, atoms.clipboard, CURRENT_TIME).is_ok() && conn.flush().is_ok()),
        }
    }
}

#[cfg(target_os = "linux")]
pub use imp::{read_html, restore, save, write_text_and_html};

#[cfg(target_os = "macos")]
mod imp {
    //! The general pasteboard: `public.html` and `public.utf8-plain-text`. Its change count says
    //! whether another app copied since.

    use objc2::rc::Retained;
    use objc2_app_kit::{NSPasteboard, NSPasteboardType, NSPasteboardTypeHTML, NSPasteboardTypeString};
    use objc2_foundation::NSString;

    fn board() -> Retained<NSPasteboard> {
        NSPasteboard::generalPasteboard()
    }

    fn html_type() -> &'static NSPasteboardType {
        // SAFETY: an AppKit constant, valid for the life of the process.
        unsafe { NSPasteboardTypeHTML }
    }

    fn text_type() -> &'static NSPasteboardType {
        // SAFETY: as above.
        unsafe { NSPasteboardTypeString }
    }

    fn read(kind: &NSPasteboardType) -> Option<String> {
        board().stringForType(kind).map(|s| s.to_string())
    }

    pub fn read_html() -> Option<String> {
        super::decode_html(read(html_type())?.as_bytes())
    }

    fn put(text: &str, html: Option<&str>) -> bool {
        let board = board();
        board.clearContents();
        let mut ok = board.setString_forType(&NSString::from_str(text), text_type());
        if let Some(html) = html {
            ok &= board.setString_forType(&NSString::from_str(html), html_type());
        }
        ok
    }

    pub fn write_text_and_html(text: &str, html_fragment: &str) -> bool {
        put(text, Some(&super::html_document(html_fragment)))
    }

    /// What was on the pasteboard: its text and HTML.
    pub struct Saved {
        text: Option<Vec<u8>>,
        html: Option<String>,
        ours: Option<isize>,
    }

    pub fn save() -> Saved {
        Saved { text: read(text_type()).map(String::into_bytes), html: read(html_type()), ours: None }
    }

    impl Saved {
        pub fn text(&self) -> Option<&[u8]> {
            self.text.as_deref()
        }

        pub fn mark_ours(&mut self) {
            self.ours = Some(board().changeCount());
        }
    }

    /// Puts the saved text (and HTML) back, unless another app copied since [`Saved::mark_ours`].
    pub fn restore(saved: Saved) -> bool {
        if saved.ours.is_some_and(|c| c != board().changeCount()) {
            return false;
        }
        match saved.text {
            Some(text) => put(&String::from_utf8_lossy(&text), saved.html.as_deref()),
            None => {
                board().clearContents();
                true
            }
        }
    }
}

#[cfg(target_os = "macos")]
pub use imp::{read_html, restore, save, write_text_and_html};

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub fn read_html() -> Option<String> {
    None
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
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
    fn linux_html_targets() {
        assert_eq!(decode_html(b"<meta charset='utf-8'><b>x</b>").as_deref(), Some("<meta charset='utf-8'><b>x</b>"));
        let utf16: Vec<u8> = [0xff, 0xfe].into_iter().chain("<i>é</i>\0".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        assert_eq!(decode_html(&utf16).as_deref(), Some("<i>é</i>"));
        assert_eq!(decode_html(b"  "), None);
        assert!(html_document("<b>x</b>").contains("<!--StartFragment--><b>x</b><!--EndFragment-->"));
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
