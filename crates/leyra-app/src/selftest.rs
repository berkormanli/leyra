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

use leyra_shared::database::TITLE_KEY;

use crate::api;
use crate::app::{LeyraApp, Screen, Status, WsView};
use crate::database::{DatabaseSurface, Place, SurfaceOptions};
use crate::editor::{At, Editor, player};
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
        // Waits (up to 10 s, no check recorded) for a dialog to be open: a fixed pause lost
        // the race on a loaded machine, and the next step then typed into nothing.
        macro_rules! wait_dialog {
            () => {{
                let deadline = Instant::now() + Duration::from_secs(10);
                while !this.update(cx, |app: &mut LeyraApp, _| app.dialog.is_some()).unwrap_or(true) && Instant::now() < deadline {
                    exec.timer(Duration::from_millis(50)).await;
                }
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

        // 6b. Live sidebar: another client (its own session, no UI) creates a page over the REST
        // API; the workspace room's `doc_changed` notice brings it into the tree with no local
        // action. Then it archives the page, which leaves the tree the same way.
        expect!("the sidebar is in the workspace sync room", 15, |app: &mut LeyraApp, _, cx| {
            let Screen::Workspace(ws) = &app.screen else { return (false, String::new()) };
            let status = ws.read(cx).room_status();
            (status == Some(crate::sync::ConnectionStatus::Online), format!("{status:?}"))
        });
        let other = this.update(cx, |app, cx| (ui::client(cx).base_url().to_string(), workspace_id(app, cx))).ok();
        let remote = match other {
            Some((base, ws)) => {
                exec.spawn(async move {
                    let c = api::Client::new(&base, None);
                    let tokens = api::login(&c, EMAIL, PASSWORD).ok()?;
                    c.apply_tokens(&tokens);
                    let page = api::create_page(&c, &api::NewPage { workspace_id: ws, title: Some("From another client".into()), ..Default::default() }).ok()?;
                    Some((c, page.id))
                })
                .await
            }
            None => None,
        };
        expect!("a page another client creates over the API appears in the sidebar by itself", 10, |app: &mut LeyraApp, _, cx| {
            let Screen::Workspace(ws) = &app.screen else { return (false, String::new()) };
            let titles: Vec<String> = ws.read(cx).pages().iter().map(|p| p.title.clone()).collect();
            (titles.iter().any(|t| t == "From another client"), format!("{titles:?}"))
        });
        if let Some((c, id)) = remote {
            let _ = exec.spawn(async move { api::archive_page(&c, &id) }).await;
        }
        expect!("the other client's archive takes it out of the sidebar by itself", 10, |app: &mut LeyraApp, _, cx| {
            let Screen::Workspace(ws) = &app.screen else { return (false, String::new()) };
            let titles: Vec<String> = ws.read(cx).pages().iter().map(|p| p.title.clone()).collect();
            (!titles.iter().any(|t| t == "From another client") && titles.len() == 1, format!("{titles:?}"))
        });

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

        // 9. Databases: create one, properties of several types, entries edited through the cell
        //    editors, filter/sort, board (move a card), gallery, an automation, live-update hook.
        act!(|app: &mut LeyraApp, _, cx| {
            if let Screen::Workspace(ws) = &app.screen {
                ws.update(cx, |ws, cx| ws.create_database(cx));
            }
        });
        wait_dialog!();
        act!(|app: &mut LeyraApp, window, cx| {
            if let Some(input) = app.dialog.as_ref().and_then(|d| d.input.clone()) {
                ui::set_value(&input, "Selftest tasks", window, cx);
                app.close_dialog(true, window, cx);
            }
        });
        expect!("create database opens it with a default Table view", 15, |app: &mut LeyraApp, _, cx| db_check(app, cx, |s| {
            let views: Vec<String> = s.views().iter().map(|v| format!("{}:{}", v.name, v.kind)).collect();
            let name = s.detail.as_ref().map(|d| d.database.name.clone()).unwrap_or_default();
            (!s.loading && name == "Selftest tasks" && views == ["Table:table"], format!("{name} {views:?}"))
        }));
        for (name, kind) in [("Status", "select"), ("Points", "number"), ("Due", "date"), ("Done", "checkbox"), ("Link", "url"), ("Owner", "user"), ("Related", "relation"), ("Tags", "multi_select")] {
            act!(move |app: &mut LeyraApp, window, cx| with_db(app, cx, |s, cx| {
                s.open_add_property(Place::Table, window, cx);
                ui::set_value(&s.new_prop_name, name, window, cx);
                s.new_prop_type = kind.into();
                s.create_property(cx);
            }));
            expect!(format!("add property {name} ({kind})"), 10, move |app: &mut LeyraApp, _, cx| db_check(app, cx, |s| {
                (s.properties().iter().any(|p| p.name == name && p.kind.as_str() == kind), format!("{} properties", s.properties().len()))
            }));
        }
        for _ in 0..3 {
            act!(|app: &mut LeyraApp, _, cx| with_db(app, cx, |s, cx| s.add_entry(Default::default(), cx)));
            exec.timer(Duration::from_millis(150)).await;
        }
        expect!("New adds entries and opens the last one in the drawer", 10, |app: &mut LeyraApp, _, cx| db_check(app, cx, |s| {
            (s.entries.len() == 3 && s.rows.len() == 3 && s.open_entry_id.as_deref() == s.entries.last().map(|e| e.id.as_str()), format!("{} entries, open {:?}", s.entries.len(), s.open_entry_id))
        }));
        shot!("db-drawer");
        act!(|app: &mut LeyraApp, _, cx| with_db(app, cx, |s, cx| s.close_entry(cx)));

        // Cell editors, like clicking a cell, typing and pressing Enter.
        let edits: Vec<(usize, &str, &str)> = vec![
            (0, TITLE_KEY, "Write the spec"),
            (1, TITLE_KEY, "Build it"),
            (2, TITLE_KEY, "Ship it"),
            (0, "Points", "8"),
            (1, "Points", "3"),
            (2, "Points", "5"),
            (1, "Points", "lots"),
            (0, "Link", "HTTPS://Example.com"),
        ];
        for (row, prop, text) in edits {
            act!(move |app: &mut LeyraApp, window, cx| with_db(app, cx, |s, cx| {
                let entry = s.entries[row].id.clone();
                let prop_id = if prop == TITLE_KEY { TITLE_KEY.to_string() } else { prop_id(s, prop) };
                s.start_edit(Place::Table, &entry, &prop_id, window, cx);
                ui::set_value(&s.cell_input, text, window, cx);
                s.commit_edit(cx);
            }));
            exec.timer(Duration::from_millis(120)).await;
        }
        // Date popover: open it, page to another month, then type a day and press Enter.
        act!(|app: &mut LeyraApp, window, cx| with_db(app, cx, |s, cx| {
            let entry = s.entries[0].id.clone();
            let due = prop_id(s, "Due");
            s.start_edit(Place::Table, &entry, &due, window, cx);
            let before = s.date_month;
            s.shift_date_month(1, cx);
            s.shift_date_month(-13, cx);
            assert_eq!(((s.date_month.0 * 12 + s.date_month.1 as i32) - (before.0 * 12 + before.1 as i32)), -12);
            ui::set_value(&s.option_query, "2027-03-09", window, cx);
            let editing = s.editing.clone().unwrap();
            let typed = ui::value(&s.option_query, cx);
            s.commit_date(&editing, &typed, cx);
        }));
        exec.timer(Duration::from_millis(120)).await;
        // Select / multi-select pickers: type a new option and press Enter (creates and picks it).
        for (row, prop, text) in [(0usize, "Status", "Todo"), (1, "Status", "Done"), (2, "Status", "Todo"), (0, "Tags", "docs"), (0, "Tags", "urgent")] {
            act!(move |app: &mut LeyraApp, window, cx| with_db(app, cx, |s, cx| {
                let entry = s.entries[row].id.clone();
                let prop_id = prop_id(s, prop);
                s.start_edit(Place::Table, &entry, &prop_id, window, cx);
                ui::set_value(&s.option_query, text, window, cx);
                s.create_option_from_query(window, cx);
            }));
            exec.timer(Duration::from_millis(400)).await;
        }
        act!(|app: &mut LeyraApp, window, cx| {
            let me = app.session.user.as_ref().map(|u| u.id.clone()).unwrap_or_default();
            with_db(app, cx, |s, cx| {
                s.cancel_edit(cx);
                let (e0, e1) = (s.entries[0].id.clone(), s.entries[1].id.clone());
                // checkbox click
                let done = prop_id(s, "Done");
                s.commit_value(&e0, &done, serde_json::Value::Bool(true), cx);
                // person picker
                let owner = prop_id(s, "Owner");
                s.start_edit(Place::Table, &e0, &owner, window, cx);
                let editing = s.editing.clone().unwrap();
                s.toggle_option(&editing, &me, cx);
                // relation picker (to this database)
                let related = prop_id(s, "Related");
                s.start_edit(Place::Table, &e0, &related, window, cx);
                let editing = s.editing.clone().unwrap();
                s.toggle_option(&editing, &e1, cx);
                s.cancel_edit(cx);
            });
        });
        expect!("cell editors save every type (validated like the server)", 10, |app: &mut LeyraApp, _, cx| db_check(app, cx, |s| {
            let v = |row: usize, name: &str| s.entries[row].values.get(&prop_id(s, name)).cloned().unwrap_or_default();
            let option_name = |row: usize, name: &str| {
                let id = v(row, name);
                s.property(&prop_id(s, name)).and_then(|p| p.config.options().iter().find(|o| Some(o.id.as_str()) == id.as_str()).map(|o| o.name.clone())).unwrap_or_default()
            };
            let titles: Vec<&str> = s.entries.iter().map(|e| e.title.as_str()).collect();
            let ok = titles == ["Write the spec", "Build it", "Ship it"]
                && v(0, "Points") == json!(8)
                && v(1, "Points") == json!(3)
                && v(0, "Due") == json!("2027-03-09")
                && v(0, "Link") == json!("https://example.com/")
                && v(0, "Done") == json!(true)
                && option_name(0, "Status") == "Todo"
                && option_name(1, "Status") == "Done"
                && v(0, "Tags").as_array().is_some_and(|a| a.len() == 2)
                && v(0, "Owner").as_str().is_some_and(|o| !o.is_empty())
                && v(0, "Related") == json!([s.entries[1].id]);
            (ok, format!("{titles:?} points {} {} due {} link {} status {} tags {} owner {} related {}", v(0, "Points"), v(1, "Points"), v(0, "Due"), v(0, "Link"), option_name(0, "Status"), v(0, "Tags"), v(0, "Owner"), v(0, "Related")))
        }));
        expect!("the values are on the server too", 10, |app: &mut LeyraApp, _, cx| {
            let (api, db) = match db_surface(app, cx) {
                Some(s) => (ui::client(cx), s.read(cx).db_id.clone()),
                None => return (false, "no database".into()),
            };
            let entries = api::entries(&api, &db, None, None).unwrap_or_default();
            let points: Vec<String> = entries.iter().map(|e| e.values.values().map(|v| v.to_string()).collect::<Vec<_>>().join("|")).collect();
            (entries.len() == 3 && entries[0].values.values().any(|v| v == &json!(8)) && entries[1].values.values().any(|v| v == &json!(3)), format!("{points:?}"))
        });
        shot!("db-table");
        act!(|app: &mut LeyraApp, window, cx| with_db(app, cx, |s, cx| {
            let (e1, status) = (s.entries[1].id.clone(), prop_id(s, "Status"));
            s.start_edit(Place::Table, &e1, &status, window, cx);
        }));
        shot!("db-picker");
        act!(|app: &mut LeyraApp, window, cx| with_db(app, cx, |s, cx| {
            let (e0, due) = (s.entries[0].id.clone(), prop_id(s, "Due"));
            s.start_edit(Place::Table, &e0, &due, window, cx);
        }));
        shot!("db-date");
        act!(|app: &mut LeyraApp, _, cx| with_db(app, cx, |s, cx| {
            s.cancel_edit(cx);
            s.menu = Some(crate::database::Menu::Header(Some(prop_id(s, "Status"))));
            cx.notify();
        }));
        shot!("db-menu");
        act!(|app: &mut LeyraApp, _, cx| with_db(app, cx, |s, cx| {
            s.menu = None;
            cx.notify();
        }));

        // Drawer: edit the title of an entry.
        act!(|app: &mut LeyraApp, _, cx| with_db(app, cx, |s, cx| {
            let id = s.entries[2].id.clone();
            s.open_entry(&id, cx);
        }));
        exec.timer(Duration::from_millis(200)).await;
        act!(|app: &mut LeyraApp, window, cx| with_db(app, cx, |s, cx| {
            s.entry_title.update(cx, |t, cx| t.replace_all("Ship it today", window, cx));
            s.commit_drawer_title(cx);
            s.close_entry(cx);
        }));
        expect!("the drawer renames the entry", 10, |app: &mut LeyraApp, _, cx| db_check(app, cx, |s| (s.entries[2].title == "Ship it today", s.entries[2].title.clone())));

        // Filter and sort (persisted to the view after the debounce).
        act!(|app: &mut LeyraApp, _, cx| with_db(app, cx, |s, cx| {
            s.show_settings = true;
            s.add_filter(cx);
            let status = prop_id(s, "Status");
            let todo = s.property(&status).and_then(|p| p.config.options().iter().find(|o| o.name == "Todo").map(|o| o.id.clone())).unwrap_or_default();
            s.update_filter(0, |r| r.property_id = status, cx);
            s.update_filter(0, |r| r.op = "equals".into(), cx);
            s.update_filter(0, |r| r.value = Some(serde_json::Value::String(todo)), cx);
            let points = prop_id(s, "Points");
            s.sort_by(&points, leyra_shared::database::SortDirection::Desc, cx);
        }));
        expect!("filter Status is Todo and sort Points descending", 5, |app: &mut LeyraApp, _, cx| db_check(app, cx, |s| {
            let titles: Vec<String> = s.row_entries().map(|e| e.title.clone()).collect();
            (titles == ["Write the spec", "Ship it today"], format!("{titles:?}"))
        }));
        shot!("db-filter");
        expect!("the view config is saved on the server", 10, |app: &mut LeyraApp, _, cx| {
            let Some(s) = db_surface(app, cx) else { return (false, String::new()) };
            let db = s.read(cx).db_id.clone();
            let views = api::views(&ui::client(cx), &db).map(|v| v.views).unwrap_or_default();
            let c = views.first().map(|v| v.config.clone()).unwrap_or_default();
            (c.filters.as_ref().is_some_and(|f| f.len() == 1 && f[0].op == "equals") && c.sorts.as_ref().is_some_and(|s| s.len() == 1), format!("{:?} {:?}", c.filters, c.sorts))
        });
        act!(|app: &mut LeyraApp, _, cx| with_db(app, cx, |s, cx| {
            s.remove_filter(0, cx);
            s.show_settings = false;
        }));
        expect!("removing the filter shows every entry", 5, |app: &mut LeyraApp, _, cx| db_check(app, cx, |s| (s.rows.len() == 3, format!("{} rows", s.rows.len()))));

        // Board: grouped by Status; drag a card to Done.
        act!(|app: &mut LeyraApp, _, cx| with_db(app, cx, |s, cx| s.add_view("board", cx)));
        expect!("a Board view groups by Status", 10, |app: &mut LeyraApp, _, cx| db_check(app, cx, |s| {
            let kind = s.active_view().map(|v| v.kind.clone()).unwrap_or_default();
            let group = s.group_prop().map(|g| g.name.clone()).unwrap_or_default();
            (kind == "board" && group == "Status" && s.views().len() == 2, format!("{kind} by {group}"))
        }));
        act!(|app: &mut LeyraApp, _, cx| with_db(app, cx, |s, cx| {
            let status = prop_id(s, "Status");
            let done = s.property(&status).and_then(|p| p.config.options().iter().find(|o| o.name == "Done").map(|o| o.id.clone())).unwrap_or_default();
            let id = s.entries[2].id.clone();
            s.move_card(&id, &done, cx);
        }));
        expect!("moving a card to Done sets its Status", 10, |app: &mut LeyraApp, _, cx| db_check(app, cx, |s| {
            let status = prop_id(s, "Status");
            let done = s.property(&status).and_then(|p| p.config.options().iter().find(|o| o.name == "Done").map(|o| o.id.clone())).unwrap_or_default();
            let v = s.entries[2].values.get(&status).and_then(|v| v.as_str()).unwrap_or_default().to_string();
            (v == done, v)
        }));
        act!(|app: &mut LeyraApp, _, cx| with_db(app, cx, |s, cx| {
            // drop "Ship it today" before "Build it" (same column): reorders
            let (a, b) = (s.entries[2].id.clone(), s.entries[1].id.clone());
            let key = s.entries[1].values.get(&prop_id(s, "Status")).and_then(|v| v.as_str()).unwrap_or_default().to_string();
            s.reorder_card(&a, &b, &key, cx);
        }));
        expect!("dropping a card on another puts it before that card", 10, |app: &mut LeyraApp, _, cx| db_check(app, cx, |s| {
            let titles: Vec<String> = s.entries.iter().map(|e| e.title.clone()).collect();
            (titles == ["Write the spec", "Ship it today", "Build it"], format!("{titles:?}"))
        }));
        shot!("db-board");

        // Gallery.
        act!(|app: &mut LeyraApp, _, cx| with_db(app, cx, |s, cx| s.add_view("gallery", cx)));
        expect!("a Gallery view shows every entry as a card", 10, |app: &mut LeyraApp, _, cx| db_check(app, cx, |s| {
            let kind = s.active_view().map(|v| v.kind.clone()).unwrap_or_default();
            (kind == "gallery" && s.rows.len() == 3 && s.views().len() == 3, format!("{kind}, {} cards", s.rows.len()))
        }));
        shot!("db-gallery");
        // The embeddable component (a page's database block): same database, inline, a given view.
        let embed = this
            .update_in(cx, |app, window, cx| {
                let s = db_surface(app, cx)?;
                let (db, ws, board) = {
                    let s = s.read(cx);
                    (s.db_id.clone(), s.workspace_id.clone(), s.views().get(1).map(|v| v.id.clone()))
                };
                let options = SurfaceOptions { inline: true, initial_view_id: board, initial_entry_id: None };
                Some(cx.new(|cx| DatabaseSurface::new(db, ws, options, window, cx)))
            })
            .ok()
            .flatten();
        expect!("the embeddable surface loads a given view inline", 10, |_: &mut LeyraApp, _, cx| match &embed {
            Some(e) => {
                let e = e.read(cx);
                let kind = e.active_view().map(|v| v.kind.clone()).unwrap_or_default();
                (!e.loading && e.inline && kind == "board" && e.rows.len() == 3, format!("{kind}, {} rows", e.rows.len()))
            }
            None => (false, "no surface".into()),
        });
        expect!("the selected view is remembered on the server", 10, |app: &mut LeyraApp, _, cx| {
            let Some(s) = db_surface(app, cx) else { return (false, String::new()) };
            let (db, active) = (s.read(cx).db_id.clone(), s.read(cx).active_view_id.clone());
            let preferred = api::database(&ui::client(cx), &db).ok().and_then(|d| d.preferred_view_id);
            (preferred.is_some() && preferred == active, format!("{preferred:?}"))
        });

        // Property management: rename (prompt), reorder, change type (confirm), delete (confirm).
        act!(|app: &mut LeyraApp, _, cx| with_db(app, cx, |s, cx| {
            let first = s.views()[0].id.clone();
            s.select_view(&first, cx);
            let id = prop_id(s, "Points");
            s.rename_property(&id, cx);
        }));
        wait_dialog!();
        act!(|app: &mut LeyraApp, window, cx| {
            if let Some(input) = app.dialog.as_ref().and_then(|d| d.input.clone()) {
                ui::set_value(&input, "Estimate", window, cx);
                app.close_dialog(true, window, cx);
            }
        });
        expect!("rename a property", 10, |app: &mut LeyraApp, _, cx| db_check(app, cx, |s| (s.properties().iter().any(|p| p.name == "Estimate"), String::new())));
        act!(|app: &mut LeyraApp, _, cx| with_db(app, cx, |s, cx| {
            let (tags, status) = (prop_id(s, "Tags"), prop_id(s, "Status"));
            s.move_property(&tags, Some(&status), cx);
        }));
        expect!("drag a column before another reorders the properties", 10, |app: &mut LeyraApp, _, cx| db_check(app, cx, |s| {
            let names: Vec<String> = s.properties().iter().map(|p| p.name.clone()).collect();
            (names.first().map(String::as_str) == Some("Tags"), format!("{names:?}"))
        }));
        act!(|app: &mut LeyraApp, _, cx| with_db(app, cx, |s, cx| {
            let id = prop_id(s, "Link");
            s.change_property_type(&id, "text", cx);
        }));
        wait_dialog!();
        act!(|app: &mut LeyraApp, window, cx| app.close_dialog(true, window, cx));
        expect!("change a property's type (values cleared)", 10, |app: &mut LeyraApp, _, cx| db_check(app, cx, |s| {
            let link = s.properties().iter().find(|p| p.name == "Link");
            let ok = link.is_some_and(|p| p.kind.as_str() == "text") && s.entries[0].values.get(&prop_id(s, "Link")).is_none_or(|v| v.is_null());
            (ok, format!("{:?}", link.map(|p| p.kind)))
        }));
        act!(|app: &mut LeyraApp, _, cx| with_db(app, cx, |s, cx| {
            let id = prop_id(s, "Link");
            s.delete_property(&id, cx);
        }));
        wait_dialog!();
        act!(|app: &mut LeyraApp, window, cx| app.close_dialog(true, window, cx));
        expect!("delete a property", 10, |app: &mut LeyraApp, _, cx| db_check(app, cx, |s| (!s.properties().iter().any(|p| p.name == "Link"), format!("{} properties", s.properties().len()))));

        // Automations: "when an entry is created, set Status to Todo".
        act!(|app: &mut LeyraApp, window, cx| with_db(app, cx, |s, cx| s.open_automations(window, cx)));
        exec.timer(Duration::from_millis(300)).await;
        // The form's required selects: no property (set a property) / no member (email) → not sent.
        act!(|app: &mut LeyraApp, window, cx| with_db(app, cx, |s, cx| {
            if let Some(panel) = s.automations.clone() {
                panel.update(cx, |a, cx| {
                    a.creating = true;
                    a.action_type = "set_property".into();
                    a.action_prop = String::new();
                    a.create(window, cx);
                });
            }
        }));
        exec.timer(Duration::from_millis(300)).await;
        expect!("a new automation needs the action's property before it is sent", 5, |app: &mut LeyraApp, _, cx| db_check_cx(app, cx, |s, cx| {
            let Some(a) = s.automations.as_ref().map(|a| a.read(cx)) else { return (false, "no panel".into()) };
            (a.invalid == Some("a-prop") && a.loaded && a.automations.is_empty(), format!("invalid {:?}, {} automations", a.invalid, a.automations.len()))
        }));
        act!(|app: &mut LeyraApp, window, cx| with_db(app, cx, |s, cx| {
            if let Some(panel) = s.automations.clone() {
                panel.update(cx, |a, cx| {
                    a.action_type = "send_email".into();
                    a.email_user = String::new();
                    a.create(window, cx);
                });
            }
        }));
        exec.timer(Duration::from_millis(300)).await;
        expect!("…and an email action needs its member", 5, |app: &mut LeyraApp, _, cx| db_check_cx(app, cx, |s, cx| {
            let Some(a) = s.automations.as_ref().map(|a| a.read(cx)) else { return (false, "no panel".into()) };
            (a.invalid == Some("a-user") && a.automations.is_empty(), format!("invalid {:?}, {} automations", a.invalid, a.automations.len()))
        }));
        act!(|app: &mut LeyraApp, window, cx| with_db(app, cx, |s, cx| {
            let status = prop_id(s, "Status");
            if let Some(panel) = s.automations.clone() {
                panel.update(cx, |a, cx| {
                    a.creating = true;
                    ui::set_value(&a.name, "Default status", window, cx);
                    a.event = "entry.created".into();
                    a.action_type = "set_property".into();
                    a.action_prop = status;
                    ui::set_value(&a.action_value, "Todo", window, cx);
                    a.create(window, cx);
                });
            }
        }));
        expect!("create an automation", 10, |app: &mut LeyraApp, _, cx| db_check_cx(app, cx, |s, cx| {
            let list: Vec<String> = s.automations.as_ref().map(|a| a.read(cx).automations.iter().map(|a| format!("{} {}", a.name, a.enabled)).collect()).unwrap_or_default();
            (list == ["Default status true"], format!("{list:?}"))
        }));
        shot!("db-automations");
        act!(|app: &mut LeyraApp, _, cx| with_db(app, cx, |s, cx| {
            s.close_automations(cx);
            s.add_entry(Default::default(), cx);
        }));
        exec.timer(Duration::from_millis(500)).await;
        // The automation's write arrives through the db room as a `doc_changed` notice: the surface
        // reloads by itself (no manual refresh here).
        expect!("the automation sets Status on a new entry (live through the db room)", 15, |app: &mut LeyraApp, _, cx| db_check(app, cx, |s| {
            let status = prop_id(s, "Status");
            let todo = s.property(&status).and_then(|p| p.config.options().iter().find(|o| o.name == "Todo").map(|o| o.id.clone()));
            let last = s.entries.last().and_then(|e| e.values.get(&status)).and_then(|v| v.as_str()).map(str::to_string);
            (s.entries.len() == 4 && last.is_some() && last == todo, format!("{} entries, last status {last:?}", s.entries.len()))
        }));
        // A second client joins the db room and switches to Board: the surface shows who did it,
        // and the client's presence shows on the Board tab.
        let db_peer = this.update(cx, |app, cx| {
            let s = db_surface(app, cx)?;
            let (db, board) = (s.read(cx).db_id.clone(), s.read(cx).views().get(1)?.id.clone());
            Some((crate::sync::connect(&leyra_shared::protocol::db_doc_id(&db), cx), board))
        });
        let db_peer = db_peer.ok().flatten();
        if let Some((peer, board)) = &db_peer {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !peer.send(&leyra_shared::protocol::ClientMessage::ViewSelect { view_id: board.clone(), actor_id: None }) && Instant::now() < deadline {
                exec.timer(Duration::from_millis(100)).await;
            }
            peer.send(&leyra_shared::protocol::ClientMessage::Awareness {
                payload: leyra_shared::protocol::AwarenessState {
                    client_id: String::new(),
                    user: leyra_shared::protocol::AwarenessUser { id: String::new(), name: String::new(), color: String::new() },
                    block_id: None,
                    offset: None,
                    tool: Some("database".into()),
                    view_id: Some(board.clone()),
                    updated_at: None,
                },
            });
        }
        expect!("another client's view_select in the db room shows who switched view", 10, |app: &mut LeyraApp, _, cx| db_check(app, cx, |s| {
            let seen = s.last_view_change.as_ref().is_some_and(|(actor, view, _)| actor.is_some() && view == "Board");
            (seen, format!("{:?}", s.last_view_change))
        }));
        expect!("its presence shows on the Board tab", 10, |app: &mut LeyraApp, _, cx| db_check(app, cx, |s| {
            let board = s.views().get(1).map(|v| v.id.clone()).unwrap_or_default();
            (s.view_peers().iter().any(|p| p.view_id == board), format!("{:?}", s.view_peers()))
        }));
        drop(db_peer);
        act!(|app: &mut LeyraApp, _, cx| with_db(app, cx, |s, cx| {
            let id = s.entries.last().map(|e| e.id.clone()).unwrap_or_default();
            s.delete_entry(&id, cx);
        }));
        expect!("delete an entry", 10, |app: &mut LeyraApp, _, cx| db_check(app, cx, |s| (s.entries.len() == 3, format!("{} entries", s.entries.len()))));

        // Search finds an entry; opening the hit opens its database with the entry in the drawer
        // (`/db/<dbId>?entry=<id>`).
        act!(|app: &mut LeyraApp, window, cx| app.navigate(crate::app::Route::Workspace { id: workspace_id(app, cx), view: WsView::Home }, window, cx));
        act!(|app: &mut LeyraApp, window, cx| {
            if let Screen::Workspace(ws) = &app.screen {
                ws.update(cx, |ws, cx| ws.open_search(window, cx));
                if let Some(search) = ws.read(cx).search.clone() {
                    let query = search.read(cx).query.clone();
                    query.update(cx, |s, cx| s.replace_all("Write the spec", window, cx));
                }
            }
        });
        expect!("search finds a database entry", 15, |app: &mut LeyraApp, _, cx| {
            let Screen::Workspace(ws) = &app.screen else { return (false, String::new()) };
            match &ws.read(cx).search {
                Some(s) => {
                    let hits: Vec<String> = s.read(cx).merged(cx).into_iter().map(|h| format!("{}:{}", h.kind, h.title)).collect();
                    (hits.iter().any(|h| h == "entry:Write the spec"), format!("{hits:?}"))
                }
                None => (false, "closed".into()),
            }
        });
        let mut entry_hit: Option<String> = None;
        act!(|app: &mut LeyraApp, _, cx| {
            if let Screen::Workspace(ws) = &app.screen {
                if let Some(search) = ws.read(cx).search.clone() {
                    let hit = search.read(cx).merged(cx).into_iter().find(|h| h.kind == "entry" && h.title == "Write the spec");
                    if let Some(hit) = hit {
                        entry_hit = Some(hit.id.clone());
                        search.update(cx, |s, cx| s.open(&hit, cx));
                    }
                }
            }
        });
        expect!("opening the entry hit opens its database with the entry's drawer", 15, |app: &mut LeyraApp, _, cx| db_check(app, cx, |s| {
            let title = s.open_entry_id.as_ref().and_then(|id| s.entries.iter().find(|e| &e.id == id)).map(|e| e.title.clone());
            (!s.loading && entry_hit.is_some() && s.open_entry_id == entry_hit && title.as_deref() == Some("Write the spec"), format!("open {title:?}"))
        }));
        act!(|app: &mut LeyraApp, _, cx| with_db(app, cx, |s, cx| s.close_entry(cx)));

        // Session expiry: the session ends (refresh token gone); the next API call gets 401 and
        // goes to sign-in; signing in again returns to this database and view (`?next=`).
        let before = this.update(cx, |app, cx| app.current_route(cx)).ok().flatten();
        act!(|app: &mut LeyraApp, _, cx| {
            ui::client(cx).clear_tokens();
            if let Screen::Workspace(ws) = &app.screen {
                ws.update(cx, |ws, cx| ws.reload(cx));
            }
        });
        expect!("a 401 after the session ended goes to sign-in, remembering the route", 10, |app: &mut LeyraApp, _, _| {
            (matches!(app.screen, Screen::Login(_)) && app.next_route.is_some(), format!("next {:?}", app.next_route.as_ref().map(|(_, r)| r)))
        });
        act!(|app: &mut LeyraApp, window, cx| {
            if let Screen::Login(v) = &app.screen {
                v.update(cx, |v, cx| {
                    ui::set_value(&v.email, EMAIL, window, cx);
                    ui::set_value(&v.password, PASSWORD, window, cx);
                    v.submit(window, cx);
                });
            }
        });
        let want = &before;
        expect!("signing in again returns to the same database view", 20, |app: &mut LeyraApp, _, cx| {
            let now = app.current_route(cx);
            let is_db = matches!(&now, Some(crate::app::Route::Workspace { view: WsView::Database { view: Some(_), .. }, .. }));
            (is_db && now == *want && db_check(app, cx, |s| (!s.loading, String::new())).0, format!("{now:?}"))
        });

        // Optional: a big database for the memory measurement (LEYRA_SELFTEST_DB_ROWS=1000).
        let big: usize = std::env::var("LEYRA_SELFTEST_DB_ROWS").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
        let mut big_db: Option<String> = None;
        if big > 0 {
            let ctx = this.update(cx, |app, cx| (ui::client(cx), workspace_id(app, cx))).ok();
            if let Some((api, ws)) = ctx {
                let started_seed = Instant::now();
                big_db = exec.spawn(async move { seed_big_database(&api, &ws, big).ok() }).await;
                println!("seeded {big} entries in {:.1}s", started_seed.elapsed().as_secs_f32());
            }
        }

        // 10. Back to the page (or the big database) and idle there (memory is measured on this
        //     view with --stay).

        let target = big_db.clone();
        act!(move |app: &mut LeyraApp, window, cx| {
            let id = workspace_id(app, cx);
            let view = match (&target, &app.screen) {
                (Some(db), _) => Some(WsView::database(db.clone())),
                (None, Screen::Workspace(ws)) => ws.read(cx).pages().first().map(|p| WsView::Page(p.id.clone())),
                _ => None,
            };
            if let Some(view) = view {
                app.navigate(crate::app::Route::Workspace { id, view }, window, cx);
            }
        });
        if big_db.is_some() {
            expect!(format!("a {big}-entry database opens in table view"), 60, move |app: &mut LeyraApp, _, cx| db_check(app, cx, |s| {
                let kind = s.active_view().map(|v| v.kind.clone()).unwrap_or_default();
                (s.rows.len() == big && kind == "table", format!("{} rows, {kind}", s.rows.len()))
            }));
        }
        exec.timer(Duration::from_millis(500)).await;

        // 10. The block editor on that page: sync, typing, slash commands, markdown shortcuts,
        // todos, inline marks, undo/redo, paste. Keys go through the window's real dispatch
        // (`dispatch_keystroke`, in-process; nothing is sent to the OS).
        macro_rules! key {
            ($k:expr) => {{
                // Outside any entity update: dispatching may draw the window. The editor's "Mod" is
                // Cmd on macOS (as in the web app), so the test's ctrl- shortcuts are cmd- there.
                let k: &'static str = if cfg!(target_os = "macos") { Box::leak($k.replace("ctrl-", "cmd-").into_boxed_str()) } else { $k };
                let _ = cx.update(|window, cx| window.dispatch_keystroke(Keystroke::parse(k).expect("keystroke"), cx));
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
        // Enter splits with Ctrl held too (the web splits on any Enter without Shift); the new
        // block is taken out again so the steps below see the same document.
        static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let count = || COUNT.load(std::sync::atomic::Ordering::SeqCst);
        with_editor!(|e: &mut Editor, window: &mut Window, cx: &mut Context<Editor>| {
            COUNT.store(e.blocks.len(), std::sync::atomic::Ordering::SeqCst);
            if let Some(id) = e.blocks.last().map(|b| b.id.clone()) {
                e.focus_block(&id, At::End, window, cx);
            }
        });
        key!("ctrl-enter");
        expect!("Ctrl+Enter splits a block like Enter", 5, move |app: &mut LeyraApp, _, cx| editor_check(app, cx, |e| {
            let last = e.blocks.last();
            (e.blocks.len() == count() + 1 && last.is_some_and(|b| b.text().is_empty()), describe(&e.blocks))
        }));
        with_editor!(move |e: &mut Editor, window: &mut Window, cx: &mut Context<Editor>| {
            if e.blocks.len() == count() + 1 && let Some(id) = e.blocks.last().map(|b| b.id.clone()) {
                let next = crate::editor::ops::remove_block(&e.blocks, &id);
                e.apply(next, window, cx);
            }
        });
        // An input method (IME) composing text: the platform marks the reading, then commits the
        // characters through the input's text-input handler, as on the web's composition events.
        with_editor!(|e: &mut Editor, window: &mut Window, cx: &mut Context<Editor>| {
            let id = e.blocks.last().map(|b| b.id.clone());
            e.add_below(id, window, cx);
            let input = e.input.clone();
            input.update(cx, |s, cx| {
                s.replace_and_mark_text_in_range(None, "ni", Some(2..2), window, cx);
                s.replace_text_in_range(None, "你好", window, cx);
            });
        });
        expect!("text composed with an input method (IME) lands in the block", 5, |app: &mut LeyraApp, _, cx| editor_check(app, cx, |e| {
            let t = e.blocks.last().map(|b| b.text().to_string()).unwrap_or_default();
            (t == "你好", describe(&e.blocks))
        }));
        with_editor!(|e: &mut Editor, window: &mut Window, cx: &mut Context<Editor>| {
            if let Some(id) = e.blocks.last().filter(|b| b.text() == "你好").map(|b| b.id.clone()) {
                let next = crate::editor::ops::remove_block(&e.blocks, &id);
                e.apply(next, window, cx);
            }
        });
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
        // HTML paste: what a browser, Word or Google Docs put on the clipboard (CF_HTML next to
        // the plain text), pasted with the real Ctrl+V; then Ctrl+C on a block with marks puts
        // CF_HTML back, which pastes as the same text. The user's clipboard is saved first and put
        // back after (unless they copied something meanwhile). On Linux the same goes through the
        // X11 clipboard's text/html target, on macOS the pasteboard's public.html.
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        {
            use crate::os_clipboard;
            let mut saved = os_clipboard::save();
            let html = "<h2>From the web</h2><p>Some <b>bold</b> and <a href=\"https://leyra.dev/docs\">a link</a></p>\
                <ul><li><input type=\"checkbox\" checked> done</li></ul><blockquote>quoted</blockquote>\
                <pre><code>let x = 1;\nlet y = 2;</code></pre><hr><ol><li>first</li></ol>";
            let wrote = os_clipboard::write_text_and_html("From the web\nSome bold and a link\ndone\nquoted\nlet x = 1;\nlet y = 2;\nfirst", html);
            saved.mark_ours();
            with_editor!(|e: &mut Editor, window: &mut Window, cx: &mut Context<Editor>| {
                let id = e.blocks.last().map(|b| b.id.clone());
                e.add_below(id, window, cx);
            });
            key!("ctrl-v");
            let para = "Some **bold** and [a link](https://leyra.dev/docs)";
            expect!("pasting HTML (CF_HTML) makes blocks: heading, marks and link, todo, quote, code, divider, list", 5, move |app: &mut LeyraApp, _, cx| editor_check(app, cx, |e| {
                let tail: Vec<(BlockType, String)> = e.blocks.iter().rev().take(7).rev().map(|b| (b.block_type, b.text().to_string())).collect();
                let want = vec![
                    (BlockType::Heading, "From the web".to_string()),
                    (BlockType::Paragraph, para.into()),
                    (BlockType::Todo, "done".into()),
                    (BlockType::Quote, "quoted".into()),
                    (BlockType::Code, "let x = 1;\nlet y = 2;".into()),
                    (BlockType::Divider, String::new()),
                    (BlockType::NumberedList, "first".into()),
                ];
                let todo_done = e.blocks.iter().rev().nth(4).is_some_and(|b| b.props.get("done") == Some(&json!(true)));
                (wrote && tail == want && todo_done, describe(&e.blocks))
            }));
            with_editor!(move |e: &mut Editor, window: &mut Window, cx: &mut Context<Editor>| {
                if let Some(id) = e.blocks.iter().find(|b| b.text() == para).map(|b| b.id.clone()) {
                    e.focus_block(&id, At::Range(0, para.len()), window, cx);
                }
            });
            key!("ctrl-c");
            exec.timer(Duration::from_millis(100)).await;
            // The copy was ours too: only a later change is someone else's.
            saved.mark_ours();
            let copied = (os_clipboard::read_html().unwrap_or_default(), this.update(cx, |_, cx| cx.read_from_clipboard().and_then(|c| c.text())).ok().flatten().unwrap_or_default());
            let ok = copied.0.contains("<!--StartFragment-->Some <strong>bold</strong> and <a href=\"https://leyra.dev/docs\"") && copied.1 == para;
            println!("{} Ctrl+C puts the raw text and CF_HTML with the marks rendered on the clipboard ({:?})", if ok { "PASS" } else { "FAIL" }, copied.1);
            checks.push(json!({ "check": "Ctrl+C puts the raw text and CF_HTML with the marks rendered on the clipboard", "ok": ok, "detail": copied.0 }));
            with_editor!(|e: &mut Editor, window: &mut Window, cx: &mut Context<Editor>| {
                let id = e.blocks.last().map(|b| b.id.clone());
                e.add_below(id, window, cx);
            });
            key!("ctrl-v");
            expect!("…and that HTML pastes back as the same text, inline", 5, move |app: &mut LeyraApp, _, cx| editor_check(app, cx, |e| {
                let last = e.blocks.last();
                (last.is_some_and(|b| b.block_type == BlockType::Paragraph && b.text() == para), describe(&e.blocks))
            }));
            let before = saved.text().map(<[u8]>::to_vec);
            let restored = os_clipboard::restore(saved);
            let after = os_clipboard::save();
            let same = !restored || after.text().map(<[u8]>::to_vec) == before;
            let detail = if restored { format!("{} bytes of text put back", before.map(|b| b.len()).unwrap_or(0)) } else { "the clipboard changed meanwhile: left as it is".into() };
            println!("{} the user's clipboard is put back ({detail})", if same { "PASS" } else { "FAIL" });
            checks.push(json!({ "check": "the user's clipboard is put back", "ok": same, "detail": detail }));
        }
        // A database block in the page shows the real database surface, inline.
        with_editor!(|e: &mut Editor, window: &mut Window, cx: &mut Context<Editor>| {
            let db = api::databases(&ui::client(cx), &e.workspace_id).ok().and_then(|d| d.first().map(|d| d.id.clone())).unwrap_or_default();
            let mut next = e.blocks.clone();
            next.push(create_block(BlockType::DatabaseView, props(&[("dbId", json!(db))])));
            e.apply(next, window, cx);
        });
        expect!("a database block shows the database inline (table with its entries)", 15, |app: &mut LeyraApp, _, cx| editor_check(app, cx, |e| {
            let surfaces: Vec<_> = e.db_blocks.values().filter_map(|b| b.surface.as_ref()).filter_map(|(_, v)| v.clone().downcast::<DatabaseSurface>().ok()).collect();
            match surfaces.first() {
                Some(s) => {
                    let s = s.read(cx);
                    (s.inline && s.entries.len() >= 3, format!("inline {} · {} entries", s.inline, s.entries.len()))
                }
                None => (false, format!("{} db blocks, no surface", e.db_blocks.len())),
            }
        }));
        shot!("editor-db");
        with_editor!(|e: &mut Editor, window: &mut Window, cx: &mut Context<Editor>| {
            let next: Vec<BlockNode> = e.blocks.iter().filter(|b| b.block_type != BlockType::DatabaseView).cloned().collect();
            e.apply(next, window, cx);
        });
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

        // 12. Offline and back. The embedded server stops under the open page: the page goes
        // offline, a session refresh (its timer firing) keeps the session in offline mode, and an
        // edit lands in the offline copy. The server comes back on the same port: the app gets
        // online by itself (session refreshed, rooms reconnected) and the edit reaches the server.
        let ids = this.update(cx, |app, cx| editor_of(app, cx).map(|e| (e.read(cx).page_id.clone(), ui::client(cx).base_url().to_string()))).ok().flatten();
        if let Some((page_id, base)) = ids {
            let offline_file = this.update(cx, |_, cx| crate::sync::offline_path(&leyra_shared::protocol::page_doc_id(&page_id), cx)).ok().flatten();
            exec.spawn(async { crate::connection::stop_local() }).await;
            expect!("with the server stopped, the page shows Offline (sync status Offline)", 20, |app: &mut LeyraApp, _, cx| {
                let Some(p) = page_of(app, cx) else { return (false, "no page".into()) };
                let p = p.read(cx);
                let collab = p.editor.as_ref().map(|e| e.read(cx).collab.status);
                (p.status == SyncStatus::Offline && collab == Some(crate::sync::ConnectionStatus::Offline), format!("page {:?}, sync {collab:?}", p.status))
            });
            act!(|app: &mut LeyraApp, window, cx| app.restore_session(true, window, cx));
            expect!("a session refresh while the server is down keeps the session, offline", 15, |app: &mut LeyraApp, _, cx| {
                let on_page = page_of(app, cx).is_some();
                (app.session.offline && app.session.status == Status::Authenticated && on_page, format!("offline {}, status {:?}, on page {on_page}", app.session.offline, app.session.status))
            });
            with_editor!(|e: &mut Editor, window: &mut Window, cx: &mut Context<Editor>| {
                let id = e.blocks.last().map(|b| b.id.clone());
                e.add_below(id, window, cx);
            });
            typing!("Written while offline");
            let file = offline_file.as_ref();
            expect!("the offline edit is kept in the offline copy", 5, move |app: &mut LeyraApp, _, cx| {
                let shown = editor_check(app, cx, |e| (e.blocks.iter().any(|b| b.text() == "Written while offline"), String::new())).0;
                let stored = file.map(|f| Collab::new(None, Some(f.clone())).blocks()).unwrap_or_default();
                let kept = stored.iter().any(|b| b.text() == "Written while offline");
                (shown && kept, format!("{} blocks in {}", stored.len(), file.map(|f| f.display().to_string()).unwrap_or_default()))
            });
            let restarted = exec.spawn(async { crate::connection::restart_local() }).await;
            let detail = match &restarted {
                Ok(url) => format!("{url} (was {base})"),
                Err(e) => e.to_string(),
            };
            let same = restarted.as_ref().is_ok_and(|u| *u == base);
            println!("{} the server restarts on the same address ({detail})", if same { "PASS" } else { "FAIL" });
            checks.push(json!({ "check": "the server restarts on the same address", "ok": same, "detail": detail }));
            expect!("the app gets back online by itself (session refreshed)", 45, |app: &mut LeyraApp, _, cx| {
                (!app.session.offline && app.session.status == Status::Authenticated && ui::client(cx).has_access_token(), format!("offline {}, status {:?}", app.session.offline, app.session.status))
            });
            expect!("the page room reconnects (Live) and the sidebar room too", 30, |app: &mut LeyraApp, _, cx| {
                let Some(p) = page_of(app, cx) else { return (false, "no page".into()) };
                let room = match &app.screen {
                    Screen::Workspace(ws) => ws.read(cx).room_status(),
                    _ => None,
                };
                let p = p.read(cx);
                (p.status == SyncStatus::Online && room == Some(crate::sync::ConnectionStatus::Online), format!("page {:?}, workspace room {room:?}", p.status))
            });
            let server_has = {
                let deadline = Instant::now() + Duration::from_secs(20);
                let (base, page_id) = (base.clone(), page_id.clone());
                exec.spawn(async move {
                    let c = api::Client::new(&base, None);
                    let tokens = api::login(&c, EMAIL, PASSWORD).map_err(|e| e.message)?;
                    c.apply_tokens(&tokens);
                    loop {
                        let blocks = api::page_blocks(&c, &page_id).map_err(|e| e.message)?;
                        let texts: Vec<String> = blocks.iter().filter_map(|b| b["props"]["text"].as_str().map(str::to_string)).collect();
                        if texts.iter().any(|t| t == "Written while offline") || Instant::now() > deadline {
                            return Ok::<_, String>(texts);
                        }
                        std::thread::sleep(Duration::from_millis(200));
                    }
                })
                .await
            };
            let ok = server_has.as_ref().is_ok_and(|t| t.iter().any(|t| t == "Written while offline"));
            println!("{} the offline edit reaches the server (REST /pages/:id/blocks)", if ok { "PASS" } else { "FAIL" });
            checks.push(json!({ "check": "the offline edit reaches the server (REST /pages/:id/blocks)", "ok": ok, "detail": format!("{server_has:?}") }));

            // 13. Started while the server is unreachable: the same server as a remote URL (its
            // saved session and offline copy in place), with the server down. The app signs in
            // from the saved session, offline, and opens the workspace from the offline copy;
            // once the server is up it gets online and reloads by itself.
            exec.spawn(async { crate::connection::stop_local() }).await;
            let remote = crate::connection::Mode::Remote { url: base.clone() };
            let copied = this
                .update(cx, |app, _| {
                    let paths = app.paths.clone();
                    let local = crate::connection::Mode::Local;
                    std::fs::create_dir_all(paths.session_file(&remote).parent()?).ok()?;
                    std::fs::copy(paths.session_file(&local), paths.session_file(&remote)).ok()?;
                    std::fs::copy(paths.cache_file(&local), paths.cache_file(&remote)).ok()?;
                    let (from, to) = (paths.cache_file(&local).with_extension("docs"), paths.cache_file(&remote).with_extension("docs"));
                    std::fs::create_dir_all(&to).ok()?;
                    for f in std::fs::read_dir(&from).ok()?.flatten() {
                        std::fs::copy(f.path(), to.join(f.file_name())).ok()?;
                    }
                    Some(())
                })
                .ok()
                .flatten()
                .is_some();
            let r = remote.clone();
            act!(move |app: &mut LeyraApp, window, cx| {
                // What a start with this saved connection does: no session yet, then connect.
                app.change_server(window, cx);
                app.connect(r.clone(), window, cx);
            });
            expect!("started while the server is down: signed in from the saved session, offline, workspace from the offline copy", 30, move |app: &mut LeyraApp, _, cx| {
                let (ws_offline, pages) = match &app.screen {
                    Screen::Workspace(ws) => (ws.read(cx).offline, ws.read(cx).pages().len()),
                    _ => (false, 0),
                };
                (copied && app.session.offline && app.session.status == Status::Authenticated && ws_offline && pages > 0, format!("copied {copied}, session offline {}, workspace offline {ws_offline}, {pages} pages, server {}", app.session.offline, app.server_label()))
            });
            shot!("offline-start");
            let restarted = exec.spawn(async { crate::connection::restart_local() }).await.is_ok();
            expect!("…and online by itself once the server is up (session refreshed, workspace reloaded)", 60, move |app: &mut LeyraApp, _, cx| {
                let (ws_offline, room) = match &app.screen {
                    Screen::Workspace(ws) => (ws.read(cx).offline, ws.read(cx).room_status()),
                    _ => (true, None),
                };
                (restarted && !app.session.offline && !ws_offline && room == Some(crate::sync::ConnectionStatus::Online), format!("session offline {}, workspace offline {ws_offline}, room {room:?}", app.session.offline))
            });
        } else {
            checks.push(json!({ "check": "offline and back", "ok": false, "detail": "no editor" }));
        }

        // 14. Inline video (Embed.svelte's iframe): a poster and no webview until play; play makes
        // exactly one webview over the block; starting another embed replaces it; scrolling it out
        // or leaving the page destroys it. The iframe loads a page the app serves (offline) instead
        // of the provider. For memory measurements, LEYRA_SELFTEST_EMBED=play (that page) or =real
        // (the provider) leaves a video playing at the end; =skip never plays one.
        let leave_playing = std::env::var("LEYRA_SELFTEST_EMBED").unwrap_or_default();
        // Run as its own boxed future: in a debug build every local of this (long) async block takes
        // stack in its one poll frame, and the main thread's stack is small.
        if player::supported() && leave_playing != "skip" { Box::pin(async {
            player::set_test_page(leave_playing != "real");
            // The previous steps reconnected the app: open the page again and wait for its editor.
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
            expect!("the page opens again for the video embeds (editor synced)", 30, |app: &mut LeyraApp, _, cx| {
                let n = editor_of(app, cx).filter(|e| e.read(cx).synced()).map(|e| e.read(cx).blocks.len());
                (n.is_some_and(|n| n > 0), format!("{n:?} blocks"))
            });
            with_editor!(|e: &mut Editor, window: &mut Window, cx: &mut Context<Editor>| {
                let mut next = e.blocks.clone();
                next.push(create_block(BlockType::Embed, props(&[("url", json!("https://www.youtube.com/watch?v=aqz-KE-bpKQ"))])));
                next.push(create_block(BlockType::Embed, props(&[("url", json!("https://vimeo.com/76979871"))])));
                for i in 1..=24 {
                    next.push(create_block(BlockType::Paragraph, props(&[("text", json!(format!("Filler line {i}, so the embeds can scroll out of view.")))])));
                }
                e.apply(next, window, cx);
                window.blur(cx);
            });
            let (first, second) = this
                .update(cx, |app, cx| {
                    let embeds: Vec<String> = editor_of(app, cx).map(|e| e.read(cx).blocks.iter().filter(|b| b.block_type == BlockType::Embed).map(|b| b.id.clone()).collect()).unwrap_or_default();
                    let n = embeds.len();
                    (embeds.get(n.wrapping_sub(2)).cloned().unwrap_or_default(), embeds.last().cloned().unwrap_or_default())
                })
                .unwrap_or_default();
            let (a, b) = (first.clone(), second.clone());
            act!(|app: &mut LeyraApp, _, cx| scroll_to_block(app, &a, cx));
            let a = first.clone();
            expect!("an embed shows its poster, with no webview until play", 10, |_: &mut LeyraApp, _, _| {
                let at = player::box_bounds(&a);
                (at.is_some() && player::alive() == 0 && player::debug_state().is_none(), format!("poster at {at:?}, {} webviews", player::alive()))
            });
            shot!("embed-poster");
            let foreground = player::foreground_window();
            let a = first.clone();
            with_editor!(|e: &mut Editor, window: &mut Window, cx: &mut Context<Editor>| e.play_embed(&a, window, cx));
            let a = first.clone();
            expect!("play creates exactly one webview, placed over the block", 30, |_: &mut LeyraApp, window: &mut Window, _| player_over(&a, window.scale_factor()));
            expect!("starting the player leaves the foreground window alone", 1, |_: &mut LeyraApp, _, _| {
                (player::foreground_window() == foreground, format!("foreground {:#x} → {:#x}", foreground, player::foreground_window()))
            });
            expect!("the page in the player is laid out at the player's size", 10, |_: &mut LeyraApp, _, _| {
                let s = player::debug_state();
                let (page, bounds) = (s.as_ref().and_then(|s| s.page_size), s.as_ref().and_then(|s| s.webview_bounds));
                (page.is_some() && page == bounds.map(|[_, _, w, h]| [w, h]), format!("page {page:?}, webview {bounds:?}"))
            });
            shot!("embed-playing");
            // The second embed is right below the first, still (at least partly) in view.
            let b2 = b.clone();
            with_editor!(|e: &mut Editor, window: &mut Window, cx: &mut Context<Editor>| e.play_embed(&b2, window, cx));
            let b2 = b.clone();
            expect!("starting a second embed replaces the first (still one webview)", 30, |_: &mut LeyraApp, window: &mut Window, _| player_over(&b2, window.scale_factor()));
            expect!("the video has the iframe's rounded corners (window region)", 5, |_: &mut LeyraApp, _, _| {
                let s = player::debug_state();
                let rounded = s.as_ref().and_then(|s| s.rounded);
                (rounded == Some(true), format!("rounded {rounded:?}, radius {:?}", s.and_then(|s| s.placement).map(|p| p.radius)))
            });
            // A tooltip over the video is drawn on top of it (cut out), as a browser's is over an
            // iframe: hover the block's drag handle, just left of the player (the tooltip opens
            // below-right of the pointer). The pointer is moved by an app event, not the real one.
            let mut tip_shown = false;
            for dx in [17., 11., 23., 29., 6.] {
                let Some(at) = player::box_bounds(&b) else { break };
                let position = point(at.left() - px(dx), at.top() + px(14.));
                let _ = cx.update(|window, cx| window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position, ..Default::default() }), cx));
                exec.timer(Duration::from_millis(1200)).await;
                tip_shown = player::debug_state().and_then(|s| s.placement).and_then(|p| p.clip).is_some_and(|(_, holes)| !holes.is_empty());
                if tip_shown {
                    break;
                }
            }
            expect!("a tooltip over the playing video is drawn on top of it (cut out)", 1, move |_: &mut LeyraApp, _, _| {
                (tip_shown, format!("{:?}", player::debug_state().and_then(|s| s.placement).and_then(|p| p.clip)))
            });
            shot!("embed-tooltip");
            let _ = cx.update(|window, cx| window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position: point(px(600.), px(14.)), ..Default::default() }), cx));
            expect!("…and the cut-out goes when the tooltip does", 5, |_: &mut LeyraApp, _, _| {
                let p = player::debug_state().and_then(|s| s.placement);
                (p.as_ref().is_some_and(|p| p.visible && p.clip.as_ref().is_none_or(|(_, holes)| holes.is_empty())), format!("{p:?}"))
            });
            // A wheel over the video scrolls the page (the iframe can't scroll, so the browser
            // chains it to the page). The turn goes to the player's own windows as messages.
            // A quiet second first: steps relayed now came from no wheel at all.
            let quiet = player::wheel_relayed();
            exec.timer(Duration::from_millis(1000)).await;
            let stray = player::wheel_relayed() - quiet;
            let before = this.update(cx, |app: &mut LeyraApp, cx| page_of(app, cx).map(|p| p.read(cx).scroll.offset().y)).ok().flatten();
            let relayed = player::wheel_relayed();
            let px0 = player::wheel_relayed_px();
            let took = player::test_wheel(1);
            // The page moves by exactly what the web view reports (CSS px = GPUI px), as the
            // browser chains the wheel to the page.
            expect!("the mouse wheel over the playing video scrolls the page", 10, move |app: &mut LeyraApp, _, cx| {
                let now = page_of(app, cx).map(|p| p.read(cx).scroll.offset().y);
                let moved = before.zip(now).map(|(b, n)| b - n);
                let steps = player::wheel_relayed() - relayed;
                let down = player::wheel_relayed_px() - px0;
                let exact = moved.is_some_and(|m| m > px(0.) && (f32::from(m) - down).abs() <= 1.);
                (steps > 0 && exact, format!("{took} input windows, {steps} steps relayed ({down} CSS px), page moved down {moved:?}; {stray} stray steps before"))
            });
            // Let the first turn finish (a slow machine can still be relaying it), then turn back.
            let mut seen = player::wheel_relayed();
            let mut quiet_for = 0;
            for _ in 0..60 {
                exec.timer(Duration::from_millis(150)).await;
                let n = player::wheel_relayed();
                quiet_for = if n == seen { quiet_for + 1 } else { 0 };
                seen = n;
                if quiet_for >= 3 {
                    break;
                }
            }
            // A second notch down (is it the same size as the first?), settled the same way.
            player::test_wheel(1);
            let mut quiet_for = 0;
            for _ in 0..60 {
                exec.timer(Duration::from_millis(150)).await;
                let n = player::wheel_relayed();
                quiet_for = if n == seen { quiet_for + 1 } else { 0 };
                seen = n;
                if quiet_for >= 3 {
                    break;
                }
            }
            let settled = this.update(cx, |app: &mut LeyraApp, cx| page_of(app, cx).map(|p| p.read(cx).scroll.offset().y)).ok().flatten();
            let px_before = player::wheel_relayed_px();
            let (steps_before, px_down) = (player::wheel_relayed(), px_before);
            player::test_wheel(-1);
            expect!("…and turning it back scrolls the page back up", 10, move |app: &mut LeyraApp, _, cx| {
                let now = page_of(app, cx).map(|p| p.read(cx).scroll.offset().y);
                let up = now.zip(settled).map(|(n, s)| n - s);
                let relayed = player::wheel_relayed_px() - px_before;
                let steps = player::wheel_relayed() - steps_before;
                let exact = up.is_some_and(|u| u > px(0.) && (f32::from(u) + relayed).abs() <= 1.);
                (exact, format!("offset {now:?}: up {up:?} from {settled:?} (started at {before:?}); relayed {relayed} CSS px in {steps} steps back, {px_down} in total before; steps {:?}", player::wheel_log()))
            });
            // The second notch back too, so the page is where the steps below expect it.
            player::test_wheel(-1);
            let mut seen = player::wheel_relayed();
            let mut quiet_for = 0;
            for _ in 0..60 {
                exec.timer(Duration::from_millis(150)).await;
                let n = player::wheel_relayed();
                quiet_for = if n == seen { quiet_for + 1 } else { 0 };
                seen = n;
                if quiet_for >= 3 {
                    break;
                }
            }
            // Over the whole sequence the page moved by exactly the steps the web view reported
            // (with equal notches, back where it started; WebView2 on CI makes its first notch
            // 200 px and the others 100, as a browser on that machine would).
            expect!("…and over two notches down and two back, the page moved by exactly what the web view reported", 5, move |app: &mut LeyraApp, _, cx| {
                let now = page_of(app, cx).map(|p| p.read(cx).scroll.offset().y);
                let relayed = player::wheel_relayed_px() - px0;
                let moved = before.zip(now).map(|(b, n)| f32::from(b - n));
                (moved.is_some_and(|m| (m - relayed).abs() <= 1.), format!("offset {now:?}, started at {before:?}: moved {moved:?} for {relayed} CSS px relayed; steps {:?}", player::wheel_log()))
            });
            // Overlays are drawn by the app, under the native view: it is cut out where they are.
            act!(|_: &mut LeyraApp, _, cx| ui::toast::info(cx, "A toast over the video"));
            expect!("a toast over the playing video is cut out of it", 5, |_: &mut LeyraApp, _, _| {
                let clip = player::debug_state().and_then(|s| s.placement).filter(|p| p.visible).and_then(|p| p.clip);
                (clip.as_ref().is_some_and(|(_, holes)| !holes.is_empty()), format!("{clip:?}"))
            });
            shot!("embed-overlay");
            act!(|app: &mut LeyraApp, window, cx| {
                if let Screen::Workspace(ws) = &app.screen {
                    ws.update(cx, |ws, cx| ws.open_search(window, cx));
                }
            });
            expect!("a modal over everything hides the video", 5, |_: &mut LeyraApp, _, _| {
                let state = player::debug_state();
                (state.as_ref().is_some_and(|s| s.placement.as_ref().is_some_and(|p| !p.visible)) && player::alive() == 1, format!("{:?}", state.and_then(|s| s.placement)))
            });
            act!(|app: &mut LeyraApp, _, cx| {
                if let Screen::Workspace(ws) = &app.screen {
                    ws.update(cx, |ws, cx| ws.close_search(cx));
                }
            });
            expect!("closing the modal shows it again", 5, |_: &mut LeyraApp, _, _| {
                let placement = player::debug_state().and_then(|s| s.placement);
                (placement.as_ref().is_some_and(|p| p.visible), format!("{placement:?}"))
            });
            act!(|app: &mut LeyraApp, _, cx| {
                if let Some(page) = page_of(app, cx) {
                    page.update(cx, |p, cx| {
                        p.scroll.set_offset(point(px(0.), -p.scroll.max_offset().y));
                        cx.notify();
                    });
                }
            });
            expect!("scrolling the playing block out of view destroys its webview", 10, |_: &mut LeyraApp, _, _| {
                (player::debug_state().is_none() && player::alive() == 0, format!("{} webviews", player::alive()))
            });
            // Play again, then leave the page: the webview goes with it.
            let a = first.clone();
            act!(|app: &mut LeyraApp, _, cx| scroll_to_block(app, &a, cx));
            let a = first.clone();
            with_editor!(|e: &mut Editor, window: &mut Window, cx: &mut Context<Editor>| e.play_embed(&a, window, cx));
            let a = first.clone();
            expect!("playing again creates one webview", 30, |_: &mut LeyraApp, window: &mut Window, _| player_over(&a, window.scale_factor()));
            let back = this.update(cx, |app, cx| page_of(app, cx).map(|p| p.read(cx).page_id.clone())).ok().flatten().unwrap_or_default();
            act!(|app: &mut LeyraApp, window, cx| {
                let id = workspace_id(app, cx);
                app.navigate(crate::app::Route::Workspace { id, view: WsView::Home }, window, cx);
            });
            expect!("leaving the page destroys the webview", 10, |_: &mut LeyraApp, _, _| {
                (player::debug_state().is_none() && player::alive() == 0, format!("{} webviews", player::alive()))
            });
            act!(|app: &mut LeyraApp, window, cx| {
                let id = workspace_id(app, cx);
                app.navigate(crate::app::Route::Workspace { id, view: WsView::Page(back.clone()) }, window, cx);
            });
            expect!("back on the page, the embeds show posters again", 20, |_: &mut LeyraApp, _, _| {
                (player::box_bounds(&first).is_some() && player::box_bounds(&second).is_some() && player::alive() == 0, format!("{} webviews", player::alive()))
            });
            if leave_playing == "play" || leave_playing == "real" {
                let a = first.clone();
                act!(|app: &mut LeyraApp, _, cx| scroll_to_block(app, &a, cx));
                let a = first.clone();
                with_editor!(|e: &mut Editor, window: &mut Window, cx: &mut Context<Editor>| e.play_embed(&a, window, cx));
            }
        }).await; }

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

