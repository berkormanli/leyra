//! Block model shared by the editor and the sync/persistence layer (port of
//! packages/shared/src/blocks.ts). Base block: `{ id, type, props, children }`; text-bearing blocks
//! keep their text in `props.text`.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockType {
    Paragraph,
    Heading,
    BulletedList,
    NumberedList,
    Todo,
    Quote,
    Code,
    Divider,
    DatabaseView,
    Embed,
}

/// `BLOCK_TYPES`, in the TS order.
pub const BLOCK_TYPES: [BlockType; 10] = [
    BlockType::Paragraph,
    BlockType::Heading,
    BlockType::BulletedList,
    BlockType::NumberedList,
    BlockType::Todo,
    BlockType::Quote,
    BlockType::Code,
    BlockType::Divider,
    BlockType::DatabaseView,
    BlockType::Embed,
];

pub const MAX_HEADING_LEVEL: i64 = 3;

/// The JSON type a prop must have (`typeof value`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropKind {
    String,
    Number,
    Boolean,
}

impl PropKind {
    pub fn as_str(self) -> &'static str {
        match self {
            PropKind::String => "string",
            PropKind::Number => "number",
            PropKind::Boolean => "boolean",
        }
    }

    pub fn matches(self, value: &Value) -> bool {
        matches!((self, value), (PropKind::String, Value::String(_)) | (PropKind::Number, Value::Number(_)) | (PropKind::Boolean, Value::Bool(_)))
    }
}

impl BlockType {
    pub fn as_str(self) -> &'static str {
        match self {
            BlockType::Paragraph => "paragraph",
            BlockType::Heading => "heading",
            BlockType::BulletedList => "bulleted_list",
            BlockType::NumberedList => "numbered_list",
            BlockType::Todo => "todo",
            BlockType::Quote => "quote",
            BlockType::Code => "code",
            BlockType::Divider => "divider",
            BlockType::DatabaseView => "database_view",
            BlockType::Embed => "embed",
        }
    }

    /// `isBlockType`
    pub fn parse(value: &str) -> Option<BlockType> {
        BLOCK_TYPES.iter().copied().find(|t| t.as_str() == value)
    }

    /// Member of `TEXT_BLOCK_TYPES` (editable text).
    pub fn is_text(self) -> bool {
        !matches!(self, BlockType::Divider | BlockType::DatabaseView | BlockType::Embed)
    }

    /// `PROP_SCHEMA[type]`: allowed props and their JSON types.
    pub fn prop_schema(self) -> &'static [(&'static str, PropKind)] {
        use PropKind::*;
        match self {
            BlockType::Paragraph | BlockType::BulletedList | BlockType::NumberedList | BlockType::Quote => &[("text", String)],
            BlockType::Heading => &[("text", String), ("level", Number)],
            BlockType::Todo => &[("text", String), ("done", Boolean)],
            BlockType::Code => &[("text", String), ("language", String)],
            BlockType::Divider => &[],
            BlockType::DatabaseView => &[("dbId", String), ("viewId", String)],
            BlockType::Embed => &[("url", String), ("fileId", String), ("name", String), ("mime", String)],
        }
    }

    pub fn prop_kind(self, key: &str) -> Option<PropKind> {
        self.prop_schema().iter().find(|(k, _)| *k == key).map(|(_, kind)| *kind)
    }
}

impl std::fmt::Display for BlockType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Block props (`BlockProps`): `text`, `level`, `done`, `language`, `url`, `fileId`, `name`, `mime`,
/// `dbId`, `viewId`, as a JSON object.
pub type BlockProps = Map<String, Value>;

/// `BlockNode`. Serializes to the same JSON as the TS one (`{id, type, props, children}`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlockNode {
    pub id: String,
    #[serde(rename = "type")]
    pub block_type: BlockType,
    #[serde(default)]
    pub props: BlockProps,
    #[serde(default)]
    pub children: Vec<BlockNode>,
}

impl BlockNode {
    /// `blockText`: `props.text` when it is a string, else "".
    pub fn text(&self) -> &str {
        self.props.get("text").and_then(Value::as_str).unwrap_or("")
    }

