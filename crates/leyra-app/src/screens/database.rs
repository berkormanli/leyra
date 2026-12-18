//! Port of routes/(app)/w/[workspaceId]/db/[dbId]/+page.svelte: the database name (rename with a
//! 400 ms debounce), "Delete database", and the database surface below (`crate::database`).

use std::time::Duration;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use leyra_shared::roles::can_edit;
use serde_json::json;

use crate::api;
use crate::app::{Route, WsView};
use crate::database::{DatabaseSurface, SurfaceEvent, SurfaceOptions};
use crate::screens::workspace::WorkspaceView;
use crate::style::LookExt as _;
use crate::ui::{self, button, dialog, toast};

pub struct DatabaseView {
    shell: WeakEntity<WorkspaceView>,
    pub workspace_id: String,
    pub db_id: String,
    pub name: Entity<InputState>,
    pub surface: Entity<DatabaseSurface>,
    suppress: bool,
    rename_task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl DatabaseView {
    pub fn new(shell: WeakEntity<WorkspaceView>, workspace_id: String, db_id: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Untitled database"));
        let surface = {
            let (db, ws) = (db_id.clone(), workspace_id.clone());
            cx.new(|cx| DatabaseSurface::new(db, ws, SurfaceOptions::default(), window, cx))
        };
        let subs = vec![
            cx.subscribe_in(&name, window, |this: &mut Self, _, ev: &InputEvent, _, cx| {
                if let InputEvent::Change = ev {
                    if !this.suppress {
                        this.rename(cx);
                    }
                }
            }),
            // `onMeta`: take the name unless the user is typing in it.
            cx.subscribe_in(&surface, window, |this: &mut Self, surface, ev: &SurfaceEvent, window, cx| {
                if let SurfaceEvent::Meta = ev {
                    let name = surface.read(cx).detail.as_ref().map(|d| d.database.name.clone()).unwrap_or_default();
                    let typing = this.name.read(cx).focus_handle(cx).is_focused(window);
                    if !typing && ui::value(&this.name, cx) != name {
                        this.suppress = true;
                        ui::set_value(&this.name, &name, window, cx);
                        this.suppress = false;
                    }
                    cx.notify();
                }
            }),
        ];
        DatabaseView { shell, workspace_id, db_id, name, surface, suppress: false, rename_task: None, _subs: subs }
    }

    /// A `doc_changed` notice of the `db:<id>` room (wired by the sync client after merge).
    #[allow(dead_code)]
    pub fn on_remote_change(&mut self, reason: Option<&str>, entity_id: Option<&str>, cx: &mut Context<Self>) {
        self.surface.update(cx, |s, cx| s.on_remote_change(reason, entity_id, cx));
    }

    pub fn title(&self, cx: &App) -> String {
        Some(ui::value(&self.name, cx)).filter(|n| !n.is_empty()).unwrap_or_else(|| "Database".into())
    }

    fn editable(&self, cx: &App) -> bool {
        can_edit(self.surface.read(cx).detail.as_ref().map(|d| d.role))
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
}

impl Render for DatabaseView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        let editable = self.editable(cx);
        let icon = self.surface.read(cx).detail.as_ref().and_then(|d| d.database.icon.clone()).unwrap_or("▦".into());
        v_flex()
            .id("db-page")
            .size_full()
            .max_w(px(1400.))
            .px(px(56.))
            .pt(px(48.))
            .pb(px(24.))
            .child(
                h_flex()
                    .flex_none()
                    .gap(px(10.))
                    .mb_4()
                    .child(div().text_size(px(34.)).child(icon))
                    .child(div().flex_1().ml(px(-10.)).child(ui::text_input(&self.name).appearance(false).disabled(!editable).text_size(px(34.)).line_height(px(44.)).h(px(50.)).font_weight(FontWeight::BOLD).font_family(p.title_font)))
                    .when(editable, |d| d.child(button("delete-db", "Delete database").ghost().danger().small().on_click(cx.listener(|this, _, _, cx| this.remove(cx))))),
            )
            .child(div().flex_1().min_h_0().w_full().child(self.surface.clone()))
    }
}
