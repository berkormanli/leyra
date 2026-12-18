//! Phase 8 plugin API (port of packages/shared/src/plugins.ts, TECHNICAL_SOURCE_OF_TRUTH.md §3 "Plugins").
//!
//! A plugin is a WebAssembly module + manifest. The module runs in a sandbox with no ambient
//! authority: it may import only the `leyra` host ABI below (no WASI, network, filesystem or
//! clock), its memory is owned and capped by the host, every run is time-boxed, and the actions it
//! emits are checked against the permissions granted in the manifest before the host executes them.
//!
//! ABI (all imports from module "leyra"):
//!   memory                       (memory, required — the module must not define its own)
//!   input_len() -> i32           byte length of the UTF-8 JSON event
//!   read_input(ptr: i32)         copies the event JSON into memory at ptr
//!   emit(ptr: i32, len: i32) -> i32   queue one JSON action; 0 = accepted, -1 = rejected (limits)
//!   log(ptr: i32, len: i32)      append a UTF-8 log line
//! Exports: handle() -> i32       entry point; non-zero return marks the run as failed

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::database::js;

pub const PLUGIN_EVENTS: [&str; 3] = ["entry.created", "entry.updated", "manual"];
pub const PLUGIN_PERMISSIONS: [&str; 4] = ["entries:read", "entries:write", "pages:write", "notify"];
pub const PLUGIN_HOST_FUNCTIONS: [&str; 4] = ["input_len", "read_input", "emit", "log"];

/// `PLUGIN_LIMITS`
pub mod limits {
    pub const MAX_MODULE_BYTES: usize = 1024 * 1024;
    /// 4 MiB
    pub const MAX_MEMORY_PAGES: u32 = 64;
    pub const TIMEOUT_MS: u64 = 1000;
    pub const MAX_ACTIONS: usize = 20;
    pub const MAX_ACTION_BYTES: i32 = 16 * 1024;
    pub const MAX_LOG_LINES: usize = 50;
    pub const MAX_LOG_BYTES: i32 = 2048;
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginManifest {
    pub name: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Subset of [`PLUGIN_EVENTS`].
    pub events: Vec<String>,
    /// Subset of [`PLUGIN_PERMISSIONS`].
    pub permissions: Vec<String>,
    /// Restrict entry events (and entry writes) to these databases; empty = whole workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub databases: Option<Vec<String>>,
    /// Free-form settings passed to the plugin in its input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<Map<String, Value>>,
}

impl PluginManifest {
    pub fn has_permission(&self, permission: &str) -> bool {
        self.permissions.iter().any(|p| p == permission)
    }

    pub fn has_event(&self, event: &str) -> bool {
        self.events.iter().any(|e| e == event)
    }

