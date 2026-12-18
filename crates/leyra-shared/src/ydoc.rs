//! Page documents on yrs, binary compatible with the Yjs clients (port of
//! packages/shared/src/ydoc.ts).
//!
//! Layout:
//!   doc.getArray("blocks") -> Y.Map { id: string, type: string, text: Y.Text, props: object }
//! `props` never contains `text`; the text lives in the Y.Text so concurrent edits merge per
//! character.
//!
//! Text offsets are UTF-16 code units (Yjs semantics): always create documents with [`new_doc`]
//! (yrs defaults to UTF-8 byte offsets).

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::{Map as JsonMap, Number as JsonNumber, Value};
use yrs::updates::decoder::Decode;
use yrs::updates::encoder::Encode;
use yrs::{
    Any, Array, ArrayRef, ClientID, Doc, GetString, In, Map, MapPrelim, MapRef, Number, OffsetKind, Options, Out, ReadTxn, StateVector, Text,
    TextPrelim, TextRef, Transact, TransactionMut, Update,
};

use crate::blocks::{BlockNode, BlockProps, BlockType};

pub use yrs;

pub const BLOCKS_KEY: &str = "blocks";
pub const META_KEY: &str = "meta";

/// Errors decoding or applying binary Yjs data.
#[derive(Debug)]
pub struct YError(pub String);

impl std::fmt::Display for YError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for YError {}

/// A new document with Yjs-compatible (UTF-16) text offsets and a random client id.
pub fn new_doc() -> Doc {
    let options = Options { offset_kind: OffsetKind::Utf16, ..Options::default() };
    Doc::with_options(options)
}

/// [`new_doc`] with a fixed client id (tests, deterministic fixtures).
pub fn new_doc_with_client(client_id: u64) -> Doc {
    let mut options = Options::with_client_id(ClientID::new(client_id));
    options.offset_kind = OffsetKind::Utf16;
    Doc::with_options(options)
}

/// A document holding `state` (a v1 update; empty = empty doc).
pub fn doc_from_state(state: &[u8]) -> Result<Doc, YError> {
    let doc = new_doc();
    if !state.is_empty() {
        apply_update(&doc, state)?;
    }
    Ok(doc)
}

/// `getBlocksArray`. Takes a write transaction internally: call it before opening one.
pub fn blocks_array(doc: &Doc) -> ArrayRef {
    doc.get_or_insert_array(BLOCKS_KEY)
}

/// `Y.applyUpdate(doc, update)` (v1 encoding).
pub fn apply_update(doc: &Doc, update: &[u8]) -> Result<(), YError> {
    let update = Update::decode_v1(update).map_err(|e| YError(format!("decode: {e}")))?;
    doc.transact_mut().apply_update(update).map_err(|e| YError(format!("apply: {e}")))
}

/// `Y.encodeStateAsUpdate(doc)`
pub fn encode_state(doc: &Doc) -> Vec<u8> {
    doc.transact().encode_state_as_update_v1(&StateVector::default())
}

/// `Y.encodeStateVector(doc)`
pub fn encode_state_vector(doc: &Doc) -> Vec<u8> {
    doc.transact().state_vector().encode_v1()
}

pub fn state_vector(doc: &Doc) -> StateVector {
    doc.transact().state_vector()
}

/// `Y.encodeStateAsUpdate(doc, stateVector)`: what `doc` has that the given state vector lacks.
pub fn encode_diff(doc: &Doc, state_vector: &StateVector) -> Vec<u8> {
    doc.transact().encode_diff_v1(state_vector)
}

/// [`encode_diff`] with an encoded (v1) state vector.
pub fn encode_diff_from(doc: &Doc, encoded_state_vector: &[u8]) -> Result<Vec<u8>, YError> {
    Ok(encode_diff(doc, &decode_state_vector(encoded_state_vector)?))
}

