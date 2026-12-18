//! Pure helpers of the database surface (port of lib/database/views/table.ts and the constants in
//! DatabaseSurface.svelte / AutomationsPanel.svelte). No GPUI state here, so it is unit tested.

use leyra_shared::automations::{AutomationAction, AutomationTrigger};
use leyra_shared::database::{DbEntry, DbProperty, PropertyType, TITLE_KEY, ViewConfig, js};
use serde_json::{Map, Value};

use crate::api::Member;

/// `PROPERTY_LABELS`.
pub fn property_label(kind: PropertyType) -> &'static str {
    match kind {
        PropertyType::Text => "Text",
        PropertyType::Number => "Number",
        PropertyType::Select => "Select",
        PropertyType::MultiSelect => "Multi-select",
        PropertyType::Relation => "Relation",
        PropertyType::Date => "Date",
        PropertyType::Checkbox => "Checkbox",
        PropertyType::Url => "URL",
        PropertyType::User => "Person",
        PropertyType::File => "File",
    }
}

pub fn property_label_str(kind: &str) -> &'static str {
    PropertyType::parse(kind).map(property_label).unwrap_or("?")
}

/// `OPTION_COLORS`: new select options cycle through these.
pub const OPTION_COLORS: [&str; 8] = ["#e3e2e0", "#fadec9", "#fdecc8", "#dbeddb", "#d3e5ef", "#e8deee", "#f5e0e9", "#ffe2dd"];

/// `OP_LABELS` of the filter editor.
pub fn op_label(op: &str) -> &'static str {
    match op {
        "equals" => "is",
        "not_equals" => "is not",
        "contains" => "contains",
        "not_contains" => "does not contain",
        "is_empty" => "is empty",
        "is_not_empty" => "is not empty",
        "gt" => ">",
        "gte" => "≥",
        "lt" => "<",
        "lte" => "≤",
        "checked" => "is checked",
        "unchecked" => "is unchecked",
        _ => "?",
    }
}

/// Ops that take no value (`NO_VALUE_OPS`).
pub fn op_takes_value(op: &str) -> bool {
    !matches!(op, "is_empty" | "is_not_empty" | "checked" | "unchecked")
}

/// `VIEW_ICONS`.
pub fn view_icon(kind: &str) -> &'static str {
    match kind {
        "board" => "▥",
        "gallery" => "▤",
        _ => "▦",
    }
}

/// Properties shown by a view: explicit `visibleProperties` order, else all properties.
pub fn visible_properties<'a>(properties: &'a [DbProperty], config: &ViewConfig) -> Vec<&'a DbProperty> {
    match config.visible_properties.as_ref().filter(|v| !v.is_empty()) {
        None => properties.iter().collect(),
        Some(ids) => ids.iter().filter_map(|id| properties.iter().find(|p| &p.id == id)).collect(),
    }
}

/// Picks a sensible board grouping property when the view doesn't specify one.
pub fn default_group_by<'a>(properties: &'a [DbProperty], config: &ViewConfig) -> Option<&'a DbProperty> {
    let explicit = config.group_by.as_ref().and_then(|g| properties.iter().find(|p| &p.id == g || &p.name == g));
    explicit
        .or_else(|| properties.iter().find(|p| p.kind == PropertyType::Select))
        .or_else(|| properties.iter().find(|p| p.kind == PropertyType::Checkbox))
        .or_else(|| properties.iter().find(|p| p.kind == PropertyType::MultiSelect))
}

/// Properties the board can group by (the "Group by" select).
pub fn can_group_by(kind: PropertyType) -> bool {
    matches!(kind, PropertyType::Select | PropertyType::MultiSelect | PropertyType::Checkbox | PropertyType::User | PropertyType::Text)
}

