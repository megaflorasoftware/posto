//! More JavaScript semantics for the project and config modules: whitespace,
//! `JSON.parse`/`JSON.stringify` with JavaScript's key order, `Number()` and
//! `String()`. `crate::js` holds the shared ones; these are used only here.

use serde_json::{Map, Value};

/// The characters JavaScript's `\s` and `String.prototype.trim` treat as
/// space. Rust's Unicode set differs (it has U+0085 and lacks U+FEFF).
pub fn is_js_whitespace(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

/// JavaScript's `\s` as a regex class, for patterns ported from TypeScript.
pub const JS_SPACE: &str = r"[\t\n\x0B\x0C\r \x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}]";

/// JavaScript's `\w`, which is ASCII only (Rust's is Unicode).
pub const JS_WORD: &str = "[A-Za-z0-9_]";

/// Builds a regex from a TypeScript pattern written with `{s}` for `\s` and
/// `{w}` for `\w`, so the ported pattern stays readable.
pub fn js_pattern(pattern: &str) -> String {
    pattern.replace("{s}", JS_SPACE).replace("{w}", JS_WORD)
}

/// `String.prototype.trim`.
pub fn js_trim(text: &str) -> &str {
    text.trim_matches(is_js_whitespace)
}

/// The character starting at byte `index`, if one does.
pub fn char_at(text: &str, index: usize) -> Option<char> {
    if !text.is_char_boundary(index) {
        return None;
    }
    text[index..].chars().next()
}

/// Whether the character before byte `index` is an ASCII word character.
pub fn word_before(text: &str, index: usize) -> bool {
    index > 0 && is_word_byte(text.as_bytes()[index - 1])
}

/// Whether the byte at `index` is an ASCII word character.
pub fn word_at(text: &str, index: usize) -> bool {
    text.as_bytes()
        .get(index)
        .is_some_and(|byte| is_word_byte(*byte))
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Advances past JavaScript whitespace starting at byte `index`.
pub fn skip_js_whitespace(text: &str, mut index: usize) -> usize {
    while let Some(c) = char_at(text, index) {
        if !is_js_whitespace(c) {
            break;
        }
        index += c.len_utf8();
    }
    index
}

/// `JSON.parse`. Objects come back in JavaScript's key order.
pub fn parse_json(source: &str) -> Result<Value, String> {
    let mut value: Value = serde_json::from_str(source).map_err(|error| error.to_string())?;
    js_key_order(&mut value);
    Ok(value)
}

/// Whether `key` is an array index, which JavaScript objects list first.
fn array_index(key: &str) -> Option<u32> {
    if key.is_empty() || (key.len() > 1 && key.starts_with('0')) {
        return None;
    }
    if !key.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    key.parse::<u32>().ok().filter(|index| *index != u32::MAX)
}

/// Reorders object keys the way JavaScript enumerates them: array indexes in
/// ascending order, then other keys in insertion order. Every object the
/// TypeScript writes has this order, so writers apply it before printing.
pub fn js_key_order(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(js_key_order),
        Value::Object(map) => {
            for item in map.values_mut() {
                js_key_order(item);
            }
            if map.keys().any(|key| array_index(key).is_some()) {
                let mut entries: Vec<(String, Value)> = std::mem::take(map).into_iter().collect();
                // A stable sort keeps the other keys in insertion order.
                entries.sort_by_key(|(key, _)| match array_index(key) {
                    Some(index) => (0, index),
                    None => (1, 0),
                });
                *map = entries.into_iter().collect::<Map<String, Value>>();
            }
        }
        _ => {}
    }
}

/// `JSON.stringify(value, null, 2)`.
pub fn stringify_pretty(value: &Value) -> String {
    let mut out = String::new();
    write_value(&mut out, value, 0);
    out
}

fn write_value(out: &mut String, value: &Value, depth: usize) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
        Value::Number(number) => out.push_str(&json_number(number)),
        Value::String(text) => write_string(out, text),
        Value::Array(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                newline(out, depth + 1);
                write_value(out, item, depth + 1);
            }
            newline(out, depth);
            out.push(']');
        }
        Value::Object(map) => {
            if map.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push('{');
            for (index, (key, item)) in map.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                newline(out, depth + 1);
                write_string(out, key);
                out.push_str(": ");
                write_value(out, item, depth + 1);
            }
            newline(out, depth);
            out.push('}');
        }
    }
}

fn newline(out: &mut String, depth: usize) {
    out.push('\n');
    for _ in 0..depth {
        out.push_str("  ");
    }
}

