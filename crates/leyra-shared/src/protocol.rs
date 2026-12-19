//! WebSocket sync protocol (port of packages/shared/src/protocol.ts).
//!
//! Message envelope: `{ type: "sync" | "awareness" | "ping" | ..., ... }` as JSON text frames.
//! Sync payloads are base64-encoded binary Yjs updates (v1); awareness payloads are JSON.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Lowercase/uppercase hex uuid, the same pattern as the TS `isUuid`.
pub fn is_uuid(value: &str) -> bool {
    let b = value.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}

pub const AWARENESS_THROTTLE_MS: u64 = 500;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AwarenessUser {
    pub id: String,
    pub name: String,
    pub color: String,
}

/// Presence of one connection. The server stamps `clientId` and `user` from the authenticated
/// connection; the optional fields serialize as `null` when unset, like the TS server sent them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AwarenessState {
    pub client_id: String,
    pub user: AwarenessUser,
    #[serde(default)]
    pub block_id: Option<String>,
    #[serde(default)]
    pub offset: Option<f64>,
    #[serde(default)]
    pub tool: Option<String>,
    #[serde(default)]
    pub view_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<i64>,
}

impl AwarenessState {
    /// Reads a client payload leniently: fields with the wrong type are dropped (the server only
    /// trusts `blockId`, `offset`, `tool` and `viewId` from clients anyway).
    pub fn from_value(value: &Value) -> Option<AwarenessState> {
        let obj = value.as_object()?;
        let client_id = obj.get("clientId")?.as_str()?.to_string();
        let str_field = |k: &str| obj.get(k).and_then(Value::as_str).map(str::to_string);
        let user = obj.get("user").and_then(Value::as_object);
        let user_field = |k: &str| user.and_then(|u| u.get(k)).and_then(Value::as_str).unwrap_or_default().to_string();
        Some(AwarenessState {
            client_id,
            user: AwarenessUser { id: user_field("id"), name: user_field("name"), color: user_field("color") },
            block_id: str_field("blockId"),
            offset: obj.get("offset").and_then(Value::as_f64),
            tool: str_field("tool"),
            view_id: str_field("viewId"),
            updated_at: obj.get("updatedAt").and_then(Value::as_i64),
        })
    }
}

/// Messages a client sends.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum ClientMessage {
    Sync {
        payload: String,
    },
    Awareness {
        payload: AwarenessState,
    },
    Ping,
    ViewSelect {
        view_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        actor_id: Option<String>,
    },
}

/// Messages the server sends.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum ServerMessage {
    Ready {
        doc_id: String,
        client_id: String,
        role: String,
        read_only: bool,
        persistent: bool,
    },
    /// `initial` messages carry the full server state plus its state vector so the client can send
    /// back only what the server lacks.
    Sync {
        payload: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        initial: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        state_vector: Option<String>,
    },
    Awareness {
        states: Vec<AwarenessState>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        removed: Option<Vec<String>>,
    },
    Pong {
        server_time: i64,
    },
    ViewSelect {
        view_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        actor_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        actor_name: Option<String>,
        server: bool,
        server_time: i64,
    },
    DocChanged {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        entity_id: Option<String>,
    },
    Error {
        message: String,
    },
}

impl ServerMessage {
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn error(message: impl Into<String>) -> Self {
        ServerMessage::Error { message: message.into() }
    }
}

