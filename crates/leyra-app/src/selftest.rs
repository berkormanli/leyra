//! `--selftest <out.json>`: drives the real screens in-process (same view methods the buttons and
//! Enter keys call, input values set on the kit inputs) against the embedded server in a fresh data
//! folder. No OS input is sent and the window is opened without focus. Writes a JSON report and
//! prints PASS/FAIL per check; quits unless `--stay` (for memory measurement).
//!
//! At a few points it writes `<out>.shot` with a name and pauses, so an outside script can capture
//! the window (PrintWindow, no focus change): see crates/leyra-app/shot.ps1.

use std::time::{Duration, Instant};

use gpui_kit::*;
use serde_json::{Value, json};

use crate::api;
use crate::app::{LeyraApp, Screen, Status, WsView};
use crate::editor::{At, Editor};
use crate::screens::presence::SyncStatus;
use crate::sync::collab::{Collab, Presence};
use leyra_shared::blocks::{BlockNode, BlockType, create_block, props};
use crate::screens::login::Mode as LoginMode;
use crate::screens::settings::Tab;
use crate::screens::workspace::Content;
use crate::ui;

const EMAIL: &str = "selftest@leyra.local";
const PASSWORD: &str = "correct horse battery";

pub fn start(out: String, stay: bool, window: &mut Window, cx: &mut Context<LeyraApp>) {
    cx.spawn_in(window, async move |this, cx| {
        let exec = cx.background_executor().clone();
        let started = Instant::now();
        let mut checks: Vec<Value> = vec![];

        macro_rules! act {
            ($f:expr) => {{
                let _ = this.update_in(cx, $f);
                exec.timer(Duration::from_millis(60)).await;
            }};
        }
        // Polls `$cond` (on the root) until it holds or `$secs` pass; records a check.
        macro_rules! expect {
            ($name:expr, $secs:expr, $cond:expr) => {{
                let deadline = Instant::now() + Duration::from_secs($secs);
                let last: (bool, String) = loop {
                    let now = this.update_in(cx, $cond).unwrap_or((false, "app gone".into()));
                    if now.0 || Instant::now() > deadline {
                        break now;
                    }
                    exec.timer(Duration::from_millis(50)).await;
                };
                println!("{} {} ({})", if last.0 { "PASS" } else { "FAIL" }, $name, last.1);
                checks.push(json!({ "check": $name, "ok": last.0, "detail": last.1 }));
                last.0
            }};
        }
        macro_rules! shot {
            ($name:expr) => {{
                let _ = std::fs::write(format!("{out}.shot"), $name);
                exec.timer(Duration::from_millis(3000)).await;
            }};
        }

        // 1. Local mode with an empty data folder: the embedded server starts, no session → sign-in.
        expect!("embedded server starts and the sign-in screen shows", 30, |app: &mut LeyraApp, _, _| {
            (matches!(app.screen, Screen::Login(_)), format!("server {}", app.server_label()))
        });
        shot!("login");

        // 2. Register (Sign up tab), like typing into the form and pressing the button.
        act!(|app: &mut LeyraApp, window, cx| {
            if let Screen::Login(v) = &app.screen {
                v.update(cx, |v, cx| {
                    v.set_mode(LoginMode::Register, cx);
                    ui::set_value(&v.name, "Self Test", window, cx);
                    ui::set_value(&v.email, EMAIL, window, cx);
                    ui::set_value(&v.password, PASSWORD, window, cx);
                    v.submit(window, cx);
                });
            }
        });
        expect!("register signs in and shows the workspace chooser", 20, |app: &mut LeyraApp, _, cx| {
            let home = matches!(&app.screen, Screen::Home(h) if !h.read(cx).loading);
            (home && app.session.status == Status::Authenticated && app.session.user.as_ref().is_some_and(|u| u.email == EMAIL), format!("status {:?}", app.session.status))
        });
        expect!("refresh token is kept on disk for the next start", 5, |app: &mut LeyraApp, _, _| {
            let file = app.mode.as_ref().map(|m| app.paths.session_file(m)).and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
            let v: Value = serde_json::from_str(&file).unwrap_or_default();
            (v["refresh"].as_str().is_some_and(|r| !r.is_empty()) && v["user"]["email"] == EMAIL, "sessions/local.json".into())
        });
        shot!("home");

        // 3. Sign out, then sign in with the password.
        act!(|app: &mut LeyraApp, window, cx| app.sign_out(window, cx));
        expect!("sign out returns to sign-in and forgets the session", 10, |app: &mut LeyraApp, _, cx| {
            (matches!(app.screen, Screen::Login(_)) && ui::client(cx).refresh_token().is_none(), format!("status {:?}", app.session.status))
        });
        act!(|app: &mut LeyraApp, window, cx| {
            if let Screen::Login(v) = &app.screen {
                v.update(cx, |v, cx| {
                    ui::set_value(&v.email, EMAIL, window, cx);
                    ui::set_value(&v.password, "wrong password!", window, cx);
                    v.submit(window, cx);
                });
            }
        });
        expect!("a wrong password shows the server's error", 10, |app: &mut LeyraApp, _, cx| {
            let err = match &app.screen { Screen::Login(v) => v.read(cx).error.clone(), _ => String::new() };
            (!err.is_empty(), err)
        });
        act!(|app: &mut LeyraApp, window, cx| {
            if let Screen::Login(v) = &app.screen {
                v.update(cx, |v, cx| {
                    ui::set_value(&v.password, PASSWORD, window, cx);
                    v.submit(window, cx);
                });
            }
        });
        expect!("login with the password", 20, |app: &mut LeyraApp, _, cx| {
            (matches!(&app.screen, Screen::Home(h) if !h.read(cx).loading) && app.session.status == Status::Authenticated, format!("status {:?}", app.session.status))
        });

        // 4. Token refresh rotation: a new access token and a new refresh token.
        let api = this.update(cx, |_, cx| ui::client(cx)).ok();
        if let Some(api) = api {
            let before = (api.access_token(), api.refresh_token());
            let refreshed = exec.spawn(async move { matches!(api.refresh(), api::Refresh::Ok(_)) && (api.access_token(), api.refresh_token()) != before }).await;
            println!("{} refresh rotates the tokens", if refreshed { "PASS" } else { "FAIL" });
            checks.push(json!({ "check": "refresh rotates the tokens", "ok": refreshed, "detail": "" }));
        }

        // 5. Create a workspace: lands on its "Getting started" page with the sidebar tree.
        act!(|app: &mut LeyraApp, window, cx| {
            if let Screen::Home(v) = &app.screen {
                v.update(cx, |v, cx| {
                    ui::set_value(&v.name, "Selftest workspace", window, cx);
                    v.create(window, cx);
                });
            }
        });
        expect!("create workspace opens it with the Getting started page in the sidebar", 20, |app: &mut LeyraApp, _, cx| {
            let Screen::Workspace(ws) = &app.screen else { return (false, "no workspace".into()) };
            let ws = ws.read(cx);
            let titles: Vec<String> = ws.pages().iter().map(|p| p.title.clone()).collect();
            (titles.iter().any(|t| t == "Getting started") && matches!(ws.view, WsView::Page(_)), format!("pages {titles:?}"))
        });
        expect!("the page view shows the page title", 10, |app: &mut LeyraApp, _, cx| {
            let Screen::Workspace(ws) = &app.screen else { return (false, "no workspace".into()) };
            match &ws.read(cx).content {
                Content::Page(p) => {
                    let t = p.read(cx).title_text(cx);
                    (t == "Getting started", t)
                }
                _ => (false, "not a page".into()),
            }
        });
        shot!("page");

        // 6. Page tree: create, rename, move under another page, archive, restore from trash.
        act!(|app: &mut LeyraApp, _, cx| {
            if let Screen::Workspace(ws) = &app.screen {
                ws.update(cx, |ws, cx| ws.create_page(None, None, cx));
            }
        });
        expect!("new page appears in the tree and opens", 10, |app: &mut LeyraApp, _, cx| {
            let Screen::Workspace(ws) = &app.screen else { return (false, String::new()) };
            let ws = ws.read(cx);
            let n = ws.pages().len();
            let open = matches!(&ws.view, WsView::Page(id) if ws.pages().iter().any(|p| &p.id == id && p.title == "Untitled"));
            (n == 2 && open, format!("{n} pages"))
        });
        act!(|app: &mut LeyraApp, window, cx| {
            if let Screen::Workspace(ws) = &app.screen {
                if let Content::Page(p) = &ws.read(cx).content {
                    // Like typing: `replace_all` emits Change (set_value is silent by design).
                    let title = p.read(cx).title.clone();
                    title.update(cx, |s, cx| s.replace_all("Selftest notes", window, cx));
                }
            }
        });
        expect!("typing a title renames the page in the tree (debounced)", 10, |app: &mut LeyraApp, _, cx| {
            let Screen::Workspace(ws) = &app.screen else { return (false, String::new()) };
            let titles: Vec<String> = ws.read(cx).pages().iter().map(|p| p.title.clone()).collect();
            (titles.iter().any(|t| t == "Selftest notes"), format!("{titles:?}"))
        });
        act!(|app: &mut LeyraApp, _, cx| {
            if let Screen::Workspace(ws) = &app.screen {
                ws.update(cx, |ws, cx| {
                    let child = ws.pages().iter().find(|p| p.title == "Selftest notes").cloned();
                    let parent = ws.pages().iter().find(|p| p.title == "Getting started").map(|p| p.id.clone());
                    if let (Some(child), Some(parent)) = (child, parent) {
                        let dragged = crate::screens::workspace::DraggedPage { id: child.id, title: child.title, icon: child.icon };
                        ws.move_page(&dragged, Some(parent), cx);
                    }
                });
            }
        });
        expect!("dropping a page on another makes it a subpage (expanded)", 10, |app: &mut LeyraApp, _, cx| {
            let Screen::Workspace(ws) = &app.screen else { return (false, String::new()) };
            let ws = ws.read(cx);
            let parent = ws.pages().iter().find(|p| p.title == "Getting started").map(|p| p.id.clone());
            let child = ws.pages().iter().find(|p| p.title == "Selftest notes");
            let ok = child.is_some_and(|c| c.parent_id == parent) && parent.as_ref().is_some_and(|p| ws.expanded.get(p).copied().unwrap_or(false));
            (ok, format!("parent {:?}", child.and_then(|c| c.parent_id.clone())))
        });
        shot!("tree");
        act!(|app: &mut LeyraApp, _, cx| {
            if let Screen::Workspace(ws) = &app.screen {
                ws.update(cx, |ws, cx| {
                    if let Some(id) = ws.pages().iter().find(|p| p.title == "Selftest notes").map(|p| p.id.clone()) {
                        ws.archive_page(id, cx);
                    }
                });
            }
        });
        expect!("archive removes the page from the tree and leaves it", 10, |app: &mut LeyraApp, _, cx| {
            let Screen::Workspace(ws) = &app.screen else { return (false, String::new()) };
            let ws = ws.read(cx);
            (ws.pages().len() == 1 && ws.view == WsView::Home, format!("{} pages, view {:?}", ws.pages().len(), ws.view))
        });
        act!(|app: &mut LeyraApp, window, cx| app.navigate(crate::app::Route::Workspace { id: workspace_id(app, cx), view: WsView::Trash }, window, cx));
        expect!("trash lists the archived page", 10, |app: &mut LeyraApp, _, cx| {
            let Screen::Workspace(ws) = &app.screen else { return (false, String::new()) };
            match &ws.read(cx).content {
                Content::Trash(t) => {
                    let t = t.read(cx);
                    (!t.loading && t.items.iter().any(|p| p.title == "Selftest notes"), format!("{} items", t.items.len()))
                }
                _ => (false, "not trash".into()),
            }
        });
        shot!("trash");

        // 7. Settings: members (you, owner), invite, roles, account, audit log, plugins.
        act!(|app: &mut LeyraApp, window, cx| app.navigate(crate::app::Route::Workspace { id: workspace_id(app, cx), view: WsView::Settings(None) }, window, cx));
        expect!("settings opens on members: you, as owner", 10, |app: &mut LeyraApp, _, cx| settings(app, cx, |s| {
            let me = s.members.iter().find(|m| m.email == EMAIL);
            (s.members_loaded && s.members.len() == 1 && me.is_some_and(|m| m.role == leyra_shared::roles::Role::Owner), format!("{} members", s.members.len()))
        }));
        act!(|app: &mut LeyraApp, window, cx| with_settings(app, cx, |s, cx| {
            ui::set_value(&s.invite_email, "invitee@leyra.local", window, cx);
            s.invite(window, cx);
        }));
        expect!("inviting adds a member with the chosen role", 10, |app: &mut LeyraApp, _, cx| settings(app, cx, |s| {
            let invited = s.members.iter().find(|m| m.email == "invitee@leyra.local");
            (invited.is_some_and(|m| m.role == leyra_shared::roles::Role::Editor), format!("{} members", s.members.len()))
        }));
        shot!("members");
        act!(|app: &mut LeyraApp, window, cx| with_settings(app, cx, |s, cx| {
            s.set_tab(Tab::Account, cx);
            ui::set_value(&s.profile_name, "Self Tested", window, cx);
            s.save_profile(window, cx);
        }));
        expect!("saving the profile updates the signed-in user", 10, |app: &mut LeyraApp, _, _| {
            let name = app.session.user.as_ref().and_then(|u| u.name.clone()).unwrap_or_default();
            (name == "Self Tested", name)
        });
        act!(|app: &mut LeyraApp, _, cx| with_settings(app, cx, |s, cx| s.set_tab(Tab::Audit, cx)));
        expect!("audit log lists the workspace's events", 10, |app: &mut LeyraApp, _, cx| settings(app, cx, |s| {
            (s.audit.iter().any(|e| e.action.starts_with("member.") || e.action.starts_with("workspace.")), format!("{} events", s.audit.len()))
        }));

        // 8. Search modal (Ctrl+K opens it the same way) and the template picker.
        act!(|app: &mut LeyraApp, window, cx| {
            if let Screen::Workspace(ws) = &app.screen {
                ws.update(cx, |ws, cx| ws.open_search(window, cx));
            }
        });
        expect!("search lists Getting started", 5, |app: &mut LeyraApp, _, cx| {
            let Screen::Workspace(ws) = &app.screen else { return (false, String::new()) };
            match &ws.read(cx).search {
                Some(s) => {
                    let titles: Vec<String> = s.read(cx).merged(cx).into_iter().map(|h| h.title).collect();
                    (titles.iter().any(|t| t == "Getting started"), format!("{titles:?}"))
                }
                None => (false, "closed".into()),
            }
        });
        shot!("search");
        act!(|app: &mut LeyraApp, window, cx| {
            if let Screen::Workspace(ws) = &app.screen {
                ws.update(cx, |ws, cx| {
                    ws.close_search(cx);
                    ws.open_templates(None, window, cx);
                });
            }
        });
        expect!("template picker lists the built-in templates", 10, |app: &mut LeyraApp, _, cx| {
            let Screen::Workspace(ws) = &app.screen else { return (false, String::new()) };
            match &ws.read(cx).templates {
                Some(t) => {
                    let t = t.read(cx);
                    (!t.loading && t.templates.iter().any(|t| t.builtin), format!("{} templates", t.templates.len()))
                }
                None => (false, "closed".into()),
            }
        });
        act!(|app: &mut LeyraApp, _, cx| {
            if let Screen::Workspace(ws) = &app.screen {
                ws.update(cx, |ws, cx| ws.close_templates(cx));
            }
        });

        // 9. Back to the page and idle there (memory is measured on this view with --stay).
        act!(|app: &mut LeyraApp, window, cx| {
            let id = workspace_id(app, cx);
            let page = match &app.screen {
                Screen::Workspace(ws) => ws.read(cx).pages().first().map(|p| p.id.clone()),
                _ => None,
            };
            if let Some(page) = page {
                app.navigate(crate::app::Route::Workspace { id, view: WsView::Page(page) }, window, cx);
            }
        });
        exec.timer(Duration::from_millis(500)).await;

        // 10. The block editor on that page: sync, typing, slash commands, markdown shortcuts,
        // todos, inline marks, undo/redo, paste. Keys go through the window's real dispatch
        // (`dispatch_keystroke`, in-process; nothing is sent to the OS).
        macro_rules! key {
            ($k:expr) => {{
                // Outside any entity update: dispatching may draw the window.
                let _ = cx.update(|window, cx| window.dispatch_keystroke(Keystroke::parse($k).expect("keystroke"), cx));
                exec.timer(Duration::from_millis(60)).await;
            }};
        }
        macro_rules! typing {
            ($t:expr) => {{
                act!(|app: &mut LeyraApp, window, cx| {
                    if let Some(e) = editor_of(app, cx) {
                        let input = e.read(cx).input.clone();
                        input.update(cx, |s, cx| s.insert($t, window, cx));
                    }
                });
            }};
        }
        macro_rules! with_editor {
            ($f:expr) => {{
                act!(|app: &mut LeyraApp, window, cx| {
                    if let Some(e) = editor_of(app, cx) {
                        e.update(cx, |e, cx| ($f)(e, window, cx));
                    }
                });
            }};
        }
        expect!("the editor syncs the page over /sync (Live)", 20, |app: &mut LeyraApp, _, cx| {
            let Some(p) = page_of(app, cx) else { return (false, "no page".into()) };
            let p = p.read(cx);
            let n = p.editor.as_ref().map(|e| e.read(cx).blocks.len()).unwrap_or(0);
            let synced = p.editor.as_ref().is_some_and(|e| e.read(cx).synced());
            (synced && p.status == SyncStatus::Online && n > 0, format!("status {:?}, {n} blocks", p.status))
        });
        let before = this.update(cx, |app, cx| editor_of(app, cx).map(|e| e.read(cx).blocks.len()).unwrap_or(0)).unwrap_or(0);
        with_editor!(|e: &mut Editor, window: &mut Window, cx: &mut Context<Editor>| e.on_tail_click(window, cx));
        typing!("/");
        typing!("head");
        expect!("typing / opens the slash menu, filtered by the query", 5, |app: &mut LeyraApp, _, cx| editor_check(app, cx, |e| {
            let items: Vec<&str> = e.slash_items().iter().map(|c| c.id).collect();
            (e.slash_open() && items.first() == Some(&"h1") && e.blocks.len() == before + 1, format!("{items:?}"))
        }));
        shot!("slash");
        key!("enter");
        typing!("Plan");
        expect!("Enter picks Heading 1 and typing fills it", 5, |app: &mut LeyraApp, _, cx| editor_check(app, cx, |e| {
            let last = e.blocks.last();
            (last.is_some_and(|b| b.block_type == BlockType::Heading && b.text() == "Plan" && b.props["level"] == 1) && !e.slash_open(), describe(&e.blocks))
        }));
        key!("enter");
        typing!("[] ");
        typing!("buy milk");
        expect!("Enter splits into a paragraph; `[] ` turns it into a todo", 5, |app: &mut LeyraApp, _, cx| editor_check(app, cx, |e| {
            let last = e.blocks.last();
            (last.is_some_and(|b| b.block_type == BlockType::Todo && b.text() == "buy milk"), describe(&e.blocks))
        }));
        with_editor!(|e: &mut Editor, window: &mut Window, cx: &mut Context<Editor>| {
            if let Some(id) = e.blocks.last().map(|b| b.id.clone()) {
                e.toggle_todo(&id, window, cx);
            }
        });
        expect!("clicking the checkbox checks the todo", 5, |app: &mut LeyraApp, _, cx| editor_check(app, cx, |e| {
            let done = e.blocks.last().map(|b| b.props.get("done").cloned().unwrap_or_default());
            (done == Some(json!(true)), format!("{done:?}"))
        }));
        key!("enter");
        key!("backspace");
        typing!("/bul");
        key!("enter");
        typing!("first item");
        expect!("Enter on a todo continues the list; Backspace makes it a paragraph; /bul makes a bulleted list", 5, |app: &mut LeyraApp, _, cx| editor_check(app, cx, |e| {
            let last = e.blocks.last();
            (last.is_some_and(|b| b.block_type == BlockType::BulletedList && b.text() == "first item"), describe(&e.blocks))
        }));
        // A pause ends the typing undo group (600 ms capture), like a person stopping to format.
        exec.timer(Duration::from_millis(800)).await;
        with_editor!(|e: &mut Editor, window: &mut Window, cx: &mut Context<Editor>| {
            if let Some(id) = e.blocks.last().map(|b| b.id.clone()) {
                e.focus_block(&id, At::Range(0, 5), window, cx);
            }
        });
        key!("ctrl-b");
        expect!("Ctrl+B bolds the selection", 5, |app: &mut LeyraApp, _, cx| editor_check(app, cx, |e| {
            let t = e.blocks.last().map(|b| b.text().to_string()).unwrap_or_default();
            (t == "**first** item", t)
        }));
        shot!("toolbar");
        key!("ctrl-z");
        expect!("Ctrl+Z undoes the bold", 5, |app: &mut LeyraApp, _, cx| editor_check(app, cx, |e| {
            let t = e.blocks.last().map(|b| b.text().to_string()).unwrap_or_default();
            (t == "first item", t)
        }));
        key!("ctrl-y");
        expect!("Ctrl+Y redoes it", 5, |app: &mut LeyraApp, _, cx| editor_check(app, cx, |e| {
            let t = e.blocks.last().map(|b| b.text().to_string()).unwrap_or_default();
            (t == "**first** item", t)
        }));
        with_editor!(|e: &mut Editor, window: &mut Window, cx: &mut Context<Editor>| {
            let id = e.blocks.last().map(|b| b.id.clone());
            e.add_below(id, window, cx);
            e.paste_text("## Pasted\n\n- one\n- two\n\n---", window, cx);
        });
        expect!("pasting Markdown inserts blocks (heading, list, divider)", 5, |app: &mut LeyraApp, _, cx| editor_check(app, cx, |e| {
            let tail: Vec<(BlockType, String)> = e.blocks.iter().rev().take(4).rev().map(|b| (b.block_type, b.text().to_string())).collect();
            let want = vec![(BlockType::Heading, "Pasted".to_string()), (BlockType::BulletedList, "one".into()), (BlockType::BulletedList, "two".into()), (BlockType::Divider, String::new())];
            (tail == want, describe(&e.blocks))
        }));
        with_editor!(|e: &mut Editor, window: &mut Window, cx: &mut Context<Editor>| {
            let mut next = e.blocks.clone();
            next.push(create_block(BlockType::Embed, props(&[("url", json!("https://www.youtube.com/watch?v=dQw4w9WgXcQ"))])));
            next.push(create_block(BlockType::Paragraph, Default::default()));
            e.apply(next, window, cx);
            window.blur(cx);
        });
        shot!("editor");

        // 11. Collaboration: a second sync client (its own WebSocket and yrs document) edits the
        // same page; both sides converge, and its presence shows in the page's avatars.
        let joined = this.update(cx, |app, cx| {
            let e = editor_of(app, cx)?;
            let doc_id = leyra_shared::protocol::page_doc_id(&e.read(cx).page_id);
            let transport = crate::sync::connect(&doc_id, cx);
            Some(Collab::new(Some(transport), None))
        });
        if let Ok(Some(mut peer)) = joined {
            let mut rx = peer.transport_mut().and_then(|t| t.take_events());
            macro_rules! pump {
                () => {
                    if let Some(rx) = rx.as_mut() {
                        while let Ok(ev) = rx.try_recv() {
                            peer.handle(ev, None);
                        }
                    }
                };
            }
            macro_rules! wait_for {
                ($name:expr, $secs:expr, $cond:expr) => {{
                    let deadline = Instant::now() + Duration::from_secs($secs);
                    let last: (bool, String) = loop {
                        pump!();
                        let now = this.update(cx, |app: &mut LeyraApp, cx| $cond(app, cx, &peer)).unwrap_or((false, "app gone".into()));
                        if now.0 || Instant::now() > deadline {
                            break now;
                        }
                        exec.timer(Duration::from_millis(50)).await;
                    };
                    println!("{} {} ({})", if last.0 { "PASS" } else { "FAIL" }, $name, last.1);
                    checks.push(json!({ "check": $name, "ok": last.0, "detail": last.1 }));
                }};
            }
            wait_for!("a second client joins the room and gets the same document", 15, |app: &mut LeyraApp, cx: &mut Context<LeyraApp>, peer: &Collab| {
                let mine = editor_of(app, cx).map(|e| describe(&e.read(cx).blocks)).unwrap_or_default();
                (peer.synced && describe(&peer.blocks()) == mine, format!("peer {:?}, {} blocks", peer.status, peer.blocks().len()))
            });
            let heading = peer.blocks().iter().find(|b| b.block_type == BlockType::Heading && b.text() == "Plan").map(|b| b.id.clone()).unwrap_or_default();
            peer.send_presence(&Presence { block_id: Some(heading.clone()), offset: Some(0.), tool: None });
            let mut blocks = peer.blocks();
            blocks.push(create_block(BlockType::Paragraph, props(&[("text", json!("Written by the second client"))])));
            peer.apply(&blocks);
            wait_for!("the other client's new block and presence appear in the editor", 10, |app: &mut LeyraApp, cx: &mut Context<LeyraApp>, _: &Collab| {
                let Some(p) = page_of(app, cx) else { return (false, "no page".into()) };
                let p = p.read(cx);
                let seen = p.editor.as_ref().is_some_and(|e| e.read(cx).blocks.iter().any(|b| b.text() == "Written by the second client"));
                (seen && !p.peers.is_empty(), format!("{} peers", p.peers.len()))
            });
            // Concurrent edits to the same block: both land.
            peer.set_text(&heading, "Shared Plan");
            let h = heading.clone();
            with_editor!(move |e: &mut Editor, window: &mut Window, cx: &mut Context<Editor>| e.focus_block(&h, At::End, window, cx));
            typing!(" for today");
            wait_for!("concurrent edits to one block merge on both clients", 10, |app: &mut LeyraApp, cx: &mut Context<LeyraApp>, peer: &Collab| {
                let mine = editor_of(app, cx).map(|e| describe(&e.read(cx).blocks)).unwrap_or_default();
                let theirs = describe(&peer.blocks());
                (mine == theirs && mine.contains("Shared Plan for today"), theirs)
            });
            act!(|_: &mut LeyraApp, window, cx| window.blur(cx));
            // Fresh presence (the throttled one may have been merged away), then the shot.
            peer.send_presence(&Presence { block_id: Some(heading.clone()), offset: Some(0.), tool: None });
            exec.timer(Duration::from_millis(600)).await;
            pump!();
            shot!("collab");
            peer.send_presence(&Presence::default());
            drop(rx);
            drop(peer);
        } else {
            checks.push(json!({ "check": "a second client joins the room", "ok": false, "detail": "no editor" }));
        }

        let passed = checks.iter().filter(|c| c["ok"] == true).count();
        let report = json!({ "passed": passed, "failed": checks.len() - passed, "seconds": started.elapsed().as_secs_f32(), "checks": checks });
        let _ = std::fs::write(&out, serde_json::to_string_pretty(&report).unwrap_or_default());
        let _ = std::fs::remove_file(format!("{out}.shot"));
        println!("{passed}/{} checks passed", checks.len());
        if !stay {
            let _ = this.update(cx, |_, cx| cx.quit());
        }
    })
    .detach();
}

