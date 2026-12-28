//! What "/" offers in the text: the kinds of blocks, then the site's
//! components. Those that usually go in the component around it come first.

use posto_core::project::adapter::ComponentRef;
use posto_richtext::commands::Command;
use posto_richtext::model::{Attrs, MarkKind, NodeKind};
use posto_richtext::state::EditorState;
use serde::{Deserialize, Serialize};
use std::ops::Range;

/// Each app has its own picture for these.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SlashIcon {
    Text,
    Heading1,
    Heading2,
    Heading3,
    Heading4,
    BulletList,
    OrderedList,
    Quote,
    Code,
    Line,
    Media,
    Html,
    Component,
}

#[derive(Clone, Debug)]
pub struct SlashItem {
    pub label: String,
    /// What else finds it.
    pub words: &'static str,
    pub icon: SlashIcon,
    pub adds: Adds,
}

#[derive(Clone, Debug)]
pub enum Adds {
    /// Turns the block into another kind.
    Block(Command),
    Component(ComponentRef),
    Media,
    Html,
}

pub fn slash_items(usual: &[ComponentRef], listed: &[ComponentRef]) -> Vec<SlashItem> {
    let component = |component: &ComponentRef| SlashItem {
        label: component.name.clone(),
        words: "component",
        icon: SlashIcon::Component,
        adds: Adds::Component(component.clone()),
    };
    let same = |a: &ComponentRef, b: &ComponentRef| a.path == b.path && a.export == b.export;
    let rest = listed
        .iter()
        .filter(|listed| !usual.iter().any(|usual| same(usual, listed)));
    let first = usual.iter().map(component);
    first.chain(blocks()).chain(rest.map(component)).collect()
}

fn blocks() -> Vec<SlashItem> {
    let item = |label: &str, words, icon, adds| SlashItem {
        label: label.to_string(),
        words,
        icon,
        adds,
    };
    let block = |label, words, icon, command| item(label, words, icon, Adds::Block(command));
    let heading = |level| Command::ToggleHeading { level };
    let code = Command::ToggleCodeBlock {
        attrs: Attrs::new(),
    };
    vec![
        block("Text", "paragraph", SlashIcon::Text, Command::SetParagraph),
        block("Heading 1", "h1", SlashIcon::Heading1, heading(1)),
        block("Heading 2", "h2", SlashIcon::Heading2, heading(2)),
        block("Heading 3", "h3", SlashIcon::Heading3, heading(3)),
        block("Heading 4", "h4", SlashIcon::Heading4, heading(4)),
        block(
            "Bullet list",
            "ul unordered",
            SlashIcon::BulletList,
            Command::ToggleBulletList,
        ),
        block(
            "Ordered list",
            "ol numbered",
            SlashIcon::OrderedList,
            Command::ToggleOrderedList,
        ),
        block(
            "Blockquote",
            "quote",
            SlashIcon::Quote,
            Command::ToggleBlockquote,
        ),
        block("Code block", "pre", SlashIcon::Code, code),
        block(
            "Horizontal line",
            "hr rule divider",
            SlashIcon::Line,
            Command::SetHorizontalRule,
        ),
        item(
            "Media",
            "image picture video audio",
            SlashIcon::Media,
            Adds::Media,
        ),
        item("HTML", "", SlashIcon::Html, Adds::Html),
    ]
}

/// The items for a search, best first: those that start with it, then those
/// with a word that does, then those that have it anywhere.
pub fn found<'a>(items: &'a [SlashItem], query: &str) -> Vec<&'a SlashItem> {
    let query = query.trim().to_lowercase();
    let rank = |item: &SlashItem| {
        let label = item.label.to_lowercase();
        let mut words = label.split_whitespace().chain(item.words.split(' '));
        if label.starts_with(&query) {
            Some(0)
        } else if words.any(|word| word.starts_with(&query)) {
            Some(1)
        } else {
            label.contains(&query).then_some(2)
        }
    };
    let ranked = items.iter().filter_map(|item| Some((rank(item)?, item)));
    let mut ranked: Vec<_> = ranked.collect();
    ranked.sort_by_key(|(rank, _)| *rank);
    ranked.into_iter().map(|(_, item)| item).collect()
}

/// Where the "/" is that was just typed, if a word could start there.
pub fn opened(state: &EditorState) -> Option<usize> {
    let (doc, selection) = (&state.doc, state.selection);
    let head = doc.resolve(selection.head).ok()?;
    let start = selection.head.checked_sub(1)?;
    let parent = head.parent();
    let takes = matches!(parent.kind, NodeKind::Paragraph | NodeKind::Heading);
    let code = head.marks().iter().any(|mark| mark.kind == MarkKind::Code);
    if !selection.empty() || !takes || code || start < head.start(head.depth()) {
        return None;
    }
    let before = doc.text_between(head.start(head.depth()), start, None, Some("\u{FFFC}"));
    (!before.ends_with(|last: char| !last.is_whitespace())).then_some(start)
}