/// Scrolls the page so `block_id`'s player box is near the top of the view.
fn scroll_to_block(app: &LeyraApp, block_id: &str, cx: &mut App) {
    let (Some(page), Some(at)) = (page_of(app, cx), player::box_bounds(block_id)) else { return };
    page.update(cx, |p, cx| {
        let view = p.scroll.bounds();
        let offset = p.scroll.offset();
        let y = (offset.y - (at.top() - view.top() - px(40.))).clamp(-p.scroll.max_offset().y, px(0.));
        p.scroll.set_offset(point(offset.x, y));
        cx.notify();
    });
}

/// The player plays `block_id` in exactly one webview whose bounds are the block's player box.
fn player_over(block_id: &str, scale: f32) -> (bool, String) {
    let (Some(state), Some(at)) = (player::debug_state(), player::box_bounds(block_id)) else {
        return (false, format!("no player ({} webviews)", player::alive()));
    };
    let r = |v: Pixels| (v.as_f32() * scale).round() as i32;
    let want = [r(at.left()), r(at.top()), r(at.right()) - r(at.left()), r(at.bottom()) - r(at.top())];
    let near = state.webview_bounds.is_some_and(|got| got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 1));
    let visible = state.placement.as_ref().is_some_and(|p| p.visible);
    let ok = state.block_id == block_id && state.phase == player::Phase::Playing && player::alive() == 1 && near && visible;
    (ok, format!("{:?}, {} webviews, webview {:?}, box {want:?}, clip {:?}", state.phase, player::alive(), state.webview_bounds, state.placement.map(|p| p.clip)))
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

