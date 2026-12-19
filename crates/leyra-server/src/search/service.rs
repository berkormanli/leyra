//! Permission-filtered search (port of modules/search/service.ts) over the FTS5 index.

use crate::db::Connection;
use rusqlite::types::Value as SqlValue;
use serde_json::{Value, json};

use crate::http::{ApiResult, forbidden};
use crate::permissions;
use crate::state::AppState;

/// What the caller may read: every workspace they belong to, plus pages/databases shared with
/// them directly (`buildAccessFilter`). Only uuids are kept, so nothing else ever reaches a query.
#[derive(Debug, Clone, PartialEq)]
pub struct AccessFilter {
    /// None when the caller gave no workspace ids (no clause), Some(uuids) otherwise.
    workspace_ids: Option<Vec<String>>,
    granted_ids: Option<Vec<String>>,
    /// "id" (pages) or "dbId" (entries).
    granted_field: &'static str,
}

fn uuids(ids: &[String]) -> Vec<String> {
    ids.iter().filter(|id| leyra_shared::protocol::is_uuid(id)).cloned().collect()
}

/// Port of `buildAccessFilter`: None when there is nothing the caller could see.
pub fn build_access_filter(workspace_ids: &[String], granted_ids: &[String], granted_field: &'static str) -> Option<AccessFilter> {
    let filter = AccessFilter {
        workspace_ids: (!workspace_ids.is_empty()).then(|| uuids(workspace_ids)),
        granted_ids: (!granted_ids.is_empty()).then(|| uuids(granted_ids)),
        granted_field,
    };
    (filter.workspace_ids.is_some() || filter.granted_ids.is_some()).then_some(filter)
}

impl AccessFilter {
    /// The Meilisearch filter the Bun server sent (`workspaceId IN ["…"] OR id IN ["…"]`).
    pub fn meili(&self) -> String {
        let quote = |ids: &[String]| ids.iter().map(|id| format!("\"{id}\"")).collect::<Vec<_>>().join(", ");
        let mut clauses = Vec::new();
        if let Some(ws) = &self.workspace_ids {
            clauses.push(format!("workspaceId IN [{}]", quote(ws)));
        }
        if let Some(ids) = &self.granted_ids {
            clauses.push(format!("{} IN [{}]", self.granted_field, quote(ids)));
        }
        clauses.join(" OR ")
    }

    /// The same filter as SQL over `alias` (`workspace_id`, and `id` or `db_id`), with its params.
    fn sql(&self, alias: &str) -> (String, Vec<SqlValue>) {
        let mut clauses = Vec::new();
        let mut params = Vec::new();
        let mut clause = |column: &str, ids: &[String]| {
            if ids.is_empty() {
                clauses.push("0".to_string());
            } else {
                clauses.push(format!("{alias}.{column} IN ({})", crate::db::placeholders(ids.len())));
                params.extend(ids.iter().cloned().map(SqlValue::Text));
            }
        };
        if let Some(ws) = &self.workspace_ids {
            clause("workspace_id", ws);
        }
        if let Some(ids) = &self.granted_ids {
            clause(if self.granted_field == "dbId" { "db_id" } else { "id" }, ids);
        }
        (format!("({})", clauses.join(" OR ")), params)
    }
}

/// FTS5 query for `q`: every word must match (quoted, so no query syntax gets through), the last
/// one as a prefix. None for a query without words (placeholder search: everything, newest first).
fn match_expression(q: &str) -> Option<String> {
    let mut terms: Vec<String> = q.split_whitespace().filter(|t| t.chars().any(char::is_alphanumeric)).map(quote).collect();
    let last = terms.last_mut()?;
    last.push('*');
    Some(terms.join(" "))
}

fn quote(term: &str) -> String {
    format!("\"{}\"", term.replace('"', "\"\""))
}

/// Meilisearch's default `minWordSizeForTypos`: one typo from 5 letters, two from 9.
fn typo_budget(word: &[char]) -> usize {
    match word.len() {
        n if n >= 9 => 2,
        n if n >= 5 => 1,
        _ => 0,
    }
}