fn workspace_id(app: &LeyraApp, cx: &App) -> String {
    match &app.screen {
        Screen::Workspace(ws) => ws.read(cx).workspace_id.clone(),
        _ => String::new(),
    }
}

fn page_of(app: &LeyraApp, cx: &App) -> Option<Entity<crate::screens::page::PageView>> {
    let Screen::Workspace(ws) = &app.screen else { return None };
    match &ws.read(cx).content {
        Content::Page(p) => Some(p.clone()),
        _ => None,
    }
}

fn editor_of(app: &LeyraApp, cx: &App) -> Option<Entity<Editor>> {
    page_of(app, cx)?.read(cx).editor.clone()
}

fn editor_check(app: &LeyraApp, cx: &App, f: impl FnOnce(&Editor) -> (bool, String)) -> (bool, String) {
    match editor_of(app, cx) {
        Some(e) => f(e.read(cx)),
        None => (false, "no editor".into()),
    }
}

/// `type:text` per block, for comparing documents in check details.
fn describe(blocks: &[BlockNode]) -> String {
    blocks.iter().map(|b| format!("{}:{}", b.block_type.as_str(), b.text())).collect::<Vec<_>>().join(" | ")
}

fn settings(app: &LeyraApp, cx: &App, f: impl FnOnce(&crate::screens::settings::SettingsView) -> (bool, String)) -> (bool, String) {
    let Screen::Workspace(ws) = &app.screen else { return (false, "no workspace".into()) };
    match &ws.read(cx).content {
        Content::Settings(s) => f(s.read(cx)),
        _ => (false, "not settings".into()),
    }
}

fn with_settings(app: &LeyraApp, cx: &mut App, f: impl FnOnce(&mut crate::screens::settings::SettingsView, &mut Context<crate::screens::settings::SettingsView>)) {
    let Screen::Workspace(ws) = &app.screen else { return };
    let content = match &ws.read(cx).content {
        Content::Settings(s) => Some(s.clone()),
        _ => None,
    };
    if let Some(s) = content {
        s.update(cx, f);
    }
}