/// Numbers print as JavaScript prints them: `1.0` is `1`, and integers past
/// 2^53 lose the precision a JavaScript number can't hold.
fn json_number(number: &serde_json::Number) -> String {
    const SAFE: u64 = 1 << 53;
    if let Some(value) = number.as_u64().filter(|value| *value <= SAFE) {
        return value.to_string();
    }
    if let Some(value) = number.as_i64().filter(|value| value.unsigned_abs() <= SAFE) {
        return value.to_string();
    }
    match number.as_f64() {
        Some(value) if value.is_finite() => crate::js::number_string(value),
        _ => "null".to_string(),
    }
}

fn write_string(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// `Number(text)` for a string: `NaN` where JavaScript gives `NaN`.
pub fn js_number(text: &str) -> f64 {
    let trimmed = js_trim(text);
    if trimmed.is_empty() {
        return 0.0;
    }
    let radix = match trimmed.get(..2) {
        Some("0x" | "0X") => Some(16),
        Some("0o" | "0O") => Some(8),
        Some("0b" | "0B") => Some(2),
        _ => None,
    };
    if let Some(radix) = radix {
        let digits = &trimmed[2..];
        if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
            return f64::NAN;
        }
        return digits.chars().fold(0.0, |total, c| {
            total * radix as f64 + c.to_digit(radix).unwrap_or(0) as f64
        });
    }
    let unsigned = trimmed.strip_prefix(['+', '-']).unwrap_or(trimmed);
    if unsigned == "Infinity" {
        return if trimmed.starts_with('-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
    }
    if !decimal_literal(unsigned) {
        return f64::NAN;
    }
    trimmed.parse::<f64>().unwrap_or(f64::NAN)
}

/// `StrUnsignedDecimalLiteral`: digits with an optional fraction and exponent.
fn decimal_literal(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut index = 0;
    let digits = |index: &mut usize| {
        let start = *index;
        while bytes.get(*index).is_some_and(u8::is_ascii_digit) {
            *index += 1;
        }
        *index - start
    };
    let whole = digits(&mut index);
    let mut fraction = 0;
    if bytes.get(index) == Some(&b'.') {
        index += 1;
        fraction = digits(&mut index);
    }
    if whole == 0 && fraction == 0 {
        return false;
    }
    if matches!(bytes.get(index), Some(b'e' | b'E')) {
        index += 1;
        if matches!(bytes.get(index), Some(b'+' | b'-')) {
            index += 1;
        }
        if digits(&mut index) == 0 {
            return false;
        }
    }
    index == bytes.len()
}

/// `String(value)` for any JSON value.
pub fn js_string(value: &Value) -> String {
    match value {
        Value::Null => "null".to_string(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => json_number(number),
        Value::String(text) => text.clone(),
        Value::Array(items) => items
            .iter()
            .map(|item| match item {
                Value::Null => String::new(),
                item => js_string(item),
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".to_string(),
    }
}

/// `value && typeof value === "object" && !Array.isArray(value)`.
pub fn as_object(value: Option<&Value>) -> Option<&Map<String, Value>> {
    value.and_then(Value::as_object)
}

/// `typeof value === "number"` for a JSON value, as a float.
pub fn as_number(value: Option<&Value>) -> Option<f64> {
    value.and_then(Value::as_f64)
}

/// `Number.isInteger(value)`.
pub fn as_integer(value: Option<&Value>) -> Option<f64> {
    as_number(value).filter(|number| number.is_finite() && number.fract() == 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn orders_index_keys_first() {
        let value = parse_json(r#"{"b":1,"2":2,"a":3,"1":4,"01":5}"#).unwrap();
        let keys: Vec<_> = value.as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys, ["1", "2", "b", "a", "01"]);
    }

    #[test]
    fn stringifies_like_javascript() {
        let value = json!({ "a": [], "b": {}, "c": [1, "x\u{1}"], "d": 1.0 });
        assert_eq!(
            stringify_pretty(&value),
            "{\n  \"a\": [],\n  \"b\": {},\n  \"c\": [\n    1,\n    \"x\\u0001\"\n  ],\n  \"d\": 1\n}"
        );
    }

    #[test]
    fn converts_strings_to_numbers() {
        assert_eq!(js_number(" 12 "), 12.0);
        assert_eq!(js_number(""), 0.0);
        assert_eq!(js_number("1e3"), 1000.0);
        assert_eq!(js_number(".5"), 0.5);
        assert_eq!(js_number("0x10"), 16.0);
        assert!(js_number("-Infinity").is_infinite());
        assert!(js_number("1_000").is_nan());
        assert!(js_number("inf").is_nan());
        assert!(js_number("-0x10").is_nan());
        assert!(js_number("1.2.3").is_nan());
    }
}
