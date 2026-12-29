//! Components in the body: which hold others, and moving, adding and inserting
//! them. Nothing here goes by what a component or its props are called.

use posto_core::mdx::import_bindings;
use posto_core::project::adapter::{ComponentFields, ComponentRef, ComponentSchemaSource};
use posto_core::shortcodes::{inline_tags, TagForm};
use posto_core::{ProjectIo, SiteConfig};
use posto_richtext::commands::media::body_node_move_transaction;
use posto_richtext::model::{Node, NodeKind};
use posto_richtext::state::{
    ComponentSchemas, ComponentSlots, EditorState, Selection, Transaction,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

/// Component schemas by the name a document has for them.
pub type Components = HashMap<String, ComponentFields>;

/// A component to act on, from a menu or a shortcut.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Act {
    MoveUp,
    MoveDown,
    Duplicate,
    Delete,
}

/// Where to add a component, from one that's there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Spot {
    Above,
    Below,
    /// At the end of one of its slots.
    Inside(usize),
}

/// The text in a component, on one line.
pub fn text_of(node: &Node) -> String {
    let text = node.text_between(0, node.content_size(), Some(" "), None);
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What to call a component in a menu, or while it's dragged: its label, or the
/// start of its text.
pub fn title(facts: &super::Facts, node: &Node, container: bool) -> String {
    const LONGEST: usize = 40;
    let text = text_of(node);
    if facts.label.is_some() || text.is_empty() || container {
        return facts.title().to_string();
    }
    match text.char_indices().nth(LONGEST) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text,
    }
}

/// Whether the components in a slot are all the same one, so that their names
/// don't tell them apart.
pub fn are_alike(slot: &Node) -> bool {
    let components = slot.content.iter();
    let components = components.filter(|node| node.kind == NodeKind::MdxComponent);
    let mut names = components.filter_map(|node| node.attrs.get("name"));
    let first = names.next();
    names.all(|name| Some(name) == first)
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
    slot.content.iter().all(|node| is_blank(node))
}

fn is_blank(node: &Node) -> bool {
    node.kind == NodeKind::Paragraph && node.content.is_empty()
}

pub fn is_component(doc: &Node, position: usize) -> bool {
    let node = doc.node_at(position);
    node.is_some_and(|node| node.kind == NodeKind::MdxComponent)
}

/// The start of the block before or after one, in the same parent.
pub fn beside(doc: &Arc<Node>, position: usize, after: bool) -> Option<usize> {
    let resolved = doc.resolve(position).ok()?;
    let (parent, index) = (resolved.parent(), resolved.index(resolved.depth()));
    if after {
        let size = parent.content.get(index)?.node_size();
        (index + 1 < parent.child_count()).then_some(position + size)
    } else {
        let before = parent.content.get(index.checked_sub(1)?)?;
        Some(position - before.node_size())
    }
}

/// The component that holds this position, by name.
pub fn holder(doc: &Arc<Node>, position: usize) -> Option<String> {
    let resolved = doc.resolve(position).ok()?;
    let slot = (1..=resolved.depth()).rev();
    let mut slot = slot.filter(|depth| resolved.node(*depth).kind == NodeKind::MdxSlot);
    let holder = resolved.node(slot.next()?.checked_sub(1)?);
    Some(holder.attrs.get("name")?.as_str()?.to_string())
}

/// What a component that's added there replaces, beside or in the one at
/// `position`.
pub fn place(node: &Node, position: usize, spot: Spot) -> Option<Range<usize>> {
    let end = position + node.node_size();
    Some(match spot {
        Spot::Above => position..position,
        Spot::Below => end..end,
        Spot::Inside(index) => {
            let slot = node.content.get(index)?;
            let before: usize = node.content[..index].iter().map(|s| s.node_size()).sum();
            let start = position + 1 + before + 1;
            let end = start + slot.content_size();
            // What's only there to write in makes way.
            match slot_is_empty(slot) {
                true => start..end,
                false => end..end,
            }
        }
    })
}

/// Puts a component there and selects it.
pub fn insertion(state: &EditorState, range: Range<usize>, node: Arc<Node>) -> Option<Transaction> {
    let mut transaction = state.tr();
    transaction
        .replace_with(range.start, range.end, vec![node])
        .ok()?;
    if let Some(selection) = Selection::node(transaction.doc(), range.start) {
        transaction.set_selection(selection);
    }
    Some(transaction)
}

