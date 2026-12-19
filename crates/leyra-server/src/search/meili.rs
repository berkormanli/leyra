//! Meilisearch, as the Bun server used it (port of `MeiliSearchClient` in
//! modules/search/client.ts): the `pages` and `db_entries` indexes with the same settings, the same
//! documents, and the same search options. Used when `MEILI_HOST` is set (the `meilisearch`
//! feature); otherwise search runs on SQLite FTS5.
//!
//! Writes wait for Meilisearch to finish the task (the Bun client returned once it was queued), so
//! a search right after `indexer.flush()` sees the change, as it did with the in-memory test client.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

pub const PAGES_INDEX: &str = "pages";
pub const ENTRIES_INDEX: &str = "db_entries";

pub struct Meili {
    host: String,
    key: String,
    agent: ureq::Agent,
    ready: AtomicBool,
}

impl Meili {
    pub fn new(host: &str, key: &str) -> Meili {
        let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(10)).build();
        Meili { host: host.trim_end_matches('/').to_string(), key: key.to_string(), agent, ready: AtomicBool::new(false) }
    }

    fn call(&self, method: &str, path: &str, body: Option<Value>) -> anyhow::Result<Value> {
        let mut req = self.agent.request(method, &format!("{}{path}", self.host));
        if !self.key.is_empty() {
            req = req.set("Authorization", &format!("Bearer {}", self.key));
        }
        let res = match body {
            Some(body) => req.send_json(body),
            None => req.call(),
        };
        match res {
            Ok(r) => Ok(r.into_json().unwrap_or(Value::Null)),
            Err(ureq::Error::Status(code, r)) => anyhow::bail!("meilisearch {method} {path}: {code} {}", r.into_string().unwrap_or_default()),
            Err(e) => Err(e.into()),
        }
    }

    /// Waits for an enqueued task (the reply of a write) to finish.
    fn wait(&self, enqueued: &Value) -> anyhow::Result<()> {
        let Some(uid) = enqueued["taskUid"].as_u64() else { return Ok(()) };
        let start = Instant::now();
        loop {
            let task = self.call("GET", &format!("/tasks/{uid}"), None)?;
            match task["status"].as_str() {
                Some("succeeded") => return Ok(()),
                Some("failed") | Some("canceled") => anyhow::bail!("meilisearch task {uid}: {}", task["error"]),
                _ if start.elapsed() > Duration::from_secs(10) => anyhow::bail!("meilisearch task {uid} timed out"),
                _ => std::thread::sleep(Duration::from_millis(5)),
            }
        }
    }

    fn write(&self, method: &str, path: &str, body: Value) -> anyhow::Result<()> {
        let enqueued = self.call(method, path, Some(body))?;
        self.wait(&enqueued)
    }

    /// `ensureIndexes`: both indexes, with the Bun server's settings.
    pub fn ensure_indexes(&self) -> anyhow::Result<()> {
        if self.ready.load(Ordering::Acquire) {
            return Ok(());
        }
        for (uid, filterable, searchable) in [
            (PAGES_INDEX, json!(["workspaceId", "id", "parentId"]), json!(["title", "plaintext", "tags"])),
            (ENTRIES_INDEX, json!(["workspaceId", "dbId", "id"]), json!(["title", "text"])),
        ] {
            // Already there is fine (`.catch(() => undefined)` in the Bun client).
            let _ = self.write("POST", "/indexes", json!({ "uid": uid, "primaryKey": "id" }));
            self.write(
                "PATCH",
                &format!("/indexes/{uid}/settings"),
                json!({ "filterableAttributes": filterable, "sortableAttributes": ["updatedAt"], "searchableAttributes": searchable }),
            )?;
        }
        self.ready.store(true, Ordering::Release);
        Ok(())
    }

    /// `updateDocuments`
    pub fn upsert(&self, index: &str, docs: Vec<Value>) -> anyhow::Result<()> {
        self.ensure_indexes()?;
        self.write("PUT", &format!("/indexes/{index}/documents"), Value::Array(docs))
    }

    /// `deleteDocuments(ids)`
    pub fn remove(&self, index: &str, ids: &[&str]) -> anyhow::Result<()> {
        self.ensure_indexes()?;
        self.write("POST", &format!("/indexes/{index}/documents/delete-batch"), json!(ids))
    }

    /// `deleteDocuments({ filter })`
    pub fn remove_by_filter(&self, index: &str, filter: &str) -> anyhow::Result<()> {
        self.ensure_indexes()?;
        self.write("POST", &format!("/indexes/{index}/documents/delete"), json!({ "filter": filter }))
    }

    /// `search(q, ...)` with the Bun server's options: (hits, estimatedTotalHits).
    pub fn search(&self, index: &str, q: &str, filter: &str, limit: i64, offset: i64) -> anyhow::Result<(Vec<Value>, i64)> {
        self.ensure_indexes()?;
        let res = self.call(
            "POST",
            &format!("/indexes/{index}/search"),
            Some(json!({
                "q": q,
                "filter": filter,
                "limit": limit,
                "offset": offset,
                "showRankingScore": true,
                "attributesToCrop": ["plaintext", "text"],
                "cropLength": 24,
                "attributesToHighlight": ["title"],
                "highlightPreTag": "<mark>",
                "highlightPostTag": "</mark>",
            })),
        )?;
        let hits = res["hits"].as_array().cloned().unwrap_or_default();
        let total = res["estimatedTotalHits"].as_i64().unwrap_or(hits.len() as i64);
        Ok((hits, total))
    }

    pub fn healthy(&self) -> bool {
        self.call("GET", "/health", None).is_ok()
    }
}