pub fn decode_state_vector(bytes: &[u8]) -> Result<StateVector, YError> {
    StateVector::decode_v1(bytes).map_err(|e| YError(format!("state vector: {e}")))
}

// ---------------------------------------------------------------------------------------------
// JSON <-> Any

/// JS has one number type; Yjs writes integers as varints and others as floats. Both map to the
/// JSON `JSON.stringify` would print (integral floats without a fraction).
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
            Some(i) if i.unsigned_abs() < (1u64 << 53) => Any::Number(Number::Int(i)),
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

fn map_string<T: ReadTxn>(txn: &T, map: &MapRef, key: &str) -> Option<String> {
    match map.get(txn, key) {
        Some(Out::Any(Any::String(s))) => Some(s.to_string()),
        _ => None,
    }
}

fn map_props<T: ReadTxn>(txn: &T, map: &MapRef) -> BlockProps {
    match map.get(txn, "props") {
        Some(Out::Any(Any::Map(m))) => m.iter().map(|(k, v)| (k.clone(), any_to_json(v))).collect::<JsonMap<_, _>>(),
        _ => JsonMap::new(),
    }
}

/// `yBlockToNode`: unknown types read as paragraphs; text blocks get `props.text` from the Y.Text.
pub fn y_block_to_node<T: ReadTxn>(txn: &T, map: &MapRef) -> BlockNode {
    let block_type = map_string(txn, map, "type").and_then(|t| BlockType::parse(&t)).unwrap_or(BlockType::Paragraph);
    let mut props = map_props(txn, map);
    if block_type.is_text() {
        let text = match map.get(txn, "text") {
            Some(Out::YText(t)) => t.get_string(txn),
            _ => String::new(),
        };
        props.insert("text".into(), Value::String(text));
    }
    let id = match map.get(txn, "id") {
        Some(Out::Any(Any::String(s))) => s.to_string(),
        Some(Out::Any(other)) => any_to_json(&other).to_string(),
        _ => String::new(),
    };
    BlockNode { id, block_type, props, children: vec![] }
}

/// `readBlocks`
pub fn read_blocks(doc: &Doc) -> Vec<BlockNode> {
    let arr = blocks_array(doc);
    let txn = doc.transact();
    read_blocks_in(&txn, &arr)
}

pub fn read_blocks_in<T: ReadTxn>(txn: &T, arr: &ArrayRef) -> Vec<BlockNode> {
    arr.iter(txn)
        .filter_map(|item| match item {
            Out::YMap(map) => Some(y_block_to_node(txn, &map)),
            _ => None,
        })
        .collect()
}

fn strip_text(props: &BlockProps) -> BlockProps {
    let mut rest = props.clone();
    rest.remove("text");
    rest
}

/// `createYBlock`: the prelim map `{id, type, text: Y.Text, props (without text)}`.
pub fn y_block_prelim(block: &BlockNode) -> MapPrelim {
    let mut map: HashMap<Arc<str>, In> = HashMap::new();
    map.insert("id".into(), In::Any(Any::from(block.id.clone())));
    map.insert("type".into(), In::Any(Any::from(block.block_type.as_str())));
    map.insert("text".into(), In::from(TextPrelim::new(block.text())));
    map.insert("props".into(), In::Any(json_to_any(&Value::Object(strip_text(&block.props)))));
    MapPrelim::from_iter(map)
}

/// `applyTextDiff`: the minimal insert/delete turning `text` into `next` (common prefix/suffix, in
/// UTF-16 units).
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

fn update_y_block(txn: &mut TransactionMut, map: &MapRef, block: &BlockNode) {
    if map_string(txn, map, "type").as_deref() != Some(block.block_type.as_str()) {
        map.insert(txn, "type", Any::from(block.block_type.as_str()));
    }
    let next_props = strip_text(&block.props);
    if map_props(txn, map) != next_props {
        map.insert(txn, "props", json_to_any(&Value::Object(next_props)));
    }
    let text = match map.get(txn, "text") {
        Some(Out::YText(t)) => t,
        _ => map.insert(txn, "text", TextPrelim::new("")),
    };
    apply_text_diff(txn, &text, block.text());
}