/// `parseClientMessage`: `None` for anything malformed or unknown.
pub fn parse_client_message(raw: &str) -> Option<ClientMessage> {
    let data: Value = serde_json::from_str(raw).ok()?;
    let obj = data.as_object()?;
    match obj.get("type")?.as_str()? {
        "sync" => Some(ClientMessage::Sync { payload: obj.get("payload")?.as_str()?.to_string() }),
        "awareness" => Some(ClientMessage::Awareness { payload: AwarenessState::from_value(obj.get("payload")?)? }),
        "ping" => Some(ClientMessage::Ping),
        "view_select" => Some(ClientMessage::ViewSelect {
            view_id: obj.get("viewId")?.as_str()?.to_string(),
            actor_id: obj.get("actorId").and_then(Value::as_str).map(str::to_string),
        }),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DocKind {
    Page,
    Db,
    View,
    Workspace,
}

impl DocKind {
    pub fn as_str(self) -> &'static str {
        match self {
            DocKind::Page => "page",
            DocKind::Db => "db",
            DocKind::View => "view",
            DocKind::Workspace => "workspace",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedDocId {
    pub kind: DocKind,
    pub id: String,
    /// `<kind>:<id>`
    pub room: String,
}

/// `parseDocId`: `page:<id>`, `db:<id>`, `view:<dbId>` (legacy `view-<dbId>`), `workspace:<id>` or a
/// bare page uuid.
pub fn parse_doc_id(raw: &str) -> Option<ParsedDocId> {
    let (kind, id) = if let Some(id) = raw.strip_prefix("page:") {
        (DocKind::Page, id)
    } else if let Some(id) = raw.strip_prefix("db:") {
        (DocKind::Db, id)
    } else if let Some(id) = raw.strip_prefix("view:") {
        (DocKind::View, id)
    } else if let Some(id) = raw.strip_prefix("workspace:") {
        (DocKind::Workspace, id)
    } else if let Some(id) = raw.strip_prefix("view-") {
        (DocKind::View, id)
    } else {
        (DocKind::Page, raw)
    };
    if !is_uuid(id) {
        return None;
    }
    Some(ParsedDocId { kind, id: id.to_string(), room: format!("{}:{id}", kind.as_str()) })
}

pub fn page_doc_id(page_id: &str) -> String {
    format!("page:{page_id}")
}
pub fn db_doc_id(db_id: &str) -> String {
    format!("db:{db_id}")
}
pub fn view_doc_id(db_id: &str) -> String {
    format!("view:{db_id}")
}
pub fn workspace_doc_id(workspace_id: &str) -> String {
    format!("workspace:{workspace_id}")
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// `toBase64` (standard alphabet, padded).
pub fn to_base64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// `fromBase64`: lenient like the TS one: characters outside the alphabet (padding, whitespace,
/// garbage) are skipped, trailing bits dropped.
pub fn from_base64(input: &str) -> Vec<u8> {
    let mut lookup = [255u8; 128];
    for (i, c) in B64.iter().enumerate() {
        lookup[*c as usize] = i as u8;
    }
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let (mut buffer, mut bits) = (0u32, 0u32);
    for c in input.bytes() {
        let value = if c < 128 { lookup[c as usize] } else { 255 };
        if value == 255 {
            continue;
        }
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buffer >> bits) & 0xff) as u8);
        }
    }
    out
}

const PRESENCE_COLORS: [&str; 8] = ["#e11d48", "#2563eb", "#16a34a", "#d97706", "#7c3aed", "#0891b2", "#db2777", "#4d7c0f"];

/// `colorForUser`: a stable presence color (hash over UTF-16 units, like the TS one).
pub fn color_for_user(user_id: &str) -> &'static str {
    let mut hash: u32 = 0;
    for unit in user_id.encode_utf16() {
        hash = hash.wrapping_mul(31).wrapping_add(u32::from(unit));
    }
    PRESENCE_COLORS[(hash % PRESENCE_COLORS.len() as u32) as usize]
}

#[cfg(test)]
mod tests {
    // packages/shared/tests/shared.test.ts: "base64 round-trips binary"
    #[test]
    fn base64_round_trips_binary() {
        use base64::Engine;
        for len in [0usize, 1, 2, 3, 4, 255, 1000] {
            let bytes: Vec<u8> = (0..len).map(|i| ((i * 37) % 256) as u8).collect();
            let encoded = super::to_base64(&bytes);
            assert_eq!(encoded, base64::engine::general_purpose::STANDARD.encode(&bytes));
            assert_eq!(super::from_base64(&encoded), bytes);
        }
    }

