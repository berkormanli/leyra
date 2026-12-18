//! Phase 7 automation model shared by the API and the UI (port of packages/shared/src/automations.ts).

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::database::{FILTER_OPS, FilterRule, js};

pub const AUTOMATION_EVENTS: [&str; 2] = ["entry.created", "entry.updated"];
pub const AUTOMATION_ACTION_TYPES: [&str; 3] = ["set_property", "create_page", "send_email"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutomationTrigger {
    /// One of [`AUTOMATION_EVENTS`].
    pub event: String,
    /// Only fire when the entry matches every condition (same semantics as view filters).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conditions: Option<Vec<FilterRule>>,
    /// For entry.updated: only fire when one of these properties changed ("title" allowed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch: Option<Vec<String>>,
}

impl AutomationTrigger {
    /// Lenient read of a stored trigger (validated on write).
    pub fn from_value(value: &Value) -> AutomationTrigger {
        let config = crate::database::ViewConfig::from_value(&serde_json::json!({ "filters": value.get("conditions").cloned().unwrap_or(Value::Null) }));
        AutomationTrigger {
            event: value.get("event").and_then(Value::as_str).unwrap_or_default().to_string(),
            conditions: value.get("conditions").is_some_and(Value::is_array).then(|| config.filters.unwrap_or_default()),
            watch: value.get("watch").and_then(Value::as_array).map(|l| l.iter().filter_map(|w| w.as_str().map(str::to_string)).collect()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AutomationAction {
    #[serde(rename_all = "camelCase")]
    SetProperty { property_id: String, #[serde(default)] value: Value },
    #[serde(rename_all = "camelCase")]
    CreatePage { title: String, #[serde(default, skip_serializing_if = "Option::is_none")] parent_id: Option<String> },
    #[serde(rename_all = "camelCase")]
    SendEmail { user_id: String, subject: String, #[serde(default, skip_serializing_if = "Option::is_none")] body: Option<String> },
}

impl AutomationAction {
    /// Reads a stored (validated) action; `None` for anything malformed.
    pub fn from_value(value: &Value) -> Option<AutomationAction> {
        let s = |k: &str| value.get(k).and_then(Value::as_str).map(str::to_string);
        match value.get("type").and_then(Value::as_str)? {
            "set_property" => Some(AutomationAction::SetProperty { property_id: s("propertyId")?, value: value.get("value").cloned().unwrap_or(Value::Null) }),
            "create_page" => Some(AutomationAction::CreatePage { title: s("title")?, parent_id: s("parentId") }),
            "send_email" => Some(AutomationAction::SendEmail { user_id: s("userId")?, subject: s("subject")?, body: s("body") }),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutomationValidation {
    pub ok: bool,
    pub errors: Vec<String>,
}

/// `validateAutomation(trigger, actions)` on raw JSON (`None` = undefined).
pub fn validate_automation(trigger: Option<&Value>, actions: Option<&Value>) -> AutomationValidation {
    let mut errors = vec![];
    let t = trigger.filter(|t| t.is_object() || t.is_array());
    let field = |k: &str| t.and_then(|t| t.as_object()).and_then(|o| o.get(k));
    let event = js::to_string(field("event"));
    if t.is_none() || !AUTOMATION_EVENTS.contains(&event.as_str()) {
        errors.push(format!("trigger.event must be one of {}", AUTOMATION_EVENTS.join(", ")));
    }
    if let Some(conditions) = field("conditions") {
        match conditions.as_array() {
            None => errors.push("trigger.conditions must be an array".into()),
            Some(list) => {
                for (i, c) in list.iter().enumerate() {
                    let ok = c.get("propertyId").is_some_and(Value::is_string) && c.get("op").and_then(Value::as_str).is_some_and(|op| FILTER_OPS.contains(&op));
                    if !ok {
                        errors.push(format!("trigger.conditions[{i}] is invalid"));
                    }
                }
            }
        }
    }
    if let Some(watch) = field("watch") {
        if !watch.as_array().is_some_and(|l| l.iter().all(Value::is_string)) {
            errors.push("trigger.watch must be a list of property ids".into());
        }
    }
    match actions.and_then(Value::as_array) {
        None => errors.push("at least one action is required".into()),
        Some(list) if list.is_empty() => errors.push("at least one action is required".into()),
        Some(list) if list.len() > 10 => errors.push("at most 10 actions".into()),
        Some(list) => {
            for (i, a) in list.iter().enumerate() {
                let get = |k: &str| a.as_object().and_then(|o| o.get(k));
                match get("type").and_then(Value::as_str) {
                    Some("set_property") => {
                        if !get("propertyId").is_some_and(Value::is_string) {
                            errors.push(format!("actions[{i}].propertyId required"));
                        }
                    }
                    Some("create_page") => {
                        if !get("title").and_then(Value::as_str).is_some_and(|t| !t.trim().is_empty()) {
                            errors.push(format!("actions[{i}].title required"));
                        }
                    }
                    Some("send_email") => {
                        if !get("userId").is_some_and(Value::is_string) || !get("subject").is_some_and(Value::is_string) {
                            errors.push(format!("actions[{i}] needs userId and subject"));
                        }
                    }
                    _ => errors.push(format!("actions[{i}].type must be one of {}", AUTOMATION_ACTION_TYPES.join(", "))),
                }
            }
        }
    }
    AutomationValidation { ok: errors.is_empty(), errors }
}

/// `interpolate`: replaces `{{title}}` and `{{PropertyName}}` placeholders with entry values;
/// the result is cut to 500 UTF-16 units.
pub fn interpolate(template: &str, values: &HashMap<String, String>) -> String {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"\{\{\s*([^}]+?)\s*\}\}").unwrap());
    let out = RE.replace_all(template, |caps: &regex::Captures| values.get(&caps[1]).cloned().unwrap_or_default());
    js::slice_utf16(&out, 500)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validates() {
        let v = validate_automation(Some(&json!({ "event": "nope" })), Some(&json!([])));
        assert_eq!(v.errors.len(), 2);
        let v = validate_automation(
            Some(&json!({ "event": "entry.updated", "watch": ["a"], "conditions": [{ "propertyId": "a", "op": "equals", "value": 1 }] })),
            Some(&json!([{ "type": "set_property", "propertyId": "a", "value": 1 }, { "type": "create_page", "title": "x" }, { "type": "send_email", "userId": "u", "subject": "s" }])),
        );
        assert!(v.ok, "{:?}", v.errors);
        let v = validate_automation(None, Some(&json!([{ "type": "boom" }, { "type": "create_page", "title": " " }])));
        assert_eq!(v.errors, ["trigger.event must be one of entry.created, entry.updated", "actions[0].type must be one of set_property, create_page, send_email", "actions[1].title required"]);
        let v = validate_automation(Some(&json!({ "event": "entry.created", "conditions": null, "watch": [1] })), Some(&json!([{ "type": "create_page", "title": "t" }])));
        assert_eq!(v.errors, ["trigger.conditions must be an array", "trigger.watch must be a list of property ids"]);
    }

    #[test]
    fn interpolates() {
        let values = HashMap::from([("title".to_string(), "Bug".to_string()), ("Priority".to_string(), "High".to_string())]);
        assert_eq!(interpolate("Escalated: {{title}} ({{ Priority }}) {{missing}}", &values), "Escalated: Bug (High) ");
        let t = AutomationTrigger::from_value(&json!({ "event": "entry.updated", "watch": ["x"], "conditions": [{ "propertyId": "p", "op": "equals", "value": "High" }] }));
        assert_eq!(t.conditions.unwrap()[0].value, Some(json!("High")));
        assert_eq!(AutomationAction::from_value(&json!({ "type": "set_property", "propertyId": "p" })), Some(AutomationAction::SetProperty { property_id: "p".into(), value: Value::Null }));
    }
}