fn block_id_at<T: ReadTxn>(txn: &T, arr: &ArrayRef, index: u32) -> Option<String> {
    match arr.get(txn, index)? {
        Out::YMap(map) => map_string(txn, &map, "id"),
        _ => None,
    }
}

/// `reconcileBlocks` inside an open transaction: removed ids are deleted, new ids inserted,
/// existing ones updated in place (text via diff); moved blocks are re-created at their new
/// position.
pub fn reconcile_blocks_in(txn: &mut TransactionMut, arr: &ArrayRef, next: &[BlockNode]) {
    let next_ids: std::collections::HashSet<&str> = next.iter().map(|b| b.id.as_str()).collect();
    let mut i = arr.len(txn);
    while i > 0 {
        i -= 1;
        let keep = block_id_at(txn, arr, i).is_some_and(|id| next_ids.contains(id.as_str()));
        if !keep {
            arr.remove(txn, i);
        }
    }
    for (i, block) in next.iter().enumerate() {
        let i = i as u32;
        if i < arr.len(txn) && block_id_at(txn, arr, i).as_deref() == Some(block.id.as_str()) {
            if let Some(Out::YMap(map)) = arr.get(txn, i) {
                update_y_block(txn, &map, block);
            }
            continue;
        }
        let len = arr.len(txn);
        if let Some(existing) = (i + 1..len).find(|&j| block_id_at(txn, arr, j).as_deref() == Some(block.id.as_str())) {
            arr.remove(txn, existing);
        }
        arr.insert(txn, i, y_block_prelim(block));
    }
    let len = arr.len(txn);
    if len > next.len() as u32 {
        arr.remove_range(txn, next.len() as u32, len - next.len() as u32);
    }
}

/// `reconcileBlocks(doc, next)`: one transaction.
pub fn reconcile_blocks(doc: &Doc, next: &[BlockNode]) {
    let arr = blocks_array(doc);
    let mut txn = doc.transact_mut();
    reconcile_blocks_in(&mut txn, &arr, next);
}

/// `appendBlocks(doc, blocks)`: one transaction.
pub fn append_blocks(doc: &Doc, blocks: &[BlockNode]) {
    let arr = blocks_array(doc);
    let mut txn = doc.transact_mut();
    append_blocks_in(&mut txn, &arr, blocks);
}

pub fn append_blocks_in(txn: &mut TransactionMut, arr: &ArrayRef, blocks: &[BlockNode]) {
    for block in blocks {
        arr.push_back(txn, y_block_prelim(block));
    }
}

/// `createDocFromBlocks`
pub fn create_doc_from_blocks(blocks: &[BlockNode]) -> Doc {
    let doc = new_doc();
    append_blocks(&doc, blocks);
    doc
}

