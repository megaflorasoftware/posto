//! The `permalinks` of a Hugo site's config, by the rules in Hugo's own
//! `permalinks.go`. What can't be told is `None`, never a guess: Hugo lists
//! its pages itself soon enough.

use super::config::HugoConfig;
use super::routes::Page;
use crate::js::glob_match;
use crate::project::folders::is_within;
use regex::{Captures, Regex};
use serde_json::Value;
use std::sync::LazyLock;
use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

/// What a rule says of the addresses of some pages.
pub(super) enum Rule {
    /// None is for the page, so it's where its file is.
    Usual,
    Pattern(String),
    /// Which one is for the page can't be told.
    Unknown,
}

/// The rule for a page in this language. `path` is its place in the content,
/// in lower case.
pub(super) fn rule_for(config: &HugoConfig, language: &str, kind: &str, path: &str) -> Rule {
    // A language's own take the place of all of the site's.
    let own = config.get(&["languages", language, "permalinks"]);
    match own.or_else(|| config.get(&["permalinks"])) {
        Some(Value::Object(rules)) => {
            let mut found: Vec<&str> = Vec::new();
            for (name, rule) in rules {
                match rule {
                    // Those that name no kind of page are for these two.
                    Value::String(pattern) if matches!(kind, "page" | "term") => {
                        found.extend(is_in_section(name, path).then_some(pattern.as_str()));
                    }
                    Value::Object(sections) if name == kind => {
                        let sections = sections.iter();
                        let sections = sections.filter(|(section, _)| is_in_section(section, path));
                        found.extend(sections.filter_map(|(_, pattern)| pattern.as_str()));
                    }
                    _ => {}
                }
            }
            found.sort();
            found.dedup();
            match found.as_slice() {
                [] => Rule::Usual,
                [pattern] => Rule::Pattern(pattern.to_string()),
                // Hugo takes any of them, and another the next time.
                _ => Rule::Unknown,
            }
        }
        // The first one counts.
        Some(Value::Array(rules)) => {
            for rule in rules {
                match is_target(rule.get("target"), kind, path) {
                    Some(true) => {}
                    Some(false) => continue,
                    None => return Rule::Unknown,
                }
                let pattern = rule.get("pattern").and_then(Value::as_str);
                return pattern.map_or(Rule::Unknown, |pattern| Rule::Pattern(pattern.into()));
            }
            Rule::Usual
        }
        _ => Rule::Usual,
    }
}

/// Whether a page is in the section that a rule is for. `/` is for those at
/// the top.
fn is_in_section(section: &str, path: &str) -> bool {
    match section.trim_matches([' ', '/']) {
        "" => !path.contains('/'),
        glob if glob.contains(['*', '?', '{', '[']) => {
            glob_match(glob, path) || glob_match(&format!("{glob}/**"), path)
        }
        section => is_within(path, section),
    }
}

/// `None` for a target that depends on more than the page.
fn is_target(target: Option<&Value>, kind: &str, path: &str) -> Option<bool> {
    let Some(target) = target.and_then(Value::as_object) else {
        return Some(true);
    };
    let mut known = true;
    for (name, value) in target {
        let glob = value.as_str().map(str::to_lowercase);
        let is_match = match (name.as_str(), glob.as_deref()) {
            (_, Some("")) => true,
            ("kind", Some(glob)) => glob_match(glob, kind),
            ("path", Some(glob)) => {
                let glob = glob.trim_start_matches('/');
                glob_match(glob, path) && glob.strip_suffix("/**") != Some(path)
            }
            _ => {
                known = false;
                continue;
            }
        };
        if !is_match {
            return Some(false);
        }
    }
    known.then_some(true)
}

/// How a site writes names in addresses.
#[derive(Clone, Copy)]
pub(super) struct Spelling {
    keeps_case: bool,
    without_accents: bool,
}

impl Spelling {
    pub fn of(config: &HugoConfig) -> Self {
        let is_on = |name: &str| config.get(&[name]) == Some(&Value::Bool(true));
        Self {
            keeps_case: is_on("disablePathToLower"),
            without_accents: is_on("removePathAccents"),
        }
    }

    /// A path with only what Hugo has in addresses. Spaces become a `-`, and
    /// the rest is left out.
    pub fn sanitized(self, path: &str) -> String {
        let mut out = String::with_capacity(path.len());
        let mut after_space = false;
        for (at, char) in path.char_indices() {
            let is_escape = || {
                let mut code = path[at + 1..].bytes();
                let mut is_hex = || code.next().is_some_and(|byte| byte.is_ascii_hexdigit());
                is_hex() && is_hex()
            };
            let is_allowed = char.is_alphanumeric()
                || is_combining_mark(char)
                || "./\\_+~-@".contains(char)
                || (char == '%' && is_escape());
            if is_allowed {
                if std::mem::take(&mut after_space) && char != '-' {
                    out.push('-');
                }
                out.push(char);
            } else if char.is_whitespace() && !out.is_empty() && !out.ends_with('-') {
                after_space = true;
            }
        }
        if self.without_accents {
            out = out.nfd().filter(|char| !is_combining_mark(*char)).collect();
            out = out.nfc().collect();
        }
        match self.keeps_case {
            true => out,
            false => out.to_lowercase(),
        }
    }
}

