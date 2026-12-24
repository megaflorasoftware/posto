//! The Link extension's plugins that watch typing and pasting: autolink,
//! link-on-paste, and its `shouldAutoLink` filter; plus the ordered list's
//! plain-text paste handler, which sits in the same `handlePaste` chain.

use super::linkify::{self, Found};
use crate::commands::links::{is_allowed_uri, is_unicode_whitespace};
use crate::commands::{self, Command};
use crate::model::{Attrs, Mark, MarkKind, Node, NodeKind, Slice};
use crate::state::{EditorState, Transaction};
use crate::transform::{Mapping, Step};
use regex::Regex;
use serde_json::{json, Value};
use std::sync::{Arc, OnceLock};

/// The Link extension's default `shouldAutoLink`: anything with a scheme,
/// otherwise only hosts with a dot that aren't bare IPv4 addresses.
pub fn should_auto_link(url: &str) -> bool {
    let scheme_len = url
        .char_indices()
        .take_while(|(i, c)| {
            if *i == 0 {
                c.is_ascii_alphabetic()
            } else {
                c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-')
            }
        })
        .count();
    let has_maybe_protocol = scheme_len > 0 && url[scheme_len..].starts_with(':');
    let has_protocol = has_maybe_protocol && url[scheme_len..].starts_with("://");
    if has_protocol || (has_maybe_protocol && !url.contains('@')) {
        return true;
    }
    let without_userinfo = url.rsplit('@').next().unwrap_or(url);
    let hostname = without_userinfo
        .split(['/', '?', '#', ':'])
        .next()
        .unwrap_or("");
    if is_ipv4_like(hostname) {
        return false;
    }
    hostname.contains('.')
}

/// `/^\d{1,3}(\.\d{1,3}){3}$/`.
fn is_ipv4_like(host: &str) -> bool {
    let parts: Vec<&str> = host.split('.').collect();
    parts.len() == 4
        && parts
            .iter()
            .all(|p| (1..=3).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()))
}

fn link_attrs(href: &str) -> Attrs {
    let mut attrs = Attrs::new();
    attrs.insert("href".into(), json!(href));
    attrs
}

/// Link's `handlePasteLink`: pasting exactly one URL over a selection links
/// the selection instead of replacing it.
pub(crate) fn paste_handler(state: &EditorState, slice: &Slice) -> Option<Transaction> {
    if state.selection.empty() {
        return None;
    }
    let text: String = slice
        .content
        .iter()
        .map(|node| node.text_content())
        .collect();
    if text.is_empty() {
        return None;
    }
    let link = linkify::find(&text, "http")
        .into_iter()
        .find(|found| found.is_link() && found.value == text)?;
    if !should_auto_link(&link.value) {
        return None;
    }
    let (handled, tr) = commands::run(
        state,
        &Command::SetMark {
            mark: MarkKind::Link,
            attrs: link_attrs(&link.href),
        },
    );
    if handled {
        tr
    } else {
        None
    }
}

/* --- Autolink. ---------------------------------------------------------- */

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ChangedRange {
    old: (usize, usize),
    new: (usize, usize),
}

