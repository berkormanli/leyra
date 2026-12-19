//! Database automations (port of modules/automations/service.ts).
//!
//! Phase 7: entry events (created/updated) are matched against the enabled automations of the
//! database; matching ones run their actions. Writes made by automations carry
//! `origin: "automation"` and never re-trigger automations (no loops, no cascades); plugin writes
//! don't trigger them either.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use std::sync::atomic::{AtomicUsize, Ordering};

use leyra_shared::automations::{AutomationAction, AutomationTrigger, interpolate, validate_automation};
use leyra_shared::database::{ViewConfig, apply_view, format_value, js};
use crate::db::{Connection, params};
use serde_json::{Map, Value, json};
use tokio::sync::Notify;

use crate::db::{self, json_col, optional, to_json_text};
use crate::events::DomainEvent;
use crate::http::{ApiResult, bad_request, not_found};
use crate::permissions::DatabaseRow;
use crate::state::AppState;
use crate::workspaces::databases::{self, EntryPatch};
use crate::workspaces::pages::{self, CreatePage};

pub const AUTOMATION_ORIGIN: &str = "automation";

// ---------------------------------------------------------------------------------------------
// Background work tracking (`pending` / `idle()`)
// ---------------------------------------------------------------------------------------------

/// Counts background jobs so tests and shutdown can wait for them (`idle()`). Cheap to clone.
#[derive(Default, Clone)]
pub struct Pending(Arc<PendingInner>);

#[derive(Default)]
pub struct PendingInner {
    count: AtomicUsize,
    notify: Notify,
}

/// Decrements the [`Pending`] count when dropped (also on panic). Owned: moves into tasks.
pub struct PendingGuard(Arc<PendingInner>);

impl Drop for PendingGuard {
    fn drop(&mut self) {
        self.0.count.fetch_sub(1, Ordering::SeqCst);
        self.0.notify.notify_waiters();
    }
}

impl Pending {
    /// Registers a job; call synchronously (before spawning) so `idle()` sees it right away.
    pub fn start(&self) -> PendingGuard {
        self.0.count.fetch_add(1, Ordering::SeqCst);
        PendingGuard(self.0.clone())
    }

    pub fn len(&self) -> usize {
        self.0.count.load(Ordering::SeqCst)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Resolves once every job started so far (and any they started) has finished.
    pub async fn idle(&self) {
        loop {
            let notified = self.0.notify.notified();
            if self.is_empty() {
                return;
            }
            notified.await;
        }
    }
}

/// Automation jobs of this process (the TS service was a singleton too).
static PENDING: LazyLock<Pending> = LazyLock::new(Pending::default);

pub fn pending() -> &'static Pending {
    &PENDING
}

