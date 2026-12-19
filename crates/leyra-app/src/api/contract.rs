//! Every call of the web frontend's API module (apps/frontend/src/lib/api/index.ts), made with this
//! app's client against the real server (the embedded `leyra-server`, as in local mode): the same
//! paths, methods and bodies must be accepted, and the replies must read into the app's types.
//! One test, in the frontend module's order: auth, workspaces, pages, databases, automations,
//! plugins, files, search.

use std::time::{Duration, Instant};

use serde_json::{Map, json};

use leyra_shared::automations::{AutomationAction, AutomationTrigger};
use leyra_shared::database::ViewConfig;

use super::*;

fn ok<T>(what: &str, r: ApiResult<T>) -> T {
    r.unwrap_or_else(|e| panic!("{what}: {} {} ({})", e.status, e.code, e.message))
}

fn eventually(what: &str, mut f: impl FnMut() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(start.elapsed() < Duration::from_secs(10), "{what}: timed out");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn every_frontend_api_call_works_against_the_server() {
    let dir = std::env::temp_dir().join(format!("leyra-contract-{}", std::process::id()));
    let base = crate::connection::start_local(dir.clone()).expect("embedded server");
    let c = Client::new(&base, None);
    let suffix = std::process::id();

    // ---- authApi ----------------------------------------------------------------------------
    let me_email = format!("contract-{suffix}@example.test");
    let tokens = ok("register", register(&c, &me_email, "correct horse battery", Some("Contract")));
    assert_eq!(tokens.user.email, me_email);
    let tokens = ok("login", login(&c, &me_email, "correct horse battery"));
    c.apply_tokens(&tokens);
    let magic_res = ok("magic", magic(&c, &me_email));
    assert_eq!(magic_res.status, "sent");
    let link = magic_res.dev_link.expect("dev link outside production");
    let token = link.split("token=").nth(1).expect("token in the link").to_string();
    let via_link = ok("verifyMagic", verify_magic(&c, &token));
    assert_eq!(via_link.user.email, me_email);
    c.apply_tokens(&via_link);
    assert_eq!(ok("me", me(&c)).email, me_email);
    // client.ts's refresh (a new access and refresh token; the old refresh token is spent).
    let old_refresh = c.refresh_token();
    match c.refresh() {
        Refresh::Ok(t) => assert_eq!(t.user.email, me_email),
        _ => panic!("auth/refresh failed"),
    }
    assert_ne!(c.refresh_token(), old_refresh, "refresh tokens rotate");
    assert_eq!(ok("me after refresh", me(&c)).email, me_email);
    let renamed = ok("updateMe", update_me(&c, Some("Contract Renamed".into()), None));
    assert_eq!(renamed.name.as_deref(), Some("Contract Renamed"));

    // ---- workspacesApi ----------------------------------------------------------------------
    let ws = ok("workspaces.create", create_workspace(&c, "Contract space"));
    assert!(ok("workspaces.list", workspaces(&c)).iter().any(|w| w.id == ws.id));
    assert_eq!(ok("workspaces.get", workspace(&c, &ws.id)).name, "Contract space");
    let t = ok("workspaces.tree", tree(&c, &ws.id));
    assert!(!t.pages.is_empty(), "a new workspace has its welcome page");
    assert_eq!(ok("workspaces.update", update_workspace(&c, &ws.id, "Contract space 2"))["name"], json!("Contract space 2"));
    let other_email = format!("contract-other-{suffix}@example.test");
    let other = ok("register other", register(&Client::new(&base, None), &other_email, "another long password", None));
    let member = ok("workspaces.invite", invite(&c, &ws.id, &other_email, "viewer"));
    assert_eq!(member.email, other_email);
    assert!(ok("workspaces.members", members(&c, &ws.id)).iter().any(|m| m.user_id == other.user.id));
    assert_eq!(ok("workspaces.changeRole", change_role(&c, &ws.id, &other.user.id, "editor"))["role"], json!("editor"));
    ok("workspaces.removeMember", remove_member(&c, &ws.id, &other.user.id));
    assert!(!ok("workspaces.members", members(&c, &ws.id)).iter().any(|m| m.user_id == other.user.id));
    assert!(!ok("workspaces.audit", audit(&c, &ws.id, None)).is_empty());

    // ---- pagesApi (and templates / trash, which the frontend lists under workspaces) ---------
    let page = ok("pages.create", create_page(&c, &NewPage { workspace_id: ws.id.clone(), title: Some("Contract page".into()), ..Default::default() }));
    let got = ok("pages.get", super::page(&c, &page.id));
    assert_eq!(got.summary.title, "Contract page");
    let updated = ok("pages.update", update_page(&c, &page.id, json!({ "title": "Contract page 2", "icon": "📄" })));
    assert_eq!(updated.title, "Contract page 2");
    let _blocks = ok("pages.blocks", page_blocks(&c, &page.id));
    let md = ok("pages.exportMarkdown", export_markdown(&c, &page.id));
    assert!(md.contains("Contract page 2"), "{md}");
    let v = ok("pages.saveVersion", save_version(&c, &page.id, Some("first")));
    assert!(ok("pages.versions", versions(&c, &page.id)).iter().any(|x| x.id == v.id));
    assert_eq!(ok("pages.version", version(&c, &page.id, &v.id)).id, v.id);
    ok("pages.restoreVersion", restore_version(&c, &page.id, &v.id));
    // Sharing (the page screen calls these through `api` directly).
    ok("pages.permissions grant", grant_page(&c, &page.id, &other_email, "viewer"));
    assert!(ok("pages.permissions", page_permissions(&c, &page.id)).iter().any(|g| g.user_id == other.user.id && g.role == "viewer"));
    ok("pages.permissions revoke", revoke_page(&c, &page.id, &other.user.id));
    assert!(!ok("pages.permissions", page_permissions(&c, &page.id)).iter().any(|g| g.user_id == other.user.id));
    let tpl = ok("workspaces.saveTemplate", save_template(&c, &ws.id, &page.id, "Contract template", "for the test"));
    assert!(ok("workspaces.templates", templates(&c, &ws.id)).iter().any(|x| x.id == tpl.id));
    let from_tpl = ok("pages.create from template", create_page(&c, &NewPage { workspace_id: ws.id.clone(), template_id: Some(tpl.id.clone()), ..Default::default() }));
    ok("workspaces.deleteTemplate", delete_template(&c, &ws.id, &tpl.id));
    ok("pages.archive", archive_page(&c, &from_tpl.id));
    assert!(ok("workspaces.trash", trash(&c, &ws.id)).iter().any(|p| p.id == from_tpl.id));
    ok("pages.restore", restore_page(&c, &from_tpl.id));
    ok("pages.archive again", archive_page(&c, &from_tpl.id));
    ok("pages.destroy", destroy_page(&c, &from_tpl.id));
    assert!(!ok("workspaces.trash", trash(&c, &ws.id)).iter().any(|p| p.id == from_tpl.id));

    // ---- databasesApi -----------------------------------------------------------------------
    let db = ok("databases.create", create_database(&c, &ws.id, "Contract db"));
    assert!(ok("databases.list", databases(&c, &ws.id)).iter().any(|d| d.id == db.id));
    assert_eq!(ok("databases.get", database(&c, &db.id)).database.id, db.id);
    assert_eq!(ok("databases.update", update_database(&c, &db.id, json!({ "name": "Contract db 2" }))).name, "Contract db 2");
    let prop = ok("databases.addProperty", add_property(&c, &db.id, "Notes", "text", json!({})));
    let prop = ok("databases.updateProperty", update_property(&c, &db.id, &prop.id, json!({ "name": "Note" })));
    assert_eq!(prop.name, "Note");
    let mut values = Map::new();
    values.insert(prop.id.clone(), json!("hello"));
    let entry = ok("databases.addEntry", add_entry(&c, &db.id, Some("First row"), values));
    let entry = ok("databases.updateEntry", update_entry(&c, &db.id, &entry.id, json!({ "title": "First row 2" })));
    assert_eq!(entry.title, "First row 2");
    let rows = ok("databases.entries", entries(&c, &db.id, None, Some(&ViewConfig::default())));
    assert!(rows.iter().any(|e| e.id == entry.id));
    let view = ok("databases.saveView", save_view(&c, &db.id, "Contract view", "table", &ViewConfig::default()));
    let view = ok("databases.updateView", update_view(&c, &db.id, &view.id, json!({ "name": "Contract view 2" })));
    assert_eq!(view.name, "Contract view 2");
    ok("databases.selectView", select_view(&c, &db.id, &view.id));
    let vs = ok("databases.views", views(&c, &db.id));
    assert_eq!(vs.preferred_view_id.as_deref(), Some(view.id.as_str()));
    assert!(ok("databases.entries by view", entries(&c, &db.id, Some(&view.id), None)).iter().any(|e| e.id == entry.id));

    // ---- automationsApi ---------------------------------------------------------------------
    let trigger = AutomationTrigger { event: "entry.created".into(), conditions: None, watch: None };
    let actions = [AutomationAction::SetProperty { property_id: prop.id.clone(), value: json!("set by automation") }];
    let auto = ok("automations.create", create_automation(&c, &db.id, "Contract rule", &trigger, &actions, Some(true)));
    assert!(ok("automations.list", automations(&c, &db.id)).iter().any(|a| a.id == auto.id));
    assert!(!ok("automations.update", update_automation(&c, &auto.id, json!({ "enabled": false }))).enabled);
    ok("automations.update", update_automation(&c, &auto.id, json!({ "enabled": true })));
    let second = ok("databases.addEntry (fires the rule)", add_entry(&c, &db.id, Some("Second row"), Map::new()));
    eventually("automations.runs", || ok("automations.runs", automation_runs(&c, &auto.id)).iter().any(|r| r.entry_id.as_deref() == Some(second.id.as_str())));
    ok("automations.remove", remove_automation(&c, &auto.id));
    ok("databases.removeEntry", remove_entry(&c, &db.id, &second.id));
    ok("databases.removeView", remove_view(&c, &db.id, &view.id));
    ok("databases.removeProperty", remove_property(&c, &db.id, &prop.id));

    // ---- pluginsApi -------------------------------------------------------------------------
    let manifest = json!({ "name": "Hello plugin", "version": "1.0.0", "description": "Example: logs its input and creates a page.", "events": ["manual"], "permissions": ["pages:write"] });
    let plugin = ok("plugins.install", install_plugin(&c, &ws.id, manifest, include_bytes!("../assets/example-plugin.wasm")));
    assert!(ok("plugins.list", plugins(&c, &ws.id)).iter().any(|p| p.id == plugin.id));
    let run = ok("plugins.run (dry)", run_plugin(&c, &plugin.id, true));
    assert_eq!(run.status, "success", "{:?}", run.logs);
    assert!(!ok("plugins.runs", plugin_runs(&c, &plugin.id)).is_empty());
    assert!(!ok("plugins.update", update_plugin(&c, &plugin.id, json!({ "enabled": false }))).enabled);
    ok("plugins.remove", remove_plugin(&c, &plugin.id));

    // ---- filesApi ---------------------------------------------------------------------------
    let file = ok("files.upload", upload_file(&c, &ws.id, "note.txt", "text/plain", b"hello file", &|_| {}));
    assert_eq!(file.size, 10);
    assert!(ok("files.list", files(&c, &ws.id)).iter().any(|f| f.id == file.id));
    let signed = ok("files.download", download_file(&c, &file.id));
    assert!(!signed.url.is_empty());
    ok("files.remove", remove_file(&c, &file.id));

    // ---- searchApi --------------------------------------------------------------------------
    eventually("search", || ok("search", search(&c, "Contract", Some(&ws.id))).hits.iter().any(|h| h.id == page.id));
    // With a typo, like Meilisearch.
    eventually("search with a typo", || ok("search", search(&c, "Contrcat", Some(&ws.id))).hits.iter().any(|h| h.id == page.id));

    // ---- last: removing the database and the workspace, then signing out ---------------------
    ok("databases.remove", remove_database(&c, &db.id));
    ok("workspaces.remove", remove_workspace(&c, &ws.id));
    ok("logout", logout(&c, c.refresh_token()));
    let _ = std::fs::remove_dir_all(&dir);
}
