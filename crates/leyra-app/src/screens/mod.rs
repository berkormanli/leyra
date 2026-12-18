//! One module per SvelteKit route / component (see app.rs for the route map).
//!
//! Phase 2 slots in at `page::PageView::editor_slot` (block editor) and
//! `database::DatabaseView::surface_slot` (database views).

pub mod connect;
pub mod database;
pub mod home;
pub mod login;
pub mod page;
pub mod plugins;
pub mod presence;
pub mod search;
pub mod settings;
pub mod templates;
pub mod trash;
pub mod workspace;