/// TipTap's `getChangedRanges` over all the steps of `trs`.
fn changed_ranges(trs: &[Transaction]) -> Vec<ChangedRange> {
    let steps: Vec<&Step> = trs.iter().flat_map(|tr| tr.steps.iter()).collect();
    let maps = trs
        .iter()
        .flat_map(|tr| tr.mapping.maps().iter().cloned())
        .collect();
    let mapping = Mapping::from_maps(maps);
    let inverted = mapping.invert();
    let mut changes: Vec<ChangedRange> = Vec::new();
    for (index, map) in mapping.maps().iter().enumerate() {
        let mut ranges = Vec::new();
        if map.is_empty() {
            match steps.get(index) {
                Some(Step::Replace { from, to, .. })
                | Some(Step::ReplaceAround { from, to, .. })
                | Some(Step::AddMark { from, to, .. })
                | Some(Step::RemoveMark { from, to, .. }) => ranges.push((*from, *to)),
                _ => continue,
            }
        } else {
            map.for_each(|old_start, old_end, _, _| ranges.push((old_start, old_end)));
        }
        let rest = mapping.slice_from(index);
        for (from, to) in ranges {
            let new_start = rest.map(from, -1);
            let new_end = rest.map(to, 1);
            let old_start = inverted.map(new_start, -1);
            let old_end = inverted.map(new_end, 1);
            let change = ChangedRange {
                old: (old_start, old_end),
                new: (new_start, new_end),
            };
            if !changes.contains(&change) {
                changes.push(change);
            }
        }
    }
    if changes.len() == 1 {
        return changes;
    }
    changes
        .iter()
        .enumerate()
        .filter(|(index, change)| {
            !changes.iter().enumerate().any(|(other_index, other)| {
                other_index != *index
                    && change.old.0 >= other.old.0
                    && change.old.1 <= other.old.1
                    && change.new.0 >= other.new.0
                    && change.new.1 <= other.new.1
            })
        })
        .map(|(_, change)| *change)
        .collect()
}

/// `isValidLinkStructure`: one link, or a link wrapped in a bracket pair.
fn is_valid_link_structure(tokens: &[Found]) -> bool {
    match tokens {
        [only] => only.is_link(),
        [open, link, close] if link.is_link() => {
            let pair = format!("{}{}", open.value, close.value);
            pair == "()" || pair == "[]"
        }
        _ => false,
    }
}

/// Link's autolink plugin: when an edit leaves whitespace after a URL, the
/// URL becomes a link.
pub(crate) fn autolink(
    trs: &[Transaction],
    old: &EditorState,
    new: &EditorState,
) -> Option<Transaction> {
    let doc_changes = trs.iter().any(|tr| tr.doc_changed()) && !old.doc.eq_node(&new.doc);
    if !doc_changes || trs.iter().any(|tr| tr.meta.prevent_autolink) {
        return None;
    }
    let doc = &new.doc;
    let mut tr = new.tr();
    for change in changed_ranges(trs) {
        let (from, to) = change.new;
        let mut blocks: Vec<(usize, Arc<Node>)> = Vec::new();
        doc.nodes_between(from, to, |node, pos, _, _| {
            if node.is_textblock() {
                blocks.push((pos, node.clone()));
            }
            true
        });
        let Some((block_pos, block)) = blocks.first().cloned() else {
            continue;
        };
        let text = if blocks.len() > 1 {
            doc.text_between(block_pos, block_pos + block.node_size(), None, Some(" "))
        } else {
            let end_text = doc.text_between(from, to, Some(" "), Some(" "));
            if !end_text.chars().last().is_some_and(is_unicode_whitespace) {
                continue;
            }
            doc.text_between(block_pos, to, None, Some(" "))
        };
        if text.is_empty() {
            continue;
        }
        let Some(last_word) = text.rsplit(is_unicode_whitespace).find(|w| !w.is_empty()) else {
            continue;
        };
        let Some(word_index) = text.rfind(last_word) else {
            continue;
        };
        let offset = block_pos + word_index;
        let tokens = linkify::tokenize(last_word, "http");
        if !is_valid_link_structure(&tokens) {
            continue;
        }
        for link in tokens.iter().filter(|t| t.is_link()) {
            let link_from = offset + link.start + 1;
            let link_to = offset + link.end + 1;
            if doc.range_has_mark(link_from, link_to, MarkKind::Code) {
                continue;
            }
            if !is_allowed_uri(&link.value) || !should_auto_link(&link.value) {
                continue;
            }
            if marks_between_have(doc, link_from, link_to, MarkKind::Link) {
                continue;
            }
            let _ = tr.add_mark(link_from, link_to, &Mark::link(&link.href));
        }
    }
    if tr.steps.is_empty() {
        None
    } else {
        Some(tr)
    }
}

