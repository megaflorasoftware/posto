//! picomatch 4.0.4 as `picomatch(pattern, { dot: false })(path)` calls it
//! on macOS and Linux.
//!
//! The pattern goes through a port of picomatch's parser, which produces
//! the same JavaScript regex source picomatch does; that source is then
//! rewritten for fancy-regex (picomatch relies on lookaheads, which the
//! `regex` crate lacks).
//!
//! One known difference, far from real content globs: backreferences and
//! octal escapes written into a glob match nothing here.

mod chars;
mod extglob;
mod parse;
mod regex_js;
mod simple;

use fancy_regex::Regex;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

/// The regex source `picomatch.makeRe(pattern, { dot: false, windows:
/// false })` builds, as a JavaScript source string (before `RegExp`
/// escapes its slashes for `.source`). `None` where picomatch throws.
pub fn regex_source(pattern: &str) -> Option<String> {
    unit_source(&regex_js::code_units(pattern)).map(|source| regex_js::from_code_units(&source))
}

/// [`regex_source`] for a pattern in `regex_js::code_units` form, which is
/// how picomatch (indexing UTF-16 strings) sees it.
fn unit_source(pattern: &str) -> Option<String> {
    if pattern.is_empty() {
        return None;
    }
    let fast = if pattern.starts_with(['.', '*']) {
        parse::fastpaths(pattern)
    } else {
        None
    };
    let (output, negated) = match fast {
        Some(output) => (output, false),
        None => {
            let parsed = parse::parse(pattern, true)?;
            (parsed.output, parsed.negated)
        }
    };
    let source = format!("^(?:{output})$");
    Some(if negated {
        format!("^(?!{source}).*$")
    } else {
        source
    })
}

/// Whether the pattern's regex compiles here; picomatch's own fallback for
/// a regex JavaScript rejects is one that matches nothing.
pub fn compiles(pattern: &str) -> bool {
    compiled(pattern).is_some()
}

/// `picomatch(pattern, { dot: false })(path)`.
pub fn is_match(pattern: &str, path: &str) -> bool {
    if path.is_empty() || pattern.is_empty() {
        return false;
    }
    // picomatch accepts an exact string match before trying the regex.
    if path == pattern {
        return true;
    }
    if let Some(matches) = simple::is_match(pattern, path) {
        return matches;
    }
    match compiled(pattern) {
        Some(regex) => regex.is_match(&regex_js::code_units(path)).unwrap_or(false),
        None => false,
    }
}

/// Callers match one pattern against every file in a project, so each
/// pattern is compiled once. A pattern picomatch can't compile is cached
/// as `None`, which like picomatch's fallback regex matches nothing.
fn compiled(pattern: &str) -> Option<Arc<Regex>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<Arc<Regex>>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Ok(cache) = cache.lock() {
        if let Some(entry) = cache.get(pattern) {
            return entry.clone();
        }
    }
    let regex = unit_source(&regex_js::code_units(pattern))
        .and_then(|source| regex_js::translate(&source))
        .and_then(|source| Regex::new(&source).ok())
        .map(Arc::new);
    if let Ok(mut cache) = cache.lock() {
        cache.insert(pattern.to_owned(), regex.clone());
    }
    regex
}
