//! The link mark's commands and URL check (TipTap's Link extension as
//! Mantine configures it).

use super::{marks, Cx};
use crate::model::{Attrs, MarkKind};
use serde_json::Value;

/// The protocols TipTap's `isAllowedUri` accepts by name.
const ALLOWED_PROTOCOLS: [&str; 10] = [
    "http", "https", "ftp", "ftps", "mailto", "tel", "callto", "sms", "cid", "xmpp",
];

/// TipTap's whitespace class for links: controls, space and the Unicode
/// spaces.
pub fn is_unicode_whitespace(c: char) -> bool {
    matches!(c, '\u{0}'..='\u{20}' | '\u{A0}' | '\u{1680}' | '\u{180E}' | '\u{2000}'..='\u{2029}' | '\u{205F}' | '\u{3000}')
}

/// TipTap's `isAllowedUri`: rejects `javascript:` and other unknown
/// schemes while letting relative URLs, fragments and bare hosts through.
/// It is the regex
/// `^(?:(?:<protocols>):|[^a-z]|[a-z0-9+.\-]+(?:[^a-z+.\-:]|$))` (case
/// insensitive) over the URL with whitespace removed.
pub fn is_allowed_uri(uri: &str) -> bool {
    if uri.is_empty() {
        return true;
    }
    let cleaned: String = uri.chars().filter(|c| !is_unicode_whitespace(*c)).collect();
    let lower = cleaned.to_ascii_lowercase();
    if ALLOWED_PROTOCOLS
        .iter()
        .any(|protocol| lower.starts_with(protocol) && lower[protocol.len()..].starts_with(':'))
    {
        return true;
    }
    let bytes = lower.as_bytes();
    let Some(&first) = bytes.first() else {
        return false;
    };
    if !first.is_ascii_lowercase() {
        return true;
    }
    let in_run =
        |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'+' | b'.' | b'-');
    let run_end = bytes
        .iter()
        .position(|b| !in_run(*b))
        .unwrap_or(bytes.len());
    // The regex backtracks: any digit after the first character can end the
    // run, since a digit is not in the terminating exclusion class.
    if bytes[1..run_end].iter().any(u8::is_ascii_digit) {
        return true;
    }
    match bytes.get(run_end) {
        None => true,
        Some(b) => !(b.is_ascii_lowercase() || matches!(b, b'+' | b'.' | b'-' | b':')),
    }
}

fn href(attrs: &Attrs) -> Option<&str> {
    attrs.get("href").and_then(Value::as_str)
}

pub(super) fn set_link(cx: &mut Cx, attrs: &Attrs) -> bool {
    if !is_allowed_uri(href(attrs).unwrap_or("")) {
        return false;
    }
    let result = marks::set_mark(cx, MarkKind::Link, attrs);
    cx.tr.meta.prevent_autolink = true;
    result
}

pub(super) fn toggle_link(cx: &mut Cx, attrs: &Attrs) -> bool {
    if let Some(href) = href(attrs) {
        if !href.is_empty() && !is_allowed_uri(href) {
            return false;
        }
    }
    let result = marks::toggle_mark(cx, MarkKind::Link, attrs, true);
    cx.tr.meta.prevent_autolink = true;
    result
}

pub(super) fn unset_link(cx: &mut Cx) -> bool {
    let result = marks::unset_mark(cx, MarkKind::Link, true);
    cx.tr.meta.prevent_autolink = true;
    result
}
