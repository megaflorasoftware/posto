//! Three ways to show and edit components in the body, to compare with the
//! cards there are now. A prototype: the toolbar switches between them.
//!
//! - `Cards`: a card reads as what it holds, and opens to its props.
//! - `Page`: components look like the page, and an inspector edits them.
//! - `Outline`: a row for each component, which opens on its own.

mod cards;
mod outline;
mod page;
mod parts;

pub use parts::source_block;

use super::nodes::NodeRef;
use gpui_kit::{App, Global, SharedString};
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
        (
            Self::Page,
            "B",
            "Page: looks like the site, with an inspector",
        ),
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

/// How a component lays out what's in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Arrange {
    #[default]
    Stack,
    Grid(usize),
    Wrap,
}

impl Arrange {
    /// Read from the classes and styles around a component's slot. It only
    /// decides how the editor places things, so a wrong guess costs little.
    pub fn read(source: &str) -> Self {
        let Some(slot) = source.find("<slot") else {
            return Self::Stack;
        };
        let start = source[..slot].rfind("---").map_or(0, |end| end + 3);
        let before = &source[start..slot];
        // The element right around the slot.
        let Some(parent) = before.rfind('<').map(|tag| &before[tag..]) else {
            return Self::Stack;
        };
        let columns = parent
            .split("grid-cols-")
            .skip(1)
            .filter_map(|rest| {
                let digits = rest.find(|c: char| !c.is_ascii_digit());
                rest[..digits.unwrap_or(rest.len())].parse::<usize>().ok()
            })
            .max();
        match columns {
            Some(columns) if columns > 1 => Self::Grid(columns.min(4)),
            _ if parent.contains("flex-wrap") => Self::Wrap,
            _ => Self::Stack,
        }
    }
}

/// What a component says, read from its props by their names and values.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub name: SharedString,
    /// What tells it from its siblings.
    pub title: Option<SharedString>,
    pub subtitle: Option<SharedString>,
    /// An asset, for a prop such as `lucide:briefcase`.
    pub icon: Option<SharedString>,
    pub picture: Option<Picture>,
    /// Lists of objects, such as the roles of a job: a title and the rest.
    pub entries: Vec<(SharedString, SharedString)>,
    pub links: Vec<(SharedString, SharedString)>,
    /// Other short values, by label.
    pub others: Vec<(SharedString, SharedString)>,
    pub has_props: bool,
}

#[derive(Clone, Debug)]
pub struct Picture {
    pub path: String,
}

impl Facts {
    /// What to call this component where there's one line for it.
    pub fn label(&self, node: &Node) -> SharedString {
        self.title.clone().unwrap_or_else(|| match text_of(node) {
            text if (1..=40).contains(&text.chars().count()) && !is_container(node) => text.into(),
            _ => self.name.clone(),
        })
    }
}

/// The text in a component, on one line.
pub fn text_of(node: &Node) -> String {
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

/// Whether a component is there to hold others.
pub fn is_container(node: &Node) -> bool {
    components_in(node).next().is_some()
}

/// A word or two, such as a badge: small enough to stand in a line.
pub fn is_pill(node: &Node) -> bool {
    let [slot] = &node.content[..] else {
        return false;
    };
    let [text] = &slot.content[..] else {
        return false;
    };
    text.kind == NodeKind::Paragraph
        && (1..=32).contains(&text.content_size())
        && text.content.iter().all(|inline| inline.text.is_some())
}

/// A component to act on, from a menu or a shortcut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    MoveUp,
    MoveDown,
    Duplicate,
    /// Adds an empty one like the last in it.
    AddInside,
    Delete,
}

impl NodeRef {
    pub fn act(&self, act: Act, cx: &mut App) {
        let id = self.id;
        self.editor
            .update(cx, |editor, cx| editor.act(id, act, cx))
            .ok();
    }
}

#[cfg(test)]
mod tests {
    use super::Arrange;

    #[test]
    fn reads_the_layout_around_a_slot() {
        let read = Arrange::read;
        let grid = "---\nconst a = 1;\n---\n<div class=\"grid sm:grid-cols-2 gap-2\">\n  <slot />";
        assert_eq!(read(grid), Arrange::Grid(2));
        let wrap = "<div class:list={['flex gap-1 flex-wrap', className]}>\n<slot />\n</div>";
        assert_eq!(read(wrap), Arrange::Wrap);
        assert_eq!(read("<div class=\"py-4\"><slot /></div>"), Arrange::Stack);
        // What's elsewhere in the component doesn't count.
        let elsewhere = "<div class=\"grid grid-cols-2\"></div><section><slot /></section>";
        assert_eq!(read(elsewhere), Arrange::Stack);
        assert_eq!(read("<p>No slot</p>"), Arrange::Stack);
    }
}
