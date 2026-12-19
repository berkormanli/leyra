//! Full-text search on SQLite FTS5 (port of modules/search; replaces Meilisearch).
//!
//! The index lives in the main database, in tables this module creates on first use
//! ([`Search::ensure`], `CREATE ... IF NOT EXISTS`, not in `db.rs` SCHEMA):
//!
//! - `search_pages` (id, workspace_id, parent_id, icon, title, plaintext, updated_at ms) and
//!   `search_entries` (id, workspace_id, db_id, db_name, title, text, updated_at ms): the indexed
//!   documents, one row per page / database entry, like the Meilisearch `pages` and `db_entries`
//!   indexes. Rows cascade away with their page / entry / workspace.
//! - `search_pages_fts(title, plaintext)` and `search_entries_fts(title, text)`: external-content
//!   FTS5 tables kept in step by triggers (unicode61 tokenizer, diacritics folded).
//!
//! - `search_pages_vocab` / `search_entries_vocab`: fts5vocab views of the indexed terms, where
//!   typo tolerance finds the terms close to a query word.
//!
//! Matching mirrors Meilisearch's defaults: every query word must match, the last one as a prefix,
//! with Meilisearch's default typo tolerance (one typo from 5 letters, two from 9; exact matches
//! rank first); ranking is bm25 with titles weighted up; snippets are 24-token crops.
//! `SEARCH_ENABLED` / `MEILI_*` are not used (the index is always local).

pub mod indexer;
#[cfg(feature = "meilisearch")]
pub mod meili;
pub mod service;

use std::sync::atomic::{AtomicBool, Ordering};

use crate::db::Connection;

use crate::config::Config;
use crate::state::AppState;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS search_pages (
  rowid INTEGER PRIMARY KEY,
  id TEXT NOT NULL UNIQUE REFERENCES pages(id) ON DELETE CASCADE,
  workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
  parent_id TEXT,
  icon TEXT,
  title TEXT NOT NULL,
  plaintext TEXT NOT NULL,
  updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS search_pages_workspace_idx ON search_pages (workspace_id);
CREATE VIRTUAL TABLE IF NOT EXISTS search_pages_fts USING fts5(
  title, plaintext, content = 'search_pages', content_rowid = 'rowid', tokenize = 'unicode61 remove_diacritics 2'
);
CREATE TRIGGER IF NOT EXISTS search_pages_ai AFTER INSERT ON search_pages BEGIN
  INSERT INTO search_pages_fts (rowid, title, plaintext) VALUES (new.rowid, new.title, new.plaintext);
END;
CREATE TRIGGER IF NOT EXISTS search_pages_ad AFTER DELETE ON search_pages BEGIN
  INSERT INTO search_pages_fts (search_pages_fts, rowid, title, plaintext) VALUES ('delete', old.rowid, old.title, old.plaintext);
END;
CREATE TRIGGER IF NOT EXISTS search_pages_au AFTER UPDATE ON search_pages BEGIN
  INSERT INTO search_pages_fts (search_pages_fts, rowid, title, plaintext) VALUES ('delete', old.rowid, old.title, old.plaintext);
  INSERT INTO search_pages_fts (rowid, title, plaintext) VALUES (new.rowid, new.title, new.plaintext);
END;

CREATE TABLE IF NOT EXISTS search_entries (
  rowid INTEGER PRIMARY KEY,
  id TEXT NOT NULL UNIQUE REFERENCES db_entries(id) ON DELETE CASCADE,
  workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
  db_id TEXT NOT NULL,
  db_name TEXT,
  title TEXT NOT NULL,
  text TEXT NOT NULL,
  updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS search_entries_workspace_idx ON search_entries (workspace_id);
CREATE INDEX IF NOT EXISTS search_entries_db_idx ON search_entries (db_id);
CREATE VIRTUAL TABLE IF NOT EXISTS search_entries_fts USING fts5(
  title, text, content = 'search_entries', content_rowid = 'rowid', tokenize = 'unicode61 remove_diacritics 2'
);
CREATE TRIGGER IF NOT EXISTS search_entries_ai AFTER INSERT ON search_entries BEGIN
  INSERT INTO search_entries_fts (rowid, title, text) VALUES (new.rowid, new.title, new.text);
END;
CREATE TRIGGER IF NOT EXISTS search_entries_ad AFTER DELETE ON search_entries BEGIN
  INSERT INTO search_entries_fts (search_entries_fts, rowid, title, text) VALUES ('delete', old.rowid, old.title, old.text);
END;
CREATE TRIGGER IF NOT EXISTS search_entries_au AFTER UPDATE ON search_entries BEGIN
  INSERT INTO search_entries_fts (search_entries_fts, rowid, title, text) VALUES ('delete', old.rowid, old.title, old.text);
  INSERT INTO search_entries_fts (rowid, title, text) VALUES (new.rowid, new.title, new.text);
END;
CREATE VIRTUAL TABLE IF NOT EXISTS search_pages_vocab USING fts5vocab('search_pages_fts', 'row');
CREATE VIRTUAL TABLE IF NOT EXISTS search_entries_vocab USING fts5vocab('search_entries_fts', 'row');
"#;

pub struct Search {
    ready: AtomicBool,
    pub(crate) indexer: indexer::Indexer,
    /// The SQLite FTS5 index (not on Postgres).
    pub(crate) fts: bool,
    /// Meilisearch, when `MEILI_HOST` is set.
    #[cfg(feature = "meilisearch")]
    pub(crate) meili: Option<meili::Meili>,
}

impl Search {
    pub fn new(config: &Config, postgres: bool) -> anyhow::Result<Self> {
        #[cfg(feature = "meilisearch")]
        let meili = config.search.meili_host.as_deref().map(|host| meili::Meili::new(host, &config.search.meili_key));
        #[cfg(feature = "meilisearch")]
        let external = meili.is_some();
        #[cfg(not(feature = "meilisearch"))]
        let external = false;
        #[cfg(not(feature = "meilisearch"))]
        if config.search.meili_host.is_some() {
            anyhow::bail!("MEILI_HOST is set, but this build has no Meilisearch support (build with --features meilisearch)");
        }
        Ok(Search {
            ready: AtomicBool::new(false),
            indexer: indexer::Indexer::new(config.search.debounce_ms),
            fts: !postgres && !external,
            #[cfg(feature = "meilisearch")]
            meili,
        })
    }

    /// Creates the index tables once per process (cheap no-op afterwards).
    pub fn ensure(&self, conn: &Connection) -> rusqlite::Result<()> {
        if self.fts && !self.ready.load(Ordering::Acquire) {
            conn.execute_batch(SCHEMA)?;
            self.ready.store(true, Ordering::Release);
        }
        Ok(())
    }

    /// FTS5 is in the main database: healthy whenever the database is. Meilisearch is asked.
    pub async fn healthy(&self) -> bool {
        #[cfg(feature = "meilisearch")]
        if let Some(m) = &self.meili {
            return m.healthy();
        }
        self.fts
    }
}

/// Subscribes the indexer to domain events (port of `registerSearchHooks`).
pub fn register_hooks(state: &AppState) {
    let _ = state.db.call(|c| Ok(state.search.ensure(c)?));
    indexer::register_hooks(state);
}