/// TipTap's `getMarksBetween(from, to, doc).some(type)`.
fn marks_between_have(doc: &Arc<Node>, from: usize, to: usize, kind: MarkKind) -> bool {
    if from == to {
        return doc
            .resolve(from)
            .is_ok_and(|pos| pos.marks().iter().any(|m| m.kind == kind));
    }
    let mut found = false;
    doc.nodes_between(from, to, |node, _, _, _| {
        if node.marks.iter().any(|m| m.kind == kind) {
            found = true;
        }
        true
    });
    found
}

/* --- Ordered list paste. ------------------------------------------------ */

const ROMAN: [(u64, &str); 13] = [
    (1000, "m"),
    (900, "cm"),
    (500, "d"),
    (400, "cd"),
    (100, "c"),
    (90, "xc"),
    (50, "l"),
    (40, "xl"),
    (10, "x"),
    (9, "ix"),
    (5, "v"),
    (4, "iv"),
    (1, "i"),
];

fn to_roman(mut n: u64) -> String {
    let mut out = String::new();
    for (value, numeral) in ROMAN {
        while n >= value {
            out.push_str(numeral);
            n -= value;
        }
    }
    out
}

fn from_roman(roman: &str) -> u64 {
    let lower = roman.to_ascii_lowercase();
    let mut rest = lower.as_str();
    let mut result = 0;
    while !rest.is_empty() {
        let Some((value, numeral)) = ROMAN.iter().find(|(_, numeral)| rest.starts_with(numeral))
        else {
            return 0;
        };
        result += value;
        rest = &rest[numeral.len()..];
    }
    result
}

fn is_valid_roman(marker: &str) -> bool {
    if marker.is_empty() || !marker.chars().all(|c| "ivxlcdmIVXLCDM".contains(c)) {
        return false;
    }
    let value = from_roman(marker);
    if value == 0 {
        return false;
    }
    let lower = to_roman(value);
    let expected = if marker == marker.to_ascii_lowercase() {
        lower
    } else {
        lower.to_ascii_uppercase()
    };
    expected == marker
}

fn from_alpha(marker: &str) -> u64 {
    let bytes: Vec<u64> = marker
        .to_ascii_lowercase()
        .bytes()
        .map(|b| u64::from(b.wrapping_sub(b'a')))
        .collect();
    match bytes.as_slice() {
        [one] => one + 1,
        [first, second] => (first + 1) * 26 + second + 1,
        _ => 0,
    }
}

fn to_alpha(n: u64) -> String {
    const ALPHA: &[u8] = b"abcdefghijklmnopqrstuvwxyz";
    let letter = |i: u64| {
        ALPHA
            .get(i as usize)
            .map_or_else(|| "undefined".to_string(), |b| (*b as char).to_string())
    };
    if n == 0 {
        return "undefined".into();
    }
    if n <= 26 {
        return letter(n - 1);
    }
    let first = (n - 1) / 26;
    let second = (n - 1) % 26;
    if first == 0 {
        return letter(second);
    }
    format!("{}{}", letter(first - 1), letter(second))
}

fn detect_marker_type(marker: &str) -> Option<&'static str> {
    if marker.is_empty() || marker.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if is_valid_roman(marker) {
        return Some(if marker == marker.to_ascii_lowercase() {
            "i"
        } else {
            "I"
        });
    }
    if (1..=2).contains(&marker.len()) {
        if marker.bytes().all(|b| b.is_ascii_lowercase()) {
            return Some("a");
        }
        if marker.bytes().all(|b| b.is_ascii_uppercase()) {
            return Some("A");
        }
    }
    None
}

