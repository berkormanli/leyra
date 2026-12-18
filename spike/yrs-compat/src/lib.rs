//! Rust port of the page-document layout in `packages/shared/src/ydoc.ts`, on yrs.
//!
//!   doc.getArray("blocks") -> Y.Map { id: string, type: string, text: Y.Text, props: object }
//!
//! Text offsets must be UTF-16 code units (Yjs semantics), so every doc is created with
//! `OffsetKind::Utf16`; yrs defaults to UTF-8 bytes.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::{Map as JsonMap, Number as JsonNumber, Value};
use yrs::updates::decoder::Decode;
use yrs::updates::encoder::Encode;
use yrs::{
    Any, Array, ArrayRef, ClientID, Doc, GetString, In, Map, MapPrelim, MapRef, Number, OffsetKind, Options, Out, ReadTxn,
    StateVector, Text, TextPrelim, TextRef, Transact, TransactionMut, Update,
};

pub const BLOCKS_KEY: &str = "blocks";

pub const BLOCK_TYPES: &[&str] = &[
    "paragraph",
    "heading",
    "bulleted_list",
    "numbered_list",
    "todo",
    "quote",
    "code",
    "divider",
    "database_view",
    "embed",
];

pub const TEXT_BLOCK_TYPES: &[&str] = &["paragraph", "heading", "bulleted_list", "numbered_list", "todo", "quote", "code"];

/// A new page document with Yjs-compatible (UTF-16) text offsets.
pub fn new_doc(client_id: Option<u64>) -> Doc {
    let mut options = match client_id {
        Some(id) => Options::with_client_id(ClientID::new(id)),
        None => Options::default(),
    };
    options.offset_kind = OffsetKind::Utf16;
    Doc::with_options(options)
}

pub fn blocks_array(doc: &Doc) -> ArrayRef {
    doc.get_or_insert_array(BLOCKS_KEY)
}

pub fn apply_update(doc: &Doc, update: &[u8]) -> anyhow::Result<()> {
    let update = Update::decode_v1(update)?;
    doc.transact_mut().apply_update(update)?;
    Ok(())
}

pub fn encode_state(doc: &Doc) -> Vec<u8> {
    doc.transact().encode_state_as_update_v1(&StateVector::default())
}

pub fn encode_state_vector(doc: &Doc) -> Vec<u8> {
    doc.transact().state_vector().encode_v1()
}

pub fn encode_diff(doc: &Doc, remote_state_vector: &[u8]) -> anyhow::Result<Vec<u8>> {
    let sv = StateVector::decode_v1(remote_state_vector)?;
    Ok(doc.transact().encode_diff_v1(&sv))
}

pub fn decode_state_vector(bytes: &[u8]) -> anyhow::Result<StateVector> {
    Ok(StateVector::decode_v1(bytes)?)
}

// ---------------------------------------------------------------------------------------------
// JSON <-> Any

/// JS numbers have one type; Yjs writes integers as varints and others as floats. Map both to the
/// JSON a JS `JSON.stringify` would print (integral floats print without a fraction).
fn number_to_json(n: &Number) -> Value {
    match n {
        Number::Int(i) => Value::Number(JsonNumber::from(*i)),
        Number::Float(f) if f.fract() == 0.0 && f.abs() < 9.007_199_254_740_992e15 => Value::Number(JsonNumber::from(*f as i64)),
        Number::Float(f) => JsonNumber::from_f64(*f).map(Value::Number).unwrap_or(Value::Null),
    }
}

pub fn any_to_json(any: &Any) -> Value {
    match any {
        Any::Null | Any::Undefined => Value::Null,
        Any::Bool(b) => Value::Bool(*b),
        Any::Number(n) => number_to_json(n),
        Any::String(s) => Value::String(s.to_string()),
        Any::Buffer(b) => Value::Array(b.iter().map(|x| Value::from(*x)).collect()),
        Any::Array(items) => Value::Array(items.iter().map(any_to_json).collect()),
        Any::Map(map) => Value::Object(map.iter().map(|(k, v)| (k.clone(), any_to_json(v))).collect()),
    }
}