pub fn default_view_name(kind: &str, existing: &[&str]) -> String {
    let base = match kind {
        "board" => "Board",
        "gallery" => "Gallery",
        _ => "Table",
    };
    if !existing.contains(&base) {
        return base.into();
    }
    let mut i = 2;
    while existing.contains(&format!("{base} {i}").as_str()) {
        i += 1;
    }
    format!("{base} {i}")
}

/// `#rrggbb` → (r, g, b) in 0..1.
pub fn parse_hex(hex: &str) -> Option<(f32, f32, f32)> {
    let hex = hex.strip_prefix('#').unwrap_or(hex);
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let ch = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok().map(|v| v as f32 / 255.);
    Some((ch(0)?, ch(2)?, ch(4)?))
}

/// `tagTextColor`: dark or white text for a tag background, by relative luminance.
pub fn tag_text_is_dark(background: &str) -> Option<bool> {
    let (r, g, b) = parse_hex(background)?;
    let lin = |c: f32| if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
    Some(0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b) > 0.4)
}

/// The option color the web shows: the stored one, else `OPTION_COLORS[i % 8]`.
pub fn option_color(color: Option<&str>, index: usize) -> String {
    color.filter(|c| !c.is_empty()).map(str::to_string).unwrap_or_else(|| OPTION_COLORS[index % OPTION_COLORS.len()].to_string())
}

/// `addEntry` seeding: new rows satisfy the active filters where possible so they don't vanish.
pub fn seed_values(config: &ViewConfig, mut values: Map<String, Value>) -> Map<String, Value> {
    for f in config.filters.iter().flatten() {
        if f.op == "equals" && f.property_id != TITLE_KEY && !values.contains_key(&f.property_id) {
            values.insert(f.property_id.clone(), f.value.clone().unwrap_or(Value::Null));
        }
        if f.op == "checked" {
            values.insert(f.property_id.clone(), Value::Bool(true));
        }
    }
    values
}

/// `entry.position` as a number (entries and properties are ordered by `CAST(position AS REAL)`).
pub fn position_of(value: Option<&Value>) -> f64 {
    let n = js::to_number(value);
    if n.is_finite() { n } else { 0.0 }
}

pub fn entry_position(entry: &DbEntry) -> f64 {
    position_of(entry.extra.get("position"))
}

pub fn property_position(property: &DbProperty) -> f64 {
    js::string_to_number(property.position.as_deref().unwrap_or_default()).max(0.0)
}

/// A position that sorts between `before` and `after` (either may be missing).
pub fn position_between(before: Option<f64>, after: Option<f64>) -> String {
    let n = match (before, after) {
        (Some(b), Some(a)) => (a + b) / 2.0,
        (Some(b), None) => b + 1.0,
        (None, Some(a)) => a - 1.0,
        (None, None) => 1.0,
    };
    js::number_to_string(n)
}

/// `propName` in AutomationsPanel.
pub fn prop_name(properties: &[DbProperty], id: &str) -> String {
    if id == TITLE_KEY {
        return "Name".into();
    }
    properties.iter().find(|p| p.id == id).map(|p| p.name.clone()).unwrap_or_else(|| "?".into())
}

/// `op.replace("_", " ")` (first underscore only, like the JS).
pub fn op_words(op: &str) -> String {
    op.replacen('_', " ", 1)
}

/// `describeTrigger`.
pub fn describe_trigger(trigger: &AutomationTrigger, properties: &[DbProperty]) -> String {
    let mut parts = vec![if trigger.event == "entry.created" { "When an entry is created".to_string() } else { "When an entry is updated".to_string() }];
    if let Some(watch) = trigger.watch.as_ref().filter(|w| !w.is_empty()) {
        parts.push(format!("({} changed)", watch.iter().map(|w| prop_name(properties, w)).collect::<Vec<_>>().join(", ")));
    }
    for c in trigger.conditions.iter().flatten() {
        let value = match &c.value {
            None | Some(Value::Null) => String::new(),
            Some(v) => js::value_to_string(v),
        };
        parts.push(format!("and {} {} {}", prop_name(properties, &c.property_id), op_words(&c.op), value));
    }
    parts.join(" ")
}

