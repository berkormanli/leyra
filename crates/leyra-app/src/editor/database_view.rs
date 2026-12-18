//! The inline database block (blocks/DatabaseView.svelte): a picker to link or create a
//! database, then the database surface itself.
//!
//! HOOK: [`database_surface`] builds the inline surface for a linked database. It is a
//! placeholder until the database views (screens/database.rs + src/database/) land: replace its
//! body with the real `DatabaseSurface` (inline mode). It is called once per block and linked
//! database; the editor keeps the returned view across renders and drops it when the block goes.

use std::rc::Rc;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use leyra_shared::blocks::{BlockNode, props};
use serde_json::json;

use super::Editor;
use crate::api::{self, Database};
use crate::app::{Route, WsView};
use crate::style::LookExt as _;
use crate::ui::{self, button, toast};

/// What the inline surface gets (DatabaseSurface's `{dbId} {workspaceId} inline initialViewId
/// onViewChange`).
#[derive(Clone)]
#[allow(dead_code)] // read by the real database surface (the placeholder only shows ids)
pub struct DatabaseEmbed {
    pub workspace_id: String,
    pub db_id: String,
    /// The view the block remembers (`props.viewId`).
    pub view_id: Option<String>,
    pub read_only: bool,
    /// Call when the user picks another view: the block stores it (`rememberView`).
    pub on_view_change: Rc<dyn Fn(String, &mut Window, &mut App)>,
}

/// HOOK: the inline database surface for `args.db_id`, showing `args.view_id`.
pub fn database_surface(args: DatabaseEmbed, _window: &mut Window, cx: &mut App) -> AnyView {
    cx.new(|_| SurfacePlaceholder { args }).into()
}

struct SurfacePlaceholder {
    args: DatabaseEmbed,
}

impl Render for SurfacePlaceholder {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        v_flex()
            .p_4()
            .gap_1()
            .rounded(px(8.))
            .border_1()
            .border_dashed()
            .border_color(p.line)
            .text_size(px(13.))
            .text_color(p.ink_faint)
            .child(div().text_color(p.ink_soft).child("▦ Inline database"))
            .child(format!("Database {}{}", self.args.db_id, self.args.view_id.as_ref().map(|v| format!(" · view {v}")).unwrap_or_default()))
    }
}

/// Per-block state.
pub struct DbBlock {
    /// `None` until the workspace's databases are loaded (picker).
    pub databases: Option<Vec<Database>>,
    pub name: Entity<InputState>,
    /// (db id, surface) once linked.
    pub surface: Option<(String, AnyView)>,
    _sub: Subscription,
}

