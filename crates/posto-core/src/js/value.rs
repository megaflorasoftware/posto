//! JavaScript values as data: what a literal in source code stands for.

use super::number_string;
use serde_json::{Number, Value};

/// A JavaScript value read from source, or to be written to it. JSON has no
/// `undefined`, which authored props can contain and which behaves differently
/// from `null` (absent keys, `[null]` when stringified).
#[derive(Clone, Debug, PartialEq)]
pub enum JsValue {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<JsValue>),
    /// Properties in JavaScript's own order: array-index keys ascending, then
    /// the rest in insertion order. `JsValue::set` keeps that order.
    Object(Vec<(String, JsValue)>),
}

impl JsValue {
    /// `object[key] = value`.
    pub fn set(entries: &mut Vec<(String, JsValue)>, key: String, value: JsValue) {
        if let Some(entry) = entries.iter_mut().find(|(k, _)| *k == key) {
            entry.1 = value;
            return;
        }
        match array_index(&key) {
            Some(index) => {
                let at = entries
                    .iter()
                    .position(|(k, _)| array_index(k).is_none_or(|other| other > index))
                    .unwrap_or(entries.len());
                entries.insert(at, (key, value));
            }
            None => entries.push((key, value)),
        }
    }

    /// The property `key` of an object; `Undefined` when absent.
    pub fn get(&self, key: &str) -> &JsValue {
        match self {
            JsValue::Object(entries) => entries
                .iter()
                .find(|(k, _)| k == key)
                .map_or(&JsValue::Undefined, |(_, v)| v),
            _ => &JsValue::Undefined,
        }
    }

    /// Converts form data. JSON numbers that don't fit an `f64` become NaN,
    /// which no JSON number does in practice.
    pub fn from_json(value: &Value) -> JsValue {
        match value {
            Value::Null => JsValue::Null,
            Value::Bool(b) => JsValue::Bool(*b),
            Value::Number(n) => JsValue::Number(n.as_f64().unwrap_or(f64::NAN)),
            Value::String(s) => JsValue::String(s.clone()),
            Value::Array(items) => JsValue::Array(items.iter().map(JsValue::from_json).collect()),
            Value::Object(map) => {
                let mut entries = Vec::new();
                for (key, value) in map {
                    JsValue::set(&mut entries, key.clone(), JsValue::from_json(value));
                }
                JsValue::Object(entries)
            }
        }
    }

    /// The value as `JSON.parse(JSON.stringify(value))` would give it: `None`
    /// for `undefined`, which has no JSON form.
    pub fn to_json(&self) -> Option<Value> {
        Some(match self {
            JsValue::Undefined => return None,
            JsValue::Null => Value::Null,
            JsValue::Bool(b) => Value::Bool(*b),
            JsValue::Number(n) => json_number(*n),
            JsValue::String(s) => Value::String(s.clone()),
            JsValue::Array(items) => Value::Array(
                items
                    .iter()
                    .map(|item| item.to_json().unwrap_or(Value::Null))
                    .collect(),
            ),
            JsValue::Object(entries) => Value::Object(
                entries
                    .iter()
                    .filter_map(|(k, v)| v.to_json().map(|v| (k.clone(), v)))
                    .collect(),
            ),
        })
    }

    /// `JSON.stringify(value)`; `None` for `undefined`.
    pub fn stringify(&self) -> Option<String> {
        let mut out = String::new();
        if !self.write_json(&mut out) {
            return None;
        }
        Some(out)
    }

    fn write_json(&self, out: &mut String) -> bool {
        match self {
            JsValue::Undefined => return false,
            JsValue::Null => out.push_str("null"),
            JsValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            JsValue::Number(n) if n.is_finite() => out.push_str(&number_string(*n)),
            JsValue::Number(_) => out.push_str("null"),
            JsValue::String(s) => write_json_string(s, out),
            JsValue::Array(items) => {
                out.push('[');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    if !item.write_json(out) {
                        out.push_str("null");
                    }
                }
                out.push(']');
            }
            JsValue::Object(entries) => {
                out.push('{');
                let mut first = true;
                for (key, value) in entries {
                    if matches!(value, JsValue::Undefined) {
                        continue;
                    }
                    if !first {
                        out.push(',');
                    }
                    first = false;
                    write_json_string(key, out);
                    out.push(':');
                    value.write_json(out);
                }
                out.push('}');
            }
        }
        true
    }
}

/// A canonical array index (`"0"`, `"17"`, not `"01"`), which JavaScript
/// orders before other keys.
fn array_index(key: &str) -> Option<u32> {
    if key.is_empty() || (key.len() > 1 && key.starts_with('0')) {
        return None;
    }
    if !key.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    key.parse::<u32>().ok().filter(|&index| index != u32::MAX)
}

fn json_number(n: f64) -> Value {
    if !n.is_finite() {
        return Value::Null;
    }
    if n.fract() == 0.0 && n.abs() < 9_007_199_254_740_992.0 {
        // Integral values stay integers, as `JSON.parse` would read them back.
        return Value::Number(Number::from(n as i64));
    }
    Number::from_f64(n).map_or(Value::Null, Value::Number)
}

fn write_json_string(text: &str, out: &mut String) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if (ch as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out.push('"');
}
