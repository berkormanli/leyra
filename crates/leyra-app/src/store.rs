//! What the web app keeps in localStorage and IndexedDB, as small JSON files:
//!
//! - `Prefs` (`prefs.json`): appearance, last workspace per server (`leyra:lastWorkspace`) and the
//!   expanded pages of each workspace tree (`leyra:tree:<id>`), the last view of each database
//!   (IndexedDB `viewState` in the web app).
//! - `Cache` (`cache/<server>.json`): port of `withOfflineCache`, network first with the last good
//!   response as the fallback when the server is unreachable.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::api::{ApiError, ApiResult};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Prefs {
    #[serde(default)]
    pub dark: bool,
    #[serde(default)]
    pub accent: usize,
    /// server key → workspace id
    #[serde(default)]
    pub last_workspace: BTreeMap<String, String>,
    /// workspace id → expanded page ids
    #[serde(default)]
    pub tree: BTreeMap<String, BTreeMap<String, bool>>,
    /// database id → last selected view (`saveViewState(dbId, { viewId })`)
    #[serde(default)]
    pub db_views: BTreeMap<String, String>,
    #[serde(skip)]
    path: Option<PathBuf>,
}

impl Prefs {
    pub fn load(path: PathBuf) -> Self {
        let mut prefs: Prefs = std::fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        prefs.path = Some(path);
        prefs
    }

    pub fn save(&self) {
        if let Some(path) = &self.path {
            let _ = std::fs::write(path, serde_json::to_string_pretty(self).unwrap_or_default());
        }
    }
}

/// The offline cache for one server. Shared between threads (API calls run in the background).
pub struct Cache {
    path: PathBuf,
    entries: std::sync::Mutex<HashMap<String, Value>>,
}

impl Cache {
    pub fn new(path: PathBuf) -> Self {
        let entries = std::fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        Cache { path, entries: std::sync::Mutex::new(entries) }
    }

    fn set(&self, key: &str, value: Value) {
        let mut entries = self.entries.lock().unwrap();
        if entries.get(key) == Some(&value) {
            return;
        }
        entries.insert(key.to_string(), value);
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&self.path, serde_json::to_string(&*entries).unwrap_or_default());
    }

    fn get(&self, key: &str) -> Option<Value> {
        self.entries.lock().unwrap().get(key).cloned()
    }

    pub fn clear(&self) {
        self.entries.lock().unwrap().clear();
        let _ = std::fs::remove_file(&self.path);
        let _ = std::fs::remove_dir_all(self.docs_dir());
    }

    /// Offline copies of synced documents (the browser's IndexedDB `docs` store), cleared with
    /// the cache.
    pub fn docs_dir(&self) -> PathBuf {
        self.path.with_extension("docs")
    }

    /// Network first; on a network or 5xx error, the cached copy (and `true` for "offline").
    pub fn with_offline<T: Serialize + DeserializeOwned>(&self, key: &str, fetch: impl FnOnce() -> ApiResult<T>) -> ApiResult<(T, bool)> {
        match fetch() {
            Ok(value) => {
                if let Ok(v) = serde_json::to_value(&value) {
                    self.set(key, v);
                }
                Ok((value, false))
            }
            Err(err) => {
                if err.status != 0 && err.status < 500 {
                    return Err(err);
                }
                match self.get(key).and_then(|v| serde_json::from_value::<T>(v).ok()) {
                    Some(cached) => Ok((cached, true)),
                    None => Err(err),
                }
            }
        }
    }
}

impl From<serde_json::Error> for ApiError {
    fn from(e: serde_json::Error) -> Self {
        ApiError { status: 200, code: "decode".into(), message: e.to_string(), details: None }
    }
}