pub fn json_to_any(value: &Value) -> Any {
    match value {
        Value::Null => Any::Null,
        Value::Bool(b) => Any::Bool(*b),
        Value::Number(n) => match n.as_i64() {
            // Yjs writes safe integers as varints; keep that so encodings match.
            Some(i) if i.unsigned_abs() <= (1u64 << 53) - 1 => Any::Number(Number::Int(i)),
            _ => Any::Number(Number::Float(n.as_f64().unwrap_or(0.0))),
        },
        Value::String(s) => Any::String(Arc::from(s.as_str())),
        Value::Array(items) => Any::Array(items.iter().map(json_to_any).collect::<Vec<_>>().into()),
        Value::Object(map) => {
            let m: HashMap<String, Any> = map.iter().map(|(k, v)| (k.clone(), json_to_any(v))).collect();
            Any::Map(Arc::new(m))
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Blocks

/// Same JSON shape as the TS `BlockNode` (`{id, type, props, children: []}`), text in `props.text`.
pub fn block_to_json<T: ReadTxn>(txn: &T, map: &MapRef) -> Value {
    let raw_type = match map.get(txn, "type") {
        Some(Out::Any(Any::String(s))) => s.to_string(),
        _ => String::new(),
    };
    let block_type = if BLOCK_TYPES.contains(&raw_type.as_str()) { raw_type } else { "paragraph".to_string() };
    let mut props = match map.get(txn, "props") {
        Some(Out::Any(Any::Map(m))) => m.iter().map(|(k, v)| (k.clone(), any_to_json(v))).collect::<JsonMap<_, _>>(),
        _ => JsonMap::new(),
    };
    if TEXT_BLOCK_TYPES.contains(&block_type.as_str()) {
        let text = match map.get(txn, "text") {
            Some(Out::YText(t)) => t.get_string(txn),
            _ => String::new(),
        };
        props.insert("text".into(), Value::String(text));
    }
    let id = match map.get(txn, "id") {
        Some(Out::Any(Any::String(s))) => s.to_string(),
        _ => String::new(),
    };
    serde_json::json!({ "id": id, "type": block_type, "props": Value::Object(props), "children": [] })
}

pub fn read_blocks(doc: &Doc) -> Vec<Value> {
    // get_or_insert_array takes a write transaction: it must run before the read txn is opened.
    let arr = blocks_array(doc);
    let txn = doc.transact();
    arr.iter(&txn)
        .filter_map(|item| match item {
            Out::YMap(map) => Some(block_to_json(&txn, &map)),
            _ => None,
        })
        .collect()
}

pub fn block_text(block: &Value) -> Option<&str> {
    block.get("props")?.get("text")?.as_str()
}

/// TS `plaintextFromBlocks`.
pub fn plaintext(blocks: &[Value]) -> String {
    blocks
        .iter()
        .map(|b| {
            if let Some(t) = block_text(b) {
                return t.to_string();
            }
            if b["type"] == "embed" {
                let p = &b["props"];
                return p.get("url").or_else(|| p.get("name")).and_then(|v| v.as_str()).unwrap_or("").to_string();
            }
            String::new()
        })
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// TS `createYBlock`: `{id, type, text: Y.Text, props (without text)}`.
pub fn block_prelim(block: &Value) -> MapPrelim {
    let id = block["id"].as_str().unwrap_or_default().to_string();
    let block_type = block["type"].as_str().unwrap_or("paragraph").to_string();
    let mut props = block["props"].as_object().cloned().unwrap_or_default();
    let text = props.remove("text").and_then(|t| t.as_str().map(str::to_string)).unwrap_or_default();
    let mut map: HashMap<Arc<str>, In> = HashMap::new();
    map.insert("id".into(), In::Any(Any::from(id)));
    map.insert("type".into(), In::Any(Any::from(block_type)));
    map.insert("text".into(), In::from(TextPrelim::new(text)));
    map.insert("props".into(), In::Any(json_to_any(&Value::Object(props))));
    MapPrelim::from_iter(map)
}

pub fn append_blocks(txn: &mut TransactionMut, arr: &ArrayRef, blocks: &[Value]) {
    for b in blocks {
        arr.push_back(txn, block_prelim(b));
    }
}

pub fn block_text_ref<T: ReadTxn>(txn: &T, arr: &ArrayRef, index: u32) -> Option<TextRef> {
    match arr.get(txn, index)? {
        Out::YMap(map) => match map.get(txn, "text")? {
            Out::YText(t) => Some(t),
            _ => None,
        },
        _ => None,
    }
}

/// TS `applyTextDiff`: minimal insert/delete via common prefix/suffix, in UTF-16 units.
pub fn apply_text_diff(txn: &mut TransactionMut, text: &TextRef, next: &str) {
    let current: Vec<u16> = text.get_string(txn).encode_utf16().collect();
    let wanted: Vec<u16> = next.encode_utf16().collect();
    if current == wanted {
        return;
    }
    let mut start = 0;
    let max_start = current.len().min(wanted.len());
    while start < max_start && current[start] == wanted[start] {
        start += 1;
    }
    let (mut end_cur, mut end_next) = (current.len(), wanted.len());
    while end_cur > start && end_next > start && current[end_cur - 1] == wanted[end_next - 1] {
        end_cur -= 1;
        end_next -= 1;
    }
    if end_cur > start {
        text.remove_range(txn, start as u32, (end_cur - start) as u32);
    }
    if end_next > start {
        let inserted = String::from_utf16_lossy(&wanted[start..end_next]);
        text.insert(txn, start as u32, &inserted);
    }
}
