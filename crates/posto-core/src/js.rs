//! JavaScript semantics the ported code relies on.

use serde_json::Value;
use std::cmp::Ordering;

/// `String(value)` for scalars, as the TypeScript `scalarString`/`asString`
/// helpers use it: objects, arrays and null are empty.
pub fn scalar_string(_value: &Value) -> String {
    todo!("posto-core documents")
}

/// `String(number)`: integral floats have no decimal point.
pub fn number_string(_value: f64) -> String {
    todo!("posto-core documents")
}

/// `a.localeCompare(b)` in the root locale (ICU collation).
pub fn locale_compare(_a: &str, _b: &str) -> Ordering {
    todo!("posto-core documents")
}

/// `encodeURIComponent`.
pub fn encode_uri_component(_text: &str) -> String {
    todo!("posto-core documents")
}

/// `decodeURIComponent`; `None` where JavaScript throws.
pub fn decode_uri_component(_text: &str) -> Option<String> {
    todo!("posto-core documents")
}

/// The npm `github-slugger` package's `slug`.
pub fn github_slug(_text: &str) -> String {
    todo!("posto-core documents")
}

/// The npm `picomatch` package with `{ dot: false }`.
pub fn glob_match(_pattern: &str, _path: &str) -> bool {
    todo!("posto-core documents")
}
