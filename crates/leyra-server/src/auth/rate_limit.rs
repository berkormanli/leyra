//! Fixed-window in-memory rate limiter (per process).

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub struct RateLimiter {
    limit: u32,
    window: Duration,
    hits: Mutex<HashMap<String, (u32, Instant)>>,
}

impl RateLimiter {
    pub fn new(limit: u32, window_ms: u64) -> Self {
        Self { limit, window: Duration::from_millis(window_ms), hits: Mutex::new(HashMap::new()) }
    }

    /// Returns true when the call is allowed.
    pub fn take(&self, key: &str) -> bool {
        let now = Instant::now();
        let mut hits = self.hits.lock().unwrap_or_else(|p| p.into_inner());
        match hits.get_mut(key) {
            Some((count, reset_at)) if *reset_at > now => {
                *count += 1;
                *count <= self.limit
            }
            _ => {
                hits.insert(key.to_string(), (1, now + self.window));
                if hits.len() > 10_000 {
                    hits.retain(|_, (_, reset_at)| *reset_at > now);
                }
                true
            }
        }
    }

    pub fn reset(&self) {
        self.hits.lock().unwrap_or_else(|p| p.into_inner()).clear();
    }
}