/// `plaintextFromBlocks`: the search projection (text, or an embed's url/name), one per line.
pub fn plaintext_from_blocks(blocks: &[BlockNode]) -> String {
    blocks
        .iter()
        .map(|b| match b.props.get("text") {
            Some(Value::String(t)) => t.clone(),
            _ if b.block_type == BlockType::Embed => match b.props.get("url").filter(|v| !v.is_null()).or_else(|| b.props.get("name").filter(|v| !v.is_null())) {
                Some(Value::String(s)) => s.clone(),
                Some(other) => other.to_string(),
                None => String::new(),
            },
            _ => String::new(),
        })
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// `plaintextFromDoc`
pub fn plaintext_from_doc(doc: &Doc) -> String {
    plaintext_from_blocks(&read_blocks(doc))
}

fn build_update(current_state: Option<&[u8]>, edit: impl FnOnce(&Doc)) -> Result<Vec<u8>, YError> {
    let doc = doc_from_state(current_state.unwrap_or_default())?;
    // Create the root type before taking the state vector, like Yjs (root types are not items).
    blocks_array(&doc);
    let before = state_vector(&doc);
    edit(&doc);
    Ok(encode_diff(&doc, &before))
}

/// `buildReplaceUpdate`: an update replacing the content of a document holding `current_state`
/// with `blocks` (REST writes, restores).
pub fn build_replace_update(current_state: Option<&[u8]>, blocks: &[BlockNode]) -> Result<Vec<u8>, YError> {
    build_update(current_state, |doc| reconcile_blocks(doc, blocks))
}

/// `buildAppendUpdate`: an update appending `blocks` after the current content.
pub fn build_append_update(current_state: Option<&[u8]>, blocks: &[BlockNode]) -> Result<Vec<u8>, YError> {
    build_update(current_state, |doc| append_blocks(doc, blocks))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::{create_block, props};
    use serde_json::json;

    fn texts(doc: &Doc) -> Vec<String> {
        read_blocks(doc).iter().map(|b| b.text().to_string()).collect()
    }

    #[test]
    fn round_trips_blocks() {
        let blocks = vec![
            create_block(BlockType::Heading, props(&[("text", json!("Title")), ("level", json!(2))])),
            create_block(BlockType::Todo, props(&[("text", json!("ship ✓ 😀")), ("done", json!(false))])),
            create_block(BlockType::Embed, props(&[("url", json!("https://x.test"))])),
        ];
        let doc = create_doc_from_blocks(&blocks);
        let read = read_blocks(&doc);
        assert_eq!(read, blocks);
        assert_eq!(plaintext_from_doc(&doc), "Title\nship ✓ 😀\nhttps://x.test");
        // full state re-applies into an empty document
        let copy = doc_from_state(&encode_state(&doc)).unwrap();
        assert_eq!(read_blocks(&copy), blocks);
    }

    #[test]
    fn reconciles_with_minimal_updates() {
        let a = create_block(BlockType::Paragraph, props(&[("text", json!("hello"))]));
        let b = create_block(BlockType::Paragraph, props(&[("text", json!("b"))]));
        let c = create_block(BlockType::Quote, props(&[("text", json!("c"))]));
        let doc = create_doc_from_blocks(&[a.clone(), b.clone(), c.clone()]);
        let mut a2 = a.clone();
        a2.props.insert("text".into(), json!("hello 😀 world"));
        reconcile_blocks(&doc, &[c.clone(), a2.clone()]);
        assert_eq!(texts(&doc), vec!["c", "hello 😀 world"]);
        let mut a3 = a2.clone();
        a3.props.insert("text".into(), json!("he😀 world"));
        reconcile_blocks(&doc, &[c.clone(), a3]);
        assert_eq!(texts(&doc), vec!["c", "he😀 world"]);
        reconcile_blocks(&doc, &[]);
        assert!(read_blocks(&doc).is_empty());
    }

    #[test]
    fn replace_and_append_updates_merge_into_peers() {
        let base = create_doc_from_blocks(&[create_block(BlockType::Paragraph, props(&[("text", json!("first"))]))]);
        let state = encode_state(&base);
        let peer = doc_from_state(&state).unwrap();
        let append = build_append_update(Some(&state), &[create_block(BlockType::Todo, props(&[("text", json!("task")), ("done", json!(true))]))]).unwrap();
        apply_update(&peer, &append).unwrap();
        assert_eq!(texts(&peer), vec!["first", "task"]);
        let replace = build_replace_update(Some(&encode_state(&peer)), &[create_block(BlockType::Heading, props(&[("text", json!("Only")), ("level", json!(1))]))]).unwrap();
        apply_update(&peer, &replace).unwrap();
        let read = read_blocks(&peer);
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].block_type, BlockType::Heading);
        assert_eq!(read[0].props["level"], json!(1));
        // An empty replace on an empty doc is an empty update (2 bytes).
        assert_eq!(build_replace_update(None, &[]).unwrap().len(), 2);
    }
}
