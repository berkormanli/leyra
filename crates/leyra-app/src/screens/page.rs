//! Port of routes/(app)/w/[workspaceId]/p/[pageId]/+page.svelte (+page.ts): top bar with
//! breadcrumbs, presence, Share and the page menu; the page head (icon, title); the history and
//! share panels.
//!
//! The block editor (src/editor) sits under the head and reports sync status/peers back through
//! `set_status` / `set_peers` (the Presence inputs), like `<Editor onStatus onPeers onMetaChanged>`.

use std::time::Duration;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{Icon, IconName, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use leyra_shared::roles::{Role, can_edit, has_role};
use serde_json::json;

use crate::api::{self, Grant, Page, PageVersion};
use crate::app::{Route, WsView};
use crate::editor::{Editor, EditorEvent};
use crate::screens::presence::{self, Peer, SyncStatus};
use crate::screens::workspace::{WorkspaceView, ancestors};
use crate::style::LookExt as _;
use crate::ui::icons::Lucide;
use crate::ui::{self, button, dialog, toast};

const ICONS: [&str; 12] = ["📄", "📝", "📌", "🎯", "🚀", "💡", "📚", "🗓️", "✅", "🛠️", "🎨", "📈"];

/// New pages are stored as "Untitled"; show that as a placeholder instead of real text.
fn display_title(t: &str) -> String {
    if t == "Untitled" { String::new() } else { t.to_string() }
}

pub struct PageView {
    shell: WeakEntity<WorkspaceView>,
    pub workspace_id: String,
    pub page_id: String,
    pub page: Option<Page>,
    pub not_found: bool,
    pub title: Entity<InputState>,
    pub icon: Option<String>,
    pub status: SyncStatus,
    pub peers: Vec<Peer>,
    pub editor: Option<Entity<Editor>>,
    menu_open: bool,
    pub history_open: bool,
    pub versions: Vec<PageVersion>,
    preview: Option<(String, String)>,
    pub share_open: bool,
    share_email: Entity<InputState>,
    share_role: String,
    role_open: bool,
    pub grants: Vec<Grant>,
    title_task: Option<Task<()>>,
    suppress: bool,
    _subs: Vec<Subscription>,
}

impl PageView {
    pub fn new(shell: WeakEntity<WorkspaceView>, workspace_id: String, page_id: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("Untitled"));
        let share_email = ui::input_state("Email", window, cx);
        let subs = vec![
            cx.subscribe_in(&title, window, |this: &mut Self, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change if !this.suppress => this.save_title(window, cx),
                // Enter moves into the editor's first block.
                InputEvent::PressEnter { .. } => match this.editor.clone() {
                    Some(editor) => editor.update(cx, |e, cx| e.focus_first(window, cx)),
                    None => window.blur(cx),
                },
                _ => {}
            }),
            cx.subscribe_in(&share_email, window, |this: &mut Self, _, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.share(window, cx);
                }
            }),
        ];
        let mut this = PageView {
            shell,
            workspace_id,
            page_id,
            page: None,
            not_found: false,
            title,
            icon: None,
            status: SyncStatus::Connecting,
            peers: vec![],
            editor: None,
            menu_open: false,
            history_open: false,
            versions: vec![],
            preview: None,
            share_open: false,
            share_email,
            share_role: "editor".into(),
            role_open: false,
            grants: vec![],
            title_task: None,
            suppress: false,
            _subs: subs,
        };
        this.load(window, cx);
        this
    }

    /// +page.ts: `withOfflineCache("page:<id>", pagesApi.get)`, 404/403 → "Page not found".
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.page_id.clone();
        let Some(cache) = ui::with_cache(cx) else { return };
        ui::spawn_api_in(window, cx, move |c| cache.with_offline(&format!("page:{id}"), || api::page(c, &id)), |this: &mut Self, res, window, cx| {
            match res {
                Ok((page, _)) => this.set_page(page, window, cx),
                // PHASE: the Rust server has no /pages routes yet ("route not found"); show the
                // page from the workspace tree meanwhile. Remove once routes/pages.rs lands.
                Err(err) if err.status == 404 && err.message == "route not found" => match this.from_tree(cx) {
                    Some(page) => this.set_page(page, window, cx),
                    None => this.not_found = true,
                },
                Err(err) if err.status == 404 || err.status == 403 => this.not_found = true,
                Err(err) => toast::error(cx, err.message),
            }
            cx.notify();
        });
    }

    fn from_tree(&self, cx: &App) -> Option<Page> {
        let shell = self.shell.upgrade()?;
        let shell = shell.read(cx);
        let summary = shell.pages().iter().find(|p| p.id == self.page_id)?.clone();
        Some(Page { summary, role: shell.role()? })
    }

    fn set_page(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.icon = page.summary.icon.clone();
        let title = display_title(&page.summary.title);
        let fresh = page.summary.title == "Untitled";
        self.page = Some(page);
        self.suppress = true;
        ui::set_value(&self.title, &title, window, cx);
        self.suppress = false;
        self.ensure_editor(window, cx);
        // `autofocus={data.page.title === "Untitled"}`
        if fresh && self.editable() {
            self.title.update(cx, |s, cx| s.focus(window, cx));
        }
    }

    /// `readOnly={!editable || Boolean(archivedAt)}`
    fn read_only(&self) -> bool {
        !self.editable() || self.page.as_ref().is_some_and(|p| p.summary.archived_at.is_some())
    }

    fn ensure_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let read_only = self.read_only();
        if let Some(editor) = &self.editor {
            editor.update(cx, |e, cx| e.set_read_only(read_only, cx));
            return;
        }
        let (ws, id) = (self.workspace_id.clone(), self.page_id.clone());
        let editor = cx.new(|cx| Editor::new(ws, id, read_only, window, cx));
        self._subs.push(cx.subscribe_in(&editor, window, |this: &mut Self, _, ev: &EditorEvent, window, cx| match ev {
            EditorEvent::Status(status) => this.set_status((*status).into(), cx),
            EditorEvent::Peers(peers) => this.set_peers(peers.iter().map(Peer::from).collect(), cx),
            EditorEvent::MetaChanged => this.meta_changed(window, cx),
        }));
        self.editor = Some(editor);
    }

    /// `onMetaChanged`: another client renamed/moved/archived the page: refetch it (keep the
    /// title being typed) and the workspace tree.
    fn meta_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.page_id.clone();
        ui::spawn_api_in(window, cx, move |c| api::page(c, &id), |this: &mut Self, res, window, cx| {
            if let Ok(page) = res {
                if this.title.read(cx).focus_handle(cx).is_focused(window) {
                    this.icon = page.summary.icon.clone();
                    this.page = Some(page);
                    this.ensure_editor(window, cx);
                } else {
                    this.set_page(page, window, cx);
                }
            }
            cx.notify();
        });
        self.invalidate(cx);
    }

    pub fn role(&self) -> Option<Role> {
        self.page.as_ref().map(|p| p.role)
    }

    pub fn editable(&self) -> bool {
        can_edit(self.role())
    }

    fn is_admin(&self) -> bool {
        has_role(self.role(), Role::Admin)
    }

    pub fn title_text(&self, cx: &App) -> String {
        ui::value(&self.title, cx)
    }

    pub fn display_title_or_untitled(&self) -> String {
        // Window titles read this during the root's render; the input may be mid-update, so use
        // the loaded page title.
        self.page.as_ref().map(|p| display_title(&p.summary.title)).filter(|t| !t.is_empty()).unwrap_or_else(|| "Untitled".into())
    }

    /// Debounced rename (400 ms), then `invalidateAll`.
    fn save_title(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let title = self.title_text(cx);
        let id = self.page_id.clone();
        self.title_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(400)).await;
            let _ = this.update(cx, |_, cx| {
                ui::spawn_api(cx, move |c| api::update_page(c, &id, json!({ "title": title })), |this: &mut Self, res, cx| match res {
                    Ok(summary) => {
                        if let Some(page) = &mut this.page {
                            page.summary.title = summary.title;
                        }
                        this.invalidate(cx);
                    }
                    Err(err) => toast::error(cx, err.message),
                });
            });
        }));
    }

    fn invalidate(&self, cx: &mut App) {
        let shell = self.shell.clone();
        cx.defer(move |cx| {
            let _ = shell.update(cx, |s, cx| s.reload(cx));
        });
    }

    pub fn set_icon(&mut self, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        let current = self.icon.clone().unwrap_or("📄".into());
        dialog::prompt(cx, format!("Page icon (emoji). Suggestions: {}", ICONS.join(" ")), current, move |choice, _, cx| {
            let icon: String = choice.trim().chars().take(8).collect();
            let icon = if icon.is_empty() { None } else { Some(icon) };
            let _ = me.update(cx, |this, cx| {
                this.icon = icon.clone();
                let id = this.page_id.clone();
                ui::spawn_api(cx, move |c| api::update_page(c, &id, json!({ "icon": icon })), |this: &mut Self, res, cx| {
                    if let Err(err) = res {
                        toast::error(cx, err.message);
                    }
                    this.invalidate(cx);
                });
                cx.notify();
            });
        });
    }

    fn export_markdown(&mut self, cx: &mut Context<Self>) {
        self.menu_open = false;
        let id = self.page_id.clone();
        let name = format!("{}.md", Some(self.title_text(cx)).filter(|t| !t.is_empty()).unwrap_or_else(|| "page".into()));
        let dir = dirs::download_dir().or_else(dirs::home_dir).unwrap_or_default();
        let path = cx.prompt_for_new_path(&dir, Some(&name));
        ui::spawn_api(cx, move |c| api::export_markdown(c, &id), move |_: &mut Self, res, cx| match res {
            Ok(markdown) => {
                cx.spawn(async move |_, cx| {
                    if let Ok(Ok(Some(path))) = path.await {
                        let ok = std::fs::write(&path, markdown).is_ok();
                        let _ = cx.update(|cx| if !ok { toast::error(cx, "Export failed") });
                    }
                })
                .detach();
            }
            Err(_) => toast::error(cx, "Export failed"),
        });
        cx.notify();
    }

    pub fn open_history(&mut self, cx: &mut Context<Self>) {
        self.menu_open = false;
        self.history_open = true;
        self.share_open = false;
        let id = self.page_id.clone();
        ui::spawn_api(cx, move |c| api::versions(c, &id).unwrap_or_default(), |this: &mut Self, v, cx| {
            this.versions = v;
            cx.notify();
        });
        cx.notify();
    }

    fn save_version(&mut self, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        let id = self.page_id.clone();
        dialog::prompt(cx, "Name this version (optional)", "", move |label, _, cx| {
            let _ = me.update(cx, |_, cx| {
                ui::spawn_api(
                    cx,
                    move |c| {
                        let saved = api::save_version(c, &id, Some(label.as_str()).filter(|l| !l.is_empty()));
                        (saved, api::versions(c, &id))
                    },
                    |this: &mut Self, (saved, list), cx| {
                        if let Err(err) = saved {
                            toast::error(cx, err.message);
                        }
                        if let Ok(list) = list {
                            this.versions = list;
                        }
                        cx.notify();
                    },
                );
            });
        });
    }

    fn show_version(&mut self, v: &PageVersion, cx: &mut Context<Self>) {
        let (id, vid) = (self.page_id.clone(), v.id.clone());
        ui::spawn_api(cx, move |c| api::version(c, &id, &vid), |this: &mut Self, res, cx| match res {
            Ok(detail) => {
                this.preview = Some((detail.id, detail.plaintext.unwrap_or_default()));
                cx.notify();
            }
            Err(err) => toast::error(cx, err.message),
        });
    }

    fn restore(&mut self, version_id: String, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        let id = self.page_id.clone();
        dialog::confirm(cx, "Restore this version? Current content will be replaced (you can restore it again from history).", "Restore", false, move |_, cx| {
            let _ = me.update(cx, |_, cx| {
                ui::spawn_api(cx, move |c| api::restore_version(c, &id, &version_id), |this: &mut Self, res, cx| {
                    if let Err(err) = res {
                        toast::error(cx, err.message);
                    }
                    toast::success(cx, "Version restored");
                    this.preview = None;
                    this.history_open = false;
                    cx.notify();
                });
            });
        });
    }

    fn save_template(&mut self, cx: &mut Context<Self>) {
        self.menu_open = false;
        let me = cx.entity().downgrade();
        let (ws, id) = (self.workspace_id.clone(), self.page_id.clone());
        let current = Some(self.title_text(cx)).filter(|t| !t.is_empty()).unwrap_or_else(|| "Untitled".into());
        dialog::prompt(cx, "Template name", current, move |name, _, cx| {
            if name.is_empty() {
                return;
            }
            let _ = me.update(cx, |_, cx| {
                ui::spawn_api(cx, move |c| api::save_template(c, &ws, &id, &name, ""), |_: &mut Self, res, cx| match res {
                    Ok(_) => toast::success(cx, "Saved as template"),
                    Err(err) => toast::error(cx, err.message),
                });
            });
        });
        cx.notify();
    }

    pub fn open_share(&mut self, cx: &mut Context<Self>) {
        self.menu_open = false;
        self.share_open = true;
        self.history_open = false;
        let id = self.page_id.clone();
        ui::spawn_api(cx, move |c| api::page_permissions(c, &id).unwrap_or_default(), |this: &mut Self, g, cx| {
            this.grants = g;
            cx.notify();
        });
        cx.notify();
    }

    fn share(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let email = ui::value(&self.share_email, cx).trim().to_string();
        if email.is_empty() {
            return;
        }
        let (id, role) = (self.page_id.clone(), self.share_role.clone());
        ui::spawn_api_in(
            window,
            cx,
            move |c| api::grant_page(c, &id, &email, &role).and_then(|_| api::page_permissions(c, &id)),
            |this: &mut Self, res, window, cx| match res {
                Ok(grants) => {
                    ui::set_value(&this.share_email, "", window, cx);
                    this.grants = grants;
                    toast::success(cx, "Access granted");
                    cx.notify();
                }
                Err(err) => toast::error(cx, err.message),
            },
        );
    }

    fn revoke(&mut self, user_id: String, cx: &mut Context<Self>) {
        let id = self.page_id.clone();
        let uid = user_id.clone();
        ui::spawn_api(cx, move |c| api::revoke_page(c, &id, &uid), move |this: &mut Self, res, cx| {
            if let Err(err) = res {
                toast::error(cx, err.message);
            }
            this.grants.retain(|g| g.user_id != user_id);
            cx.notify();
        });
    }

    fn trash(&mut self, cx: &mut Context<Self>) {
        self.menu_open = false;
        let id = self.page_id.clone();
        let ws = self.workspace_id.clone();
        ui::spawn_api(cx, move |c| api::archive_page(c, &id), move |this: &mut Self, res, cx| {
            if let Err(err) = res {
                toast::error(cx, err.message);
            }
            toast::info(cx, "Moved to trash");
            this.invalidate(cx);
            ui::navigate(cx, Route::Workspace { id: ws.clone(), view: WsView::Home });
        });
    }

    /// From the editor: connection status and peers for Presence.
    pub fn set_status(&mut self, status: SyncStatus, cx: &mut Context<Self>) {
        self.status = status;
        cx.notify();
    }

    pub fn set_peers(&mut self, peers: Vec<Peer>, cx: &mut Context<Self>) {
        self.peers = peers;
        cx.notify();
    }

    // ---- rendering ---------------------------------------------------------------------------

    fn top_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        let pages = self.shell.upgrade().map(|s| s.read(cx).pages().to_vec()).unwrap_or_default();
        let mut crumbs = ancestors(&pages, &self.page_id);
        crumbs.pop();
        let title = self.title_text(cx);
        let icon = self.icon.clone().unwrap_or_default();
        let archived = self.page.as_ref().is_some_and(|p| p.summary.archived_at.is_some());
        let editable = self.editable();
        h_flex()
            .flex_none()
            .justify_between()
            .min_h(px(44.))
            .pl_4()
            .pr_3()
            .py(px(6.))
            .bg(p.paper)
            .child(
                h_flex()
                    .min_w_0()
                    .gap_1()
                    .text_size(px(14.))
                    .overflow_hidden()
                    .children(crumbs.into_iter().enumerate().map(|(ix, c)| {
                        let id = c.id.clone();
                        h_flex()
                            .flex_none()
                            .gap_1()
                            .child(
                                div()
                                    .id(("crumb", ix))
                                    .px_1()
                                    .py_0p5()
                                    .rounded(px(4.))
                                    .text_color(p.ink_soft)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(p.hover))
                                    .child(format!("{} {}", c.icon.unwrap_or_default(), if c.title.is_empty() { "Untitled".into() } else { c.title }).trim().to_string())
                                    .on_click(cx.listener(move |this, _, _, cx| ui::navigate(cx, Route::Workspace { id: this.workspace_id.clone(), view: WsView::Page(id.clone()) }))),
                            )
                            .child(div().text_color(p.ink_faint).child("/"))
                    }))
                    .child(div().px_1().truncate().child(format!("{icon} {}", if title.is_empty() { "Untitled" } else { &title }).trim().to_string()))
                    .when(archived, |d| d.child(ui::tag("In trash", cx)))
                    .when(self.page.is_some() && !editable, |d| d.child(ui::tag("View only", cx))),
            )
            .child(
                h_flex()
                    .relative()
                    .flex_none()
                    .gap(px(6.))
                    .child(presence::render(&self.peers, self.status, cx))
                    .when(self.is_admin(), |d| d.child(button("share", "Share").ghost().small().on_click(cx.listener(|this, _, _, cx| this.open_share(cx)))))
                    .child(
                        button("page-menu", "").icon(Icon::new(IconName::Ellipsis)).ghost().small().on_click(cx.listener(|this, _, _, cx| {
                            this.menu_open = !this.menu_open;
                            cx.notify();
                        })),
                    )
                    .when(self.menu_open, |d| {
                        d.child(deferred(
                            anchored().anchor(Anchor::TopRight).snap_to_window_with_margin(px(8.)).child(
                                ui::popover(cx)
                                    .mt(px(34.))
                                    .w(px(220.))
                                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                        this.menu_open = false;
                                        cx.notify();
                                    }))
                                    .child(menu_row("m-history", Lucide::RotateCcwClock, "Page history", cx).on_click(cx.listener(|this, _, _, cx| this.open_history(cx))))
                                    .child(menu_row("m-export", Lucide::Download, "Export as Markdown", cx).on_click(cx.listener(|this, _, _, cx| this.export_markdown(cx))))
                                    .when(editable, |d| d.child(menu_row("m-template", Lucide::LayoutTemplate, "Save as template", cx).on_click(cx.listener(|this, _, _, cx| this.save_template(cx)))))
                                    .when(editable, |d| d.child(menu_row("m-trash", Lucide::Trash, "Move to trash", cx).text_color(p.danger).on_click(cx.listener(|this, _, _, cx| this.trash(cx))))),
                            ),
                        ))
                    }),
            )
    }

    fn editor_slot(&self) -> impl IntoElement {
        div().w_full().mt_2().children(self.editor.clone())
    }

    fn history_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.look();
        let editable = self.editable();
        let active = self.preview.as_ref().map(|(id, _)| id.clone());
        let content = v_flex()
            .gap(px(10.))
            .child(
                h_flex()
                    .justify_between()
                    .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child("Page history"))
                    .child(button("close-history", "").icon(Icon::new(IconName::Close)).ghost().small().on_click(cx.listener(|this, _, _, cx| {
                        this.history_open = false;
                        this.preview = None;
                        cx.notify();
                    }))),
            )
            .when(editable, |d| d.child(h_flex().child(button("save-version", "Save current version").small().on_click(cx.listener(|this, _, _, cx| this.save_version(cx))))))
            .child(v_flex().text_size(px(13.)).map(|d| {
                if self.versions.is_empty() {
                    d.child(ui::faint("No versions yet. Versions are recorded automatically while you edit.", cx))
                } else {
                    d.children(self.versions.iter().enumerate().map(|(ix, v)| {
                        let version = v.clone();
                        let on = active.as_deref() == Some(v.id.as_str());
                        ui::menu_item(("version", ix), ui::local_datetime(&v.created_at), cx)
                            .justify_between()
                            .when(on, |d| d.bg(p.selected))
                            .child(ui::faint(revision_label(&v.revision), cx))
                            .on_click(cx.listener(move |this, _, _, cx| this.show_version(&version, cx)))
                    }))
                }
            }))
            .when_some(self.preview.clone(), |d, (id, text)| {
                d.child(
                    v_flex()
                        .gap_2()
                        .child(
                            div()
                                .id("preview")
                                .max_h(px(320.))
                                .overflow_y_scroll()
                                .p(px(10.))
                                .rounded(px(6.))
                                .bg(p.code_bg)
                                .font_family(p.mono_font)
                                .text_size(px(13.))
                                .child(if text.is_empty() { "(empty)".to_string() } else { text }),
                        )
                        .when(editable, |d| d.child(h_flex().child(button("restore-version", "Restore this version").primary().small().on_click(cx.listener(move |this, _, _, cx| this.restore(id.clone(), cx)))))),
                )
            });
        ui::side_panel("history-panel", content, cx)
    }

    fn share_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.look();
        let title = Some(self.title_text(cx)).filter(|t| !t.is_empty()).unwrap_or_else(|| "Untitled".into());
        let me = cx.entity().downgrade();
        let me2 = me.clone();
        let roles = vec![("viewer".to_string(), "Can view".to_string()), ("editor".to_string(), "Can edit".to_string()), ("admin".to_string(), "Full access".to_string())];
        let content = v_flex()
            .gap(px(10.))
            .child(
                h_flex()
                    .justify_between()
                    .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(format!("Share “{title}”")))
                    .child(button("close-share", "").icon(Icon::new(IconName::Close)).ghost().small().on_click(cx.listener(|this, _, _, cx| {
                        this.share_open = false;
                        cx.notify();
                    }))),
            )
            .child(ui::faint("Give someone access to this page and its subpages without adding them to the workspace.", cx).text_size(px(14.)))
            .child(
                h_flex()
                    .gap(px(6.))
                    .child(div().flex_1().child(ui::text_input(&self.share_email)))
                    .child(ui::dropdown(
                        "share-role",
                        &self.share_role,
                        roles,
                        self.role_open,
                        move |_, cx| {
                            let _ = me.update(cx, |this, cx| {
                                this.role_open = !this.role_open;
                                cx.notify();
                            });
                        },
                        move |role, _, cx| {
                            let _ = me2.update(cx, |this, cx| {
                                this.share_role = role;
                                this.role_open = false;
                                cx.notify();
                            });
                        },
                        cx,
                    ))
                    .child(button("invite", "Invite").primary().on_click(cx.listener(|this, _, window, cx| this.share(window, cx)))),
            )
            .child(v_flex().text_size(px(13.)).children(self.grants.iter().enumerate().map(|(ix, g)| {
                let uid = g.user_id.clone();
                h_flex()
                    .gap_2()
                    .py_1()
                    .child(div().flex_1().truncate().child(g.name.clone().or(g.email.clone()).unwrap_or(g.user_id.clone())))
                    .child(ui::tag(g.role.clone(), cx))
                    .child(button(("revoke", ix), "Remove").ghost().small().on_click(cx.listener(move |this, _, _, cx| this.revoke(uid.clone(), cx))))
            })));
        let _ = p;
        ui::side_panel("share-panel", content, cx)
    }
}