    /// A string prop, if set.
    pub fn prop_str(&self, key: &str) -> Option<&str> {
        self.props.get(key).and_then(Value::as_str)
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

/// `newBlockId`: a random uuid.
pub fn new_block_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// `createBlock(type, props)`: text blocks get `text: ""` unless given.
pub fn create_block(block_type: BlockType, props: BlockProps) -> BlockNode {
    let mut all = BlockProps::new();
    if block_type.is_text() {
        all.insert("text".into(), Value::String(String::new()));
    }
    all.extend(props);
    BlockNode { id: new_block_id(), block_type, props: all, children: vec![] }
}

/// Builds props from `(key, value)` pairs: `props(&[("text", json!("hi"))])`.
pub fn props<'a>(pairs: impl IntoIterator<Item = &'a (&'a str, Value)>) -> BlockProps {
    pairs.into_iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockValidationResult {
    pub ok: bool,
    pub errors: Vec<String>,
}

fn js_type_name(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        Value::Array(_) => "[array]".into(),
        Value::Object(_) => "[object Object]".into(),
    }
}

/// `validateBlock`: checks props against the per-type schema (unknown keys are rejected).
pub fn validate_block(block: &Value) -> BlockValidationResult {
    let mut errors = vec![];
    let Some(obj) = block.as_object() else {
        return BlockValidationResult { ok: false, errors: vec!["block must be an object".into()] };
    };
    if !matches!(obj.get("id"), Some(Value::String(s)) if !s.is_empty()) {
        errors.push("id must be a non-empty string".into());
    }
    let block_type = obj.get("type").and_then(Value::as_str).and_then(BlockType::parse);
    let Some(block_type) = block_type else {
        let shown = obj.get("type").map(js_type_name).unwrap_or_else(|| "undefined".into());
        errors.push(format!("unknown block type: {shown}"));
        return BlockValidationResult { ok: false, errors };
    };
    let empty = Value::Object(Map::new());
    let props = match obj.get("props") {
        None | Some(Value::Null) => &empty,
        Some(p) => p,
    };
    let Some(props) = props.as_object() else {
        errors.push("props must be an object".into());
        return BlockValidationResult { ok: false, errors };
    };
    for (key, value) in props {
        if value.is_null() {
            continue;
        }
        match block_type.prop_kind(key) {
            None => errors.push(format!("unexpected prop \"{key}\" for {block_type}")),
            Some(kind) if !kind.matches(value) => errors.push(format!("prop \"{key}\" must be {}", kind.as_str())),
            _ => {}
        }
    }
    if block_type == BlockType::Heading {
        if let Some(level) = props.get("level").and_then(Value::as_f64) {
            if level < 1.0 || level > MAX_HEADING_LEVEL as f64 {
                errors.push(format!("heading level must be 1-{MAX_HEADING_LEVEL}"));
            }
        }
    }
    if let Some(children) = obj.get("children") {
        if !children.is_array() {
            errors.push("children must be an array".into());
        }
    }
    BlockValidationResult { ok: errors.is_empty(), errors }
}

/// JS `Math.round` (halves round towards +infinity).
fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// `normalizeBlock`: turns arbitrary input into a valid block, dropping unknown or mistyped props.
/// Keeps a non-empty string `id`, else assigns a new one.
pub fn normalize_block(input: &Value) -> BlockNode {
    let block_type = input.get("type").and_then(Value::as_str).and_then(BlockType::parse).unwrap_or(BlockType::Paragraph);
    let mut props = BlockProps::new();
    if let Some(Value::Object(given)) = input.get("props") {
        for (key, value) in given {
            if block_type.prop_kind(key).is_some_and(|kind| kind.matches(value)) {
                props.insert(key.clone(), value.clone());
            }
        }
    }
    if block_type.is_text() && !props.get("text").is_some_and(Value::is_string) {
        props.insert("text".into(), Value::String(String::new()));
    }
    if block_type == BlockType::Heading {
        let level = props.get("level").and_then(Value::as_f64).unwrap_or(1.0);
        let level = js_round(level).clamp(1.0, MAX_HEADING_LEVEL as f64) as i64;
        props.insert("level".into(), Value::from(level));
    }
    let id = match input.get("id") {
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        _ => new_block_id(),
    };
    BlockNode { id, block_type, props, children: vec![] }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn creates_blocks() {
        let b = create_block(BlockType::Todo, props(&[("done", json!(true))]));
        assert_eq!(b.props, *json!({ "text": "", "done": true }).as_object().unwrap());
        assert!(create_block(BlockType::Divider, BlockProps::new()).props.is_empty());
        let j = b.to_json();
        assert_eq!(j["type"], "todo");
        assert_eq!(j["children"], json!([]));
    }

    #[test]
    fn validates() {
        let ok = validate_block(&json!({ "id": "a", "type": "heading", "props": { "text": "x", "level": 2 } }));
        assert!(ok.ok, "{:?}", ok.errors);
        // Props are checked in the input object's key order, as in JS (serde_json preserve_order);
        // expected output taken from packages/shared validateBlock run under bun.
        let bad = validate_block(&json!({ "id": "", "type": "heading", "props": { "text": 1, "level": 9, "evil": true } }));
        assert_eq!(
            bad.errors,
            vec!["id must be a non-empty string", "prop \"text\" must be string", "unexpected prop \"evil\" for heading", "heading level must be 1-3"]
        );
        assert_eq!(validate_block(&json!({ "id": "a", "type": "bogus" })).errors, vec!["unknown block type: bogus"]);
        assert_eq!(validate_block(&json!(3)).errors, vec!["block must be an object"]);
    }

    #[test]
    fn normalizes() {
        let b = normalize_block(&json!({ "type": "bogus", "props": { "evil": 1, "text": "hi" } }));
        assert_eq!(b.block_type, BlockType::Paragraph);
        assert_eq!(b.props, *json!({ "text": "hi" }).as_object().unwrap());
        assert_eq!(b.id.len(), 36);
        let h = normalize_block(&json!({ "id": "x", "type": "heading", "props": { "level": 7.4 } }));
        assert_eq!(h.id, "x");
        assert_eq!(h.props["level"], json!(3));
        assert_eq!(h.props["text"], json!(""));
        assert_eq!(normalize_block(&json!({ "type": "heading", "props": { "level": 1.5 } })).props["level"], json!(2));
        assert_eq!(normalize_block(&json!(null)).block_type, BlockType::Paragraph);
        let t = normalize_block(&json!({ "type": "todo", "props": { "text": "task", "done": "yes" } }));
        assert_eq!(t.props, *json!({ "text": "task" }).as_object().unwrap());
    }

    #[test]
    fn serde_round_trip() {
        let b: BlockNode = serde_json::from_value(json!({ "id": "1", "type": "numbered_list", "props": { "text": "a" } })).unwrap();
        assert_eq!(b.block_type, BlockType::NumberedList);
        assert_eq!(b.to_json(), json!({ "id": "1", "type": "numbered_list", "props": { "text": "a" }, "children": [] }));
    }
}
