//! Ported from `packages/core/src/pagescms/frontmatterScalars.ts`.

use super::frontmatter::parse_file;
use crate::js::scalar_string;
use crate::types::PathSegment;
use serde_json::Value;

/// Returns non-empty top-level scalar frontmatter values in their sidebar
/// representation, in document order. YAML numbers and booleans are
/// normalized with `String`; maps, sequences, nulls, and invalid frontmatter
/// are omitted.
pub fn scalar_frontmatter(content: &str) -> Option<Vec<(String, String)>> {
    let parsed = parse_file(content);
    if parsed.error.is_some() || !parsed.had_frontmatter {
        return None;
    }
    let Value::Object(values) = parsed.doc.to_value() else {
        return None;
    };
    let mut pairs = Vec::new();
    for (key, value) in values {
        match &value {
            Value::String(text) if !is_js_blank(text) => pairs.push((key, text.clone())),
            Value::Number(_) => {
                // The YAML package accepts leading-zero integers as numbers
                // even though the editor's filename/sort metadata treats that
                // spelling as an ID.
                let source = parsed.doc.scalar_source(&[PathSegment::Key(key.clone())]);
                match source.filter(|source| is_leading_zero_integer(source)) {
                    Some(source) => pairs.push((key, source)),
                    None => pairs.push((key, scalar_string(&value))),
                }
            }
            Value::Bool(_) => pairs.push((key, scalar_string(&value))),
            _ => {}
        }
    }
    (!pairs.is_empty()).then_some(pairs)
}

/// `/^[+-]?0\d+$/`
fn is_leading_zero_integer(source: &str) -> bool {
    let digits = source.strip_prefix(['+', '-']).unwrap_or(source);
    digits.len() > 1 && digits.starts_with('0') && digits.bytes().all(|b| b.is_ascii_digit())
}

/// `text.trim() === ""`: JavaScript also trims the byte order mark.
fn is_js_blank(text: &str) -> bool {
    text.chars().all(|c| c.is_whitespace() || c == '\u{feff}')
}
