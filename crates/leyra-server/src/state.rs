//! Shared application state handed to every handler and background task.

use std::sync::Arc;

use tokio::sync::broadcast;

use crate::auth::rate_limit::RateLimiter;
use crate::config::Config;
use crate::db::Db;
use crate::events::{DomainEvent, EventBus, RoomNotice};

#[derive(Clone)]
pub struct AppState(Arc<Inner>);

pub struct Inner {
    pub config: Config,
    pub db: Db,
    pub events: EventBus,
    pub rooms: broadcast::Sender<RoomNotice>,
    pub auth_limiter: RateLimiter,
    pub storage: crate::files::storage::Storage,
    pub search: crate::search::Search,
    pub mailer: crate::mail::Mailer,
    pub sync: crate::sync::Hub,
    pub plugins: crate::plugins::Engine,
}

impl std::ops::Deref for AppState {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}

impl AppState {
    /// Opens the database and builds every service. Call [`crate::start_background`] once after.
    pub fn new(config: Config) -> anyhow::Result<AppState> {
        let db = Db::open_configured(&config.db_path, config.postgres_url.as_deref())?;
        let (rooms, _) = broadcast::channel(1024);
        let inner = Inner {
            auth_limiter: RateLimiter::new(config.auth.rate_limit_per_minute, 60_000),
            storage: crate::files::storage::Storage::new(&config.storage)?,
            search: crate::search::Search::new(&config, db.is_postgres())?,
            mailer: crate::mail::Mailer::new(&config.mail),
            sync: crate::sync::Hub::new(),
            plugins: crate::plugins::Engine::new(),
            events: EventBus::default(),
            rooms,
            db,
            config,
        };
        Ok(AppState(Arc::new(inner)))
    }

    pub fn emit(&self, event: DomainEvent) {
        self.events.emit(self, event);
    }

    /// Port of `notifyRoom`: tells the sync hub about a change to a room. Never fails.
    pub fn notify_room(&self, notice: RoomNotice) {
        let _ = self.rooms.send(notice);
    }
}