/// `describeAction`.
pub fn describe_action(action: &AutomationAction, properties: &[DbProperty], members: &[Member]) -> String {
    match action {
        AutomationAction::SetProperty { property_id, value } => format!("set {} → {}", prop_name(properties, property_id), js::value_to_string(value)),
        AutomationAction::CreatePage { title, .. } => format!("create page “{title}”"),
        AutomationAction::SendEmail { user_id, .. } => format!("email {}", members.iter().find(|m| &m.user_id == user_id).map(|m| m.email.clone()).unwrap_or_else(|| "member".into())),
    }
}

/// The value typed for a "Set a property" action: `true`/`false` become booleans.
pub fn action_value(text: &str) -> Value {
    match text {
        "true" => Value::Bool(true),
        "false" => Value::Bool(false),
        other => Value::String(other.to_string()),
    }
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// `2027-03-09` → `Mar 9, 2027` for table/board display; anything else is shown as is.
pub fn nice_date(iso: &str) -> String {
    let day = iso.get(..10).unwrap_or(iso);
    let parts: Vec<u32> = day.split('-').filter_map(|p| p.parse().ok()).collect();
    match parts.as_slice() {
        [y, m, d] if (1..=12).contains(m) && iso.len() >= 10 => {
            let date = format!("{} {}, {}", MONTHS[(*m as usize) - 1], d, y);
            match iso.get(11..16).filter(|t| t.len() == 5) {
                Some(time) => format!("{date} {time}"),
                None => date,
            }
        }
        _ => iso.to_string(),
    }
}

/// `YYYY-MM-DD` (or a longer ISO string) → (year, month, day).
pub fn parse_day(s: &str) -> Option<(i32, u32, u32)> {
    let d = chrono::NaiveDate::parse_from_str(s.get(..10)?, "%Y-%m-%d").ok()?;
    use chrono::Datelike as _;
    Some((d.year(), d.month(), d.day()))
}

pub fn today() -> chrono::NaiveDate {
    chrono::Local::now().date_naive()
}

pub fn today_month() -> (i32, u32) {
    use chrono::Datelike as _;
    let t = today();
    (t.year(), t.month())
}

pub fn month_title(year: i32, month: u32) -> String {
    format!("{} {year}", MONTHS[(month as usize).clamp(1, 12) - 1])
}

/// The weeks shown for a month, Monday first: 6 rows of 7 days (with spill-over days).
pub fn month_grid(year: i32, month: u32) -> Vec<[chrono::NaiveDate; 7]> {
    use chrono::Datelike as _;
    let first = chrono::NaiveDate::from_ymd_opt(year, month, 1).unwrap_or_else(today);
    let start = first - chrono::Days::new(first.weekday().num_days_from_monday() as u64);
    (0..6).map(|w| std::array::from_fn(|d| start + chrono::Days::new((w * 7 + d) as u64))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use leyra_shared::database::{FilterRule, PropertyConfig, SelectOption};
    use serde_json::json;

    #[test]
    fn month_grid_starts_on_monday() {
        let grid = month_grid(2026, 12);
        assert_eq!(grid.len(), 6);
        assert_eq!(grid[0][0].to_string(), "2026-11-30");
        assert_eq!(grid[0][1].to_string(), "2026-12-01");
        assert_eq!(parse_day("2026-12-18T10:00:00Z"), Some((2026, 12, 18)));
        assert_eq!(parse_day("nope"), None);
        assert_eq!(month_title(2026, 1), format!("{} 2026", MONTHS[0]));
    }

    fn prop(id: &str, name: &str, kind: PropertyType) -> DbProperty {
        DbProperty { id: id.into(), db_id: None, name: name.into(), kind, config: PropertyConfig::default(), position: None }
    }

    #[test]
    fn visible_and_group() {
        let props = vec![prop("a", "A", PropertyType::Text), prop("b", "B", PropertyType::Checkbox), prop("c", "C", PropertyType::Select)];
        let all = visible_properties(&props, &ViewConfig::default());
        assert_eq!(all.len(), 3);
        let config = ViewConfig { visible_properties: Some(vec!["c".into(), "a".into(), "gone".into()]), ..Default::default() };
        assert_eq!(visible_properties(&props, &config).iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["c", "a"]);
        assert_eq!(default_group_by(&props, &ViewConfig::default()).map(|p| p.id.as_str()), Some("c"));
        let config = ViewConfig { group_by: Some("B".into()), ..Default::default() };
        assert_eq!(default_group_by(&props, &config).map(|p| p.id.as_str()), Some("b"));
        assert_eq!(default_group_by(&props[..1], &ViewConfig::default()), None);
    }

    #[test]
    fn view_names() {
        assert_eq!(default_view_name("table", &[]), "Table");
        assert_eq!(default_view_name("board", &["Board"]), "Board 2");
        assert_eq!(default_view_name("board", &["Board", "Board 2"]), "Board 3");
        assert_eq!(default_view_name("gallery", &["Table"]), "Gallery");
    }

    #[test]
    fn tag_colors() {
        assert_eq!(tag_text_is_dark("#e3e2e0"), Some(true));
        assert_eq!(tag_text_is_dark("#2563eb"), Some(false));
        assert_eq!(tag_text_is_dark("blue"), None);
        assert_eq!(option_color(None, 9), "#fadec9");
        assert_eq!(option_color(Some("#000000"), 0), "#000000");
    }

    #[test]
    fn seeding_and_positions() {
        let config = ViewConfig {
            filters: Some(vec![
                FilterRule { property_id: "s".into(), op: "equals".into(), value: Some(json!("o1")) },
                FilterRule { property_id: TITLE_KEY.into(), op: "equals".into(), value: Some(json!("x")) },
                FilterRule { property_id: "d".into(), op: "checked".into(), value: None },
            ]),
            ..Default::default()
        };
        let seeded = seed_values(&config, Map::new());
        assert_eq!(Value::Object(seeded), json!({ "s": "o1", "d": true }));
        assert_eq!(position_between(Some(1.0), Some(2.0)), "1.5");
        assert_eq!(position_between(None, Some(1.0)), "0");
        assert_eq!(position_between(Some(3.0), None), "4");
    }

    #[test]
    fn automation_texts() {
        let mut status = prop("s", "Status", PropertyType::Select);
        status.config.options = Some(vec![SelectOption { id: "o".into(), name: "Done".into(), color: None }]);
        let props = vec![status];
        let trigger = AutomationTrigger {
            event: "entry.updated".into(),
            conditions: Some(vec![FilterRule { property_id: "s".into(), op: "not_equals".into(), value: Some(json!("Done")) }]),
            watch: Some(vec!["s".into(), TITLE_KEY.into()]),
        };
        assert_eq!(describe_trigger(&trigger, &props), "When an entry is updated (Status, Name changed) and Status not equals Done");
        let action = AutomationAction::SetProperty { property_id: "s".into(), value: json!(true) };
        assert_eq!(describe_action(&action, &props, &[]), "set Status → true");
        assert_eq!(describe_action(&AutomationAction::SendEmail { user_id: "u".into(), subject: "x".into(), body: None }, &props, &[]), "email member");
        assert_eq!(action_value("false"), json!(false));
        assert_eq!(action_value("Done"), json!("Done"));
    }

    #[test]
    fn dates() {
        assert_eq!(nice_date("2027-03-09"), "Mar 9, 2027");
        assert_eq!(nice_date("2027-03-09T10:30:00Z"), "Mar 9, 2027 10:30");
        assert_eq!(nice_date("soon"), "soon");
    }
}