/// Typos between a query word and a term, as Meilisearch counts them: a missing, extra or wrong
/// letter, or two neighbours swapped, is one typo (optimal string alignment distance); a typo on
/// the first letter counts as two. None above `max`.
fn typos(a: &[char], b: &[char], max: usize) -> Option<usize> {
    if a.len().abs_diff(b.len()) > max {
        return None;
    }
    let (n, m) = (a.len(), b.len());
    let mut d = vec![vec![0usize; m + 1]; n + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for j in 0..=m {
        d[0][j] = j;
    }
    for i in 1..=n {
        for j in 1..=m {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut v = (d[i - 1][j] + 1).min(d[i][j - 1] + 1).min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                v = v.min(d[i - 2][j - 2] + 1);
            }
            d[i][j] = v;
        }
    }
    let mut t = d[n][m];
    if t > 0 && a.first() != b.first() {
        t += 1;
    }
    (t <= max).then_some(t)
}

/// Indexed terms within the typo budget of `word` (closest first, at most 10, never the word
/// itself). For the last query word, a prefix, a term's start is compared and returned.
fn typo_variants(c: &Connection, vocab: &str, word: &str, prefix: bool) -> rusqlite::Result<Vec<String>> {
    let w: Vec<char> = word.to_lowercase().chars().collect();
    let max = typo_budget(&w);
    if max == 0 || !w.iter().all(|c| c.is_alphanumeric()) {
        return Ok(Vec::new());
    }
    let (lo, hi) = (w.len() - max, if prefix { i64::MAX as usize } else { w.len() + max });
    let mut stmt = c.prepare_cached(&format!("SELECT term FROM {vocab} WHERE length(term) BETWEEN ?1 AND ?2"))?;
    let terms = stmt.query_map(rusqlite::params![lo as i64, hi as i64], |r| r.get::<_, String>(0))?;
    let mut found: Vec<(usize, String)> = Vec::new();
    for term in terms {
        let t: Vec<char> = term?.chars().collect();
        let best = if prefix {
            (lo..=(w.len() + max).min(t.len())).filter_map(|k| typos(&w, &t[..k], max).map(|n| (n, k))).min()
        } else {
            typos(&w, &t, max).map(|n| (n, t.len()))
        };
        if let Some((n, k)) = best.filter(|(n, _)| *n > 0) {
            let v: String = t[..k].iter().collect();
            if !found.iter().any(|(_, f)| *f == v) {
                found.push((n, v));
            }
        }
    }
    found.sort();
    found.truncate(10);
    Ok(found.into_iter().map(|(_, v)| v).collect())
}

/// `match_expression` with each word widened to the indexed terms a typo away, or None when no
/// word has any (the exact expression is all there is).
fn typo_expression(c: &Connection, kind: &Kind, q: &str) -> rusqlite::Result<Option<String>> {
    let words: Vec<&str> = q.split_whitespace().filter(|t| t.chars().any(char::is_alphanumeric)).collect();
    let mut widened = false;
    let mut parts = Vec::with_capacity(words.len());
    for (i, word) in words.iter().enumerate() {
        let last = i + 1 == words.len();
        let star = if last { "*" } else { "" };
        let variants = typo_variants(c, kind.vocab, word, last)?;
        widened |= !variants.is_empty();
        let mut alts: Vec<String> = std::iter::once(word.to_string()).chain(variants).map(|t| format!("{}{star}", quote(&t))).collect();
        parts.push(if alts.len() > 1 { format!("({})", alts.join(" OR ")) } else { alts.remove(0) });
    }
    Ok(widened.then(|| parts.join(" AND ")))
}

/// JS `.slice(0, n)` on UTF-16 units (without splitting a surrogate pair).
fn slice_utf16(s: &str, n: usize) -> String {
    let mut used = 0;
    let mut out = String::new();
    for c in s.chars() {
        used += c.len_utf16();
        if used > n {
            break;
        }
        out.push(c);
    }
    out
}

/// First 24 words, "…" when cut (Meilisearch's crop for documents without a match).
fn crop_start(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() > 24 { format!("{}…", words[..24].join(" ")) } else { words.join(" ") }
}

/// bm25 (lower is better, ≤ 0) → a 0..1 score where higher is better, like `_rankingScore`.
fn score(rank: Option<f64>) -> f64 {
    match rank {
        Some(r) => {
            let x = (-r).max(0.0);
            x / (1.0 + x)
        }
        None => 1.0,
    }
}