fn db_surface(app: &LeyraApp, cx: &App) -> Option<Entity<DatabaseSurface>> {
    let Screen::Workspace(ws) = &app.screen else { return None };
    match &ws.read(cx).content {
        Content::Database(d) => Some(d.read(cx).surface.clone()),
        _ => None,
    }
}

fn db_check(app: &LeyraApp, cx: &App, f: impl FnOnce(&DatabaseSurface) -> (bool, String)) -> (bool, String) {
    match db_surface(app, cx) {
        Some(s) => f(s.read(cx)),
        None => (false, "not a database".into()),
    }
}

fn db_check_cx(app: &LeyraApp, cx: &App, f: impl FnOnce(&DatabaseSurface, &App) -> (bool, String)) -> (bool, String) {
    match db_surface(app, cx) {
        Some(s) => f(s.read(cx), cx),
        None => (false, "not a database".into()),
    }
}

fn with_db(app: &LeyraApp, cx: &mut App, f: impl FnOnce(&mut DatabaseSurface, &mut Context<DatabaseSurface>)) {
    if let Some(s) = db_surface(app, cx) {
        s.update(cx, f);
    }
}

fn prop_id(s: &DatabaseSurface, name: &str) -> String {
    s.properties().iter().find(|p| p.name == name).map(|p| p.id.clone()).unwrap_or_default()
}

