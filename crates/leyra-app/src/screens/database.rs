//! Port of routes/(app)/w/[workspaceId]/db/[dbId]/+page.svelte: the database name (rename with a
//! 400 ms debounce) and "Delete database".
//!
//! PHASE 2 SLOT: `DatabaseSurface` (table/board/gallery views, properties, entries, automations)
//! goes where `surface_slot` draws its placeholder.

use std::time::Duration;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use leyra_shared::roles::{Role, can_edit};
use serde_json::json;

use crate::api::{self, DatabaseDetail};
use crate::app::{Route, WsView};
use crate::screens::workspace::WorkspaceView;
use crate::style::LookExt as _;
use crate::ui::{self, button, dialog, toast};

pub struct DatabaseView {
    shell: WeakEntity<WorkspaceView>,
    pub workspace_id: String,
    pub db_id: String,
    pub detail: Option<DatabaseDetail>,
    pub name: Entity<InputState>,
    role: Option<Role>,
    suppress: bool,
    rename_task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl DatabaseView {
    pub fn new(shell: WeakEntity<WorkspaceView>, workspace_id: String, db_id: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Untitled database"));
        let subs = vec![cx.subscribe_in(&name, window, |this: &mut Self, _, ev: &InputEvent, _, cx| {
            if let InputEvent::Change = ev {
                if !this.suppress {
                    this.rename(cx);
                }
            }
        })];
        let mut this = DatabaseView { shell, workspace_id, db_id, detail: None, name, role: None, suppress: false, rename_task: None, _subs: subs };
        this.load(window, cx);
        this
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.db_id.clone();
        ui::spawn_api_in(window, cx, move |c| api::database(c, &id), |this: &mut Self, res, window, cx| {
            match res {
                Ok(detail) => {
                    this.role = Some(detail.role);
                    let name = detail.database.name.clone();
                    this.detail = Some(detail);
                    this.set_name(&name, window, cx);
                }
                // PHASE: the Rust server has no /databases routes yet; use the workspace tree.
                Err(err) if err.status == 404 && err.message == "route not found" => {
                    if let Some(shell) = this.shell.upgrade() {
                        let shell = shell.read(cx);
                        this.role = shell.role();
                        if let Some(db) = shell.databases().iter().find(|d| d.id == this.db_id) {
                            let name = db.name.clone();
                            this.set_name(&name, window, cx);
                        }
                    }
                }
                Err(err) => toast::error(cx, err.message),
            }
            cx.notify();
        });
    }

    fn set_name(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.suppress = true;
        ui::set_value(&self.name, name, window, cx);
        self.suppress = false;
    }

    pub fn title(&self) -> String {
        self.detail.as_ref().map(|d| d.database.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| "Database".into())
    }

    fn editable(&self) -> bool {
        can_edit(self.role)
    }

    fn rename(&mut self, cx: &mut Context<Self>) {
        let name = ui::value(&self.name, cx);
        let id = self.db_id.clone();
        self.rename_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(400)).await;
            let _ = this.update(cx, |_, cx| {
                ui::spawn_api(cx, move |c| api::update_database(c, &id, json!({ "name": name })), |this: &mut Self, res, cx| {
                    if let Err(err) = res {
                        toast::error(cx, err.message);
                    }
                    let shell = this.shell.clone();
                    cx.defer(move |cx| {
                        let _ = shell.update(cx, |s, cx| s.reload(cx));
                    });
                });
            });
        }));
    }

    fn remove(&mut self, cx: &mut Context<Self>) {
        let name = ui::value(&self.name, cx);
        let me = cx.entity().downgrade();
        dialog::confirm(cx, format!("Delete database \"{name}\" and all its entries? This cannot be undone."), "Delete", true, move |_, cx| {
            let _ = me.update(cx, |this, cx| {
                let id = this.db_id.clone();
                ui::spawn_api(cx, move |c| api::remove_database(c, &id), |this: &mut Self, res, cx| {
                    if let Err(err) = res {
                        toast::error(cx, err.message);
                    }
                    let shell = this.shell.clone();
                    cx.defer(move |cx| {
                        let _ = shell.update(cx, |s, cx| s.reload(cx));
                    });
                    ui::navigate(cx, Route::Workspace { id: this.workspace_id.clone(), view: WsView::Home });
                });
            });
        });
    }

    /// PHASE 2: replace with DatabaseSurface.
    fn surface_slot(&self, cx: &App) -> impl IntoElement {
        let p = *cx.look();
        let name = Some(ui::value(&self.name, cx)).filter(|n| !n.is_empty()).unwrap_or_else(|| "Untitled database".into());
        v_flex()
            .p_5()
            .gap_1()
            .rounded(px(10.))
            .border_1()
            .border_dashed()
            .border_color(p.line)
            .text_size(px(14.))
            .text_color(p.ink_faint)
            .child(div().text_color(p.ink_soft).font_weight(FontWeight::MEDIUM).child(format!("Database placeholder · {name}")))
            .child("Table, board and gallery views arrive in the next phase.")
    }
}

impl Render for DatabaseView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        let editable = self.editable();
        let icon = self.detail.as_ref().and_then(|d| d.database.icon.clone()).unwrap_or("▦".into());
        div().id("db-scroll").size_full().overflow_y_scroll().child(
            v_flex()
                .max_w(px(1400.))
                .px(px(56.))
                .pt(px(48.))
                .pb(px(80.))
                .child(
                    h_flex()
                        .gap(px(10.))
                        .mb_4()
                        .child(div().text_size(px(34.)).child(icon))
                        .child(div().flex_1().ml(px(-10.)).child(ui::text_input(&self.name).appearance(false).disabled(!editable).text_size(px(34.)).line_height(px(44.)).h(px(50.)).font_weight(FontWeight::BOLD).font_family(p.title_font)))
                        .when(editable, |d| d.child(button("delete-db", "Delete database").ghost().danger().small().on_click(cx.listener(|this, _, _, cx| this.remove(cx))))),
                )
                .child(self.surface_slot(cx)),
        )
    }
}