/// Moves the component at `source` to `target`, a place between blocks, and
/// selects it. Also says where it is then.
pub fn movement(state: &EditorState, source: usize, target: usize) -> Option<(Transaction, usize)> {
    let mut transaction = body_node_move_transaction(state, source, target, true)?;
    // What's left of where it was may take more or less room than before.
    let now = transaction.mapping.map(target, -1);
    // Text that was only there to write in makes way.
    let blank = transaction.doc().resolve(now).ok().and_then(|at| {
        let [a, b] = &at.parent().content[..] else {
            return None;
        };
        let slot = at.parent().kind == NodeKind::MdxSlot;
        let start = at.start(at.depth());
        match (slot && is_blank(a), slot && is_blank(b)) {
            (true, false) => Some(start..start + a.node_size()),
            (false, true) => Some(start + a.node_size()..start + a.node_size() + b.node_size()),
            _ => None,
        }
    });
    let now = match blank {
        Some(blank) if transaction.delete(blank.start, blank.end).is_ok() => now.min(blank.start),
        _ => now,
    };
    if let Some(selection) = Selection::node(transaction.doc(), now) {
        transaction.set_selection(selection);
    }
    Some((transaction, now))
}

/// Where a component at `position` goes when it's moved past the one before or
/// after it.
pub fn step(doc: &Arc<Node>, position: usize, down: bool) -> Option<usize> {
    let next = beside(doc, position, down)?;
    match down {
        true => Some(next + doc.node_at(next)?.node_size()),
        false => Some(next),
    }
}

/// Whether the caret is inside written text, where an insertion has to be
/// inline. An empty paragraph is replaced by a block instead.
pub fn inserts_inline(state: &EditorState) -> bool {
    let position = state.doc.resolve(state.selection.from());
    position.is_ok_and(|position| {
        let parent = position.parent();
        parent.is_textblock() && parent.content_size() > 0
    })
}

/// A component to put in written text.
pub fn new_inline(name: &str, form: TagForm, schema: Option<&ComponentFields>) -> Value {
    let verbatim = schema.is_some_and(|schema| schema.verbatim_content);
    let markdown = schema.is_some_and(|schema| schema.has_default_slot == Some(true));
    let tags = inline_tags(name, form, verbatim || markdown);
    let tag = |source: String| json!({"type": "mdxRawInline", "attrs": {"source": source}});
    tags.into_iter().map(tag).collect()
}

/// An empty component as a block, with a section for each of its slots.
pub fn new_block(name: &str, form: TagForm, schema: Option<&ComponentFields>) -> Value {
    let empty = |slot: Option<&str>| {
        json!({
            "type": "mdxSlot",
            "attrs": {"slot": slot},
            "content": [{"type": "paragraph"}]
        })
    };
    // Until its source has been read, assume it takes children. The
    // editor matches the sections to the component once it has.
    let slots = match schema {
        Some(schema) => {
            let default = schema
                .has_default_slot
                .unwrap_or(false)
                .then(|| empty(None));
            let named = schema.slots.iter().flatten().map(|slot| empty(Some(slot)));
            default.into_iter().chain(named).collect()
        }
        None => vec![empty(None)],
    };
    let mut attrs = json!({"name": name, "props": [], "propsSource": "", "raw": null});
    if form != TagForm::Jsx {
        attrs["form"] = json!(form);
    }
    if schema.is_some_and(|schema| schema.verbatim_content) {
        attrs["content"] = json!("");
    }
    json!({"type": "mdxComponent", "attrs": attrs, "content": slots})
}

/// An empty HTML element, to fill in.
pub fn new_html(inline: bool) -> Value {
    match inline {
        true => json!({"type": "htmlInline", "attrs": {"source": "<span></span>"}}),
        false => json!({"type": "htmlBlock", "attrs": {"source": "<div>\n</div>"}}),
    }
}

/// The schemas of the components these statements import. Blocks.
pub fn load(
    source: &dyn ComponentSchemaSource,
    document_path: &str,
    imports: &[String],
    config: &SiteConfig,
    io: &dyn ProjectIo,
) -> Components {
    let mut components = HashMap::new();
    for import in imports
        .iter()
        .flat_map(|statement| import_bindings(statement))
    {
        let Some(component) = source.imported_component(document_path, &import, io) else {
            continue;
        };
        // One broken import doesn't hide the schemas of the rest.
        if let Ok(Some(fields)) = source.component_fields(&component, io, Some(config)) {
            components.insert(import.local, fields);
        }
    }
    components
}

/// The slots of components, for the document to have a section for each.
pub fn slots(components: &Components) -> ComponentSchemas {
    let slots = components.iter().map(|(name, fields)| {
        let slots = ComponentSlots {
            slots: fields.slots.clone().unwrap_or_default(),
            has_default_slot: fields.has_default_slot.unwrap_or(false),
        };
        (name.clone(), slots)
    });
    slots.collect()
}

/// What to say when a component's props aren't all known.
pub fn unknown_fields(schema: Option<&ComponentFields>) -> Option<String> {
    let Some(schema) = schema else {
        return Some(
            "We're not sure what the fields for this component should be. \
             If you're a developer, add a type definition to this component."
                .into(),
        );
    };
    let reasons = schema.diagnostics.iter().map(|reason| &*reason.message);
    let reasons = reasons.collect::<Vec<_>>().join("\n\n");
    (!reasons.is_empty()).then_some(reasons)
}

