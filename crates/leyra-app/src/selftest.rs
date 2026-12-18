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
