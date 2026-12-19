//! Port of routes/(app)/w/[workspaceId]/settings/+page.svelte: members & roles, invites, general
//! (rename, delete), files, audit log, plugins, and the account (profile, password).

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use leyra_shared::roles::{ROLES, Role, has_role};

use crate::api::{self, AuditEvent, FileRecord, Member, Workspace};
use crate::app::Route;
use crate::screens::plugins::PluginsPanel;
use crate::screens::workspace::WorkspaceView;
use crate::style::LookExt as _;
use crate::ui::{self, button, dialog, toast};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    General,
    Members,
    Files,
    Audit,
    Plugins,
    Account,
}

const TABS: [(Tab, &str, bool); 6] = [
    (Tab::Members, "Members", false),
    (Tab::General, "General", false),
    (Tab::Files, "Files", false),
    (Tab::Audit, "Audit log", true),
    (Tab::Plugins, "Plugins", true),
    (Tab::Account, "My account", false),
];

pub struct SettingsView {
    shell: WeakEntity<WorkspaceView>,
    pub workspace_id: String,
    pub tab: Tab,
    pub members: Vec<Member>,
    pub files: Vec<FileRecord>,
    pub audit: Vec<AuditEvent>,
    pub invite_email: Entity<InputState>,
    pub invite_role: String,
    pub ws_name: Entity<InputState>,
    pub profile_name: Entity<InputState>,
    pub current_password: Entity<InputState>,
    pub new_password: Entity<InputState>,
    pub uploading: bool,
    /// Which dropdown is open ("invite-role", "role-<userId>").
    open: Option<String>,
    plugins: Option<Entity<PluginsPanel>>,
    initialized: bool,
    pub members_loaded: bool,
    _subs: Vec<Subscription>,
}

