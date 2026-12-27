//! What "/" offers in the text: the kinds of blocks, then the site's
//! components. Those that usually go in the component around it come first.

use crate::rich_text::{Adds, SlashItem};
use gpui_kit::assets::IconName;
use posto_core::project::adapter::ComponentRef;
use posto_richtext::commands::Command;
use posto_richtext::model::Attrs;

pub fn slash_items(usual: &[ComponentRef], listed: &[ComponentRef]) -> Vec<SlashItem> {
    let component = |component: &ComponentRef| SlashItem {
        label: component.name.clone().into(),
        words: "component",
        icon: IconName::Component,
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
    let block = |label: &'static str, words, icon, command| SlashItem {
        label: label.into(),
        words,
        icon,
        adds: Adds::Block(command),
    };
    let heading = |level| Command::ToggleHeading { level };
    let code = Command::ToggleCodeBlock {
        attrs: Attrs::new(),
    };
    let mut items = vec![
        block(
            "Text",
            "paragraph",
            IconName::Pilcrow,
            Command::SetParagraph,
        ),
        block("Heading 1", "h1", IconName::Heading1, heading(1)),
        block("Heading 2", "h2", IconName::Heading2, heading(2)),
        block("Heading 3", "h3", IconName::Heading3, heading(3)),
        block("Heading 4", "h4", IconName::Heading4, heading(4)),
        block(
            "Bullet list",
            "ul unordered",
            IconName::List,
            Command::ToggleBulletList,
        ),
        block(
            "Ordered list",
            "ol numbered",
            IconName::ListOrdered,
            Command::ToggleOrderedList,
        ),
        block(
            "Blockquote",
            "quote",
            IconName::TextQuote,
            Command::ToggleBlockquote,
        ),
        block("Code block", "pre", IconName::SquareCode, code),
        block(
            "Horizontal line",
            "hr rule divider",
            IconName::Minus,
            Command::SetHorizontalRule,
        ),
    ];
    let other = |label: &'static str, words, icon, adds| SlashItem {
        label: label.into(),
        words,
        icon,
        adds,
    };
    items.push(other(
        "Media",
        "image picture video audio",
        IconName::Image,
        Adds::Media,
    ));
    items.push(other("HTML", "", IconName::CodeXml, Adds::Html));
    items
}

#[cfg(test)]
mod tests {
    use super::{slash_items, ComponentRef};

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
}