// ---------------------------------------------------------------------------------------------
// Rows
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct AutomationRow {
    pub id: String,
    pub workspace_id: String,
    pub db_id: String,
    pub name: String,
    pub enabled: bool,
    pub trigger: Value,
    pub actions: Value,
    pub created_by: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

const COLUMNS: &str = r#"id, workspace_id, db_id, name, enabled, "trigger", actions, created_by, created_at, updated_at"#;

impl AutomationRow {
    fn from_row(r: &crate::db::Row) -> rusqlite::Result<AutomationRow> {
        Ok(AutomationRow {
            id: r.get("id")?,
            workspace_id: r.get("workspace_id")?,
            db_id: r.get("db_id")?,
            name: r.get("name")?,
            enabled: r.get::<_, i64>("enabled")? != 0,
            trigger: json_col(r.get("trigger")?),
            actions: json_col(r.get("actions")?),
            created_by: r.get("created_by")?,
            created_at: r.get("created_at")?,
            updated_at: r.get("updated_at")?,
        })
    }

    pub fn json(&self) -> Value {
        json!({
            "id": self.id,
            "workspaceId": self.workspace_id,
            "dbId": self.db_id,
            "name": self.name,
            "enabled": self.enabled,
            "trigger": self.trigger,
            "actions": self.actions,
            "createdBy": self.created_by,
            "createdAt": self.created_at,
            "updatedAt": self.updated_at,
        })
    }
}

pub fn list(conn: &Connection, db_id: &str) -> ApiResult<Vec<AutomationRow>> {
    let mut stmt = conn.prepare(&format!("SELECT {COLUMNS} FROM automations WHERE db_id = ?1 ORDER BY created_at, rowid"))?;
    let rows = stmt.query_map([db_id], AutomationRow::from_row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn get(conn: &Connection, id: &str) -> ApiResult<AutomationRow> {
    optional(conn.query_row(&format!("SELECT {COLUMNS} FROM automations WHERE id = ?1"), [id], AutomationRow::from_row))?.ok_or_else(|| not_found("automation"))
}

fn assert_actions_refer_to_db(conn: &Connection, db_id: &str, workspace_id: &str, actions: &Value) -> ApiResult<()> {
    let props = databases::list_properties(conn, db_id)?;
    for action in actions.as_array().map(Vec::as_slice).unwrap_or(&[]) {
        match AutomationAction::from_value(action) {
            Some(AutomationAction::SetProperty { property_id, .. }) if !props.iter().any(|p| p.id == property_id) => {
                return Err(bad_request(format!("unknown property {property_id}")));
            }
            Some(AutomationAction::SendEmail { user_id, .. }) => {
                let member: Option<String> =
                    optional(conn.query_row("SELECT id FROM memberships WHERE workspace_id = ?1 AND user_id = ?2", params![workspace_id, user_id], |r| r.get(0)))?;
                if member.is_none() {
                    return Err(bad_request("send_email recipients must be workspace members"));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn validate(trigger: Option<&Value>, actions: Option<&Value>) -> ApiResult<()> {
    let check = validate_automation(trigger, actions);
    if !check.ok {
        return Err(bad_request("invalid automation").with_details(json!(check.errors)));
    }
    Ok(())
}

/// `create` input; `trigger`/`actions` are the raw JSON (`None` = absent).
#[derive(Debug, Default, Clone)]
pub struct NewAutomation {
    pub name: String,
    pub trigger: Option<Value>,
    pub actions: Option<Value>,
    pub enabled: Option<bool>,
    pub user_id: String,
}

pub fn create(conn: &Connection, database: &DatabaseRow, input: NewAutomation) -> ApiResult<AutomationRow> {
    validate(input.trigger.as_ref(), input.actions.as_ref())?;
    let (trigger, actions) = (input.trigger.unwrap_or(Value::Null), input.actions.unwrap_or(Value::Null));
    assert_actions_refer_to_db(conn, &database.id, &database.workspace_id, &actions)?;
    let name = js::slice_utf16(input.name.trim(), 120);
    let name = if name.is_empty() { "Automation".to_string() } else { name };
    let now = db::now();
    Ok(conn.query_row(
        &format!(
            r#"INSERT INTO automations (id, workspace_id, db_id, name, enabled, "trigger", actions, created_by, created_at, updated_at)
               VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9) RETURNING {COLUMNS}"#
        ),
        params![db::new_id(), database.workspace_id, database.id, name, input.enabled.unwrap_or(true), to_json_text(&trigger), to_json_text(&actions), input.user_id, now],
        AutomationRow::from_row,
    )?)
}

/// `update` patch; a JSON null trigger/actions keeps the stored one (TS `??`).
#[derive(Debug, Default, Clone)]
pub struct AutomationPatch {
    pub name: Option<String>,
    pub trigger: Option<Value>,
    pub actions: Option<Value>,
    pub enabled: Option<bool>,
}

pub fn update(conn: &Connection, row: &AutomationRow, patch: AutomationPatch) -> ApiResult<AutomationRow> {
    let trigger = patch.trigger.filter(|t| !t.is_null()).unwrap_or_else(|| row.trigger.clone());
    let actions = patch.actions.filter(|a| !a.is_null()).unwrap_or_else(|| row.actions.clone());
    validate(Some(&trigger), Some(&actions))?;
    assert_actions_refer_to_db(conn, &row.db_id, &row.workspace_id, &actions)?;
    let name = patch.name.map(|n| {
        let n = js::slice_utf16(n.trim(), 120);
        if n.is_empty() { row.name.clone() } else { n }
    });
    Ok(conn.query_row(
        &format!(
            r#"UPDATE automations SET name = COALESCE(?1, name), enabled = COALESCE(?2, enabled), "trigger" = ?3, actions = ?4, updated_at = ?5
               WHERE id = ?6 RETURNING {COLUMNS}"#
        ),
        params![name, patch.enabled, to_json_text(&trigger), to_json_text(&actions), db::now(), row.id],
        AutomationRow::from_row,
    )?)
}

pub fn remove(conn: &Connection, id: &str) -> ApiResult<Option<AutomationRow>> {
    optional(conn.query_row(&format!("DELETE FROM automations WHERE id = ?1 RETURNING {COLUMNS}"), [id], AutomationRow::from_row))
}

/// The last 50 runs, newest first.
pub fn runs(conn: &Connection, automation_id: &str) -> ApiResult<Vec<Value>> {
    let mut stmt = conn.prepare("SELECT id, automation_id, entry_id, status, error, created_at FROM automation_runs WHERE automation_id = ?1 ORDER BY created_at DESC, rowid DESC LIMIT 50")?;
    let rows = stmt.query_map([automation_id], |r| {
        Ok(json!({
            "id": r.get::<_, String>(0)?,
            "automationId": r.get::<_, String>(1)?,
            "entryId": r.get::<_, Option<String>>(2)?,
            "status": r.get::<_, String>(3)?,
            "error": r.get::<_, Option<String>>(4)?,
            "createdAt": r.get::<_, String>(5)?,
        }))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn record_run(conn: &Connection, automation_id: &str, entry_id: &str, error: Option<&str>) -> ApiResult<()> {
    conn.execute(
        "INSERT INTO automation_runs (id, automation_id, entry_id, status, error, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![db::new_id(), automation_id, entry_id, if error.is_some() { "error" } else { "success" }, error, db::now()],
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Event processing
// ---------------------------------------------------------------------------------------------

/// Subscribes automations to `EntryChanged` (port of `registerAutomationHooks`).
pub fn register_hooks(state: &AppState) {
    state.events.on(|state, event| {
        let DomainEvent::EntryChanged { entry_id, db_id, created, changed, origin } = event else { return };
        // Neither automation nor plugin writes re-trigger automations (no loops between the two engines).
        if matches!(origin.as_deref(), Some(AUTOMATION_ORIGIN) | Some(crate::plugins::PLUGIN_ORIGIN)) {
            return;
        }
        let guard = pending().start();
        let (state, entry_id, db_id, created, changed) = (state.clone(), entry_id.clone(), db_id.clone(), *created, changed.clone().unwrap_or_default());
        tokio::spawn(async move {
            let _guard = guard;
            if let Err(err) = process(&state, &entry_id, &db_id, created, &changed).await {
                crate::logger::error("automation processing failed", json!({ "error": err.to_string() }));
            }
        });
    });
}

async fn process(state: &AppState, entry_id: &str, db_id: &str, created: bool, changed: &[String]) -> ApiResult<()> {
    let kind = if created { "entry.created" } else { "entry.updated" };
    let candidates: Vec<AutomationRow> = state.db.call(|c| list(c, db_id))?.into_iter().filter(|a| a.enabled && a.trigger.get("event").and_then(Value::as_str) == Some(kind)).collect();
    if candidates.is_empty() {
        return Ok(());
    }
    let (entry, properties) = state.db.call(|c| Ok((databases::get_entry(c, db_id, entry_id).ok(), databases::list_properties(c, db_id)?)))?;
    let Some(entry) = entry else { return Ok(()) };
    for automation in candidates {
        let trigger = AutomationTrigger::from_value(&automation.trigger);
        if let Some(watch) = trigger.watch.as_ref().filter(|w| !w.is_empty()) {
            if !created && !watch.iter().any(|w| changed.contains(w)) {
                continue;
            }
        }
        if let Some(conditions) = trigger.conditions.filter(|c| !c.is_empty()) {
            let config = ViewConfig { filters: Some(conditions), ..Default::default() };
            if apply_view(std::slice::from_ref(&entry), &properties, &config).is_empty() {
                continue;
            }
        }
        let mut error = None;
        for action in automation.actions.as_array().map(Vec::as_slice).unwrap_or(&[]) {
            if let Err(e) = run_action(state, &automation, action, &entry, &properties).await {
                error = Some(js::slice_utf16(&e, 500));
                break;
            }
        }
        state.db.call(|c| record_run(c, &automation.id, &entry.id, error.as_deref()))?;
    }
    Ok(())
}

async fn run_action(
    state: &AppState,
    automation: &AutomationRow,
    action: &Value,
    entry: &leyra_shared::database::DbEntry,
    properties: &[leyra_shared::database::DbProperty],
) -> Result<(), String> {
    let mut values: HashMap<String, String> = HashMap::from([("title".to_string(), entry.title.clone())]);
    for p in properties {
        values.insert(p.name.clone(), format_value(Some(p), entry.values.get(&p.id)));
    }
    let Some(action) = AutomationAction::from_value(action) else { return Ok(()) };
    match action {
        AutomationAction::SetProperty { property_id, value } => {
            let patch = EntryPatch { values: Some(Map::from_iter([(property_id, value)])), ..Default::default() };
            databases::update_entry(state, &automation.db_id, &entry.id, patch, Some(AUTOMATION_ORIGIN)).map_err(|e| e.message)?;
        }
        AutomationAction::CreatePage { title, parent_id } => {
            let title = interpolate(&title, &values);
            let text = format!("Created by automation “{}” for “{}”.", automation.name, entry.title);
            pages::create(
                state,
                CreatePage {
                    workspace_id: automation.workspace_id.clone(),
                    parent_id,
                    title: Some(if title.is_empty() { "Untitled".into() } else { title }),
                    // `userId: createdBy ?? undefined`: pages::create stores an empty user_id as no creator.
                    user_id: automation.created_by.clone().unwrap_or_default(),
                    blocks: Some(vec![json!({ "id": db::new_id(), "type": "paragraph", "props": { "text": text }, "children": [] })]),
                    ..Default::default()
                },
            )
            .map_err(|e| e.message)?;
        }
        AutomationAction::SendEmail { user_id, subject, body } => {
            let email: Option<String> = state.db.call(|c| optional(c.query_row("SELECT email FROM users WHERE id = ?1", [&user_id], |r| r.get(0)))).map_err(|e| e.message)?;
            let Some(email) = email else { return Err("recipient not found".into()) };
            let body = body.unwrap_or_else(|| format!("Entry “{{{{title}}}}” triggered “{}”.", automation.name));
            crate::mail::send_mail(state, crate::mail::Mail { to: email, subject: interpolate(&subject, &values), text: interpolate(&body, &values), html: None }).await;
        }
    }
    Ok(())
}
