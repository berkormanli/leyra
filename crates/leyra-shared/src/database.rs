//! Database engine model (port of packages/shared/src/database.ts, TECHNICAL_SOURCE_OF_TRUTH.md §3
//! "Database engine model"). Entries carry `values` keyed by property id; `title` is a built-in column.
//!
//! Pure and used on both sides: the server applies views for `?viewId=` and validates writes, the
//! desktop app filters/sorts/groups locally for instant feedback. Values are `serde_json::Value`s
//! with the same JavaScript semantics as the TS code (see [`js`]).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const PROPERTY_TYPES: [&str; 10] = ["text", "number", "select", "multi_select", "relation", "date", "checkbox", "url", "user", "file"];
pub const VIEW_TYPES: [&str; 3] = ["table", "board", "gallery"];
pub const TITLE_KEY: &str = "title";
pub const NO_VALUE_GROUP: &str = "__none__";
pub const FILTER_OPS: [&str; 12] = [
    "equals",
    "not_equals",
    "contains",
    "not_contains",
    "is_empty",
    "is_not_empty",
    "gt",
    "gte",
    "lt",
    "lte",
    "checked",
    "unchecked",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PropertyType {
    Text,
    Number,
    Select,
    MultiSelect,
    Relation,
    Date,
    Checkbox,
    Url,
    User,
    File,
}

impl PropertyType {
    pub fn as_str(self) -> &'static str {
        match self {
            PropertyType::Text => "text",
            PropertyType::Number => "number",
            PropertyType::Select => "select",
            PropertyType::MultiSelect => "multi_select",
            PropertyType::Relation => "relation",
            PropertyType::Date => "date",
            PropertyType::Checkbox => "checkbox",
            PropertyType::Url => "url",
            PropertyType::User => "user",
            PropertyType::File => "file",
        }
    }

    /// `normalizePropertyType`: accepts `multi-select` (first dash only, like the TS `replace`).
    pub fn parse(value: &str) -> Option<PropertyType> {
        let normalized = value.replacen('-', "_", 1);
        Some(match normalized.as_str() {
            "text" => PropertyType::Text,
            "number" => PropertyType::Number,
            "select" => PropertyType::Select,
            "multi_select" => PropertyType::MultiSelect,
            "relation" => PropertyType::Relation,
            "date" => PropertyType::Date,
            "checkbox" => PropertyType::Checkbox,
            "url" => PropertyType::Url,
            "user" => PropertyType::User,
            "file" => PropertyType::File,
            _ => return None,
        })
    }
}

impl std::fmt::Display for PropertyType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// `normalizePropertyType` on any JSON value.
pub fn normalize_property_type(value: &Value) -> Option<PropertyType> {
    value.as_str().and_then(PropertyType::parse)
}