/// What's typed after the "/" at `start`, or `None` when the caret isn't there
/// anymore.
pub fn query(state: &EditorState, start: usize) -> Option<String> {
    let (doc, selection) = (&state.doc, state.selection);
    if !selection.is_text() || !selection.empty() || selection.head <= start {
        return None;
    }
    let from = doc.resolve(start).ok()?;
    if selection.head > from.end(from.depth()) || !from.parent().is_textblock() {
        return None;
    }
    let text = doc.text_between(start, selection.head, None, Some("\u{FFFC}"));
    let query = text.strip_prefix('/')?;
    (!query.starts_with(char::is_whitespace)).then(|| query.to_string())
}

/// The text a component takes the place of, with what was typed for it. The
/// space before the "/" was only there to type it.
pub fn typed(state: &EditorState, start: usize) -> Range<usize> {
    let before = start.saturating_sub(1);
    let spaced = state.doc.text_between(before, start, None, None) == " ";
    (if spaced { before } else { start })..state.selection.head
}

/// Where a component goes that's typed for in this range: instead of its
/// paragraph when there's nothing else in that, which the second value
/// says, and else after it.
pub fn block_place(state: &EditorState, typed: &Range<usize>) -> Option<(Range<usize>, bool)> {
    let resolved = state.doc.resolve(typed.start).ok()?;
    let component = NodeKind::MdxComponent;
    let depth = resolved.depth();
    let alone = resolved.parent().content_size() == typed.len();
    (1..=depth).rev().find_map(|at| {
        let index = resolved.index(at - 1);
        let parent = resolved.node(at - 1);
        let whole = alone && at == depth;
        let from = if whole { index } else { index + 1 };
        let fits = parent.can_replace_with(from, index + 1, component, None);
        // What's typed goes first, unless it makes way.
        let end = resolved.after(at);
        let place = match whole {
            true => resolved.before(at)..end,
            false => end - typed.len()..end - typed.len(),
        };
        fits.then_some((place, whole))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use posto_richtext::markdown::{parse, BodySyntax};
    use posto_richtext::state::{EditorConfig, Selection};

    fn labels(query: &str) -> Vec<String> {
        let item = |label: &str, words| SlashItem {
            label: label.into(),
            words,
            icon: SlashIcon::Component,
            adds: Adds::Media,
        };
        let items = [
            item("Heading 1", "h1 title"),
            item("Quote", "blockquote"),
            item("PullQuote", ""),
            item("Code block", "```"),
        ];
        let found = found(&items, query);
        found.into_iter().map(|item| item.label.clone()).collect()
    }

    #[test]
    fn finds_by_label_and_other_words() {
        assert_eq!(labels("").len(), 4);
        assert_eq!(labels("h1"), ["Heading 1"]);
        assert_eq!(labels("heading 1"), ["Heading 1"]);
        // What starts with it comes before what has it in the middle.
        assert_eq!(labels("quo"), ["Quote", "PullQuote"]);
        assert_eq!(labels("BLOCK"), ["Quote", "Code block"]);
        assert!(labels("nothing").is_empty());
    }

    #[test]
    fn what_usually_goes_there_comes_first_and_once() {
        let component = |name: &str| ComponentRef {
            name: name.into(),
            path: format!("/{name}.astro"),
            export: None,
        };
        let listed = ["Card", "Grid", "Note"].map(component);
        let items = slash_items(&[component("Note")], &listed);
        let labels: Vec<_> = items.iter().map(|item| &*item.label).collect();
        assert_eq!(labels[..2], ["Note", "Text"]);
        assert_eq!(labels[labels.len() - 2..], ["Card", "Grid"]);
    }

    /// With the caret after the first `|` in the text of a page.
    fn at_caret(text: &str) -> EditorState {
        let at = text.find('|').unwrap();
        let doc = parse(&text.replace('|', ""), &BodySyntax::MDX);
        EditorState::with_selection(doc, Selection::cursor(1 + at), EditorConfig::default())
    }

    #[test]
    fn opens_where_a_word_could_start_and_follows_what_is_typed() {
        assert_eq!(opened(&at_caret("/|")), Some(1));
        assert_eq!(opened(&at_caret("and /|")), Some(5));
        assert_eq!(opened(&at_caret("and/|or")), None);
        assert_eq!(query(&at_caret("/car|"), 1).as_deref(), Some("car"));
        assert_eq!(query(&at_caret("/ car|"), 1), None);
        assert_eq!(query(&at_caret("|/car"), 1), None);
    }

    #[test]
    fn a_component_goes_instead_of_a_paragraph_only_typed_for_it() {
        let alone = at_caret("/car|");
        let place = block_place(&alone, &typed(&alone, 1));
        assert_eq!(place, Some((0..6, true)));
        let after = at_caret("Some /car|");
        assert_eq!(typed(&after, 6), 5..10);
        let (place, whole) = block_place(&after, &typed(&after, 6)).unwrap();
        assert!(!whole && place.is_empty());
    }
}