    /// Lenient read of a stored (validated) manifest.
    pub fn from_value(value: &Value) -> PluginManifest {
        serde_json::from_value(value.clone()).unwrap_or(PluginManifest {
            name: value.get("name").and_then(Value::as_str).unwrap_or_default().into(),
            version: value.get("version").and_then(Value::as_str).unwrap_or_default().into(),
            description: None,
            events: vec![],
            permissions: vec![],
            databases: None,
            config: None,
        })
    }
}

/// `validateManifest`: the normalized manifest, or the list of problems.
pub fn validate_manifest(input: Option<&Value>) -> Result<PluginManifest, Vec<String>> {
    let empty = Map::new();
    let m = input.and_then(Value::as_object).unwrap_or(&empty);
    let mut errors = vec![];
    let name = m.get("name").and_then(Value::as_str);
    if !name.is_some_and(|n| !n.trim().is_empty() && js::len_utf16(n) <= 80) {
        errors.push("name must be 1-80 characters".to_string());
    }
    static SEMVER: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"^\d+\.\d+\.\d+(?:[-+][\w.-]+)?$").unwrap());
    let version = m.get("version").and_then(Value::as_str);
    if !version.is_some_and(|v| SEMVER.is_match(v)) {
        errors.push("version must be semver (e.g. 1.0.0)".into());
    }
    let description = m.get("description");
    if description.is_some_and(|d| !d.as_str().is_some_and(|d| js::len_utf16(d) <= 500)) {
        errors.push("description must be ≤ 500 characters".into());
    }
    let events = m.get("events").and_then(Value::as_array);
    if !events.is_some_and(|e| !e.is_empty() && e.iter().all(|e| e.as_str().is_some_and(|e| PLUGIN_EVENTS.contains(&e)))) {
        errors.push(format!("events must be a non-empty subset of {}", PLUGIN_EVENTS.join(", ")));
    }
    let permissions = m.get("permissions").and_then(Value::as_array);
    if !permissions.is_some_and(|p| p.iter().all(|p| p.as_str().is_some_and(|p| PLUGIN_PERMISSIONS.contains(&p)))) {
        errors.push(format!("permissions must be a subset of {}", PLUGIN_PERMISSIONS.join(", ")));
    }
    let databases = m.get("databases");
    if databases.is_some_and(|d| !d.as_array().is_some_and(|l| l.iter().all(Value::is_string))) {
        errors.push("databases must be a list of ids".into());
    }
    let config = m.get("config");
    if config.is_some_and(|c| !c.is_object()) {
        errors.push("config must be an object".into());
    }
    if config.is_some_and(|c| js::len_utf16(&c.to_string()) > 8192) {
        errors.push("config too large".into());
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    let dedupe = |list: &[Value]| {
        let mut out: Vec<String> = vec![];
        for v in list.iter().filter_map(Value::as_str) {
            if !out.iter().any(|o| o == v) {
                out.push(v.to_string());
            }
        }
        out
    };
    Ok(PluginManifest {
        name: name.unwrap_or_default().trim().to_string(),
        version: version.unwrap_or_default().to_string(),
        description: description.and_then(Value::as_str).map(str::to_string),
        events: dedupe(events.map(Vec::as_slice).unwrap_or(&[])),
        permissions: dedupe(permissions.map(Vec::as_slice).unwrap_or(&[])),
        databases: databases.and_then(Value::as_array).map(|l| l.iter().filter_map(|d| d.as_str().map(str::to_string)).collect()),
        config: config.and_then(Value::as_object).cloned(),
    })
}

/// An action a plugin emitted. Serializes like the TS object (`entryId`/`value`/`markdown`/`body`
/// omitted when absent; `parentId` always present).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PluginAction {
    #[serde(rename_all = "camelCase")]
    SetProperty {
        property_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        entry_id: Option<String>,
        /// `Some(Value::Null)` = explicit null, `None` = absent (both clear the value).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<Value>,
    },
    #[serde(rename_all = "camelCase")]
    CreatePage {
        title: String,
        parent_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        markdown: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    SendEmail {
        user_id: String,
        subject: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<String>,
    },
}

impl PluginAction {
    pub fn kind(&self) -> &'static str {
        match self {
            PluginAction::SetProperty { .. } => "set_property",
            PluginAction::CreatePage { .. } => "create_page",
            PluginAction::SendEmail { .. } => "send_email",
        }
    }

    /// `PLUGIN_ACTION_PERMISSION[action.type]`
    pub fn permission(&self) -> &'static str {
        match self {
            PluginAction::SetProperty { .. } => "entries:write",
            PluginAction::CreatePage { .. } => "pages:write",
            PluginAction::SendEmail { .. } => "notify",
        }
    }

    /// Applies `fill` to every string field (and every string inside `value`).
    pub fn map_strings(self, fill: &dyn Fn(&str) -> String) -> PluginAction {
        fn map_value(v: Value, fill: &dyn Fn(&str) -> String) -> Value {
            match v {
                Value::String(s) => Value::String(fill(&s)),
                Value::Array(items) => Value::Array(items.into_iter().map(|i| map_value(i, fill)).collect()),
                Value::Object(map) => Value::Object(map.into_iter().map(|(k, v)| (k, map_value(v, fill))).collect()),
                other => other,
            }
        }
        match self {
            PluginAction::SetProperty { property_id, entry_id, value } => {
                PluginAction::SetProperty { property_id: fill(&property_id), entry_id: entry_id.map(|e| fill(&e)), value: value.map(|v| map_value(v, fill)) }
            }
            PluginAction::CreatePage { title, parent_id, markdown } => {
                PluginAction::CreatePage { title: fill(&title), parent_id: parent_id.map(|p| fill(&p)), markdown: markdown.map(|m| fill(&m)) }
            }
            PluginAction::SendEmail { user_id, subject, body } => PluginAction::SendEmail { user_id: fill(&user_id), subject: fill(&subject), body: body.map(|b| fill(&b)) },
        }
    }
}

