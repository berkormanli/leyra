//! Full-text search on SQLite FTS5 (replaces Meilisearch; port of modules/search). PLACEHOLDER.

pub mod indexer;
pub mod service;

use crate::config::Config;
use crate::state::AppState;

pub struct Search {}

impl Search {
    pub fn new(_config: &Config) -> Self {
        Search {}
    }

    pub async fn healthy(&self) -> bool {
        true
    }
}

/// Subscribes the indexer to domain events.
pub fn register_hooks(_state: &AppState) {}