struct Kind {
    table: &'static str,
    fts: &'static str,
    vocab: &'static str,
    body: &'static str,
    /// Extra selected columns (after id, workspace_id, title, updated_at).
    extra: &'static str,
}

const PAGES: Kind = Kind { table: "search_pages", fts: "search_pages_fts", vocab: "search_pages_vocab", body: "plaintext", extra: "icon" };
const ENTRIES: Kind = Kind { table: "search_entries", fts: "search_entries_fts", vocab: "search_entries_vocab", body: "text", extra: "db_id, db_name" };

/// One index: (hits as JSON, estimated total). With typo tolerance, documents matching the words
/// exactly come first (Meilisearch's "typo" ranking rule), then those that match only with typos.
fn search_index(c: &Connection, kind: &Kind, q: Option<&str>, raw: &str, filter: &AccessFilter, limit: i64, offset: i64) -> rusqlite::Result<(Vec<Value>, i64)> {
    let typo = match q {
        Some(_) => typo_expression(c, kind, raw)?,
        None => None,
    };
    let Some(typo) = typo else { return run_index(c, kind, q, filter, limit, offset) };
    let (exact, _) = run_index(c, kind, q, filter, limit + offset, 0)?;
    let (widened, total) = run_index(c, kind, Some(&typo), filter, limit + offset, 0)?;
    let mut hits = exact;
    for mut hit in widened {
        if !hits.iter().any(|h| h["id"] == hit["id"]) {
            hit["score"] = json!(hit["score"].as_f64().unwrap_or(0.) / 2.);
            hits.push(hit);
        }
    }
    Ok((hits.into_iter().skip(offset as usize).take(limit as usize).collect(), total))
}

fn run_index(c: &Connection, kind: &Kind, q: Option<&str>, filter: &AccessFilter, limit: i64, offset: i64) -> rusqlite::Result<(Vec<Value>, i64)> {
    let (where_sql, mut params) = filter.sql("d");
    let (from, sql_where, snippet, rank, order) = match q {
        Some(expr) => {
            params.insert(0, SqlValue::Text(expr.to_string()));
            (
                format!("{fts} JOIN {table} d ON d.rowid = {fts}.rowid", fts = kind.fts, table = kind.table),
                format!("{} MATCH ? AND {where_sql}", kind.fts),
                format!("snippet({}, 1, '', '', '…', 24)", kind.fts),
                format!("bm25({}, 10.0, 1.0)", kind.fts),
                "rank_value, d.updated_at DESC",
            )
        }
        None => (format!("{} d", kind.table), where_sql, format!("d.{}", kind.body), "NULL".to_string(), "d.updated_at DESC"),
    };
    let total: i64 = c.query_row(&format!("SELECT count(*) FROM {from} WHERE {sql_where}"), crate::db::params_from_iter(params.iter()), |r| r.get(0))?;
    let sql = format!(
        "SELECT d.id, d.workspace_id, d.title, d.updated_at, {snippet} AS snip, {rank} AS rank_value, {extra} FROM {from} WHERE {sql_where} ORDER BY {order} LIMIT ? OFFSET ?",
        extra = kind.extra.split(", ").map(|c| format!("d.{c}")).collect::<Vec<_>>().join(", ")
    );
    params.push(SqlValue::Integer(limit));
    params.push(SqlValue::Integer(offset));
    let mut stmt = c.prepare(&sql)?;
    let is_page = kind.table == PAGES.table;
    let rows = stmt.query_map(crate::db::params_from_iter(params.iter()), |r| {
        let snip: String = r.get::<_, Option<String>>(4)?.unwrap_or_default();
        let snip = if q.is_some() { snip } else { crop_start(&snip) };
        let mut hit = json!({
            "id": r.get::<_, String>(0)?,
            "kind": if is_page { "page" } else { "entry" },
            "title": r.get::<_, Option<String>>(2)?.unwrap_or_else(|| "Untitled".into()),
            "snippet": slice_utf16(&snip, 240),
            "workspaceId": r.get::<_, String>(1)?,
        });
        if is_page {
            hit["icon"] = json!(r.get::<_, Option<String>>(6)?);
        } else {
            hit["dbId"] = json!(r.get::<_, String>(6)?);
            hit["dbName"] = json!(r.get::<_, Option<String>>(7)?);
        }
        hit["score"] = json!(score(r.get::<_, Option<f64>>(5)?));
        hit["updatedAt"] = json!(r.get::<_, i64>(3)?);
        Ok(hit)
    })?;
    Ok((rows.collect::<Result<_, _>>()?, total))
}