impl SettingsView {
    pub fn new(shell: WeakEntity<WorkspaceView>, workspace_id: String, tab: Option<Tab>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let invite_email = ui::input_state("name@company.com", window, cx);
        let ws_name = ui::input_state("", window, cx);
        let profile_name = ui::input_state("", window, cx);
        let current_password = ui::password_state("", window, cx);
        let new_password = ui::password_state("", window, cx);
        let subs = vec![
            cx.subscribe_in(&invite_email, window, |this: &mut Self, _, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.invite(window, cx);
                }
            }),
            cx.subscribe_in(&ws_name, window, |this: &mut Self, _, ev: &InputEvent, _, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.rename_workspace(cx);
                }
            }),
        ];
        let mut this = SettingsView {
            shell,
            workspace_id,
            tab: tab.unwrap_or(Tab::Members),
            members: vec![],
            files: vec![],
            audit: vec![],
            invite_email,
            invite_role: "editor".into(),
            ws_name,
            profile_name,
            current_password,
            new_password,
            uploading: false,
            open: None,
            plugins: None,
            initialized: false,
            members_loaded: false,
            _subs: subs,
        };
        let tab = this.tab;
        this.load_tab(tab, cx);
        this
    }

    fn workspace(&self, cx: &App) -> Option<Workspace> {
        self.shell.upgrade().and_then(|s| s.read(cx).workspace.clone())
    }

    fn role(&self, cx: &App) -> Option<Role> {
        self.workspace(cx).map(|w| w.role)
    }

    pub fn set_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.tab = tab;
        self.open = None;
        self.load_tab(tab, cx);
        cx.notify();
    }

    fn load_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        let ws = self.workspace_id.clone();
        match tab {
            Tab::Members => ui::spawn_api(cx, move |c| api::members(c, &ws).unwrap_or_default(), |this: &mut Self, m, cx| {
                this.members = m;
                this.members_loaded = true;
                cx.notify();
            }),
            Tab::Files => ui::spawn_api(cx, move |c| api::files(c, &ws).unwrap_or_default(), |this: &mut Self, f, cx| {
                this.files = f;
                cx.notify();
            }),
            // Admin-only on the server; the tab is hidden for others.
            Tab::Audit => ui::spawn_api(cx, move |c| api::audit(c, &ws, None).unwrap_or_default(), |this: &mut Self, a, cx| {
                this.audit = a;
                cx.notify();
            }),
            _ => {}
        }
    }

    fn reload_shell(&self, cx: &mut App) {
        let shell = self.shell.clone();
        cx.defer(move |cx| {
            let _ = shell.update(cx, |s, cx| s.reload(cx));
        });
    }

    // ---- members -----------------------------------------------------------------------------

    pub fn invite(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let email = ui::value(&self.invite_email, cx).trim().to_string();
        // The web form's `<input type="email" required>`: the browser stops an empty submit.
        if email.is_empty() {
            toast::error(cx, "Please fill in the email to invite.");
            return;
        }
        let (ws, role) = (self.workspace_id.clone(), self.invite_role.clone());
        ui::spawn_api_in(window, cx, move |c| api::invite(c, &ws, &email, &role), |this: &mut Self, res, window, cx| match res {
            Ok(_) => {
                ui::set_value(&this.invite_email, "", window, cx);
                toast::success(cx, "Member added — they can sign in with an email link.");
                this.load_tab(Tab::Members, cx);
            }
            Err(err) => toast::error(cx, err.message),
        });
    }

    fn change_role(&mut self, user_id: String, role: String, cx: &mut Context<Self>) {
        self.open = None;
        let ws = self.workspace_id.clone();
        ui::spawn_api(cx, move |c| api::change_role(c, &ws, &user_id, &role), |this: &mut Self, res, cx| {
            if let Err(err) = res {
                toast::error(cx, err.message);
            }
            this.load_tab(Tab::Members, cx);
        });
        cx.notify();
    }

    fn remove_member(&mut self, m: &Member, cx: &mut Context<Self>) {
        let me_id = ui::session(cx).user.map(|u| u.id);
        let is_self = me_id.as_deref() == Some(m.user_id.as_str());
        let msg = if is_self { "Leave this workspace?".to_string() } else { format!("Remove {}?", m.name.clone().unwrap_or(m.email.clone())) };
        let me = cx.entity().downgrade();
        let (ws, uid) = (self.workspace_id.clone(), m.user_id.clone());
        dialog::confirm(cx, msg, if is_self { "Leave" } else { "Remove" }, true, move |_, cx| {
            let _ = me.update(cx, |_, cx| {
                ui::spawn_api(cx, move |c| api::remove_member(c, &ws, &uid), move |this: &mut Self, res, cx| match res {
                    Ok(_) if is_self => ui::navigate(cx, Route::Home { choose: true }),
                    Ok(_) => this.load_tab(Tab::Members, cx),
                    Err(err) => toast::error(cx, err.message),
                });
            });
        });
    }

    // ---- general -----------------------------------------------------------------------------

    pub fn rename_workspace(&mut self, cx: &mut Context<Self>) {
        if !has_role(self.role(cx), Role::Admin) {
            return;
        }
        let (ws, name) = (self.workspace_id.clone(), ui::value(&self.ws_name, cx));
        ui::spawn_api(cx, move |c| api::update_workspace(c, &ws, &name), |this: &mut Self, res, cx| {
            if let Err(err) = res {
                toast::error(cx, err.message);
            }
            toast::success(cx, "Workspace renamed");
            this.reload_shell(cx);
        });
    }

    fn delete_workspace(&mut self, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace(cx) else { return };
        let me = cx.entity().downgrade();
        let name = workspace.name.clone();
        dialog::prompt(cx, format!("Type \"{name}\" to delete this workspace and everything in it."), "", move |typed, _, cx| {
            if typed != name {
                return;
            }
            let _ = me.update(cx, |this, cx| {
                let ws = this.workspace_id.clone();
                ui::spawn_api(cx, move |c| api::remove_workspace(c, &ws), |_: &mut Self, res, cx| {
                    if let Err(err) = res {
                        toast::error(cx, err.message);
                    }
                    ui::with_root(cx, |app, window, cx| {
                        app.forget_last_workspace();
                        app.navigate(Route::Home { choose: true }, window, cx);
                    });
                });
            });
        });
    }

    // ---- files -------------------------------------------------------------------------------

    fn upload(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: None });
        let ws = self.workspace_id.clone();
        let api = ui::client(cx);
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let _ = this.update(cx, |this, cx| {
                this.uploading = true;
                cx.notify();
            });
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
            let file_name = name.clone();
            let result = cx
                .background_spawn(async move {
                    let bytes = std::fs::read(&path).map_err(|e| crate::api::ApiError { status: 0, code: "read".into(), message: e.to_string(), details: None })?;
                    api::upload_file(&api, &ws, &name, mime_for(&name), &bytes, &|_| {})
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.uploading = false;
                match result {
                    Ok(_) => {
                        toast::success(cx, format!("Uploaded {file_name}"));
                        this.load_tab(Tab::Files, cx);
                    }
                    Err(err) => toast::error(cx, err.message),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn download(&mut self, f: &FileRecord, cx: &mut Context<Self>) {
        let id = f.id.clone();
        ui::spawn_api(cx, move |c| api::download_file(c, &id).map(|d| c.url(&d.url)), |_: &mut Self, res, cx| match res {
            Ok(url) => cx.open_url(&url),
            Err(err) => toast::error(cx, err.message),
        });
    }

    fn delete_file(&mut self, f: &FileRecord, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        let id = f.id.clone();
        dialog::confirm(cx, format!("Delete {}?", f.name), "Delete", true, move |_, cx| {
            let _ = me.update(cx, |_, cx| {
                ui::spawn_api(cx, move |c| api::remove_file(c, &id), |this: &mut Self, res, cx| {
                    if let Err(err) = res {
                        toast::error(cx, err.message);
                    }
                    this.load_tab(Tab::Files, cx);
                });
            });
        });
    }

    // ---- account -----------------------------------------------------------------------------

    pub fn save_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = ui::value(&self.profile_name, cx);
        let current = ui::value(&self.current_password, cx);
        let new = ui::value(&self.new_password, cx);
        if !new.is_empty() && new.chars().count() < 8 {
            toast::error(cx, "Use at least 8 characters for the new password.");
            return;
        }
        let passwords = if new.is_empty() { None } else { Some((current, new)) };
        let name = if name.is_empty() { None } else { Some(name) };
        ui::spawn_api_in(window, cx, move |c| api::update_me(c, name, passwords), |this: &mut Self, res, window, cx| match res {
            Ok(user) => {
                ui::with_root(cx, move |app, _, cx| app.set_user(user, cx));
                ui::set_value(&this.current_password, "", window, cx);
                ui::set_value(&this.new_password, "", window, cx);
                toast::success(cx, "Account updated");
            }
            Err(err) => toast::error(cx, err.message),
        });
    }

    // ---- rendering ---------------------------------------------------------------------------

    fn role_options(is_owner: bool) -> Vec<(String, String)> {
        ROLES.iter().filter(|r| **r != Role::Owner || is_owner).map(|r| (r.as_str().to_string(), r.as_str().to_string())).collect()
    }

    fn toggle_open(&mut self, key: String, cx: &mut Context<Self>) {
        self.open = if self.open.as_deref() == Some(key.as_str()) { None } else { Some(key) };
        cx.notify();
    }

    fn members_tab(&self, role: Option<Role>, cx: &mut Context<Self>) -> Div {
        let p = *cx.look();
        let is_admin = has_role(role, Role::Admin);
        let is_owner = role == Some(Role::Owner);
        let me_id = ui::session(cx).user.map(|u| u.id).unwrap_or_default();
        let me = cx.entity().downgrade();
        let invite_open = self.open.as_deref() == Some("invite-role");
        v_flex()
            .when(is_admin, |d| {
                let (m1, m2) = (me.clone(), me.clone());
                d.child(
                    h_flex()
                        .gap_2()
                        .mb_4()
                        .child(div().flex_1().child(ui::text_input(&self.invite_email)))
                        .child(ui::dropdown(
                            "invite-role",
                            &self.invite_role,
                            Self::role_options(is_owner),
                            invite_open,
                            move |_, cx| {
                                let _ = m1.update(cx, |this, cx| this.toggle_open("invite-role".into(), cx));
                            },
                            move |r, _, cx| {
                                let _ = m2.update(cx, |this, cx| {
                                    this.invite_role = r;
                                    this.open = None;
                                    cx.notify();
                                });
                            },
                            cx,
                        ))
                        .child(button("invite", "Invite").primary().on_click(cx.listener(|this, _, window, cx| this.invite(window, cx)))),
                )
            })
            .child(ui::row_line(cx).py(px(6.)).child(ui::th("Member", cx).flex_1()).child(ui::th("Role", cx).w(px(150.))).child(div().w(px(90.))))
            .children(self.members.iter().map(|m| {
                let is_me = m.user_id == me_id;
                let can_change = is_admin && !is_me && (m.role != Role::Owner || is_owner);
                let key = format!("role-{}", m.user_id);
                let open = self.open.as_deref() == Some(key.as_str());
                let (m1, m2) = (me.clone(), me.clone());
                let uid = m.user_id.clone();
                let member = m.clone();
                let role_cell: AnyElement = if can_change {
                    ui::dropdown(
                        key.clone(),
                        m.role.as_str(),
                        Self::role_options(is_owner),
                        open,
                        move |_, cx| {
                            let _ = m1.update(cx, |this, cx| this.toggle_open(key.clone(), cx));
                        },
                        move |r, _, cx| {
                            let _ = m2.update(cx, |this, cx| this.change_role(uid.clone(), r, cx));
                        },
                        cx,
                    )
                    .into_any_element()
                } else {
                    ui::tag(m.role.as_str(), cx).into_any_element()
                };
                let action: Option<AnyElement> = if is_me {
                    Some(button(SharedString::from(format!("leave-{}", m.user_id)), "Leave").small().on_click(cx.listener(move |this, _, _, cx| this.remove_member(&member, cx))).into_any_element())
                } else if is_admin && (m.role != Role::Owner || is_owner) {
                    Some(button(SharedString::from(format!("remove-{}", m.user_id)), "Remove").small().danger().on_click(cx.listener(move |this, _, _, cx| this.remove_member(&member, cx))).into_any_element())
                } else {
                    None
                };
                ui::row_line(cx)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(h_flex().gap_1().child(div().font_weight(FontWeight::MEDIUM).child(m.name.clone().unwrap_or(m.email.clone()))).when(is_me, |d| d.child(div().text_color(p.ink_faint).child("(you)"))))
                            .child(div().text_size(px(12.)).text_color(p.ink_faint).child(m.email.clone())),
                    )
                    .child(div().w(px(150.)).child(role_cell))
                    .child(h_flex().w(px(90.)).justify_end().children(action))
            }))
    }

    fn general_tab(&self, workspace: &Workspace, role: Option<Role>, cx: &mut Context<Self>) -> Div {
        let p = *cx.look();
        let is_admin = has_role(role, Role::Admin);
        let card = || v_flex().gap(px(10.)).p_4().px_5().mb_4().rounded(px(10.)).bg(p.sidebar).border_1().border_color(p.line);
        v_flex()
            .child(
                card()
                    .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child("Workspace name"))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().flex_1().child(ui::text_input(&self.ws_name).disabled(!is_admin)))
                            .when(is_admin, |d| d.child(button("save-ws", "Save").primary().on_click(cx.listener(|this, _, _, cx| this.rename_workspace(cx))))),
                    )
                    .child(div().text_size(px(12.)).text_color(p.ink_faint).child(format!("Slug: {}", workspace.slug))),
            )
            .when(role == Some(Role::Owner), |d| {
                d.child(
                    card()
                        .border_color(p.danger.opacity(0.3))
                        .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child("Danger zone"))
                        .child(ui::muted("Deleting the workspace removes all pages, databases and files for every member.", cx).text_size(px(14.)))
                        .child(h_flex().child(button("delete-ws", "Delete workspace").danger().on_click(cx.listener(|this, _, _, cx| this.delete_workspace(cx))))),
                )
            })
    }

    fn files_tab(&self, role: Option<Role>, cx: &mut Context<Self>) -> Div {
        let can_upload = has_role(role, Role::Editor);
        v_flex()
            .when(can_upload, |d| d.child(h_flex().mb_4().child(button("upload", if self.uploading { "Uploading…" } else { "Upload file" }).primary().disabled(self.uploading).on_click(cx.listener(|this, _, _, cx| this.upload(cx))))))
            .child(
                ui::row_line(cx)
                    .py(px(6.))
                    .child(ui::th("Name", cx).flex_1())
                    .child(ui::th("Type", cx).w(px(150.)))
                    .child(ui::th("Size", cx).w(px(80.)))
                    .child(ui::th("Uploaded", cx).w(px(100.)))
                    .child(div().w(px(150.))),
            )
            .map(|d| {
                if self.files.is_empty() {
                    d.child(ui::row_line(cx).child(ui::faint("No files uploaded yet.", cx)))
                } else {
                    d.children(self.files.iter().map(|f| {
                        let (f1, f2) = (f.clone(), f.clone());
                        ui::row_line(cx)
                            .child(div().flex_1().min_w_0().truncate().child(f.name.clone()))
                            .child(ui::faint(f.mime.clone(), cx).w(px(150.)).truncate())
                            .child(div().w(px(80.)).child(size(f.size)))
                            .child(ui::faint(ui::local_date(&f.created_at), cx).w(px(100.)))
                            .child(
                                h_flex()
                                    .w(px(150.))
                                    .gap_1()
                                    .justify_end()
                                    .child(button(SharedString::from(format!("dl-{}", f.id)), "Download").small().on_click(cx.listener(move |this, _, _, cx| this.download(&f1, cx))))
                                    .when(can_upload, |d| d.child(button(SharedString::from(format!("rm-{}", f.id)), "Delete").small().danger().on_click(cx.listener(move |this, _, _, cx| this.delete_file(&f2, cx))))),
                            )
                    }))
                }
            })
    }

    fn audit_tab(&self, cx: &mut Context<Self>) -> Div {
        let p = *cx.look();
        v_flex()
            .child(ui::row_line(cx).py(px(6.)).child(ui::th("When", cx).w(px(170.))).child(ui::th("Who", cx).w(px(180.))).child(ui::th("What", cx).flex_1()))
            .map(|d| {
                if self.audit.is_empty() {
                    d.child(ui::row_line(cx).child(ui::faint("No activity yet.", cx)))
                } else {
                    d.children(self.audit.iter().map(|e| {
                        ui::row_line(cx)
                            .child(ui::faint(ui::local_datetime(&e.created_at), cx).w(px(170.)))
                            .child(div().w(px(180.)).truncate().child(e.actor_name.clone().or(e.actor_email.clone()).unwrap_or("system".into())))
                            .child(div().flex_1().min_w_0().child(div().px_1().rounded(px(4.)).bg(p.code_bg).font_family(p.mono_font).text_size(px(13.)).child(describe(e))))
                    }))
                }
            })
    }

    fn account_tab(&self, cx: &mut Context<Self>) -> Div {
        let p = *cx.look();
        let email = ui::session(cx).user.map(|u| u.email).unwrap_or_default();
        v_flex().p_4().px_5().rounded(px(10.)).bg(p.sidebar).border_1().border_color(p.line).child(
            v_flex()
                .max_w(px(420.))
                .gap(px(10.))
                .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child("Profile"))
                .child(ui::field("Name", ui::text_input(&self.profile_name), cx))
                .child(ui::field("Email", div().px_3().py_1p5().rounded(px(6.)).border_1().border_color(p.line).text_color(p.ink_faint).child(email), cx))
                .child(div().pt_2().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child("Change password"))
                .child(ui::field("Current password", ui::text_input(&self.current_password).mask_toggle(), cx))
                .child(ui::field("New password", ui::text_input(&self.new_password).mask_toggle(), cx))
                .child(h_flex().child(button("save-profile", "Save").primary().on_click(cx.listener(|this, _, window, cx| this.save_profile(window, cx))))),
        )
    }
}

