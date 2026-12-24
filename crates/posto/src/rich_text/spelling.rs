//! Spell checking the body. Each textblock goes to the checker on its own,
//! and what it found is kept by the block's text, so a keystroke checks only
//! the block it changed. Code, HTML and components are never checked.

use gpui_kit::actions;
use posto_richtext::model::text::textblocks;
use posto_richtext::model::{MarkKind, Node, NodeKind};
use posto_richtext::state::{EditorState, Selection, Transaction};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

actions!(
    posto,
    [
        /// Accept the misspelled word the menu was opened on, in this document.
        IgnoreSpelling
    ]
);

/// A textblock's text as the checker sees it, with one byte for each
/// document position so offsets carry over. Inline code turns into spaces,
/// and so does each image, chip or line break. `None` for a code block.
pub fn block_text(block: &Node) -> Option<String> {
    if block.kind == NodeKind::CodeBlock {
        return None;
    }
    let mut text = String::with_capacity(block.content_size());
    for child in &block.content {
        let code = child.marks.iter().any(|mark| mark.kind == MarkKind::Code);
        match &child.text {
            Some(content) if !code => text.push_str(content),
            _ => text.extend(std::iter::repeat_n(' ', child.node_size())),
        }
    }
    Some(text)
}

/// The misspelled words in a document, and the checks they came from.
#[derive(Default)]
pub struct Misspellings {
    /// Each block text checked, with its misspelled ranges.
    checked: HashMap<String, Rc<[Range<usize>]>>,
    /// Document ranges, in order.
    found: Vec<Range<usize>>,
}

impl Misspellings {
    /// Finds the misspelled words in `doc`. A block checked before keeps its
    /// result; others go to `check` for as long as `more` allows, and the
    /// rest wait for the next call. Returns whether any are waiting.
    pub fn update(
        &mut self,
        doc: &Arc<Node>,
        mut check: impl FnMut(&str) -> Vec<Range<usize>>,
        mut more: impl FnMut() -> bool,
    ) -> bool {
        let mut checked = HashMap::with_capacity(self.checked.len());
        let mut found = Vec::new();
        let mut waiting = false;
        for (position, block) in textblocks(doc) {
            let Some(text) = block_text(&block) else {
                continue;
            };
            let known = self.checked.remove(&text);
            let ranges = match known.or_else(|| checked.get(&text).cloned()) {
                Some(ranges) => ranges,
                None if more() => Rc::from(check(&text)),
                None => {
                    waiting = true;
                    continue;
                }
            };
            let start = position + 1;
            found.extend(
                ranges
                    .iter()
                    .map(|range| start + range.start..start + range.end),
            );
            checked.insert(text, ranges);
        }
        // Only what the document still holds is kept.
        self.checked = checked;
        self.found = found;
        waiting
    }

    /// The misspelled word at or touching a position.
    pub fn at(&self, position: usize) -> Option<Range<usize>> {
        let after = self.found.partition_point(|range| range.end < position);
        let range = self.found.get(after)?;
        (range.start <= position).then(|| range.clone())
    }

    /// The misspelled words in the block whose content is `start..end`.
    pub fn within(&self, start: usize, end: usize) -> &[Range<usize>] {
        let from = self.found.partition_point(|range| range.start < start);
        let to = self.found.partition_point(|range| range.start < end);
        &self.found[from..to.max(from)]
    }

    /// Checks again every block that had `word` wrong, once the checker
    /// has learned or ignored it.
    pub fn forget(&mut self, word: &str) {
        self.checked.retain(|text, ranges| {
            !ranges
                .iter()
                .any(|range| text.get(range.clone()) == Some(word))
        });
    }
}

/// The text of the block holding `range`, as the checker saw it, and where
/// the range is in it.
pub fn word_in_block(doc: &Arc<Node>, range: &Range<usize>) -> Option<(String, Range<usize>)> {
    let resolved = doc.resolve(range.start).ok()?;
    let start = resolved.start(resolved.depth());
    let text = block_text(resolved.parent())?;
    let within = range.start - start..range.end - start;
    text.get(within.clone())?;
    Some((text, within))
}

