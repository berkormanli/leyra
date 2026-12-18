//! Periodic jobs (port of modules/jobs/scheduler.ts) and the files event hooks.
//!
//! - `files.cleanup` (hourly): orphaned uploads (TECHNICAL_SOURCE_OF_TRUTH.md §8).
//! - `deltas.compact` (every 6 hours, §5) was a sync-side job in the Bun server.
//!   TODO(merge): call the docs store's compaction (`crate::docs::store`, sync area) from here once
//!   it exists, unless `sync::start` schedules it itself.

use std::future::Future;
use std::time::Duration;

use serde_json::json;

use crate::state::AppState;

const HOUR: Duration = Duration::from_secs(60 * 60);

/// Runs `f` every `period` (first run after one period, like `setInterval`), logging the outcome.
fn every<F, Fut, T>(state: &AppState, name: &'static str, period: Duration, f: F)
where
    F: Fn(AppState) -> Fut + Send + 'static,
    Fut: Future<Output = Result<T, crate::http::ApiError>> + Send,
    T: serde::Serialize,
{
    let state = state.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            interval.tick().await;
            match f(state.clone()).await {
                Ok(result) => crate::logger::debug(&format!("job {name} done"), json!({ "result": result })),
                Err(err) => crate::logger::error(&format!("job {name} failed"), json!({ "error": err.to_string() })),
            }
        }
    });
}

/// API-side scheduled jobs. Call once per state, inside a tokio runtime.
pub fn start(state: &AppState) {
    crate::files::service::register_hooks(state);
    every(state, "files.cleanup", HOUR, |state| async move { crate::files::service::cleanup_orphans(&state, chrono::Utc::now().timestamp_millis()).await });
}