/// A component to choose from a list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub component: ComponentRef,
    pub description: String,
}

/// The components to choose from, those that usually go in `inside` first.
pub fn choices(
    mut listed: Vec<ComponentRef>,
    root: &str,
    framework: Option<&str>,
    usage: &super::Usage,
    inside: Option<&str>,
) -> Vec<Choice> {
    let usual = inside.map_or(Vec::new(), |inside| usage.of_name(inside));
    let rank = |component: &ComponentRef| {
        let same = |known: &ComponentRef| known.path == component.path;
        usual.iter().position(same).unwrap_or(usize::MAX)
    };
    listed.sort_by_key(|component| rank(component));
    let choices = listed.into_iter().map(|component| {
        let path = component.path.strip_prefix(root);
        let path = path.unwrap_or(&component.path).trim_start_matches('/');
        let description = match (path, framework) {
            ("", Some(framework)) => format!("Comes with {framework}"),
            (path, _) => path.to_string(),
        };
        let holds = usage.of(&component);
        let holds: Vec<_> = holds.iter().take(2).map(|holds| &*holds.name).collect();
        let description = match inside {
            Some(inside) if rank(&component) != usize::MAX => {
                format!("Often in {inside} · {description}")
            }
            _ if !holds.is_empty() => format!("Holds {} · {description}", holds.join(", ")),
            _ => description,
        };
        Choice {
            component,
            description,
        }
    });
    choices.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use posto_backend::paths::PathExt as _;
    use posto_backend::NativeIo;
    use posto_core::project::astro::ASTRO_COMPONENT_BLOCKS;
    use posto_richtext::markdown::{parse, serialize, BodySyntax};
    use posto_richtext::state::EditorConfig;

    fn state(markdown: &str) -> EditorState {
        let config = EditorConfig {
            syntax: BodySyntax::MDX,
            ..EditorConfig::default()
        };
        EditorState::new(parse(markdown, &BodySyntax::MDX), config)
    }

    #[test]
    fn a_components_unread_props_are_explained() {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, script: &str| {
            let source = format!("---\n{script}\n---\n<slot />");
            std::fs::write(dir.path().join(name), source).unwrap();
        };
        write("Known.astro", "type Props = { title: string };");
        write("Plain.astro", "");
        write(
            "Card.astro",
            "import type { Size } from 'ui';\ntype Props = { size: Size };",
        );
        let imports = ["Known", "Plain", "Card", "Gone"]
            .map(|name| format!("import {name} from './{name}.astro';"));
        let components = load(
            &ASTRO_COMPONENT_BLOCKS,
            &dir.path().join("post.mdx").to_text(),
            &imports,
            &SiteConfig::default(),
            &NativeIo,
        );
        let said = |name| unknown_fields(components.get(name));
        assert_eq!([said("Known"), said("Plain")], [None, None]);
        let card = said("Card").unwrap();
        assert!(
            card.contains("props of Card weren't found: Size."),
            "{card}"
        );
        assert!(said("Gone").unwrap().starts_with("We're not sure"));
    }

    #[test]
    fn components_step_past_their_neighbors_and_are_selected() {
        let before = state("<A />\n\n<B />\n\nText");
        let target = step(&before.doc, 0, true).unwrap();
        let (transaction, now) = movement(&before, 0, target).unwrap();
        let after = before.apply(transaction);
        assert!(serialize(&after.doc, &BodySyntax::MDX).starts_with("<B />\n\n<A />"));
        assert_eq!(after.selection, Selection::node(&after.doc, now).unwrap());
        assert_eq!(step(&before.doc, 0, false), None);
    }

    #[test]
    fn one_added_to_an_empty_slot_takes_the_place_of_its_blank_text() {
        let empty: Node = serde_json::from_value(new_block("A", TagForm::Jsx, None)).unwrap();
        let before = state("Text");
        let before = before.apply(insertion(&before, 0..0, Arc::new(empty)).unwrap());
        let holder_node = before.doc.node_at(0).unwrap().clone();
        let range = place(&holder_node, 0, Spot::Inside(0)).unwrap();
        let node: Node = serde_json::from_value(new_block("B", TagForm::Jsx, None)).unwrap();
        let after = before.apply(insertion(&before, range.clone(), Arc::new(node)).unwrap());
        let held: Vec<_> = components_in(after.doc.node_at(0).unwrap()).collect();
        assert_eq!(held.len(), 1);
        assert_eq!(after.doc.node_at(0).unwrap().content[0].child_count(), 1);
        assert_eq!(holder(&after.doc, range.start).as_deref(), Some("A"));
    }
}
