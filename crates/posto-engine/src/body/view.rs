//! A document as an app that isn't written in Rust draws it: plain data, with
//! everything already looked up. Places are counted from the start of the block
//! that's at the top of the page, so what's below an edit stays the same.

use super::Facts;
use posto_core::project::adapter::ComponentRef;
use serde::Serialize;

fn no(value: &bool) -> bool {
    !value
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum BlockKind {
    Paragraph,
    Heading,
    Code,
    Quote,
    BulletList,
    OrderedList,
    ListItem,
    Rule,
    Image,
    Component,
    Html,
    /// Syntax that's kept as it is.
    Raw,
    Import,
    Table,
    /// Others that hold blocks.
    Group,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Block {
    /// Where it starts, and how long it is with its own ends.
    pub at: usize,
    pub size: usize,
    pub kind: BlockKind,
    /// For what keeps its name while the text around it changes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
    /// Of a heading.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<u8>,
    /// The number of a list's first item.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first: Option<u64>,
    /// Of a task.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked: Option<bool>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<Run>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Block>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<Image>,
    /// What stands in for source that isn't shown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table: Option<TableView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub component: Option<ComponentView>,
}

/// A part of a line: text that's written one way, or one of something else.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(skip_serializing_if = "no")]
    pub bold: bool,
    #[serde(skip_serializing_if = "no")]
    pub italic: bool,
    #[serde(skip_serializing_if = "no")]
    pub strike: bool,
    #[serde(skip_serializing_if = "no")]
    pub code: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// A line break.
    #[serde(skip_serializing_if = "no")]
    pub ends: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<Image>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chip: Option<Chip>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Image {
    pub id: u64,
    pub src: String,
    pub alt: String,
    /// Its file, or its address on the web.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ChipKind {
    Component,
    Source,
    Html,
}

/// Stands in a line for source that the document doesn't show.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Chip {
    pub id: u64,
    pub kind: ChipKind,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TableView {
    /// `left`, `center` or `right`, for each column.
    pub columns: Vec<&'static str>,
    pub header: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComponentView {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// What to call it in a menu, or while it's dragged.
    pub title: String,
    pub values: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picture: Option<Picture>,
    pub has_props: bool,
    /// It's there to hold others.
    pub container: bool,
    /// Its name says something, as those beside it have others.
    pub named: bool,
    /// What it holds elsewhere on the site, the most frequent first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub usual: Vec<ComponentRef>,
    pub slots: Vec<Slot>,
}

impl ComponentView {
    pub(super) fn new(facts: Facts, title: String) -> Self {
        let picks = facts.picks_picture;
        Self {
            title,
            values: facts.values_line(),
            picture: (facts.picture).map(|(prop, path)| Picture { prop, path, picks }),
            name: facts.name,
            label: facts.label,
            has_props: facts.has_props,
            container: false,
            named: true,
            usual: Vec::new(),
            slots: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Picture {
    pub prop: String,
    pub path: String,
    /// Another one can be chosen.
    pub picks: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Slot {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub at: usize,
    pub size: usize,
    /// There's nothing in it but room to write.
    #[serde(skip_serializing_if = "no")]
    pub empty: bool,
    pub children: Vec<Block>,
}