/// `parsePluginAction`: parses an emitted action; `None` when malformed.
pub fn parse_plugin_action(raw: &str) -> Option<PluginAction> {
    let data: Value = serde_json::from_str(raw).ok()?;
    let data = data.as_object()?;
    let s = |k: &str| data.get(k).and_then(Value::as_str).map(str::to_string);
    match data.get("type").and_then(Value::as_str)? {
        "set_property" => {
            let entry_ok = data.get("entryId").is_none_or(Value::is_string);
            (entry_ok && data.get("propertyId").is_some_and(Value::is_string))
                .then(|| PluginAction::SetProperty { property_id: s("propertyId").unwrap_or_default(), entry_id: s("entryId"), value: data.get("value").cloned() })
        }
        "create_page" => Some(PluginAction::CreatePage { title: s("title")?, parent_id: s("parentId"), markdown: s("markdown") }),
        "send_email" => Some(PluginAction::SendEmail { user_id: s("userId")?, subject: s("subject")?, body: s("body") }),
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------------
// Static module inspection (no instantiation): imports/exports, memory limits, forbidden sections.
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleInspection {
    pub ok: bool,
    pub errors: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_min_pages: Option<u32>,
    /// `Some(None)` = memory import without a maximum.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_max_pages: Option<Option<u32>>,
}

/// Reads bytes like a JS `Uint8Array` index: out of range is `undefined` (0 after masking).
fn byte_at(bytes: &[u8], pos: usize) -> u8 {
    bytes.get(pos).copied().unwrap_or(0)
}

fn read_leb(bytes: &[u8], mut pos: usize) -> (u32, usize) {
    let mut result: u32 = 0;
    let mut shift = 0;
    loop {
        let byte = byte_at(bytes, pos);
        pos += 1;
        if shift < 32 {
            result |= u32::from(byte & 0x7f) << shift;
        }
        shift += 7;
        if byte & 0x80 == 0 || shift >= 35 {
            break;
        }
    }
    (result, pos)
}

fn read_name(bytes: &[u8], p: usize) -> (String, usize) {
    let (len, after) = read_leb(bytes, p);
    let end = after.saturating_add(len as usize);
    let slice = bytes.get(after.min(bytes.len())..end.min(bytes.len())).unwrap_or(&[]);
    (String::from_utf8_lossy(slice).into_owned(), end)
}

const SECTION_IMPORT: u8 = 2;
const SECTION_MEMORY: u8 = 5;
const SECTION_EXPORT: u8 = 7;
const SECTION_START: u8 = 8;

/// `inspectPluginModule`: validates a plugin module against the ABI without running it.
pub fn inspect_plugin_module(bytes: &[u8]) -> ModuleInspection {
    let fail = |errors: Vec<String>| ModuleInspection { ok: false, errors, memory_min_pages: None, memory_max_pages: None };
    if bytes.len() > limits::MAX_MODULE_BYTES {
        return fail(vec![format!("module exceeds {} bytes", limits::MAX_MODULE_BYTES)]);
    }
    if bytes.len() < 8 || bytes[..4] != [0x00, 0x61, 0x73, 0x6d] {
        return fail(vec!["not a WebAssembly module".into()]);
    }
    let mut errors: Vec<String> = vec![];
    let mut pos = 8;
    let mut memory_min: Option<u32> = None;
    let mut memory_max: Option<Option<u32>> = None;
    let mut has_handle = false;
    while pos < bytes.len() {
        let id = bytes[pos];
        pos += 1;
        let (size, start) = read_leb(bytes, pos);
        let end = start.saturating_add(size as usize);
        if end > bytes.len() {
            return fail(vec!["malformed module: truncated section".into()]);
        }
        if id == SECTION_MEMORY {
            errors.push("module must import leyra.memory instead of defining its own memory".into());
        }
        if id == SECTION_START {
            errors.push("start functions are not allowed (use the exported handle)".into());
        }
        if id == SECTION_IMPORT {
            let (count, first) = read_leb(bytes, start);
            let mut p = first;
            for _ in 0..count {
                let (module, after_mod) = read_name(bytes, p);
                let (name, after_name) = read_name(bytes, after_mod);
                p = after_name;
                let kind = byte_at(bytes, p);
                p += 1;
                if kind == 0x00 {
                    p = read_leb(bytes, p).1;
                    if module != "leyra" || !PLUGIN_HOST_FUNCTIONS.contains(&name.as_str()) {
                        errors.push(format!("forbidden import {module}.{name}"));
                    }
                } else if kind == 0x02 {
                    let flags = byte_at(bytes, p);
                    p += 1;
                    let (min, after_min) = read_leb(bytes, p);
                    p = after_min;
                    let mut max = None;
                    if flags & 0x01 != 0 {
                        let (m, after_max) = read_leb(bytes, p);
                        max = Some(m);
                        p = after_max;
                    }
                    if module != "leyra" || name != "memory" {
                        errors.push(format!("forbidden import {module}.{name}"));
                    }
                    if flags & 0x02 != 0 {
                        errors.push("shared memory is not allowed".into());
                    }
                    memory_min = Some(min);
                    memory_max = Some(max);
                } else {
                    errors.push(format!("forbidden import {module}.{name} (only functions and memory may be imported)"));
                    break;
                }
                if p > bytes.len() + 64 {
                    break;
                }
            }
        }
        if id == SECTION_EXPORT {
            let (count, first) = read_leb(bytes, start);
            let mut p = first;
            for _ in 0..count {
                let (name, after_name) = read_name(bytes, p);
                p = after_name;
                let kind = byte_at(bytes, p);
                p += 1;
                p = read_leb(bytes, p).1;
                if name == "handle" && kind == 0x00 {
                    has_handle = true;
                }
                if p > bytes.len() + 64 {
                    break;
                }
            }
        }
        pos = end;
    }
    match memory_min {
        None => errors.push("module must import leyra.memory".into()),
        Some(min) if min > limits::MAX_MEMORY_PAGES => errors.push(format!("module requests {min} memory pages (max {})", limits::MAX_MEMORY_PAGES)),
        _ => {}
    }
    if !has_handle {
        errors.push("module must export a handle() function".into());
    }
    ModuleInspection { ok: errors.is_empty(), errors, memory_min_pages: memory_min, memory_max_pages: memory_max }
}

// ---------------------------------------------------------------------------------------------
// Minimal WebAssembly encoder for example plugins (and tests). Real plugins are compiled from
// Rust / Zig / AssemblyScript / TinyGo targeting wasm32 with the `leyra` imports above.
// ---------------------------------------------------------------------------------------------

fn leb(mut n: u32) -> Vec<u8> {
    let mut out = vec![];
    loop {
        let mut byte = (n & 0x7f) as u8;
        n >>= 7;
        if n != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if n == 0 {
            return out;
        }
    }
}

fn sleb(mut n: i32) -> Vec<u8> {
    let mut out = vec![];
    loop {
        let mut byte = (n & 0x7f) as u8;
        n >>= 7;
        let done = (n == 0 && byte & 0x40 == 0) || (n == -1 && byte & 0x40 != 0);
        if !done {
            byte |= 0x80;
        }
        out.push(byte);
        if done {
            return out;
        }
    }
}

fn wasm_str(s: &str) -> Vec<u8> {
    let mut out = leb(s.len() as u32);
    out.extend_from_slice(s.as_bytes());
    out
}

fn vec_of(items: Vec<Vec<u8>>) -> Vec<u8> {
    let mut out = leb(items.len() as u32);
    for item in items {
        out.extend(item);
    }
    out
}

fn section(id: u8, body: Vec<u8>) -> Vec<u8> {
    let mut out = vec![id];
    out.extend(leb(body.len() as u32));
    out.extend(body);
    out
}

/// Options for [`build_example_plugin`] (`ExampleModuleOptions`).
#[derive(Debug, Clone, Default)]
pub struct ExampleModuleOptions {
    /// JSON actions written into the data segment and emitted in order.
    pub actions: Vec<Value>,
    /// Log lines emitted before the actions.
    pub logs: Vec<String>,
    /// Log the raw input JSON (exercises input_len/read_input).
    pub echo_input: bool,
    /// Spin forever (to demonstrate the timeout).
    pub spin: bool,
    /// Add a forbidden import (to demonstrate install-time rejection).
    pub forbidden_import: Option<String>,
}

/// `buildExamplePlugin`: assembles a tiny plugin module that emits fixed actions/logs (the host
/// interpolates `{{entry.*}}`). Same encoding as the TS one (actions are serialized by serde_json,
/// so object keys come out sorted).
pub fn build_example_plugin(opts: &ExampleModuleOptions) -> Vec<u8> {
    const I32: u8 = 0x7f;
    const CALL: u8 = 0x10;
    const I32_CONST: u8 = 0x41;
    const DROP: u8 = 0x1a;
    const LOOP: u8 = 0x03;
    const BR: u8 = 0x0c;
    const END: u8 = 0x0b;
    const LOCAL_GET: u8 = 0x20;
    const LOCAL_SET: u8 = 0x21;
    const VOID: u8 = 0x40;

    struct Seg {
        emit: bool,
        offset: i32,
        bytes: Vec<u8>,
    }
    let strings: Vec<(bool, String)> = opts.logs.iter().map(|s| (false, s.clone())).chain(opts.actions.iter().map(|a| (true, a.to_string()))).collect();
    let mut offset = 0i32;
    let segments: Vec<Seg> = strings
        .into_iter()
        .map(|(emit, s)| {
            let seg = Seg { emit, offset, bytes: s.into_bytes() };
            offset += seg.bytes.len() as i32;
            seg
        })
        .collect();
    let input_offset = 1024.max(offset + 16);

    // types: 0 () -> i32, 1 (i32) -> (), 2 (i32,i32) -> i32, 3 (i32,i32) -> ()
    let types = vec_of(vec![vec![0x60, 0, 1, I32], vec![0x60, 1, I32, 0], vec![0x60, 2, I32, I32, 1, I32], vec![0x60, 2, I32, I32, 0]]);
    let import = |module: &str, name: &str, desc: Vec<u8>| [wasm_str(module), wasm_str(name), desc].concat();
    let mut imports = vec![
        import("leyra", "memory", [vec![0x02, 0x00], leb(1)].concat()),
        import("leyra", "input_len", [vec![0x00], leb(0)].concat()),
        import("leyra", "read_input", [vec![0x00], leb(1)].concat()),
        import("leyra", "emit", [vec![0x00], leb(2)].concat()),
        import("leyra", "log", [vec![0x00], leb(3)].concat()),
    ];
    if let Some(name) = &opts.forbidden_import {
        imports.push(import("env", name, [vec![0x00], leb(0)].concat()));
    }
    let imported_funcs = if opts.forbidden_import.is_some() { 5 } else { 4 };
    let (f_input_len, f_read_input, f_emit, f_log) = (0u8, 1u8, 2u8, 3u8);

    let mut body: Vec<u8> = vec![];
    let mut locals: Vec<Vec<u8>> = vec![];
    if opts.spin {
        body.extend([LOOP, VOID, BR, 0, END]);
    }
    for seg in segments.iter().filter(|s| !s.emit) {
        body.push(I32_CONST);
        body.extend(sleb(seg.offset));
        body.push(I32_CONST);
        body.extend(sleb(seg.bytes.len() as i32));
        body.extend([CALL, f_log]);
    }
    if opts.echo_input {
        locals.push(vec![1, I32]);
        body.extend([CALL, f_input_len, LOCAL_SET, 0]);
        body.push(I32_CONST);
        body.extend(sleb(input_offset));
        body.extend([CALL, f_read_input]);
        body.push(I32_CONST);
        body.extend(sleb(input_offset));
        body.extend([LOCAL_GET, 0, CALL, f_log]);
    }
    for seg in segments.iter().filter(|s| s.emit) {
        body.push(I32_CONST);
        body.extend(sleb(seg.offset));
        body.push(I32_CONST);
        body.extend(sleb(seg.bytes.len() as i32));
        body.extend([CALL, f_emit, DROP]);
    }
    body.extend([I32_CONST, 0, END]);
    let func_body = [vec_of(locals), body].concat();

    let data = if segments.is_empty() {
        vec![]
    } else {
        section(
            11,
            vec_of(segments.iter().map(|seg| [vec![0x00, I32_CONST], sleb(seg.offset), vec![END], leb(seg.bytes.len() as u32), seg.bytes.clone()].concat()).collect()),
        )
    };

    [
        vec![0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00],
        section(1, types),
        section(2, vec_of(imports)),
        section(3, vec_of(vec![leb(0)])),
        section(7, vec_of(vec![[wasm_str("handle"), vec![0x00], leb(imported_funcs)].concat()])),
        section(10, vec_of(vec![[leb(func_body.len() as u32), func_body].concat()])),
        data,
    ]
    .concat()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn inspects_modules() {
        let forbidden = build_example_plugin(&ExampleModuleOptions { forbidden_import: Some("fetch".into()), ..Default::default() });
        assert!(inspect_plugin_module(&forbidden).errors.contains(&"forbidden import env.fetch".to_string()));
        assert!(!inspect_plugin_module(&[1, 2, 3]).ok);
        let ok = inspect_plugin_module(&build_example_plugin(&ExampleModuleOptions::default()));
        assert!(ok.ok, "{:?}", ok.errors);
        assert_eq!(ok.memory_min_pages, Some(1));
        let mut truncated = build_example_plugin(&ExampleModuleOptions::default());
        truncated.truncate(truncated.len() - 3);
        assert_eq!(inspect_plugin_module(&truncated).errors, ["malformed module: truncated section"]);
    }

    #[test]
    fn encodes_like_the_ts_builder() {
        // buildExamplePlugin({ logs: ["hello"], echoInput: true, spin: true, forbiddenImport: "fetch", actions: [{ title: "t", type: "create_page" }] })
        let ts = "0061736d010000000114046000017f60017f0060027f7f017f60027f7f00025b06056c65797261066d656d6f7279020001056c6579726109696e7075745f6c656e0000056c657972610a726561645f696e7075740001056c6579726104656d69740002056c65797261036c6f67000303656e76056665746368000003020100070a010668616e646c6500050a2a012801017f03400c000b410041051003100021004180081001418008200010034105412210021a41000b0b32020041000b0568656c6c6f0041050b227b227469746c65223a2274222c2274797065223a226372656174655f70616765227d";
        let opts = ExampleModuleOptions {
            logs: vec!["hello".into()],
            echo_input: true,
            spin: true,
            forbidden_import: Some("fetch".into()),
            actions: vec![json!({ "title": "t", "type": "create_page" })],
        };
        let hex: String = build_example_plugin(&opts).iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, ts);
    }

    #[test]
    fn validates_manifests() {
        let errors = validate_manifest(Some(&json!({ "name": "", "version": "one", "events": ["boom"], "permissions": ["root"] }))).unwrap_err();
        assert_eq!(errors.len(), 4);
        let m = validate_manifest(Some(&json!({ "name": " Hello ", "version": "1.0.0", "events": ["manual", "manual"], "permissions": [] }))).unwrap();
        assert_eq!(m.name, "Hello");
        assert_eq!(m.events, ["manual"]);
        assert_eq!(serde_json::to_value(&m).unwrap(), json!({ "name": "Hello", "version": "1.0.0", "events": ["manual"], "permissions": [] }));
    }

    #[test]
    fn parses_actions() {
        let a = parse_plugin_action(r#"{"type":"create_page","title":"t"}"#).unwrap();
        assert_eq!(serde_json::to_value(&a).unwrap(), json!({ "type": "create_page", "title": "t", "parentId": null }));
        let a = parse_plugin_action(r#"{"type":"set_property","propertyId":"p","value":null}"#).unwrap();
        assert_eq!(serde_json::to_value(&a).unwrap(), json!({ "type": "set_property", "propertyId": "p", "value": null }));
        assert!(parse_plugin_action(r#"{"type":"set_property","propertyId":"p","entryId":null}"#).is_none());
        assert!(parse_plugin_action("[1]").is_none());
        assert!(parse_plugin_action("nope").is_none());
        let filled = parse_plugin_action(r#"{"type":"create_page","title":"Lead: {{entry.title}}"}"#).unwrap().map_strings(&|s| s.replace("{{entry.title}}", "Acme"));
        assert_eq!(filled, PluginAction::CreatePage { title: "Lead: Acme".into(), parent_id: None, markdown: None });
    }
}
