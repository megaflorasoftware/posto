//! TipTap's paste rules (`PasteRule.ts`, `markPasteRule`): after a paste,
//! text in the pasted range that matches a rule gets its mark (`**x**`
//! turns bold, a URL becomes a link).
//!
//! Each TipTap rule is its own plugin. Bold and Italic register two rules
//! (stars, underscores), run here one after the other on one transaction,
//! the second diffing against the document the first left, which is what
//! two consecutive plugins see. HTML, image and block image nodes have
//! input rules only, so their groups do nothing.

use super::link::should_auto_link;
use super::linkify;
use super::PasteRuleGroup;
use crate::commands::links::is_allowed_uri;
use crate::model::{fragment, Mark, MarkKind, Node};
use crate::state::{EditorState, Transaction, UiEvent};
use fancy_regex::Regex;
use std::sync::{Arc, OnceLock};

#[derive(Clone, Copy)]
enum Finder {
    Pattern(&'static str),
    Code,
    Link,
}

struct Rule {
    mark: MarkKind,
    finder: Finder,
}

fn rules_for(group: PasteRuleGroup) -> Vec<Rule> {
    let rule = |mark, finder| Rule { mark, finder };
    match group {
        PasteRuleGroup::Link => vec![rule(MarkKind::Link, Finder::Link)],
        PasteRuleGroup::Bold => vec![
            rule(MarkKind::Bold, Finder::Pattern(BOLD_STAR)),
            rule(MarkKind::Bold, Finder::Pattern(BOLD_UNDERSCORE)),
        ],
        PasteRuleGroup::Italic => vec![
            rule(MarkKind::Italic, Finder::Pattern(ITALIC_STAR)),
            rule(MarkKind::Italic, Finder::Pattern(ITALIC_UNDERSCORE)),
        ],
        PasteRuleGroup::Strike => vec![rule(MarkKind::Strike, Finder::Pattern(STRIKE))],
        PasteRuleGroup::Code => vec![rule(MarkKind::Code, Finder::Code)],
        PasteRuleGroup::HtmlInline
        | PasteRuleGroup::HtmlBlock
        | PasteRuleGroup::Image
        | PasteRuleGroup::BlockImage => Vec::new(),
    }
}

const BOLD_STAR: &str = r"(?:^|\s)(\*\*(?!\s+\*\*)((?:[^*]+))\*\*(?!\s+\*\*))";
const BOLD_UNDERSCORE: &str = r"(?:^|\s)(__(?!\s+__)((?:[^_]+))__(?!\s+__))";
const ITALIC_STAR: &str = r"(?:^|\s)(\*(?!\s+\*)((?:[^*]+))\*(?!\s+\*))";
const ITALIC_UNDERSCORE: &str = r"(?:^|\s)(_(?!\s+_)((?:[^_]+))_(?!\s+_))";
const STRIKE: &str = r"(?:^|\s)(~~(?!\s+~~)((?:[^~]+))~~(?!\s+~~))";
const CODE: &str = r"`([^`]+)`(?!`)";

fn compiled(pattern: &'static str) -> Option<&'static Regex> {
    static CACHE: OnceLock<Vec<(&'static str, Option<Regex>)>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| {
        [
            BOLD_STAR,
            BOLD_UNDERSCORE,
            ITALIC_STAR,
            ITALIC_UNDERSCORE,
            STRIKE,
            CODE,
        ]
        .into_iter()
        .map(|p| (p, Regex::new(p).ok()))
        .collect()
    });
    cache
        .iter()
        .find(|(p, _)| *p == pattern)
        .and_then(|(_, re)| re.as_ref())
}

/// One match: where it starts in the text, the whole matched text and the
/// part to keep (the last capture group).
struct Match {
    index: usize,
    full: String,
    capture: Option<String>,
    href: Option<String>,
}

fn find_matches(finder: Finder, text: &str) -> Vec<Match> {
    match finder {
        Finder::Pattern(pattern) => {
            let Some(re) = compiled(pattern) else {
                return Vec::new();
            };
            re.captures_iter(text)
                .filter_map(Result::ok)
                .filter_map(|caps| {
                    let full = caps.get(0)?;
                    let last = caps.get(caps.len() - 1).map(|m| m.as_str().to_string());
                    Some(Match {
                        index: full.start(),
                        full: full.as_str().to_string(),
                        capture: last,
                        href: None,
                    })
                })
                .collect()
        }
        Finder::Code => {
            let Some(re) = compiled(CODE) else {
                return Vec::new();
            };
            re.captures_iter(text)
                .filter_map(Result::ok)
                .filter_map(|caps| {
                    let full = caps.get(0)?;
                    // An opening backtick right after another is part of a
                    // longer fence, not inline code.
                    if text[..full.start()].ends_with('`') {
                        return None;
                    }
                    Some(Match {
                        index: full.start(),
                        full: full.as_str().to_string(),
                        capture: caps.get(1).map(|m| m.as_str().to_string()),
                        href: None,
                    })
                })
                .collect()
        }
        Finder::Link => {
            if text.is_empty() {
                return Vec::new();
            }
            linkify::find(text, "http")
                .into_iter()
                .filter(|link| is_allowed_uri(&link.value) && should_auto_link(&link.value))
                .map(|link| Match {
                    index: link.start,
                    full: link.value.clone(),
                    capture: Some(link.value),
                    href: Some(link.href),
                })
                .collect()
        }
    }
}

/// ProseMirror's `findDiffEnd` for two document contents: the end of the
/// change in `a` and in `b`. Text is compared bytewise and the result kept
/// on character boundaries.
pub(crate) fn find_diff_end(
    a: &[Arc<Node>],
    b: &[Arc<Node>],
    mut pos_a: usize,
    mut pos_b: usize,
) -> Option<(usize, usize)> {
    let mut index_a = a.len();
    let mut index_b = b.len();
    loop {
        if index_a == 0 || index_b == 0 {
            return if index_a == index_b {
                None
            } else {
                Some((pos_a, pos_b))
            };
        }
        index_a -= 1;
        index_b -= 1;
        let child_a = &a[index_a];
        let child_b = &b[index_b];
        let size = child_a.node_size();
        if Arc::ptr_eq(child_a, child_b) {
            pos_a -= size;
            pos_b -= size;
            continue;
        }
        if !child_a.same_markup(child_b) {
            return Some((pos_a, pos_b));
        }
        if child_a.is_text() && child_a.text != child_b.text {
            let ta = child_a.text_str();
            let tb = child_b.text_str();
            let mut same = 0;
            let min = ta.len().min(tb.len());
            while same < min
                && ta.as_bytes()[ta.len() - same - 1] == tb.as_bytes()[tb.len() - same - 1]
            {
                same += 1;
            }
            while same > 0
                && !(ta.is_char_boundary(ta.len() - same) && tb.is_char_boundary(tb.len() - same))
            {
                same -= 1;
            }
            return Some((pos_a - same, pos_b - same));
        }
        if !child_a.content.is_empty() || !child_b.content.is_empty() {
            if let Some(inner) =
                find_diff_end(&child_a.content, &child_b.content, pos_a - 1, pos_b - 1)
            {
                return Some(inner);
            }
        }
        pos_a -= size;
        pos_b -= size;
    }
}

/// A textblock's text between two document positions, with U+FFFC for
/// inline leaves, and the document position of every byte boundary.
fn block_text(block: &Node, content_start: usize, from: usize, to: usize) -> (String, Vec<usize>) {
    let mut text = String::new();
    let mut positions = Vec::new();
    let mut pos = content_start;
    for child in &block.content {
        let end = pos + child.node_size();
        if end > from && pos < to {
            if child.is_text() {
                let value = child.text_str();
                let start = floor(value, from.saturating_sub(pos));
                let stop = floor(value, (to - pos).min(value.len()));
                for offset in start..stop {
                    positions.push(pos + offset);
                }
                text.push_str(&value[start..stop.max(start)]);
            } else {
                positions.extend([pos; 3]);
                text.push('\u{FFFC}');
            }
        }
        pos = end;
    }
    // The boundary after the last character, whether text or a leaf.
    let after = positions
        .last()
        .map_or(from.max(content_start), |last| last + 1);
    positions.push(after);
    (text, positions)
}

fn floor(text: &str, mut offset: usize) -> usize {
    offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

/// TipTap's `getMarksBetween(...).filter(excluded).filter(to > textStart)`:
/// whether a mark that excludes `kind` covers text ending after
/// `text_start`.
fn excluded_by_marks(
    doc: &Arc<Node>,
    from: usize,
    to: usize,
    kind: MarkKind,
    text_start: usize,
) -> bool {
    let mut found = false;
    if from < to {
        doc.nodes_between(from, to, |node, pos, _, _| {
            let excludes = node
                .marks
                .iter()
                .any(|m| m.kind != kind && m.kind.excludes(kind));
            if excludes && pos + node.node_size() > text_start {
                found = true;
            }
            true
        });
    }
    found
}

/// Runs one rule over the pasted range on `tr`. Returns false when a
/// handler refused (TipTap then drops the whole rule's transaction).
fn run_rule(rule: &Rule, tr: &mut Transaction, from: usize, to: usize) -> bool {
    let doc = tr.doc().clone();
    let base_steps = tr.steps.len();
    let mut ok = true;
    // `run` walks `from - 1 .. to - 1` and reads each textblock from one
    // position early, which comes out as the textblock's content clipped
    // to `from..to`.
    let walk_from = from.saturating_sub(1);
    let walk_to = to.saturating_sub(1);
    let mut blocks: Vec<(usize, Arc<Node>)> = Vec::new();
    if walk_to > walk_from {
        doc.nodes_between(walk_from, walk_to, |node, pos, _, _| {
            if node.is_textblock() && !node.kind.is_code() {
                blocks.push((pos, node.clone()));
            }
            true
        });
    }
    for (pos, block) in blocks {
        let resolved_from = walk_from.max(pos);
        let resolved_to = walk_to.min(pos + block.content_size());
        if resolved_from >= resolved_to {
            continue;
        }
        let (text, positions) = block_text(&block, pos + 1, resolved_from + 1, resolved_to + 1);
        for found in find_matches(rule.finder, &text) {
            let start = positions[found.index];
            let end = positions[(found.index + found.full.len()).min(positions.len() - 1)];
            let mapping = tr.mapping.slice_from(base_steps);
            let range_from = mapping.map(start, 1);
            let range_to = mapping.map(end, 1);
            // Offsets inside the match, in positions rather than bytes.
            let at = |byte: usize| positions[(found.index + byte).min(positions.len() - 1)] - start;
            let Some(capture) = found.capture.clone().filter(|c| !c.is_empty()) else {
                continue;
            };
            let Some(capture_at) = found.full.find(&capture) else {
                continue;
            };
            let start_spaces = found
                .full
                .char_indices()
                .find(|(_, c)| !linkify::is_js_space(*c))
                .map_or(0, |(i, _)| at(i));
            let text_start = range_from + at(capture_at);
            let text_end = text_start + (at(capture_at + capture.len()) - at(capture_at));
            let current = tr.doc().clone();
            if excluded_by_marks(&current, range_from, range_to, rule.mark, text_start) {
                ok = false;
                continue;
            }
            if text_end < range_to {
                let _ = tr.delete(text_end, range_to);
            }
            if text_start > range_from {
                let _ = tr.delete(range_from + start_spaces, text_start);
            }
            let mark_from = range_from + start_spaces;
            let mark_to = mark_from + (text_end - text_start);
            let mark = match &found.href {
                Some(href) => Mark::link(href),
                None => Mark::of(rule.mark),
            };
            let _ = tr.add_mark(mark_from, mark_to, &mark);
            let at_end = found.index + found.full.len() >= text.len();
            if !at_end {
                tr.remove_stored_mark(rule.mark);
            }
        }
    }
    ok
}

/// One extension's paste rules, for the normalizer of `group`.
pub(crate) fn paste_rule(
    group: PasteRuleGroup,
    trs: &[Transaction],
    old: &EditorState,
    new: &EditorState,
) -> Option<Transaction> {
    let rules = rules_for(group);
    let first = trs.first()?;
    // Content copied from a ProseMirror editor keeps its own marks; drops
    // count only when they came from outside.
    let is_paste = matches!(
        first.meta.ui_event,
        Some(UiEvent::Paste) | Some(UiEvent::Drop)
    ) && !first.meta.pasted_from_editor;
    if rules.is_empty() || !is_paste {
        return None;
    }
    let mut tr = new.tr();
    for rule in &rules {
        let doc = tr.doc().clone();
        let Some(from) = fragment::find_diff_start(&old.doc.content, &doc.content, 0) else {
            continue;
        };
        let Some((_, to)) = find_diff_end(
            &old.doc.content,
            &doc.content,
            old.doc.content_size(),
            doc.content_size(),
        ) else {
            continue;
        };
        if from == to {
            continue;
        }
        let before = tr.clone();
        let steps_before = tr.steps.len();
        let ok = run_rule(rule, &mut tr, from, to);
        if !ok || tr.steps.len() == steps_before {
            tr = before;
        }
    }
    if tr.steps.is_empty() {
        None
    } else {
        Some(tr)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_compile() {
        for pattern in [
            BOLD_STAR,
            BOLD_UNDERSCORE,
            ITALIC_STAR,
            ITALIC_UNDERSCORE,
            STRIKE,
            CODE,
        ] {
            assert!(compiled(pattern).is_some(), "{pattern}");
        }
    }

    #[test]
    fn code_matches_skip_fences() {
        let found = find_matches(Finder::Code, "a `b` ``c`` d");
        let texts: Vec<&str> = found.iter().map(|m| m.full.as_str()).collect();
        assert_eq!(texts, vec!["`b`"]);
    }
}
