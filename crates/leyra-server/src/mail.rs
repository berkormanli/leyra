//! Outgoing mail (port of modules/mail/mailer.ts + smtp.ts). SMTP delivery: PLACEHOLDER (owner:
//! files/search area). Without SMTP_HOST, or in tests, mails go to the in-memory outbox.

use std::sync::Mutex;

use serde::Serialize;

use crate::config::MailConfig;
use crate::state::AppState;

#[derive(Debug, Clone, Serialize)]
pub struct Mail {
    pub to: String,
    pub subject: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub html: Option<String>,
}

pub struct Mailer {
    /// Sent mails kept in memory (no SMTP configured, or tests).
    pub outbox: Mutex<Vec<Mail>>,
}

impl Mailer {
    pub fn new(_config: &MailConfig) -> Self {
        Mailer { outbox: Mutex::new(Vec::new()) }
    }

    pub fn outbox(&self) -> Vec<Mail> {
        self.outbox.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub fn clear_outbox(&self) {
        self.outbox.lock().unwrap_or_else(|p| p.into_inner()).clear();
    }
}

/// Sends (or, without SMTP_HOST / in tests, keeps in the outbox) a message. Never fails the caller.
pub async fn send_mail(state: &AppState, mail: Mail) {
    let config = &state.config;
    if config.is_test || config.mail.host.is_empty() {
        if !config.is_test {
            crate::logger::info("mail (no SMTP configured)", serde_json::json!({ "to": mail.to, "subject": mail.subject, "text": mail.text }));
        }
        state.mailer.outbox.lock().unwrap_or_else(|p| p.into_inner()).push(mail);
        return;
    }
    crate::logger::error("mail delivery failed", serde_json::json!({ "to": mail.to, "error": "SMTP not ported yet" }));
}
