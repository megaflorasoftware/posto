//! Scalar resolution with npm `yaml`'s YAML 1.2 core schema, so a value reads
//! the same here as in the TypeScript (`007` is 7, `yes` and timestamps stay
//! strings, `0X1F` stays a string).

use serde_json::{Map, Number, Value};

const CORE: &str = "tag:yaml.org,2002:";

/// A plain (unquoted, untagged) scalar's value.
pub(crate) fn resolve_plain(source: &str) -> Value {
    if is_null(source) {
        Value::Null
    } else if let Some(value) = bool_value(source) {
        Value::Bool(value)
    } else if let Some(number) = core_number(source) {
        number_value(number)
    } else {
        Value::String(source.to_string())
    }
}

/// A scalar with an explicit tag. Like npm `yaml`, a core tag whose pattern
/// doesn't match (`!!int abc`) and any unknown tag leave the text a string.
pub(crate) fn resolve_tagged(source: &str, tag: &str) -> Value {
    let Some(name) = tag.strip_prefix(CORE) else {
        return Value::String(source.to_string());
    };
    match name {
        "null" if is_null(source) => Value::Null,
        "bool" => bool_value(source).map_or_else(|| Value::String(source.into()), Value::Bool),
        "int" => int_value(source).map_or_else(|| Value::String(source.into()), number_value),
        "float" => float_value(source).map_or_else(|| Value::String(source.into()), number_value),
        _ => Value::String(source.to_string()),
    }
}

fn is_null(source: &str) -> bool {
    matches!(source, "" | "~" | "null" | "Null" | "NULL")
}

fn bool_value(source: &str) -> Option<bool> {
    match source {
        "true" | "True" | "TRUE" => Some(true),
        "false" | "False" | "FALSE" => Some(false),
        _ => None,
    }
}

/// The core schema's number tags in npm `yaml`'s order: octal, decimal
/// integer, hex, then the float forms.
pub(crate) fn core_number(source: &str) -> Option<f64> {
    int_value(source).or_else(|| float_value(source))
}

fn int_value(source: &str) -> Option<f64> {
    if let Some(octal) = source.strip_prefix("0o") {
        return radix_value(octal, 8);
    }
    if let Some(hex) = source.strip_prefix("0x") {
        return radix_value(hex, 16);
    }
    let digits = source.strip_prefix(['+', '-']).unwrap_or(source);
    if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
        // `parseInt` of a decimal string is the correctly rounded double.
        return source.parse::<f64>().ok();
    }
    None
}

fn radix_value(digits: &str, radix: u32) -> Option<f64> {
    if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
        return None;
    }
    if let Ok(exact) = u128::from_str_radix(digits, radix) {
        // `as` rounds to nearest, like `parseInt` for power-of-two radixes.
        return Some(exact as f64);
    }
    Some(
        digits
            .chars()
            .filter_map(|c| c.to_digit(radix))
            .fold(0.0, |acc, d| acc * f64::from(radix) + f64::from(d)),
    )
}

fn float_value(source: &str) -> Option<f64> {
    match source {
        ".nan" | ".NaN" | ".NAN" => return Some(f64::NAN),
        ".inf" | ".Inf" | ".INF" | "+.inf" | "+.Inf" | "+.INF" => return Some(f64::INFINITY),
        "-.inf" | "-.Inf" | "-.INF" => return Some(f64::NEG_INFINITY),
        _ => {}
    }
    let body = source.strip_prefix(['+', '-']).unwrap_or(source);
    let (mantissa, exponent) = match body.find(['e', 'E']) {
        Some(at) => (&body[..at], Some(&body[at + 1..])),
        None => (body, None),
    };
    let digits = |text: &str| text.bytes().all(|b| b.is_ascii_digit());
    let mantissa_ok = match mantissa.split_once('.') {
        // `.5` needs fraction digits; `1.` and `1.5` need integer digits.
        Some(("", frac)) => !frac.is_empty() && digits(frac),
        Some((int, frac)) => digits(int) && digits(frac),
        // A bare integer is only a float with an exponent (`1e3`).
        None => exponent.is_some() && !mantissa.is_empty() && digits(mantissa),
    };
    if !mantissa_ok {
        return None;
    }
    if let Some(exp) = exponent {
        let digits = exp.strip_prefix(['+', '-']).unwrap_or(exp);
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
    }
    // Rust's parser accepts the same shapes as `parseFloat` here (`1.`, `.5`).
    source.parse::<f64>().ok()
}