/// Puts `replacement` in place of the word at `range`, which reads `word`.
/// Only the letters that differ change, and new ones take the formatting of
/// the letters they replace, so a bold or linked word stays so. The caret
/// ends after the word, and the change is its own step for undo.
pub fn replace_word(
    state: &EditorState,
    range: Range<usize>,
    word: &str,
    replacement: &str,
) -> Option<Transaction> {
    let doc = &state.doc;
    if doc.text_between(range.start, range.end, None, None) != word {
        return None;
    }
    let prefix = common_prefix(word, replacement);
    let suffix = common_suffix(&word[prefix..], &replacement[prefix..]);
    let from = range.start + prefix;
    let to = range.end - suffix;
    let middle = &replacement[prefix..replacement.len() - suffix];
    let mut transaction = state.tr();
    if middle.is_empty() {
        transaction.delete(from, to).ok()?;
    } else {
        // The letter being replaced, or else the one the new letters follow.
        let resolved = doc.resolve(from).ok()?;
        let beside = match (from < to, prefix > 0) {
            (false, true) => resolved.node_before(),
            _ => resolved.node_after().or_else(|| resolved.node_before()),
        };
        let marks = beside.map(|node| node.marks.clone()).unwrap_or_default();
        let text = Arc::new(Node::text(middle, marks));
        transaction.replace_with(from, to, vec![text]).ok()?;
    }
    let end = range.start + replacement.len();
    let selection = Selection::text(transaction.doc(), end, end);
    transaction.set_selection(selection).scroll_into_view();
    transaction.meta.close_history = true;
    Some(transaction)
}

/// The length in bytes of the start two strings share, in whole characters.
fn common_prefix(a: &str, b: &str) -> usize {
    a.char_indices()
        .zip(b.chars())
        .find(|((_, x), y)| x != y)
        .map_or(a.len().min(b.len()), |((index, _), _)| index)
}

fn common_suffix(a: &str, b: &str) -> usize {
    a.chars()
        .rev()
        .zip(b.chars().rev())
        .take_while(|(x, y)| x == y)
        .map(|(x, _)| x.len_utf8())
        .sum()
}

#[cfg(test)]
mod tests {
    use super::{block_text, replace_word, word_in_block, Misspellings};
    use posto_richtext::commands::{self, Command};
    use posto_richtext::document::LoadedBody;
    use posto_richtext::markdown::MarkdownOptions;
    use posto_richtext::model::Node;
    use posto_richtext::state::{EditorConfig, EditorState};
    use std::cell::RefCell;
    use std::ops::Range;
    use std::sync::Arc;

    fn doc(markdown: &str) -> Arc<Node> {
        LoadedBody::load(markdown, MarkdownOptions::for_path("a.mdx")).doc
    }

    fn markdown(doc: &Node) -> String {
        let mut body = LoadedBody::load("", MarkdownOptions::for_path("a.mdx"));
        body.compose(doc).trim_end().to_string()
    }