/// A database with `rows` entries of five property types, made over the API.
fn seed_big_database(api: &api::Client, workspace_id: &str, rows: usize) -> api::ApiResult<String> {
    let db = api::create_database(api, workspace_id, "Load test")?;
    let statuses = ["Backlog", "Todo", "In progress", "Review", "Done"];
    let options: Vec<Value> = statuses.iter().enumerate().map(|(i, s)| json!({ "id": format!("s{i}"), "name": s, "color": crate::database::model::OPTION_COLORS[i] })).collect();
    let status = api::add_property(api, &db.id, "Status", "select", json!({ "options": options }))?;
    let points = api::add_property(api, &db.id, "Points", "number", json!({}))?;
    let due = api::add_property(api, &db.id, "Due", "date", json!({}))?;
    let done = api::add_property(api, &db.id, "Done", "checkbox", json!({}))?;
    let owner = api::add_property(api, &db.id, "Owner", "text", json!({}))?;
    let words = ["sync", "offline", "search", "files", "views", "mcp"];
    let people = ["Berk", "Ada", "Linus", "Grace", "Ken", "Barbara"];
    let mut seed: u64 = 0x5eed;
    for i in 0..rows {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let r = seed;
        let mut values = serde_json::Map::new();
        values.insert(status.id.clone(), json!(format!("s{}", (r >> 8) % 5)));
        values.insert(points.id.clone(), json!((r >> 16) % 13));
        values.insert(due.id.clone(), json!(format!("2027-{:02}-{:02}", (r >> 40) % 12 + 1, (r >> 48) % 28 + 1)));
        values.insert(done.id.clone(), json!((r >> 56) % 3 == 0));
        values.insert(owner.id.clone(), json!(people[((r >> 32) % 6) as usize]));
        let title = format!("Entry {} — {}", i + 1, words[(r % 6) as usize]);
        api::add_entry(api, &db.id, Some(&title), values)?;
    }
    Ok(db.id)
}