fn marker_to_start(marker: &str) -> u64 {
    if !marker.is_empty() && marker.bytes().all(|b| b.is_ascii_digit()) {
        return marker.parse().unwrap_or(u64::MAX);
    }
    match detect_marker_type(marker) {
        Some("i") | Some("I") => from_roman(marker),
        Some(_) => from_alpha(marker).max(1),
        None => 1,
    }
}

fn start_to_marker(kind: &str, start: u64) -> String {
    match kind {
        "a" => to_alpha(start),
        "A" => to_alpha(start).to_ascii_uppercase(),
        "i" => to_roman(start),
        "I" => to_roman(start).to_ascii_uppercase(),
        _ => start.to_string(),
    }
}

fn markers_sequential(markers: &[&str]) -> bool {
    let Some(first) = markers.first() else {
        return false;
    };
    let kind = detect_marker_type(first).unwrap_or("numeric");
    let start = marker_to_start(first);
    if start < 1 {
        return false;
    }
    markers
        .iter()
        .enumerate()
        .all(|(i, marker)| *marker == start_to_marker(kind, start.saturating_add(i as u64)))
}

fn list_line_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^(\d+|[ivxlcdmIVXLCDM]+|[a-zA-Z]{1,2})([.)])\s+([^\r\n\u{2028}\u{2029}]+)$")
            .unwrap_or_else(|_| Regex::new("$^").expect("empty regex"))
    })
}

/// The ordered list's `handlePaste`: plain text whose every line is a
/// sequential list item ("1. a", "2. b") pastes as an ordered list.
pub(crate) fn ordered_list_paste(state: &EditorState, text: &str) -> Option<Transaction> {
    let trim = |s: &str| s.trim_matches(super::linkify::is_js_space).to_string();
    let lines: Vec<String> = text
        .split('\n')
        .map(trim)
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        return None;
    }
    let mut items: Vec<(String, String)> = Vec::new();
    // Each line must be a list item. The regex's alternation is tried in
    // order, as in JavaScript, which the regex crate's leftmost-first
    // semantics match.
    for line in &lines {
        let captures = list_line_regex().captures(line)?;
        items.push((captures[1].to_string(), captures[3].to_string()));
    }
    let markers: Vec<&str> = items.iter().map(|(m, _)| m.as_str()).collect();
    if !markers_sequential(&markers) {
        return None;
    }
    let mut attrs = Attrs::new();
    if let Some(kind) = detect_marker_type(markers[0]) {
        attrs.insert("type".into(), json!(kind));
    }
    let start = marker_to_start(markers[0]);
    if start != 1 {
        attrs.insert("start".into(), Value::from(start));
    }
    let list_items = items
        .into_iter()
        .map(|(_, content)| {
            let text = Arc::new(Node::text(content, Vec::new()));
            let paragraph = Arc::new(Node::create(NodeKind::Paragraph, &Attrs::new(), vec![text]));
            Arc::new(Node::create(
                NodeKind::ListItem,
                &Attrs::new(),
                vec![paragraph],
            ))
        })
        .collect();
    let list = Arc::new(Node::create(NodeKind::OrderedList, &attrs, list_items));
    let mut tr = state.tr();
    tr.replace_selection_with(list, true).ok()?;
    Some(tr)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_auto_link_matches_tiptap() {
        assert!(should_auto_link("https://a.example"));
        assert!(should_auto_link("mailto:x"));
        assert!(should_auto_link("example.com"));
        assert!(!should_auto_link("localhost"));
        assert!(!should_auto_link("127.0.0.1"));
        assert!(should_auto_link("foo@bar.com"));
    }

    #[test]
    fn ordered_list_markers() {
        assert!(markers_sequential(&["1", "2", "3"]));
        assert!(markers_sequential(&["a", "b"]));
        assert!(markers_sequential(&["iv", "v"]));
        assert!(!markers_sequential(&["c", "d"]));
        assert!(!markers_sequential(&["1", "3"]));
        assert_eq!(to_alpha(27), "aa");
        assert_eq!(from_alpha("aa"), 27);
    }
}