/// `describe(e)`: action plus the first of title/name/email/role in the metadata.
pub fn describe(e: &AuditEvent) -> String {
    let meta = &e.metadata;
    let detail = ["title", "name", "email", "role"].iter().find_map(|k| meta.get(*k).filter(|v| !v.is_null()).map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()))).unwrap_or_default();
    if detail.is_empty() { e.action.clone() } else { format!("{} · {detail}", e.action) }
}

pub fn size(n: i64) -> String {
    let n = n as f64;
    if n < 1024. {
        format!("{n} B")
    } else if n < 1024. * 1024. {
        format!("{:.1} KB", n / 1024.)
    } else {
        format!("{:.1} MB", n / (1024. * 1024.))
    }
}

/// `file.type || "application/octet-stream"`, from the extension.
fn mime_for(name: &str) -> &'static str {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "txt" => "text/plain",
        "md" => "text/markdown",
        "csv" => "text/csv",
        "json" => "application/json",
        "zip" => "application/zip",
        "wasm" => "application/wasm",
        "mp4" => "video/mp4",
        "mp3" => "audio/mpeg",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        _ => "application/octet-stream",
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let workspace = self.workspace(cx);
        let role = workspace.as_ref().map(|w| w.role);
        let is_admin = has_role(role, Role::Admin);
        if !self.initialized {
            if let Some(ws) = &workspace {
                ui::set_value(&self.ws_name, &ws.name, window, cx);
                let name = ui::session(cx).user.and_then(|u| u.name).unwrap_or_default();
                ui::set_value(&self.profile_name, &name, window, cx);
                self.initialized = true;
            }
        }
        if self.tab == Tab::Plugins && is_admin && self.plugins.is_none() {
            let ws = self.workspace_id.clone();
            self.plugins = Some(cx.new(|cx| PluginsPanel::new(ws, window, cx)));
        }
        let me = cx.entity().downgrade();
        let tabs: Vec<(Tab, &'static str)> = TABS.iter().filter(|(_, _, admin)| !admin || is_admin).map(|(t, l, _)| (*t, *l)).collect();
        let body: AnyElement = match (self.tab, &workspace) {
            (Tab::Members, _) => self.members_tab(role, cx).into_any_element(),
            (Tab::General, Some(ws)) => self.general_tab(ws, role, cx).into_any_element(),
            (Tab::Files, _) => self.files_tab(role, cx).into_any_element(),
            (Tab::Audit, _) if is_admin => self.audit_tab(cx).into_any_element(),
            (Tab::Plugins, _) if is_admin => self.plugins.clone().map(|p| p.into_any_element()).unwrap_or_else(|| div().into_any_element()),
            (Tab::Account, _) => self.account_tab(cx).into_any_element(),
            _ => div().into_any_element(),
        };
        div().id("settings-scroll").size_full().overflow_y_scroll().child(
            v_flex()
                .max_w(px(860.))
                .mx_auto()
                .px(px(48.))
                .py(px(56.))
                .child(ui::heading("Settings", 30., cx))
                .child(
                    div().mt_4().mb_5().child(ui::tabs("settings-tab", &tabs, self.tab, move |t, _, cx| {
                        let _ = me.update(cx, |this, cx| this.set_tab(t, cx));
                    }, cx)),
                )
                .child(body),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{AuditEvent, describe, size};
    use serde_json::json;

    #[test]
    fn sizes_like_the_web() {
        assert_eq!(size(512), "512 B");
        assert_eq!(size(2048), "2.0 KB");
        assert_eq!(size(3 * 1024 * 1024), "3.0 MB");
    }

    #[test]
    fn describes_audit_events() {
        let e: AuditEvent = serde_json::from_value(json!({ "id": "1", "action": "page.create", "metadata": { "title": "Plan" }, "createdAt": "2026-01-01T00:00:00.000Z" })).unwrap();
        assert_eq!(describe(&e), "page.create · Plan");
        let e: AuditEvent = serde_json::from_value(json!({ "id": "1", "action": "auth.login", "metadata": {}, "createdAt": "2026-01-01T00:00:00.000Z" })).unwrap();
        assert_eq!(describe(&e), "auth.login");
    }
}