/// The search on Meilisearch, hits shaped as `SearchService.query` shaped them.
#[cfg(feature = "meilisearch")]
fn meili_query(m: &super::meili::Meili, q: &str, page_filter: Option<&AccessFilter>, entry_filter: Option<&AccessFilter>, limit: i64, offset: i64) -> Value {
    use super::meili::{ENTRIES_INDEX, PAGES_INDEX};
    let run = || -> anyhow::Result<Value> {
        let pages = page_filter.map(|f| m.search(PAGES_INDEX, q, &f.meili(), limit, offset)).transpose()?;
        let entries = entry_filter.map(|f| m.search(ENTRIES_INDEX, q, &f.meili(), limit, offset)).transpose()?;
        let text = |h: &Value, k: &str| -> String {
            let v = h["_formatted"][k].as_str().or_else(|| h[k].as_str()).unwrap_or_default();
            slice_utf16(v, 240)
        };
        let title = |h: &Value| match &h["title"] {
            Value::Null => "Untitled".to_string(),
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        let mut hits: Vec<Value> = Vec::new();
        for h in pages.as_ref().map(|p| p.0.as_slice()).unwrap_or_default() {
            let mut hit = json!({ "id": h["id"], "kind": "page", "title": title(h), "snippet": text(h, "plaintext"), "workspaceId": h["workspaceId"], "icon": h["icon"] });
            if let Some(score) = h["_rankingScore"].as_f64() {
                hit["score"] = json!(score);
            }
            if !h["updatedAt"].is_null() {
                hit["updatedAt"] = h["updatedAt"].clone();
            }
            hits.push(hit);
        }
        for h in entries.as_ref().map(|e| e.0.as_slice()).unwrap_or_default() {
            let mut hit = json!({ "id": h["id"], "kind": "entry", "title": title(h), "snippet": text(h, "text"), "workspaceId": h["workspaceId"], "dbId": h["dbId"] });
            if !h["dbName"].is_null() {
                hit["dbName"] = h["dbName"].clone();
            }
            if let Some(score) = h["_rankingScore"].as_f64() {
                hit["score"] = json!(score);
            }
            if !h["updatedAt"].is_null() {
                hit["updatedAt"] = h["updatedAt"].clone();
            }
            hits.push(hit);
        }
        hits.sort_by(|a, b| {
            let s = |v: &Value| v["score"].as_f64().unwrap_or(0.0);
            s(b).partial_cmp(&s(a)).unwrap_or(std::cmp::Ordering::Equal)
        });
        hits.truncate(limit as usize);
        let total = pages.map_or(0, |p| p.1) + entries.map_or(0, |e| e.1);
        Ok(json!({ "hits": hits, "total": total, "query": q, "limit": limit, "offset": offset }))
    };
    run().unwrap_or_else(|err| {
        crate::logger::warn("search query failed", json!({ "error": err.to_string() }));
        json!({ "hits": [], "total": 0, "query": q, "limit": limit, "offset": offset, "error": "search_unavailable" })
    })
}

/// `GET /api/v1/search`: pages and entries the caller may read, best matches first.
pub fn query(state: &AppState, user_id: &str, q: &str, workspace_id: Option<&str>, limit: Option<i64>, offset: Option<i64>) -> ApiResult<Value> {
    let limit = limit.unwrap_or(20).clamp(1, 50);
    let offset = offset.unwrap_or(0).max(0);
    let (page_filter, entry_filter) = state.db.call(|c| {
        let mut workspace_ids = permissions::workspace_ids(c, user_id)?;
        let (granted_pages, granted_dbs) = permissions::granted_resource_ids(c, user_id)?;
        let scoped = workspace_id.is_some();
        if let Some(ws) = workspace_id {
            if !workspace_ids.iter().any(|w| w == ws) {
                return Err(forbidden("not a member of this workspace"));
            }
            workspace_ids = vec![ws.to_string()];
        }
        let none: Vec<String> = Vec::new();
        Ok((
            build_access_filter(&workspace_ids, if scoped { &none } else { &granted_pages }, "id"),
            build_access_filter(&workspace_ids, if scoped { &none } else { &granted_dbs }, "dbId"),
        ))
    })?;
    if page_filter.is_none() && entry_filter.is_none() {
        return Ok(json!({ "hits": [], "total": 0, "query": q, "limit": limit, "offset": offset }));
    }
    #[cfg(feature = "meilisearch")]
    if let Some(m) = &state.search.meili {
        return Ok(meili_query(m, q, page_filter.as_ref(), entry_filter.as_ref(), limit, offset));
    }
    if !state.search.fts {
        return Ok(json!({ "hits": [], "total": 0, "query": q, "limit": limit, "offset": offset, "error": "search_unavailable" }));
    }
    let expr = match_expression(q);
    let result = state.db.call(|c| {
        state.search.ensure(c)?;
        let pages = page_filter.as_ref().map(|f| search_index(c, &PAGES, expr.as_deref(), q, f, limit, offset)).transpose()?;
        let entries = entry_filter.as_ref().map(|f| search_index(c, &ENTRIES, expr.as_deref(), q, f, limit, offset)).transpose()?;
        Ok((pages, entries))
    });
    let Ok((pages, entries)) = result else {
        if let Err(err) = result {
            crate::logger::warn("search query failed", json!({ "error": err.to_string() }));
        }
        return Ok(json!({ "hits": [], "total": 0, "query": q, "limit": limit, "offset": offset, "error": "search_unavailable" }));
    };
    let total = pages.as_ref().map_or(0, |p| p.1) + entries.as_ref().map_or(0, |e| e.1);
    let mut hits: Vec<Value> = pages.map(|p| p.0).unwrap_or_default();
    hits.extend(entries.map(|e| e.0).unwrap_or_default());
    hits.sort_by(|a, b| {
        let s = |v: &Value| v["score"].as_f64().unwrap_or(0.0);
        s(b).partial_cmp(&s(a)).unwrap_or(std::cmp::Ordering::Equal)
    });
    hits.truncate(limit as usize);
    Ok(json!({ "hits": hits, "total": total, "query": q, "limit": limit, "offset": offset }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::indexer;
    use crate::db::params;

    const A: &str = "11111111-1111-4111-8111-111111111111";

    #[test]
    fn filters_only_interpolate_uuids() {
        let ws = vec![A.to_string(), "\" OR 1=1 --".to_string()];
        assert_eq!(build_access_filter(&ws, &[], "id").unwrap().meili(), format!("workspaceId IN [\"{A}\"]"));
        assert_eq!(build_access_filter(&[], &[A.to_string()], "dbId").unwrap().meili(), format!("dbId IN [\"{A}\"]"));
        assert_eq!(build_access_filter(&[], &[], "id"), None);
        let (sql, params) = build_access_filter(&ws, &[A.to_string()], "dbId").unwrap().sql("d");
        assert_eq!(sql, "(d.workspace_id IN (?) OR d.db_id IN (?))");
        assert_eq!(params.len(), 2);
    }

    #[test]
    fn match_expressions() {
        assert_eq!(match_expression("zebra"), Some("\"zebra\"*".into()));
        assert_eq!(match_expression(" quarterly  zeb "), Some("\"quarterly\" \"zeb\"*".into()));
        assert_eq!(match_expression("a\"b OR"), Some("\"a\"\"b\" \"OR\"*".into()));
        assert_eq!(match_expression("  !! "), None);
    }

    fn state() -> AppState {
        let mut config = crate::config::Config::from_env();
        // These check the SQLite FTS5 index, whatever services the environment names.
        config.postgres_url = None;
        config.search.meili_host = None;
        config.db_path = ":memory:".into();
        config.storage.driver = "memory".into();
        AppState::new(config).unwrap()
    }

    /// Inserts a user, a workspace with the user as member, and returns their ids.
    fn seed(state: &AppState, name: &str) -> (String, String) {
        let (user, ws) = (crate::db::new_id(), crate::db::new_id());
        state
            .db
            .call(|c| {
                let now = crate::db::now();
                c.execute("INSERT INTO users (id, email, name, created_at) VALUES (?1, ?2, ?3, ?4)", params![user, format!("{name}-{user}@t.est"), name, now])?;
                c.execute("INSERT INTO workspaces (id, name, slug, created_at) VALUES (?1, ?2, ?3, ?4)", params![ws, name, format!("s-{ws}"), now])?;
                c.execute("INSERT INTO memberships (id, workspace_id, user_id, role, created_at) VALUES (?1, ?2, ?3, 'owner', ?4)", params![crate::db::new_id(), ws, user, now])?;
                Ok(())
            })
            .unwrap();
        (user, ws)
    }

    fn page(state: &AppState, ws: &str, title: &str, plaintext: &str) -> String {
        let id = crate::db::new_id();
        state
            .db
            .call(|c| {
                let now = crate::db::now();
                c.execute(
                    "INSERT INTO pages (id, workspace_id, title, snapshot, updated_at, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
                    params![id, ws, title, json!({ "plaintext": plaintext }).to_string(), now],
                )?;
                state.search.ensure(c)?;
                indexer::index_page(c, &id)
            })
            .unwrap();
        id
    }

    fn ids(res: &Value) -> Vec<String> {
        res["hits"].as_array().unwrap().iter().map(|h| h["id"].as_str().unwrap().to_string()).collect()
    }

    #[test]
    fn indexes_and_filters_by_membership() {
        let st = state();
        let (alice, ws_a) = seed(&st, "alice");
        let (bob, ws_b) = seed(&st, "bob");
        let p1 = page(&st, &ws_a, "Quarterly zebra plan", "unicorn budget for the zoo");
        let _p2 = page(&st, &ws_b, "Bob zebra notes", "");
        let db_id = crate::db::new_id();
        let entry = crate::db::new_id();
        st.db
            .call(|c| {
                let now = crate::db::now();
                c.execute("INSERT INTO databases (id, workspace_id, name, updated_at, created_at) VALUES (?1, ?2, 'Zoo', ?3, ?3)", params![db_id, ws_a, now])?;
                c.execute("INSERT INTO db_properties (id, db_id, name, type, config) VALUES ('p1', ?1, 'Status', 'select', ?2)", params![db_id, json!({ "options": [{ "id": "o1", "name": "Striped" }] }).to_string()])?;
                c.execute("INSERT INTO db_entries (id, db_id, title, created_at, updated_at) VALUES (?1, ?2, 'zebra entry', ?3, ?3)", params![entry, db_id, now])?;
                c.execute("INSERT INTO db_entry_properties (id, entry_id, property_id, value) VALUES (?1, ?2, 'p1', '\"o1\"')", params![crate::db::new_id(), entry])?;
                indexer::index_entry(c, &entry)
            })
            .unwrap();

        let res = query(&st, &alice, "zebra", None, None, None).unwrap();
        let mut kinds: Vec<&str> = res["hits"].as_array().unwrap().iter().map(|h| h["kind"].as_str().unwrap()).collect();
        kinds.sort();
        assert_eq!(kinds, ["entry", "page"]);
        assert!(res["hits"].as_array().unwrap().iter().all(|h| h["workspaceId"] == json!(ws_a)));
        assert_eq!(res["total"], json!(2));
        assert_eq!(ids(&query(&st, &alice, "unicorn", None, None, None).unwrap()), [p1.clone()]);
        assert_eq!(ids(&query(&st, &alice, "UNIC", None, None, None).unwrap()), [p1.clone()]);
        assert_eq!(ids(&query(&st, &alice, "striped", None, None, None).unwrap()), [entry.clone()]);
        let hit = &query(&st, &alice, "unicorn", None, None, None).unwrap()["hits"][0];
        assert_eq!(hit["snippet"], json!("unicorn budget for the zoo"));
        assert!(hit["score"].as_f64().unwrap() > 0.0);
        assert_eq!(query(&st, &alice, "zebra", Some(&ws_b), None, None).unwrap_err().status.as_u16(), 403);

        // Shared directly: bob sees alice's page through a grant, but not her other documents.
        st.db
            .call(|c| Ok(crate::permissions::grant(c, &ws_a, "page", &p1, &bob, leyra_shared::roles::Role::Viewer)?))
            .unwrap();
        let mut seen = ids(&query(&st, &bob, "zebra", None, None, None).unwrap());
        seen.sort();
        assert_eq!(seen.len(), 2);
        assert!(seen.contains(&p1));
        assert_eq!(ids(&query(&st, &bob, "zebra", Some(&ws_b), None, None).unwrap()).len(), 1);

        // Placeholder search lists everything visible, newest first.
        assert_eq!(query(&st, &alice, "", None, None, None).unwrap()["total"], json!(2));

        // Archiving / deleting removes from the index.
        st.db.call(|c| Ok(c.execute("UPDATE pages SET archived_at = ?1 WHERE id = ?2", params![crate::db::now(), p1])?)).unwrap();
        st.db.call(|c| indexer::index_page(c, &p1)).unwrap();
        assert!(ids(&query(&st, &alice, "unicorn", None, None, None).unwrap()).is_empty());
        st.db.call(|c| Ok(c.execute("DELETE FROM db_entries WHERE id = ?1", [&entry])?)).unwrap();
        assert!(ids(&query(&st, &alice, "striped", None, None, None).unwrap()).is_empty());
    }

    #[test]
    fn counts_typos_like_meilisearch() {
        let w = |s: &str| s.chars().collect::<Vec<char>>();
        assert_eq!(typos(&w("metting"), &w("meeting"), 1), Some(1));
        assert_eq!(typos(&w("meetnig"), &w("meeting"), 1), Some(1)); // a swap is one typo
        assert_eq!(typos(&w("neeting"), &w("meeting"), 1), None); // the first letter counts twice
        assert_eq!(typos(&w("neeting"), &w("meeting"), 2), Some(2));
        assert_eq!(typos(&w("mtng"), &w("meeting"), 2), None);
        assert_eq!(typo_budget(&w("zebr")), 0);
        assert_eq!(typo_budget(&w("zebra")), 1);
        assert_eq!(typo_budget(&w("quarterly")), 2);
    }

    #[test]
    fn tolerates_typos_and_ranks_exact_matches_first() {
        let st = state();
        let (alice, ws) = seed(&st, "alice");
        let exact = page(&st, &ws, "Metting room", "");
        let meeting = page(&st, &ws, "Weekly meeting notes", "the quarterly review");
        let _other = page(&st, &ws, "Garden", "tomatoes");
        // One typo in a 7-letter word; the exact spelling (also indexed) ranks first.
        assert_eq!(ids(&query(&st, &alice, "metting", None, None, None).unwrap()), [exact.clone(), meeting.clone()]);
        // A swap, two typos in a long word, and a misspelt prefix.
        assert_eq!(ids(&query(&st, &alice, "weekly meetnig", None, None, None).unwrap()), [meeting.clone()]);
        assert_eq!(ids(&query(&st, &alice, "qaurtrely", None, None, None).unwrap()), [meeting.clone()]);
        assert_eq!(ids(&query(&st, &alice, "reveiw", None, None, None).unwrap()), [meeting.clone()]);
        assert_eq!(ids(&query(&st, &alice, "the quartel", None, None, None).unwrap()), [meeting.clone()]);
        // Short words get no typos; a typo on the first letter costs two.
        assert!(ids(&query(&st, &alice, "gardn", None, None, None).unwrap()).contains(&_other));
        assert!(ids(&query(&st, &alice, "tomatos", None, None, None).unwrap()).contains(&_other));
        assert!(ids(&query(&st, &alice, "zarden", None, None, None).unwrap()).is_empty());
        assert!(ids(&query(&st, &alice, "gxrd room", None, None, None).unwrap()).is_empty());
        // Pagination runs over the merged list.
        assert_eq!(ids(&query(&st, &alice, "metting", None, Some(1), Some(1)).unwrap()), [meeting]);
        assert_eq!(query(&st, &alice, "metting", None, None, None).unwrap()["total"], json!(2));
    }

    #[test]
    fn utf16_slices() {
        assert_eq!(slice_utf16("abc", 2), "ab");
        assert_eq!(slice_utf16("a😀b", 2), "a");
        assert_eq!(crop_start(&"w ".repeat(30)).matches('w').count(), 24);
    }
}
