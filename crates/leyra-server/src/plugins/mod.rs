//! WebAssembly plugins (port of modules/plugins): install/run/permissions in [`service`], the
//! wasmtime sandbox in [`sandbox`].

pub mod sandbox;
pub mod service;

pub use service::{PLUGIN_ORIGIN, register_hooks};

use crate::automations::Pending;

/// Per-server plugin runtime state: the background runs in flight (`pluginsService.idle()`).
#[derive(Default)]
pub struct Engine {
    pub pending: Pending,
}

impl Engine {
    pub fn new() -> Self {
        Engine::default()
    }
}