/// A JavaScript number as JSON: integral values within the safe range are
/// stored as integers so they print like JavaScript does. JSON has no
/// `Infinity` or `NaN`; like `JSON.stringify`, they become null.
pub(crate) fn number_value(number: f64) -> Value {
    const SAFE: f64 = 9_007_199_254_740_992.0;
    if !number.is_finite() {
        return Value::Null;
    }
    if number.fract() == 0.0 && number.abs() < SAFE {
        return Value::Number(Number::from(number as i64));
    }
    Number::from_f64(number).map_or(Value::Null, Value::Number)
}

/// The property name JavaScript gives a resolved map key (`String(key)`,
/// null as an empty string).
pub(crate) fn key_string(key: &Value) -> String {
    match key {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        Value::Bool(value) => value.to_string(),
        Value::Number(number) => number_text(number),
        // npm `yaml` writes a collection key as flow YAML (and warns).
        other => super::render::flow(
            other,
            super::render::Ctx {
                style: super::StringStyle::Plain,
                indent: 0,
                in_flow: true,
            },
        ),
    }
}

/// Orders an object's keys the way a JavaScript object enumerates them:
/// array-index keys (`"0"`, `"12"`) first in numeric order, then the rest in
/// insertion order. `toJS` builds plain objects, so this is the order the
/// TypeScript sees.
pub(crate) fn js_object(map: Map<String, Value>) -> Map<String, Value> {
    if !map.keys().any(|key| array_index(key).is_some()) {
        return map;
    }
    let mut indexed: Vec<(u32, String, Value)> = Vec::new();
    let mut named = Vec::new();
    for (key, value) in map {
        match array_index(&key) {
            Some(index) => indexed.push((index, key, value)),
            None => named.push((key, value)),
        }
    }
    indexed.sort_by_key(|(index, _, _)| *index);
    indexed
        .into_iter()
        .map(|(_, key, value)| (key, value))
        .chain(named)
        .collect()
}

pub(crate) fn array_index(key: &str) -> Option<u32> {
    let canonical = key == "0"
        || (!key.starts_with('0') && !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit()));
    if !canonical {
        return None;
    }
    key.parse::<u32>().ok().filter(|&index| index < u32::MAX)
}

/// `String(number)` for a JSON number.
pub(crate) fn number_text(number: &Number) -> String {
    if let Some(int) = number.as_i64() {
        return int.to_string();
    }
    if let Some(uint) = number.as_u64() {
        if uint < (1 << 53) {
            return uint.to_string();
        }
    }
    crate::js::number_string(number.as_f64().unwrap_or(f64::NAN))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn core_schema() {
        let cases = [
            ("007", json!(7)),
            ("0o14", json!(12)),
            ("0x1F", json!(31)),
            ("0X1F", json!("0X1F")),
            ("0O17", json!("0O17")),
            ("1e3", json!(1000)),
            ("1.50", json!(1.5)),
            ("1.", json!(1)),
            (".5", json!(0.5)),
            ("+12", json!(12)),
            ("-0", json!(0)),
            ("1_000", json!("1_000")),
            (".inf", Value::Null),
            ("~", Value::Null),
            ("", Value::Null),
            ("NULL", Value::Null),
            ("nULL", json!("nULL")),
            ("yes", json!("yes")),
            ("FALSE", json!(false)),
            ("fAlse", json!("fAlse")),
            ("2020-01-01", json!("2020-01-01")),
            (".", json!(".")),
            ("e3", json!("e3")),
            ("1e", json!("1e")),
            ("0x", json!("0x")),
            ("-0x1", json!("-0x1")),
            ("+.5e-3", json!(0.0005)),
        ];
        for (source, expected) in cases {
            assert_eq!(resolve_plain(source), expected, "{source}");
        }
    }
}