    /// Flags every word in `wrong`, as a checker would, splitting on spaces.
    fn checker<'a>(
        wrong: &'a [&'a str],
        calls: &'a RefCell<Vec<String>>,
    ) -> impl FnMut(&str) -> Vec<Range<usize>> + 'a {
        move |text| {
            calls.borrow_mut().push(text.to_string());
            let mut found = Vec::new();
            let mut start = 0;
            for word in text.split([' ', '\n']) {
                let bare = word.trim_matches(|c: char| !c.is_alphanumeric());
                if wrong.contains(&bare) {
                    let offset = start + word.find(bare).unwrap_or(0);
                    found.push(offset..offset + bare.len());
                }
                start += word.len() + 1;
            }
            found
        }
    }

    fn words(doc: &Arc<Node>, found: &Misspellings) -> Vec<String> {
        found
            .found
            .iter()
            .map(|range| doc.text_between(range.start, range.end, None, None))
            .collect()
    }

    #[test]
    fn hides_code_and_inline_nodes_from_the_checker() {
        let doc = doc("Say `teh` <b>wrod</b> **bold**\n\n```\nteh\n```");
        let paragraph = &doc.content[0];
        let text = block_text(paragraph).unwrap();
        assert_eq!(text.len(), paragraph.content_size());
        assert!(text.starts_with("Say     "), "{text:?}");
        assert!(!text.contains("teh") && !text.contains('<'), "{text:?}");
        assert!(text.ends_with("bold"));
        assert_eq!(block_text(&doc.content[1]), None);
    }

    #[test]
    fn maps_words_to_document_positions() {
        let doc = doc("# A wrod\n\n- one\n- **twoo** and `wrod`\n\n> nested wrod");
        let calls = RefCell::new(Vec::new());
        let mut found = Misspellings::default();
        let waiting = found.update(&doc, checker(&["wrod", "twoo"], &calls), || true);
        assert!(!waiting);
        assert_eq!(words(&doc, &found), ["wrod", "twoo", "wrod"]);
        let twoo = found.found[1].clone();
        assert_eq!(found.at(twoo.start), Some(twoo.clone()));
        assert_eq!(found.at(twoo.end), Some(twoo.clone()));
        assert_eq!(found.at(twoo.end + 1), None);
        let (text, within) = word_in_block(&doc, &twoo).unwrap();
        assert_eq!(&text[within], "twoo");
    }

    #[test]
    fn checks_only_blocks_it_has_not_seen() {
        let first = doc("one wrod\n\ntwo\n\none wrod");
        let calls = RefCell::new(Vec::new());
        let mut found = Misspellings::default();
        found.update(&first, checker(&["wrod"], &calls), || true);
        // The same text twice is checked once.
        assert_eq!(calls.borrow().len(), 2);
        let second = doc("one wrod\n\ntwo wrod\n\none wrod");
        found.update(&second, checker(&["wrod"], &calls), || true);
        assert_eq!(calls.borrow().len(), 3);
        assert_eq!(calls.borrow()[2], "two wrod");
        assert_eq!(found.found.len(), 3);
        // Once the word is learned, the blocks with it are checked again.
        found.forget("wrod");
        found.update(&second, checker(&[], &calls), || true);
        assert_eq!(calls.borrow().len(), 5);
        assert!(found.found.is_empty());
    }

    #[test]
    fn stops_when_out_of_time_and_goes_on_later() {
        let doc = doc("a wrod\n\nb wrod\n\nc wrod");
        let calls = RefCell::new(Vec::new());
        let mut found = Misspellings::default();
        let mut budget = 2;
        let more = || {
            budget -= 1;
            budget >= 0
        };
        assert!(found.update(&doc, checker(&["wrod"], &calls), more));
        assert_eq!(found.found.len(), 2);
        assert!(!found.update(&doc, checker(&["wrod"], &calls), || true));
        assert_eq!(found.found.len(), 3);
        assert_eq!(calls.borrow().len(), 3);
        let (start, end) = (found.found[1].start - 3, found.found[1].end);
        assert_eq!(found.within(start, end), &found.found[1..2]);
    }

    fn state(markdown: &str) -> EditorState {
        EditorState::new(doc(markdown), EditorConfig::default())
    }

    fn find(state: &EditorState, word: &str) -> Range<usize> {
        let mut found = Misspellings::default();
        let calls = RefCell::new(Vec::new());
        found.update(&state.doc, checker(&[word], &calls), || true);
        found.found[0].clone()
    }

    #[test]
    fn replaces_a_word_keeping_its_marks() {
        for (before, wrong, right, after) in [
            ("A **wrod** here", "wrod", "word", "A **word** here"),
            (
                "A [teh](https://a.b) link",
                "teh",
                "the",
                "A [the](https://a.b) link",
            ),
            ("*speling*", "speling", "spelling", "*spelling*"),
            ("**wo**rdd end", "wordd", "word", "**wo**rd end"),
            ("**wo**rdd end", "wordd", "worlds", "**wo**rlds end"),
            ("x recieve y", "recieve", "receive", "x receive y"),
        ] {
            let state = state(before);
            let range = find(&state, wrong);
            let transaction = replace_word(&state, range.clone(), wrong, right).unwrap();
            assert!(transaction.meta.close_history);
            let next = state.apply(transaction);
            assert_eq!(markdown(&next.doc), after, "{before}");
            let end = range.start + right.len();
            assert_eq!((next.selection.anchor, next.selection.head), (end, end));
            // One undo brings the word back.
            let (_, undo) = commands::run(&next, &Command::Undo);
            let undone = next.apply(undo.unwrap());
            assert_eq!(markdown(&undone.doc), before);
        }
    }

    #[test]
    fn leaves_a_word_that_changed_since() {
        let state = state("A wrod");
        let range = find(&state, "wrod");
        assert!(replace_word(&state, range, "word", "ward").is_none());
    }
}