pub fn is_view_type(value: &str) -> bool {
    VIEW_TYPES.contains(&value)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SelectOption {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PropertyConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<SelectOption>>,
    /// Relation target database id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub db_id: Option<String>,
    /// Other keys (`format` for numbers, ...).
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl PropertyConfig {
    /// Lenient read of a stored config (`row.config ?? {}`).
    pub fn from_value(value: &Value) -> PropertyConfig {
        serde_json::from_value(value.clone()).unwrap_or_default()
    }

    pub fn options(&self) -> &[SelectOption] {
        self.options.as_deref().unwrap_or(&[])
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DbProperty {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub db_id: Option<String>,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: PropertyType,
    #[serde(default)]
    pub config: PropertyConfig,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DbEntry {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub db_id: Option<String>,
    pub title: String,
    #[serde(default)]
    pub values: Map<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    /// Other row fields the API returns (`position`, `createdBy`).
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilterRule {
    pub property_id: String,
    /// One of [`FILTER_OPS`]; rules with other ops are ignored by [`apply_view`].
    pub op: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SortDirection {
    #[default]
    Asc,
    Desc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SortRule {
    pub property_id: String,
    pub direction: SortDirection,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sorts: Option<Vec<SortRule>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filters: Option<Vec<FilterRule>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description_field: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible_properties: Option<Vec<String>>,
    /// Legacy single-key sort (property name or id).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort_dir: Option<SortDirection>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl ViewConfig {
    /// Lenient read of a stored or client-supplied config: malformed parts are dropped instead of
    /// failing the whole config (filters with a non-string op, sorts without a property, ...).
    pub fn from_value(value: &Value) -> ViewConfig {
        let Some(obj) = value.as_object() else { return ViewConfig::default() };
        let str_of = |k: &str| obj.get(k).and_then(Value::as_str).map(str::to_string);
        let dir_of = |v: Option<&Value>| match v.and_then(Value::as_str) {
            Some("desc") => SortDirection::Desc,
            _ => SortDirection::Asc,
        };
        let filters = obj.get("filters").and_then(Value::as_array).map(|list| {
            list.iter()
                .filter_map(|f| {
                    let f = f.as_object()?;
                    Some(FilterRule {
                        property_id: f.get("propertyId").and_then(Value::as_str).unwrap_or_default().to_string(),
                        op: f.get("op").and_then(Value::as_str).unwrap_or_default().to_string(),
                        value: f.get("value").cloned(),
                    })
                })
                .collect()
        });
        let sorts = obj.get("sorts").and_then(Value::as_array).map(|list| {
            list.iter()
                .filter_map(|s| {
                    let s = s.as_object()?;
                    Some(SortRule { property_id: s.get("propertyId").and_then(Value::as_str).unwrap_or_default().to_string(), direction: dir_of(s.get("direction")) })
                })
                .collect()
        });
        let known = ["sorts", "filters", "groupBy", "descriptionField", "visibleProperties", "sortBy", "sortDir"];
        ViewConfig {
            sorts,
            filters,
            group_by: str_of("groupBy"),
            description_field: str_of("descriptionField"),
            visible_properties: obj
                .get("visibleProperties")
                .and_then(Value::as_array)
                .map(|l| l.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()),
            sort_by: str_of("sortBy"),
            sort_dir: obj.get("sortDir").map(|v| dir_of(Some(v))),
            extra: obj.iter().filter(|(k, _)| !known.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect(),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// JavaScript value semantics (String(), Number(), ===, truthiness, Date.parse, localeCompare)
// ---------------------------------------------------------------------------------------------

/// Helpers reproducing the JS coercions the TS model relies on.
pub mod js {
    use serde_json::Value;

    /// `String(n)` for a finite or non-finite double.
    pub fn number_to_string(n: f64) -> String {
        if n.is_nan() {
            return "NaN".into();
        }
        if n.is_infinite() {
            return if n > 0.0 { "Infinity".into() } else { "-Infinity".into() };
        }
        if n == 0.0 {
            return "0".into();
        }
        let abs = n.abs();
        if (1e-7..1e21).contains(&abs) {
            if n.fract() == 0.0 && abs < 9.007_199_254_740_992e15 {
                return format!("{}", n as i64);
            }
            return format!("{n}");
        }
        // Exponent form: Rust gives `1e21` / `1.5e-7`, JS `1e+21` / `1.5e-7`.
        let s = format!("{n:e}");
        match s.split_once('e') {
            Some((m, e)) if !e.starts_with('-') => format!("{m}e+{e}"),
            _ => s,
        }
    }

    /// A double as a JSON number, integral values as integers (`8`, not `8.0`, like JSON.stringify).
    pub fn number_value(n: f64) -> Value {
        if n.fract() == 0.0 && n.abs() < 9.007_199_254_740_992e15 {
            Value::from(n as i64)
        } else {
            serde_json::Number::from_f64(n).map(Value::Number).unwrap_or(Value::Null)
        }
    }

    pub fn as_f64(v: &Value) -> Option<f64> {
        v.as_f64()
    }

    /// `String(value)`; `None` is `undefined`.
    pub fn to_string(value: Option<&Value>) -> String {
        match value {
            None => "undefined".into(),
            Some(v) => value_to_string(v),
        }
    }

    pub fn value_to_string(v: &Value) -> String {
        match v {
            Value::Null => "null".into(),
            Value::Bool(b) => b.to_string(),
            Value::Number(n) => number_to_string(n.as_f64().unwrap_or(f64::NAN)),
            Value::String(s) => s.clone(),
            Value::Array(items) => join(items, ","),
            Value::Object(_) => "[object Object]".into(),
        }
    }

    /// `Array.prototype.join`: null/undefined elements become "".
    pub fn join(items: &[Value], sep: &str) -> String {
        items.iter().map(|v| if v.is_null() { String::new() } else { value_to_string(v) }).collect::<Vec<_>>().join(sep)
    }

    /// `Number(string)`.
    pub fn string_to_number(s: &str) -> f64 {
        let t = s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
        if t.is_empty() {
            return 0.0;
        }
        let radix = |prefix: &[&str], radix: u32| -> Option<f64> {
            for p in prefix {
                if let Some(rest) = t.strip_prefix(p) {
                    return Some(if rest.is_empty() { f64::NAN } else { u128::from_str_radix(rest, radix).map(|v| v as f64).unwrap_or(f64::NAN) });
                }
            }
            None
        };
        if let Some(v) = radix(&["0x", "0X"], 16).or_else(|| radix(&["0o", "0O"], 8)).or_else(|| radix(&["0b", "0B"], 2)) {
            return v;
        }
        match t {
            "Infinity" | "+Infinity" => return f64::INFINITY,
            "-Infinity" => return f64::NEG_INFINITY,
            _ => {}
        }
        let valid = t.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'+' | b'-')) && t.bytes().any(|b| b.is_ascii_digit());
        if !valid {
            return f64::NAN;
        }
        t.parse::<f64>().unwrap_or(f64::NAN)
    }

    /// `Number(value)`; `None` is `undefined` (NaN).
    pub fn to_number(value: Option<&Value>) -> f64 {
        match value {
            None => f64::NAN,
            Some(Value::Null) => 0.0,
            Some(Value::Bool(b)) => f64::from(u8::from(*b)),
            Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
            Some(Value::String(s)) => string_to_number(s),
            Some(v @ Value::Array(_)) => string_to_number(&value_to_string(v)),
            Some(Value::Object(_)) => f64::NAN,
        }
    }

    /// JS truthiness.
    pub fn truthy(value: Option<&Value>) -> bool {
        match value {
            None | Some(Value::Null) => false,
            Some(Value::Bool(b)) => *b,
            Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
            Some(Value::String(s)) => !s.is_empty(),
            Some(_) => true,
        }
    }

    /// `===` on JSON values (objects/arrays are never equal: different references).
    pub fn strict_eq(a: Option<&Value>, b: Option<&Value>) -> bool {
        match (a, b) {
            (None, None) => true,
            (Some(Value::Null), Some(Value::Null)) => true,
            (Some(Value::Bool(x)), Some(Value::Bool(y))) => x == y,
            (Some(Value::Number(x)), Some(Value::Number(y))) => x.as_f64() == y.as_f64(),
            (Some(Value::String(x)), Some(Value::String(y))) => x == y,
            _ => false,
        }
    }

    /// `Date.parse` for the ISO forms the app stores (date-only and date-time without offset are
    /// read as UTC). Milliseconds since the epoch, `None` = NaN.
    pub fn date_parse(s: &str) -> Option<f64> {
        use chrono::{DateTime, NaiveDate, NaiveDateTime};
        let s = s.trim();
        if let Ok(t) = DateTime::parse_from_rfc3339(s) {
            return Some(t.timestamp_millis() as f64);
        }
        for fmt in ["%Y-%m-%dT%H:%M:%S%.f%#z", "%Y-%m-%dT%H:%M%#z"] {
            if let Ok(t) = DateTime::parse_from_str(s, fmt) {
                return Some(t.timestamp_millis() as f64);
            }
        }
        if let Ok(d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
            return Some(d.and_hms_opt(0, 0, 0)?.and_utc().timestamp_millis() as f64);
        }
        for fmt in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%d %H:%M"] {
            if let Ok(t) = NaiveDateTime::parse_from_str(s, fmt) {
                return Some(t.and_utc().timestamp_millis() as f64);
            }
        }
        None
    }

    /// `str.slice(0, n)` counted in UTF-16 code units (never splits a surrogate pair).
    pub fn slice_utf16(s: &str, max: usize) -> String {
        let mut units = 0;
        let mut end = s.len();
        for (i, c) in s.char_indices() {
            if units + c.len_utf16() > max {
                end = i;
                break;
            }
            units += c.len_utf16();
        }
        s[..end].to_string()
    }

    pub fn len_utf16(s: &str) -> usize {
        s.encode_utf16().count()
    }

    fn fold(c: char) -> char {
        let c = c.to_lowercase().next().unwrap_or(c);
        match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
            'ç' | 'ć' | 'č' | 'ĉ' => 'c',
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' => 'e',
            'ì' | 'í' | 'î' | 'ï' | 'ī' | 'į' | 'ı' => 'i',
            'ñ' | 'ń' | 'ň' => 'n',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ō' | 'ő' | 'ø' => 'o',
            'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' | 'ų' => 'u',
            'ý' | 'ÿ' => 'y',
            'ğ' | 'ĝ' => 'g',
            'ş' | 'ś' | 'š' => 's',
            'ž' | 'ź' | 'ż' => 'z',
            'ř' => 'r',
            'ť' => 't',
            'ď' => 'd',
            'ľ' | 'ĺ' | 'ł' => 'l',
            other => other,
        }
    }

    fn class(c: char) -> u8 {
        if c.is_alphabetic() {
            2
        } else if c.is_numeric() {
            1
        } else {
            0
        }
    }

    /// `a.localeCompare(b, undefined, { numeric: true, sensitivity: "base" })`: case- and
    /// accent-insensitive, digit runs compared by value, punctuation < digits < letters.
    pub fn locale_compare(a: &str, b: &str) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        let (a, b): (Vec<char>, Vec<char>) = (a.chars().map(fold).collect(), b.chars().map(fold).collect());
        let (mut i, mut j) = (0, 0);
        while i < a.len() && j < b.len() {
            if a[i].is_ascii_digit() && b[j].is_ascii_digit() {
                let si = i;
                while i < a.len() && a[i].is_ascii_digit() {
                    i += 1;
                }
                let sj = j;
                while j < b.len() && b[j].is_ascii_digit() {
                    j += 1;
                }
                let x: String = a[si..i].iter().collect::<String>().trim_start_matches('0').to_string();
                let y: String = b[sj..j].iter().collect::<String>().trim_start_matches('0').to_string();
                let ord = x.len().cmp(&y.len()).then_with(|| x.cmp(&y));
                if ord != Ordering::Equal {
                    return ord;
                }
                continue;
            }
            let ord = class(a[i]).cmp(&class(b[j])).then_with(|| a[i].cmp(&b[j]));
            if ord != Ordering::Equal {
                return ord;
            }
            i += 1;
            j += 1;
        }
        (a.len() - i).cmp(&(b.len() - j))
    }
}

// ---------------------------------------------------------------------------------------------
// Values
// ---------------------------------------------------------------------------------------------

/// `isEmptyValue`: null, undefined, "" or [].
pub fn is_empty_value(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => s.is_empty(),
        Some(Value::Array(a)) => a.is_empty(),
        _ => false,
    }
}

/// `CoerceResult`: the stored value, or `"<property name>: <why>"`.
pub type CoerceResult = Result<Value, String>;

fn date_ok(s: &str) -> bool {
    static DATE_RE: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^\d{4}-\d{2}-\d{2}(T[\d:.]+(Z|[+-]\d{2}:?\d{2})?)?$").unwrap());
    DATE_RE.is_match(s) && js::date_parse(s).is_some()
}

/// `new URL(raw)` for http(s) URLs: scheme and host lowercased, `/` path when empty. `Err` = not a
/// valid URL, `Ok(None)` = valid but not http(s).
fn normalize_url(raw: &str) -> Result<Option<String>, ()> {
    let raw = raw.trim_matches(|c: char| c <= ' ');
    let raw: String = raw.chars().filter(|c| !matches!(c, '\t' | '\n' | '\r')).collect();
    let Some(colon) = raw.find(':') else { return Err(()) };
    let scheme = &raw[..colon];
    let mut sc = scheme.chars();
    if !sc.next().is_some_and(|c| c.is_ascii_alphabetic()) || !sc.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) {
        return Err(());
    }
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Ok(None);
    }
    let rest = raw[colon + 1..].trim_start_matches(['/', '\\']);
    let end = rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let host_port = authority.rsplit_once('@').map(|(_, h)| h).unwrap_or(authority);
    let userinfo = authority.rsplit_once('@').map(|(u, _)| format!("{u}@")).unwrap_or_default();
    let (host, port) = if host_port.starts_with('[') {
        match host_port.find(']') {
            Some(i) => (&host_port[..=i], host_port[i + 1..].strip_prefix(':')),
            None => return Err(()),
        }
    } else {
        match host_port.rsplit_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (host_port, None),
        }
    };
    if host.is_empty() || host.chars().any(|c| c.is_whitespace() || matches!(c, '<' | '>' | '^' | '|' | '%' | '"')) {
        return Err(());
    }
    let port = match port {
        None | Some("") => String::new(),
        Some(p) => {
            let n: u32 = p.parse().map_err(|_| ())?;
            if n > 65535 {
                return Err(());
            }
            let default = if scheme == "http" { 80 } else { 443 };
            if n == default { String::new() } else { format!(":{n}") }
        }
    };
    let tail = tail.replace('\\', "/").replace(' ', "%20");
    let tail = if tail.starts_with('/') { tail } else { format!("/{tail}") };
    Ok(Some(format!("{scheme}://{userinfo}{}{port}{tail}", host.to_lowercase())))
}

/// `coercePropertyValue`: validates and coerces a raw value for a property; empty clears it
/// (`false` for checkboxes, `[]` for multi-selects and relations, `null` otherwise).
pub fn coerce_property_value(kind: PropertyType, config: &PropertyConfig, name: &str, raw: &Value) -> CoerceResult {
    if is_empty_value(Some(raw)) {
        return Ok(match kind {
            PropertyType::Checkbox => Value::Bool(false),
            PropertyType::MultiSelect | PropertyType::Relation => Value::Array(vec![]),
            _ => Value::Null,
        });
    }
    let fail = |why: String| Err(format!("{name}: {why}"));
    let resolve_option = |value: &Value| {
        let s = js::value_to_string(value);
        let options = config.options();
        options.iter().find(|o| o.id == s).or_else(|| options.iter().find(|o| o.name.to_lowercase() == s.to_lowercase())).cloned()
    };
    match kind {
        PropertyType::Text => Ok(Value::String(js::value_to_string(raw))),
        PropertyType::Number => {
            let n = match raw {
                Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
                other => js::string_to_number(&js::value_to_string(other)),
            };
            if n.is_finite() { Ok(js::number_value(n)) } else { fail("must be a number".into()) }
        }
        PropertyType::Checkbox => match raw {
            Value::Bool(b) => Ok(Value::Bool(*b)),
            Value::String(s) if s == "true" || s == "1" => Ok(Value::Bool(true)),
            Value::String(s) if s == "false" || s == "0" => Ok(Value::Bool(false)),
            Value::Number(n) if n.as_f64() == Some(1.0) => Ok(Value::Bool(true)),
            Value::Number(n) if n.as_f64() == Some(0.0) => Ok(Value::Bool(false)),
            _ => fail("must be a boolean".into()),
        },
        PropertyType::Date => {
            let s = js::value_to_string(raw);
            if date_ok(&s) { Ok(Value::String(s)) } else { fail("must be an ISO date".into()) }
        }
        PropertyType::Url => match normalize_url(&js::value_to_string(raw)) {
            Ok(Some(url)) => Ok(Value::String(url)),
            Ok(None) => fail("must be http(s)".into()),
            Err(()) => fail("must be a valid URL".into()),
        },
        PropertyType::Select => match resolve_option(raw) {
            Some(o) => Ok(Value::String(o.id)),
            None => fail(format!("unknown option \"{}\"", js::value_to_string(raw))),
        },
        PropertyType::MultiSelect => {
            let list: Vec<Value> = match raw {
                Value::Array(a) => a.clone(),
                other => js::value_to_string(other).split(',').map(str::trim).filter(|s| !s.is_empty()).map(|s| Value::String(s.into())).collect(),
            };
            let mut ids: Vec<Value> = vec![];
            for item in &list {
                let Some(option) = resolve_option(item) else { return fail(format!("unknown option \"{}\"", js::value_to_string(item))) };
                let id = Value::String(option.id);
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            Ok(Value::Array(ids))
        }
        PropertyType::Relation => {
            let list: Vec<Value> = match raw {
                Value::Array(a) => a.clone(),
                other => vec![other.clone()],
            };
            if !list.iter().all(|v| v.as_str().is_some_and(|s| !s.is_empty())) {
                return fail("must be a list of entry ids".into());
            }
            let mut out: Vec<Value> = vec![];
            for v in list {
                if !out.contains(&v) {
                    out.push(v);
                }
            }
            Ok(Value::Array(out))
        }
        PropertyType::User | PropertyType::File => match raw {
            Value::String(s) => Ok(Value::String(s.clone())),
            _ => fail("must be an id".into()),
        },
    }
}

/// `getEntryValue`: the title for [`TITLE_KEY`], else the stored value (`None` = unset).
pub fn entry_value(entry: &DbEntry, property_id: &str) -> Option<Value> {
    if property_id == TITLE_KEY { Some(Value::String(entry.title.clone())) } else { entry.values.get(property_id).cloned() }
}

/// `formatValue`: human-readable value (select ids resolved to option names).
pub fn format_value(property: Option<&DbProperty>, value: Option<&Value>) -> String {
    if is_empty_value(value) {
        return String::new();
    }
    let value = value.expect("non-empty");
    let Some(property) = property else {
        return match value {
            Value::Array(items) => js::join(items, ", "),
            other => js::value_to_string(other),
        };
    };
    let options = property.config.options();
    let option_name = |id: &Value| options.iter().find(|o| id.as_str() == Some(o.id.as_str())).map(|o| o.name.clone()).unwrap_or_else(|| js::value_to_string(id));
    match property.kind {
        PropertyType::Select => option_name(value),
        PropertyType::MultiSelect => match value {
            Value::Array(items) => items.iter().map(option_name).collect::<Vec<_>>().join(", "),
            other => option_name(other),
        },
        PropertyType::Checkbox => {
            if js::truthy(Some(value)) {
                "✓".into()
            } else {
                String::new()
            }
        }
        PropertyType::Relation => match value {
            Value::Array(items) => format!("{} linked", items.len()),
            other => js::value_to_string(other),
        },
        _ => match value {
            Value::Array(items) => js::join(items, ", "),
            other => js::value_to_string(other),
        },
    }
}

fn resolve_property_key(properties: &[DbProperty], key: Option<&str>) -> Option<String> {
    let key = key.filter(|k| !k.is_empty())?;
    if key == TITLE_KEY {
        return Some(TITLE_KEY.into());
    }
    properties.iter().find(|p| p.id == key).or_else(|| properties.iter().find(|p| p.name == key)).map(|p| p.id.clone())
}

fn matches_filter(entry: &DbEntry, property: Option<&DbProperty>, rule: &FilterRule) -> bool {
    let owned = entry_value(entry, &rule.property_id);
    let value = owned.as_ref();
    let target = rule.value.as_ref();
    let as_text = || format_value(property, value).to_lowercase();
    let target_text = || match target {
        None | Some(Value::Null) => String::new(),
        Some(t) => js::value_to_string(t),
    }
    .to_lowercase();
    match rule.op.as_str() {
        "is_empty" => is_empty_value(value) || value == Some(&Value::Bool(false)),
        "is_not_empty" => !is_empty_value(value) && value != Some(&Value::Bool(false)),
        "checked" => value == Some(&Value::Bool(true)),
        "unchecked" => value != Some(&Value::Bool(true)),
        "equals" | "not_equals" => {
            let kind = property.map(|p| p.kind);
            let eq = if let Some(Value::Array(items)) = value {
                items.iter().any(|v| js::strict_eq(Some(v), target))
            } else if kind == Some(PropertyType::Number) {
                js::to_number(value) == js::to_number(target)
            } else if kind == Some(PropertyType::Select) {
                let option = property
                    .and_then(|p| p.config.options().iter().find(|o| target.and_then(Value::as_str).is_some_and(|t| o.id == t || o.name == t)).cloned());
                match option {
                    Some(o) => value.and_then(Value::as_str) == Some(o.id.as_str()),
                    None => js::strict_eq(value, target),
                }
            } else {
                let left = match value {
                    None | Some(Value::Null) => String::new(),
                    Some(v) => js::value_to_string(v),
                };
                left.to_lowercase() == target_text()
            };
            if rule.op == "equals" { eq } else { !eq }
        }
        "contains" => as_text().contains(&target_text()),
        "not_contains" => !as_text().contains(&target_text()),
        "gt" | "gte" | "lt" | "lte" => {
            if is_empty_value(value) {
                return false;
            }
            let is_date = property.map(|p| p.kind) == Some(PropertyType::Date);
            let num = |v: Option<&Value>| if is_date { js::date_parse(&js::to_string(v)).unwrap_or(f64::NAN) } else { js::to_number(v) };
            let (left, right) = (num(value), num(target));
            if left.is_nan() || right.is_nan() {
                return false;
            }
            match rule.op.as_str() {
                "gt" => left > right,
                "gte" => left >= right,
                "lt" => left < right,
                _ => left <= right,
            }
        }
        _ => true,
    }
}

/// Comparator result as a JS number (`NaN` counts as 0, like `Array.prototype.sort`).
fn compare_values(property: Option<&DbProperty>, a: Option<&Value>, b: Option<&Value>) -> f64 {
    let (empty_a, empty_b) = (is_empty_value(a), is_empty_value(b));
    if empty_a && empty_b {
        return 0.0;
    }
    if empty_a {
        return 1.0;
    }
    if empty_b {
        return -1.0;
    }
    let diff = match property.map(|p| p.kind) {
        Some(PropertyType::Number) => js::to_number(a) - js::to_number(b),
        Some(PropertyType::Date) => js::date_parse(&js::to_string(a)).unwrap_or(f64::NAN) - js::date_parse(&js::to_string(b)).unwrap_or(f64::NAN),
        Some(PropertyType::Checkbox) => f64::from(u8::from(js::truthy(a))) - f64::from(u8::from(js::truthy(b))),
        Some(PropertyType::Select) => {
            let options = property.map(|p| p.config.options()).unwrap_or(&[]);
            let index = |v: Option<&Value>| options.iter().position(|o| v.and_then(Value::as_str) == Some(o.id.as_str())).map(|i| i as f64).unwrap_or(-1.0);
            index(a) - index(b)
        }
        _ => match js::locale_compare(&format_value(property, a), &format_value(property, b)) {
            std::cmp::Ordering::Less => -1.0,
            std::cmp::Ordering::Equal => 0.0,
            std::cmp::Ordering::Greater => 1.0,
        },
    };
    if diff.is_nan() { 0.0 } else { diff }
}

/// `resolveSorts`: the view's sorts with keys resolved to property ids (legacy `sortBy` fallback).
pub fn resolve_sorts(properties: &[DbProperty], config: &ViewConfig) -> Vec<SortRule> {
    if let Some(sorts) = config.sorts.as_ref().filter(|s| !s.is_empty()) {
        return sorts
            .iter()
            .filter_map(|s| resolve_property_key(properties, Some(&s.property_id)).map(|property_id| SortRule { property_id, direction: s.direction }))
            .collect();
    }
    match resolve_property_key(properties, config.sort_by.as_deref()) {
        Some(property_id) => vec![SortRule { property_id, direction: config.sort_dir.unwrap_or_default() }],
        None => vec![],
    }
}

/// `applyView`: a view's filters and sorts (stable). Pure: used server-side for `?viewId=` and
/// client-side for instant feedback.
pub fn apply_view(entries: &[DbEntry], properties: &[DbProperty], config: &ViewConfig) -> Vec<DbEntry> {
    let by_id = |id: &str| properties.iter().find(|p| p.id == id);
    let filters: Vec<FilterRule> = config
        .filters
        .iter()
        .flatten()
        .filter_map(|f| {
            let property_id = resolve_property_key(properties, Some(&f.property_id))?;
            FILTER_OPS.contains(&f.op.as_str()).then(|| FilterRule { property_id, ..f.clone() })
        })
        .collect();
    let sorts = resolve_sorts(properties, config);
    let mut result: Vec<&DbEntry> = entries.iter().filter(|e| filters.iter().all(|rule| matches_filter(e, by_id(&rule.property_id), rule))).collect();
    if !sorts.is_empty() {
        let values: Vec<Vec<Option<Value>>> = result.iter().map(|e| sorts.iter().map(|s| entry_value(e, &s.property_id)).collect()).collect();
        let mut order: Vec<usize> = (0..result.len()).collect();
        order.sort_by(|&x, &y| {
            for (k, sort) in sorts.iter().enumerate() {
                let (a, b) = (values[x][k].as_ref(), values[y][k].as_ref());
                let cmp = compare_values(by_id(&sort.property_id), a, b);
                if cmp != 0.0 {
                    let both_present = !is_empty_value(a) && !is_empty_value(b);
                    let cmp = if sort.direction == SortDirection::Desc && both_present { -cmp } else { cmp };
                    return cmp.partial_cmp(&0.0).unwrap_or(std::cmp::Ordering::Equal);
                }
            }
            x.cmp(&y)
        });
        result = order.into_iter().map(|i| result[i]).collect();
    }
    result.into_iter().cloned().collect()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EntryGroup {
    pub key: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    pub entries: Vec<DbEntry>,
}

/// `groupEntries`: groups entries for the board view. Select options keep their configured order.
pub fn group_entries(entries: &[DbEntry], property: Option<&DbProperty>) -> Vec<EntryGroup> {
    let Some(property) = property else {
        return vec![EntryGroup { key: NO_VALUE_GROUP.into(), label: "All".into(), color: None, entries: entries.to_vec() }];
    };
    let mut groups: Vec<EntryGroup> = vec![];
    if matches!(property.kind, PropertyType::Select | PropertyType::MultiSelect) {
        for option in property.config.options() {
            if !groups.iter().any(|g| g.key == option.id) {
                groups.push(EntryGroup { key: option.id.clone(), label: option.name.clone(), color: option.color.clone(), entries: vec![] });
            }
        }
    }
    if property.kind == PropertyType::Checkbox {
        groups.push(EntryGroup { key: "true".into(), label: "Checked".into(), color: None, entries: vec![] });
        groups.push(EntryGroup { key: "false".into(), label: "Unchecked".into(), color: None, entries: vec![] });
    }
    let mut none = EntryGroup { key: NO_VALUE_GROUP.into(), label: format!("No {}", property.name), color: None, entries: vec![] };
    for entry in entries {
        let value = entry_value(entry, &property.id);
        if property.kind == PropertyType::Checkbox {
            let key = if value == Some(Value::Bool(true)) { "true" } else { "false" };
            if let Some(g) = groups.iter_mut().find(|g| g.key == key) {
                g.entries.push(entry.clone());
            }
            continue;
        }
        let keys: Vec<String> = match &value {
            Some(Value::Array(items)) => items.iter().map(js::value_to_string).collect(),
            v if is_empty_value(v.as_ref()) => vec![],
            Some(v) => vec![js::value_to_string(v)],
            None => vec![],
        };
        if keys.is_empty() {
            none.entries.push(entry.clone());
            continue;
        }
        for key in keys {
            match groups.iter_mut().find(|g| g.key == key) {
                Some(g) => g.entries.push(entry.clone()),
                None => {
                    let label = format_value(Some(property), Some(&Value::String(key.clone())));
                    groups.push(EntryGroup { key, label, color: None, entries: vec![entry.clone()] });
                }
            }
        }
    }
    if !none.entries.is_empty() || property.kind == PropertyType::Select {
        groups.insert(0, none);
    }
    groups
}

/// `valueForGroup`: the value to write when a card is dropped into a board group.
pub fn value_for_group(property: &DbProperty, group_key: &str) -> Value {
    if group_key == NO_VALUE_GROUP {
        return if property.kind == PropertyType::MultiSelect { Value::Array(vec![]) } else { Value::Null };
    }
    match property.kind {
        PropertyType::Checkbox => Value::Bool(group_key == "true"),
        PropertyType::MultiSelect => Value::Array(vec![Value::String(group_key.into())]),
        PropertyType::Number => js::number_value(js::string_to_number(group_key)),
        _ => Value::String(group_key.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn select(name: &str, options: &[&str]) -> DbProperty {
        DbProperty {
            id: format!("p-{name}"),
            db_id: None,
            name: name.into(),
            kind: PropertyType::Select,
            config: PropertyConfig { options: Some(options.iter().map(|o| SelectOption { id: format!("o-{o}"), name: (*o).into(), color: None }).collect()), ..Default::default() },
            position: None,
        }
    }

    fn number(name: &str) -> DbProperty {
        DbProperty { id: format!("p-{name}"), db_id: None, name: name.into(), kind: PropertyType::Number, config: PropertyConfig::default(), position: None }
    }

    fn entry(title: &str, values: Value) -> DbEntry {
        DbEntry { id: title.into(), title: title.into(), values: values.as_object().cloned().unwrap_or_default(), ..Default::default() }
    }

    #[test]
    fn coerces_values() {
        let status = select("Status", &["Todo", "Done"]);
        let c = |p: &DbProperty, v: Value| coerce_property_value(p.kind, &p.config, &p.name, &v);
        assert_eq!(c(&status, json!("done")), Ok(json!("o-Done")));
        assert_eq!(c(&status, json!("nope")), Err("Status: unknown option \"nope\"".into()));
        let points = number("Points");
        assert_eq!(c(&points, json!("8")), Ok(json!(8)));
        assert_eq!(c(&points, json!(" 2.5 ")), Ok(json!(2.5)));
        assert!(c(&points, json!("lots")).unwrap_err().contains("Points"));
        assert_eq!(c(&points, json!(null)), Ok(json!(null)));
        let check = DbProperty { kind: PropertyType::Checkbox, ..number("Done") };
        assert_eq!(c(&check, json!("")), Ok(json!(false)));
        assert_eq!(c(&check, json!(1)), Ok(json!(true)));
        let date = DbProperty { kind: PropertyType::Date, ..number("Due") };
        assert_eq!(c(&date, json!("2024-02-29")), Ok(json!("2024-02-29")));
        assert!(c(&date, json!("2024-13-01")).is_err());
        assert_eq!(c(&date, json!("2024-01-01T10:00:00Z")), Ok(json!("2024-01-01T10:00:00Z")));
        let url = DbProperty { kind: PropertyType::Url, ..number("Link") };
        assert_eq!(c(&url, json!("HTTPS://Example.com")), Ok(json!("https://example.com/")));
        assert_eq!(c(&url, json!("ftp://x")), Err("Link: must be http(s)".into()));
        assert_eq!(c(&url, json!("not a url")), Err("Link: must be a valid URL".into()));
        let multi = DbProperty { kind: PropertyType::MultiSelect, ..select("Tags", &["a", "b"]) };
        assert_eq!(c(&multi, json!("a, b, a")), Ok(json!(["o-a", "o-b"])));
        let rel = DbProperty { kind: PropertyType::Relation, ..number("Rel") };
        assert_eq!(c(&rel, json!(["x", "x", "y"])), Ok(json!(["x", "y"])));
        assert!(c(&rel, json!([1])).is_err());
    }

    #[test]
    fn formats_values() {
        let status = select("Status", &["Todo"]);
        assert_eq!(format_value(Some(&status), Some(&json!("o-Todo"))), "Todo");
        assert_eq!(format_value(None, Some(&json!([1, null, "x"]))), "1, , x");
        assert_eq!(format_value(None, Some(&json!(1e21))), "1e+21");
        assert_eq!(format_value(None, None), "");
    }

    #[test]
    fn applies_views() {
        let status = select("Status", &["Todo", "Doing", "Done"]);
        let points = number("Points");
        let props = vec![status.clone(), points.clone()];
        let entries = vec![
            entry("A", json!({ "p-Status": "o-Done", "p-Points": 3 })),
            entry("B", json!({ "p-Status": "o-Todo", "p-Points": 8 })),
            entry("C", json!({ "p-Status": "o-Doing", "p-Points": 5 })),
            entry("D", json!({})),
        ];
        let titles = |v: Vec<DbEntry>| v.into_iter().map(|e| e.title).collect::<Vec<_>>();
        let config = ViewConfig::from_value(&json!({ "filters": [{ "propertyId": "p-Points", "op": "gte", "value": 5 }], "sorts": [{ "propertyId": "p-Points", "direction": "desc" }] }));
        assert_eq!(titles(apply_view(&entries, &props, &config)), ["B", "C"]);
        assert_eq!(titles(apply_view(&entries, &props, &ViewConfig::from_value(&json!({ "sortBy": "Status" })))), ["B", "C", "A", "D"]);
        assert_eq!(titles(apply_view(&entries, &props, &ViewConfig::from_value(&json!({ "sortBy": "title", "sortDir": "desc" })))), ["D", "C", "B", "A"]);
        let eq = ViewConfig::from_value(&json!({ "filters": [{ "propertyId": "Status", "op": "equals", "value": "Done" }] }));
        assert_eq!(titles(apply_view(&entries, &props, &eq)), ["A"]);
        let empty = ViewConfig::from_value(&json!({ "filters": [{ "propertyId": "Status", "op": "is_empty" }, { "propertyId": "x", "op": "bogus" }] }));
        assert_eq!(titles(apply_view(&entries, &props, &empty)), ["D"]);
        let contains = ViewConfig::from_value(&json!({ "filters": [{ "propertyId": "title", "op": "contains", "value": "b" }] }));
        assert_eq!(titles(apply_view(&entries, &props, &contains)), ["B"]);
    }

    #[test]
    fn groups_entries() {
        let status = select("Status", &["Todo", "Done"]);
        let entries = vec![entry("A", json!({ "p-Status": "o-Done" })), entry("B", json!({}))];
        let groups = group_entries(&entries, Some(&status));
        assert_eq!(groups.iter().map(|g| g.key.as_str()).collect::<Vec<_>>(), ["__none__", "o-Todo", "o-Done"]);
        assert_eq!(groups[0].entries.len(), 1);
        assert_eq!(value_for_group(&status, NO_VALUE_GROUP), json!(null));
        assert_eq!(value_for_group(&number("N"), "4"), json!(4));
    }

    #[test]
    fn locale_compare_is_numeric_and_case_insensitive() {
        use std::cmp::Ordering::*;
        assert_eq!(js::locale_compare("item 2", "Item 10"), Less);
        assert_eq!(js::locale_compare("Éclair", "eclair"), Equal);
        assert_eq!(js::locale_compare("b", "A"), Greater);
        assert_eq!(js::number_to_string(0.1), "0.1");
        assert_eq!(js::slice_utf16("a😀b", 2), "a");
    }
}