fn menu_row(id: &'static str, icon: Lucide, label: &'static str, cx: &App) -> Stateful<Div> {
    let p = cx.look();
    ui::menu_item(id, "", cx).child(Icon::new(icon).size_4().text_color(p.ink_faint)).child(label)
}

fn revision_label(revision: &str) -> String {
    if !revision.is_empty() && revision.chars().all(|c| c.is_ascii_digit()) { format!("rev {revision}") } else { revision.to_string() }
}

impl Render for PageView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        if self.not_found {
            return v_flex().size_full().items_center().justify_center().gap_2().child(ui::heading("404", 30., cx)).child(ui::muted("Page not found", cx)).into_any_element();
        }
        let editable = self.editable();
        let icon = self.icon.clone();
        let head = v_flex()
            .mb_2()
            .map(|d| {
                if editable {
                    d.child(
                        div()
                            .id("page-icon")
                            .flex_none()
                            .self_start()
                            .mb_2()
                            .p_1()
                            .rounded(px(6.))
                            .text_size(px(56.))
                            .line_height(relative(1.))
                            .cursor_pointer()
                            .hover(|s| s.bg(p.hover))
                            .child(icon.clone().unwrap_or("📄".into()))
                            .on_click(cx.listener(|this, _, _, cx| this.set_icon(cx))),
                    )
                } else if let Some(icon) = icon.clone() {
                    d.child(div().mb_2().p_1().text_size(px(56.)).line_height(relative(1.)).child(icon))
                } else {
                    d
                }
            })
            .child(
                div().ml(px(-10.)).child(
                    ui::text_input(&self.title).appearance(false).disabled(!editable).text_size(px(40.)).line_height(px(52.)).h(px(58.)).font_weight(FontWeight::BOLD).font_family(p.title_font),
                ),
            );
        v_flex()
            .size_full()
            .relative()
            .child(self.top_bar(cx))
            .child(
                div()
                    .id("page-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(v_flex().max_w(px(760.)).mx_auto().px(px(72.)).pt(px(48.)).pb(px(120.)).when(self.page.is_some(), |d| d.child(head).child(self.editor_slot()))),
            )
            .when(self.history_open, |d| d.child(self.history_panel(cx)))
            .when(self.share_open, |d| d.child(self.share_panel(cx)))
            .into_any_element()
    }
}
