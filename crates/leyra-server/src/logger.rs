//! Structured JSON logger (port of apps/backend/src/logger.ts): one JSON object per line.

use serde_json::{Map, Value, json};

fn write(level: &str, msg: &str, fields: Value) {
    let test = std::env::var("NODE_ENV").map(|v| v == "test").unwrap_or(false);
    if test && level != "error" {
        return;
    }
    let mut line = Map::new();
    line.insert("level".into(), json!(level));
    line.insert("time".into(), json!(crate::db::now()));
    line.insert("msg".into(), json!(msg));
    if let Value::Object(extra) = fields {
        line.extend(extra);
    }
    let text = Value::Object(line).to_string();
    if level == "error" || level == "warn" {
        eprintln!("{text}");
    } else {
        println!("{text}");
    }
}

pub fn debug(msg: &str, fields: Value) {
    if std::env::var("LOG_LEVEL").map(|v| v == "debug").unwrap_or(false) {
        write("debug", msg, fields);
    }
}
pub fn info(msg: &str, fields: Value) {
    write("info", msg, fields);
}
pub fn warn(msg: &str, fields: Value) {
    write("warn", msg, fields);
}
pub fn error(msg: &str, fields: Value) {
    write("error", msg, fields);
}
