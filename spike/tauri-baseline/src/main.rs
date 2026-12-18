//! Phase 0 / part D: the restored SvelteKit app (apps/frontend) in a Tauri v2 window, measured
//! against the GPUI prototype. The window loads the app's production build from `vite preview`;
//! the app talks to the current Bun backend.
//!
//! Environment (set by spike/run-ui.ps1):
//!   LEYRA_START_URL       page to open (default http://localhost:4173)
//!   LEYRA_LOGIN_EMAIL / LEYRA_LOGIN_PASSWORD
//!                         dev seed account (packages/db/seeds); signs in once per window
//!   LEYRA_FOCUS_EDITOR=1  put the caret at the end of the second block, like the GPUI run
//!   LEYRA_AUTOTYPE_AFTER / LEYRA_AUTOTYPE_FOR (seconds)
//!                         type ~8 chars/s into that block with `insertText` (the browser's
//!                         text-input path), on the same schedule as the GPUI run
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use tauri::{WebviewUrl, WebviewWindowBuilder};

fn js_string(s: &str) -> String {
    format!("{:?}", s) // Rust debug quoting is a valid JS string literal for these values
}

fn main() {
    let start = std::env::var("LEYRA_START_URL").unwrap_or_else(|_| "http://localhost:4173".into());
    let email = std::env::var("LEYRA_LOGIN_EMAIL").unwrap_or_default();
    let password = std::env::var("LEYRA_LOGIN_PASSWORD").unwrap_or_default();
    let focus = std::env::var("LEYRA_FOCUS_EDITOR").map(|v| v == "1").unwrap_or(false);
    let num = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    let (type_after, type_for) = (num("LEYRA_AUTOTYPE_AFTER"), num("LEYRA_AUTOTYPE_FOR"));

    let script = format!(
        r#"(() => {{
  const target = {target};
  const email = {email};
  const password = {password};
  const focusEditor = {focus};
  const typeAfter = {type_after};
  const typeFor = {type_for};
  const editorBlock = () => {{ const b = document.querySelectorAll('[contenteditable]'); return b[1] || b[0]; }};
  const caretToEnd = (el) => {{
    el.focus();
    const range = document.createRange();
    range.selectNodeContents(el);
    range.collapse(false);
    const sel = window.getSelection();
    sel.removeAllRanges();
    sel.addRange(range);
  }};
  if (email && !sessionStorage.getItem('spikeLogin')) {{
    sessionStorage.setItem('spikeLogin', '1');
    fetch('http://localhost:3000/api/v1/auth/login', {{
      method: 'POST', credentials: 'include',
      headers: {{ 'content-type': 'application/json', 'x-leyra-client': 'web' }},
      body: JSON.stringify({{ email, password }})
    }}).finally(() => location.replace(target));
    return;
  }}
  if (focusEditor) {{
    window.addEventListener('load', () => setTimeout(() => {{
      const el = editorBlock();
      if (el) caretToEnd(el);
    }}, 4000));
    if (typeFor > 0) {{
      setTimeout(() => {{
        const el = editorBlock();
        if (!el) return;
        caretToEnd(el);
        const chars = 'leyra typing test ';
        let i = 0;
        const t0 = Date.now();
        const timer = setInterval(() => {{
          if (Date.now() - t0 > typeFor * 1000) {{ clearInterval(timer); return; }}
          const target = editorBlock();
          if (document.activeElement !== target) caretToEnd(target);
          document.execCommand('insertText', false, chars[i++ % chars.length]);
        }}, 120);
      }}, typeAfter * 1000);
    }}
  }}
}})();"#,
        target = js_string(&start),
        email = js_string(&email),
        password = js_string(&password),
        focus = focus,
        type_after = type_after,
        type_for = type_for,
    );

    tauri::Builder::default()
        .setup(move |app| {
            WebviewWindowBuilder::new(app, "main", WebviewUrl::External(start.parse()?))
                .title("Leyra — Tauri + SvelteKit baseline")
                .inner_size(1100.0, 800.0)
                .center()
                .initialization_script(&script)
                .build()?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
