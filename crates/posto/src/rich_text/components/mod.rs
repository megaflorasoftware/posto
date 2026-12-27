//! Three ways to show and edit components in the body, to compare with the
//! cards there are now. A prototype: the toolbar switches between them.
//!
//! - `Cards`: a card reads as what it holds, and opens to its props.
//! - `Page`: the page reads as text, in marked regions, and an inspector has
//!   the props.
//! - `Outline`: a row for each component, which opens on its own.

mod cards;
mod outline;
mod page;
mod parts;

pub use parts::source_block;

use super::nodes::NodeRef;
use gpui_kit::{App, Global, SharedString};
use posto_core::project::adapter::ComponentRef;
use posto_richtext::model::{Node, NodeKind};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ComponentView {
    #[default]
    Current,
    Cards,
    Page,
    Outline,
}

impl Global for ComponentView {}

impl ComponentView {
    pub const ALL: [(Self, &'static str, &'static str); 4] = [
        (Self::Current, "Now", "Components as they are today"),
        (Self::Cards, "A", "Cards: read first, open for the props"),
        (Self::Page, "B", "Page: text first, with an inspector"),
        (Self::Outline, "C", "Outline: rows, opened one at a time"),
    ];

    /// `POSTO_COMPONENTS=a|b|c` starts with one of them.
    pub fn get(cx: &App) -> Self {
        if let Some(view) = cx.try_global::<Self>() {
            return *view;
        }
        match std::env::var("POSTO_COMPONENTS").as_deref() {
            Ok("a") => Self::Cards,
            Ok("b") => Self::Page,
            Ok("c") => Self::Outline,
            _ => Self::Current,
        }
    }
}

/// What can be told of any component from its declared props and its content.
/// Nothing here goes by what a prop is called.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub name: SharedString,
    /// The first plain text it declares, which most often tells it from others
    /// of its kind. A guess, so the component's name is always shown with it.
    pub label: Option<SharedString>,
    /// The other props it's given, by name, in the order they're declared.
    pub values: Vec<(SharedString, SharedString)>,
    /// From a prop that takes an image.
    pub picture: Option<String>,
    pub has_props: bool,
}

impl Facts {
    /// What to call it in a menu, or while it's dragged.
    pub fn title(&self) -> SharedString {
        self.label.clone().unwrap_or_else(|| self.name.clone())
    }
}

/// The text in a component, on one line.
fn text_of(node: &Node) -> String {
    let text = node.text_between(0, node.content_size(), Some(" "), None);
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The components right inside this one.
pub fn components_in(node: &Node) -> impl Iterator<Item = &Node> {
    let children = node.content.iter().flat_map(|slot| slot.content.iter());
    children
        .map(|child| &**child)
        .filter(|child| child.kind == NodeKind::MdxComponent)
}

/// Whether a component is there to hold others. An empty one is if it does
/// elsewhere.
pub fn is_container(node: &Node, elsewhere: bool) -> bool {
    components_in(node).next().is_some() || elsewhere && !node.content.is_empty() && is_empty(node)
}

/// Whether nothing is in any of a component's slots.
fn is_empty(node: &Node) -> bool {
    node.content.iter().all(|slot| slot_is_empty(slot))
}

pub fn slot_is_empty(slot: &Node) -> bool {
    let blank = |node: &Node| node.kind == NodeKind::Paragraph && node.content.is_empty();
    slot.content.iter().all(|node| blank(node))
}

/// How much room the components in another take.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Density {
    /// One below the other, each a card.
    #[default]
    Cards,
    /// Each has a line of text at most, so it's a row.
    Rows,
    /// Each has a few words, so they go beside each other.
    Pills,
}

/// The longest text of a [`Density::Pills`], and of a [`Density::Rows`].
const WORDS: usize = 32;
const LINE: usize = 90;

impl Density {
    /// By what's in a component's children, whichever they are.
    pub fn of(node: &Node) -> Self {
        let children = node.content.iter().flat_map(|slot| &slot.content);
        let mut lengths = Vec::new();
        for child in children {
            match line_in(child) {
                Some(line) => lengths.push(line),
                None => return Self::Cards,
            }
        }
        let longest = lengths.iter().map(|(length, _)| *length).max();
        let plain = lengths.iter().all(|(_, plain)| *plain);
        match longest {
            // An empty one was just added to the others.
            Some(1..=WORDS) if plain && lengths.len() > 1 => Self::Pills,
            Some(0..=LINE) => Self::Rows,
            _ => Self::Cards,
        }
    }
}

/// How long the text in a component is and whether it's nothing but text, if
/// there's no more than a line.
fn line_in(node: &Node) -> Option<(usize, bool)> {
    if node.kind != NodeKind::MdxComponent {
        return None;
    }
    let slot = match &node.content[..] {
        [] => return Some((0, false)),
        [slot] => slot,
        _ => return None,
    };
    let [text] = &slot.content[..] else {
        return None;
    };
    let breaks = |inline: &Node| matches!(inline.kind, NodeKind::HardBreak | NodeKind::Image);
    if text.kind != NodeKind::Paragraph || text.content.iter().any(|inline| breaks(inline)) {
        return None;
    }
    let plain = text.content.iter().all(|inline| inline.text.is_some());
    Some((text_of(node).chars().count(), plain))
}

/// A component to act on, from a menu or a shortcut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    MoveUp,
    MoveDown,
    Duplicate,
    Delete,
}

/// Where to add a component, from one that's there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    Above,
    Below,
    /// At the end of one of its slots.
    Inside(usize),
}

impl NodeRef {
    pub fn act(&self, act: Act, cx: &mut App) {
        let id = self.id;
        self.editor
            .update(cx, |editor, cx| editor.act(id, act, cx))
            .ok();
    }

    /// Adds this component, or asks which.
    pub fn add(&self, spot: Spot, component: Option<ComponentRef>, cx: &mut App) {
        let id = self.id;
        self.editor
            .update(cx, |editor, cx| editor.add_beside(id, spot, component, cx))
            .ok();
    }
}

#[cfg(test)]
mod tests {
    use super::Density;
    use posto_richtext::markdown::{parse, BodySyntax};

    fn density(inside: &str) -> Density {
        let doc = parse(&format!("<Any>\n{inside}\n</Any>"), &BodySyntax::MDX);
        Density::of(&doc.content[0])
    }

    #[test]
    fn lists_take_the_room_their_items_need() {
        let item = |text: &str| format!("<Thing>\n{text}\n</Thing>");
        let list = |texts: &[&str]| {
            texts
                .iter()
                .map(|text| item(text))
                .collect::<Vec<_>>()
                .join("\n\n")
        };
        assert_eq!(density(&list(&["Red", "Green"])), Density::Pills);
        let lines = ["Working at a place with quite a long name", "Reading"];
        assert_eq!(density(&list(&lines)), Density::Rows);
        // One alone is a line too, so the next doesn't change it.
        assert_eq!(density(&list(&["Red"])), Density::Rows);
        assert_eq!(
            density(&list(&["Red", "Two\n\nparagraphs"])),
            Density::Cards
        );
        assert_eq!(
            density(&list(&["Red", &"long ".repeat(30)])),
            Density::Cards
        );
        assert_eq!(density("Text\n\n<Thing />"), Density::Cards);
    }
}
