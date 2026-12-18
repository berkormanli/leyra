//! WebAssembly plugins (port of modules/plugins). PLACEHOLDER (owner: databases area).

pub mod sandbox;
pub mod service;

use crate::state::AppState;

pub struct Engine {}

impl Engine {
    pub fn new() -> Self {
        Engine {}
    }
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

pub fn register_hooks(_state: &AppState) {}