    use super::*;
    use serde_json::json;

    const ID: &str = "0b7e6a52-3c1f-4f3e-9a51-1d2c3b4a5f60";

    #[test]
    fn doc_ids() {
        assert_eq!(parse_doc_id(&format!("page:{ID}")).unwrap().room, format!("page:{ID}"));
        assert_eq!(parse_doc_id(ID).unwrap().kind, DocKind::Page);
        assert_eq!(parse_doc_id(&format!("view-{ID}")).unwrap().room, format!("view:{ID}"));
        assert_eq!(parse_doc_id(&format!("workspace:{ID}")).unwrap().kind, DocKind::Workspace);
        assert!(parse_doc_id("nope").is_none());
        assert!(parse_doc_id("db:123").is_none());
    }

    #[test]
    fn base64() {
        let bytes: Vec<u8> = (0..=255).collect();
        assert_eq!(from_base64(&to_base64(&bytes)), bytes);
        assert_eq!(to_base64(&[1, 2]), "AQI=");
        assert_eq!(from_base64("AQ I=\n"), vec![1, 2]);
    }

    #[test]
    fn messages() {
        let ready = ServerMessage::Ready { doc_id: "page:x".into(), client_id: "c".into(), role: "owner".into(), read_only: false, persistent: true };
        assert_eq!(
            serde_json::to_value(&ready).unwrap(),
            json!({ "type": "ready", "docId": "page:x", "clientId": "c", "role": "owner", "readOnly": false, "persistent": true })
        );
        let sync = ServerMessage::Sync { payload: "AA==".into(), initial: Some(true), state_vector: Some("AA==".into()) };
        assert_eq!(serde_json::to_value(&sync).unwrap(), json!({ "type": "sync", "payload": "AA==", "initial": true, "stateVector": "AA==" }));
        assert_eq!(serde_json::to_value(ServerMessage::DocChanged { reason: Some("meta".into()), entity_id: None }).unwrap(), json!({ "type": "doc_changed", "reason": "meta" }));
        assert_eq!(serde_json::to_value(ServerMessage::Pong { server_time: 5 }).unwrap(), json!({ "type": "pong", "serverTime": 5 }));
        let back: ServerMessage = serde_json::from_str(&sync.to_json()).unwrap();
        assert_eq!(back, sync);

        assert_eq!(parse_client_message(r#"{"type":"ping"}"#), Some(ClientMessage::Ping));
        assert_eq!(parse_client_message(r#"{"type":"sync","payload":"AA=="}"#), Some(ClientMessage::Sync { payload: "AA==".into() }));
        assert_eq!(parse_client_message(r#"{"type":"sync","payload":1}"#), None);
        assert_eq!(parse_client_message(r#"{"type":"awareness","payload":{"user":{}}}"#), None);
        let Some(ClientMessage::Awareness { payload }) = parse_client_message(r#"{"type":"awareness","payload":{"clientId":"x","blockId":"b1","offset":"3"}}"#) else { panic!() };
        assert_eq!(payload.block_id.as_deref(), Some("b1"));
        assert_eq!(payload.offset, None);
        assert_eq!(
            parse_client_message(r#"{"type":"view_select","viewId":"v"}"#),
            Some(ClientMessage::ViewSelect { view_id: "v".into(), actor_id: None })
        );
        assert_eq!(parse_client_message("garbage"), None);
        assert_eq!(serde_json::to_value(ClientMessage::ViewSelect { view_id: "v".into(), actor_id: None }).unwrap(), json!({ "type": "view_select", "viewId": "v" }));
    }

    #[test]
    fn colors() {
        // hash("ab") = (97 * 31 + 98) = 3105; 3105 % 8 = 1
        assert_eq!(color_for_user("ab"), "#2563eb");
    }
}
