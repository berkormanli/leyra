//! Object storage drivers: disk (default), memory, s3 (port of modules/files/storage.ts). PLACEHOLDER.

use crate::config::StorageConfig;

pub struct Storage {}

impl Storage {
    pub fn new(_config: &StorageConfig) -> anyhow::Result<Self> {
        Ok(Storage {})
    }

    pub async fn healthy(&self) -> bool {
        true
    }
}