/// An address by a pattern, without a `/` around it.
pub(super) fn expanded(pattern: &str, page: &Page, spelling: Spelling) -> Option<String> {
    static TOKEN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r":[0-9A-Za-z_]+(?:\[.+?\])?").expect("tokens"));
    const COLON: &str = "\0";
    let pattern = pattern.replace("\\:", COLON);
    let mut known = true;
    let filled = TOKEN.replace_all(&pattern, |token: &Captures| {
        let value = value_of(&token[0][1..], page, spelling);
        known &= value.is_some();
        value.unwrap_or_default()
    });
    if !known {
        return None;
    }
    // Hugo reads it as an address, in which a `+` is a space.
    let address = filled.replace(COLON, ":").replace('+', " ");
    Some(crate::js::decode_uri_component(&address).unwrap_or(address))
}

fn value_of(token: &str, page: &Page, spelling: Spelling) -> Option<String> {
    let title = |title: String| spelling.sanitized(&title);
    let slug = || page.slug().map(|slug| spelling.sanitized(&slug));
    let base_name = || spelling.sanitized(&page.base_name);
    let file_name = || match page.is_branch {
        true => String::new(),
        false => base_name(),
    };
    let sections = || page.section.split('/').filter(|name| !name.is_empty());
    let sections: Vec<String> = sections().map(str::to_string).collect();
    let section_names = || {
        let names = page.section_names()?.into_iter();
        Some(names.map(title).collect::<Vec<_>>())
    };
    if let Some(part) = token.strip_prefix("sections[") {
        return Some(slice(&sections, part)?.join("/"));
    }
    if let Some(part) = token.strip_prefix("sectionslugs[") {
        return Some(slice(&section_names()?, part)?.join("/"));
    }
    let date = |format: &str| Some(page.date()?.format(format).to_string());
    match token {
        "year" => date("%-Y"),
        "month" | "01" => date("%m"),
        "monthname" | "January" => date("%B"),
        "day" | "02" => date("%d"),
        "weekday" => date("%w"),
        "weekdayname" | "Monday" => date("%A"),
        "yearday" => date("%-j"),
        // A few of the ways in which Go writes parts of a date.
        "2006" => date("%Y"),
        "06" => date("%y"),
        "Jan" => date("%b"),
        "Mon" => date("%a"),
        "1" => date("%-m"),
        "2" => date("%-d"),
        "section" => Some(sections.first().cloned().unwrap_or_default()),
        "sections" => Some(sections.join("/")),
        "sectionslug" => Some(section_names()?.into_iter().next().unwrap_or_default()),
        "sectionslugs" => Some(section_names()?.join("/")),
        "title" => page.title().map(title),
        "slug" => slug().or_else(|| page.title().map(title)),
        "contentbasename" => Some(base_name()),
        "slugorcontentbasename" => Some(slug().unwrap_or_else(base_name)),
        "filename" => Some(file_name()),
        "slugorfilename" => Some(slug().unwrap_or_else(file_name)),
        _ => None,
    }
}

/// `1:]`, `last]` or `0]` of a list.
fn slice<'a>(items: &'a [String], part: &str) -> Option<&'a [String]> {
    let part = part.strip_suffix(']')?.trim().to_lowercase();
    let place = |text: &str| match text {
        "last" => Some(items.len().saturating_sub(1)),
        text => text.parse::<usize>().ok(),
    };
    let (from, to) = match part.split_once(':') {
        Some((from, to)) => (
            if from.is_empty() { 0 } else { place(from)? },
            if to.is_empty() {
                items.len()
            } else {
                place(to)?
            },
        ),
        None => (place(&part)?, place(&part)? + 1),
    };
    Some(items.get(from..to.min(items.len())).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_of_a_list_can_be_out_of_reach() {
        let items = ["a", "b", "c"].map(str::to_string);
        for (part, expected) in [
            ("0]", "a"),
            ("last]", "c"),
            ("1:]", "b/c"),
            (":last]", "a/b"),
            ("1:2]", "b"),
            ("5]", ""),
            ("2:9]", "c"),
            ("2:1]", ""),
        ] {
            let found = slice(&items, part).map(|part| part.join("/"));
            assert_eq!(found.as_deref(), Some(expected), "{part}");
        }
        assert_eq!(slice(&items, "x]"), None);
        assert_eq!(slice(&[], "last]").map(<[_]>::len), Some(0));
    }
}
