//! JavaScript semantics the ported code relies on.
//!
//! The TypeScript leans on a few built-ins and npm packages whose exact
//! behavior ends up in user files or in sort orders people see: number
//! formatting, `localeCompare`, URI escaping, heading slugs and glob
//! matching. Each one here is checked against Node by the goldens that
//! `scripts/golden/js.mjs` records.
//!
//! [`ast`] and [`modules`] read JavaScript and TypeScript source, and [`eval`]
//! works out what an expression in it stands for.

pub mod ast;
mod collate;
pub mod eval;
mod glob;
pub mod modules;
mod number;
mod slugger;
mod slugger_table;
mod uri;
mod value;

use serde_json::Value;
use std::cmp::Ordering;

pub use collate::{locale_compare_with, CompareOptions, Sensitivity};
pub use value::JsValue;

/// `String(value)` for scalars, as the TypeScript `scalarString`/`asString`
/// helpers use it: objects, arrays and null are empty.
pub fn scalar_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        // JSON numbers become doubles in JavaScript, so even integers that
        // don't fit one exactly print the way the double does.
        Value::Number(number) => number.as_f64().map(number_string).unwrap_or_default(),
        Value::Bool(flag) => flag.to_string(),
        Value::Null | Value::Array(_) | Value::Object(_) => String::new(),
    }
}

/// `String(number)`: integral floats have no decimal point.
pub fn number_string(value: f64) -> String {
    number::to_js_string(value)
}

/// `a.localeCompare(b)` in the root locale (ICU collation).
pub fn locale_compare(a: &str, b: &str) -> Ordering {
    locale_compare_with(a, b, CompareOptions::default())
}

/// `encodeURIComponent`.
pub fn encode_uri_component(text: &str) -> String {
    uri::encode_component(text)
}

/// `decodeURIComponent`; `None` where JavaScript throws.
pub fn decode_uri_component(text: &str) -> Option<String> {
    uri::decode_component(text)
}

/// The npm `github-slugger` package's `slug`.
pub fn github_slug(text: &str) -> String {
    slugger::slug(text)
}

/// The npm `picomatch` package with `{ dot: false }`.
pub fn glob_match(pattern: &str, path: &str) -> bool {
    glob::is_match(pattern, path)
}

/// The JavaScript regex source picomatch builds for `pattern`, so tests can
/// compare it with picomatch's own. `None` where picomatch throws.
#[doc(hidden)]
pub fn glob_regex_source(pattern: &str) -> Option<String> {
    glob::regex_source(pattern)
}

/// Whether `pattern` compiles to a working matcher, so tests can tell a
/// pattern that matches nothing from one that failed to translate.
#[doc(hidden)]
pub fn glob_compiles(pattern: &str) -> bool {
    glob::compiles(pattern)
}