impl Editor {
    fn db_block(&mut self, block_id: &str, window: &mut Window, cx: &mut Context<Self>) -> &mut DbBlock {
        if !self.db_blocks.contains_key(block_id) {
            let name = ui::input_state("New database name", window, cx);
            let id = block_id.to_string();
            let sub = cx.subscribe_in(&name, window, move |this: &mut Self, _, ev: &InputEvent, _, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.create_database(&id, cx);
                }
            });
            self.db_blocks.insert(block_id.to_string(), DbBlock { databases: None, name, surface: None, _sub: sub });
        }
        self.db_blocks.get_mut(block_id).expect("just inserted")
    }

    fn load_databases(&mut self, block_id: &str, cx: &mut Context<Self>) {
        if self.workspace_id.is_empty() {
            return;
        }
        let (ws, id) = (self.workspace_id.clone(), block_id.to_string());
        ui::spawn_api(cx, move |c| api::databases(c, &ws).unwrap_or_default(), move |this: &mut Self, list, cx| {
            if let Some(b) = this.db_blocks.get_mut(&id) {
                b.databases = Some(list);
            }
            cx.notify();
        });
    }

    fn create_database(&mut self, block_id: &str, cx: &mut Context<Self>) {
        let Some(b) = self.db_blocks.get(block_id) else { return };
        let name = ui::value(&b.name, cx).trim().to_string();
        let name = if name.is_empty() { "Untitled database".to_string() } else { name };
        let (ws, id) = (self.workspace_id.clone(), block_id.to_string());
        ui::spawn_api(cx, move |c| api::create_database(c, &ws, &name), move |this: &mut Self, res, cx| match res {
            Ok(db) => this.update_props(&id, props(&[("dbId", json!(db.id))]), cx),
            Err(err) => toast::error(cx, err.message),
        });
    }

    pub(super) fn render_database_view(&mut self, block: &BlockNode, locked: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.look();
        let id = block.id.clone();
        let db_id = block.prop_str("dbId").unwrap_or_default().to_string();
        if !db_id.is_empty() {
            let view_id = block.prop_str("viewId").map(str::to_string);
            let needs_surface = self.db_block(&id, window, cx).surface.as_ref().is_none_or(|(d, _)| *d != db_id);
            if needs_surface {
                let me = cx.entity().downgrade();
                let (bid, did) = (id.clone(), db_id.clone());
                let args = DatabaseEmbed {
                    workspace_id: self.workspace_id.clone(),
                    db_id: db_id.clone(),
                    view_id,
                    read_only: locked,
                    on_view_change: Rc::new(move |view, _, cx| {
                        let (bid, did) = (bid.clone(), did.clone());
                        let _ = me.update(cx, |this, cx| {
                            if !this.locked() {
                                this.update_props(&bid, props(&[("dbId", json!(did)), ("viewId", json!(view))]), cx);
                            }
                        });
                    }),
                };
                let view = database_surface(args, window, cx);
                self.db_block(&id, window, cx).surface = Some((db_id.clone(), view));
            }
            let surface = self.db_blocks.get(&id).and_then(|b| b.surface.as_ref()).map(|(_, v)| v.clone());
            let ws = self.workspace_id.clone();
            return v_flex()
                .w_full()
                .my_1()
                .child(
                    h_flex().justify_end().child(
                        div()
                            .id(SharedString::from(format!("open-db-{id}")))
                            .text_size(px(12.))
                            .text_color(p.ink_soft)
                            .cursor_pointer()
                            .hover(|s| s.text_color(p.ink))
                            .child("Open as page ↗")
                            .on_click(move |_, _, cx| ui::navigate(cx, Route::Workspace { id: ws.clone(), view: WsView::Database(db_id.clone()) })),
                    ),
                )
                .when_some(surface, |d, s| d.child(s))
                .into_any_element();
        }
        if locked {
            return div().my_1().text_color(p.ink_faint).child("Empty database block").into_any_element();
        }
        let state = self.db_block(&id, window, cx);
        let (databases, name) = (state.databases.clone(), state.name.clone());
        if databases.is_none() && !self.loading_dbs.contains(&id) {
            self.loading_dbs.insert(id.clone());
            self.load_databases(&id, cx);
        }
        let create_id = id.clone();
        v_flex()
            .w_full()
            .my_1()
            .p_2()
            .rounded(px(8.))
            .bg(p.sidebar)
            .child(ui::menu_label("Link a database", cx))
            .when(databases.as_ref().is_some_and(|d| d.is_empty()), |d| d.child(ui::faint("No databases yet.", cx).px_2().text_size(px(14.))))
            .children(databases.unwrap_or_default().into_iter().enumerate().map(|(ix, db)| {
                let bid = id.clone();
                ui::menu_item(SharedString::from(format!("db-{id}-{ix}")), format!("{} {}", db.icon.clone().unwrap_or("▦".into()), db.name), cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.update_props(&bid, props(&[("dbId", json!(db.id))]), cx)))
            }))
            .child(
                h_flex()
                    .mt(px(6.))
                    .gap(px(6.))
                    .child(div().flex_1().child(ui::text_input(&name)))
                    .child(button(SharedString::from(format!("create-db-{id}")), "Create").on_click(cx.listener(move |this, _, _, cx| this.create_database(&create_id, cx)))),
            )
            .into_any_element()
    }
}
