//! Document fix-ups the TypeScript editor makes in `appendTransaction`
//! hooks, as pure functions: StarterKit's trailing paragraph, `MdxSlotSync`
//! and the raw-source drop `MdxRawInvalidate` makes on a card's first edit.

use crate::model::{Attrs, Node, NodeKind};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

/// The slots a component's `.astro` source declares.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SlotSchema {
    /// Named slots in declaration order.
    pub slots: Vec<String>,
    pub has_default_slot: bool,
}

/// Slot schemas by component name. TypeScript keeps these in a module
/// global (`componentSchemas.current`); here they are passed in.
pub type ComponentSchemas = HashMap<String, SlotSchema>;

fn paragraph() -> Arc<Node> {
    Arc::new(Node::new(NodeKind::Paragraph, Attrs::new(), Vec::new()))
}

/// StarterKit's TrailingNode: the first transaction appends an empty
/// paragraph when the document doesn't end in one. Serialized, that adds a
/// blank `\n\n` at the end.
pub fn ensure_trailing_paragraph(doc: &Arc<Node>) -> Arc<Node> {
    if doc
        .content
        .last()
        .is_some_and(|last| last.kind == NodeKind::Paragraph)
    {
        return doc.clone();
    }
    let mut next = Node::clone(doc);
    next.content.push(paragraph());
    Arc::new(next)
}

fn slot_name(slot: &Node) -> Option<&str> {
    slot.attrs.get("slot").and_then(Value::as_str)
}

/// A slot holding nothing but empty paragraphs.
fn slot_is_empty(slot: &Node) -> bool {
    slot.content
        .iter()
        .all(|child| child.kind == NodeKind::Paragraph && child.content.is_empty())
}

fn empty_slot(name: Option<&str>) -> Arc<Node> {
    let mut attrs = Attrs::new();
    attrs.insert("slot".into(), name.map_or(Value::Null, Value::from));
    Arc::new(Node::new(NodeKind::MdxSlot, attrs, vec![paragraph()]))
}

/// `MdxSlotSync`: gives each card an empty section for every slot its
/// component declares and lacks (the default one first, named ones at the
/// end in declared order), and drops empty sections the component doesn't
/// declare. Components without a schema are left alone. Sections never
/// change the markdown.
pub fn sync_slots(doc: &Arc<Node>, schemas: &ComponentSchemas) -> Arc<Node> {
    if schemas.is_empty() {
        return doc.clone();
    }
    sync_node(doc, schemas).unwrap_or_else(|| doc.clone())
}

/// The synced node, or `None` when nothing changed.
fn sync_node(node: &Arc<Node>, schemas: &ComponentSchemas) -> Option<Arc<Node>> {
    let mut changed = false;
    let mut content: Vec<Arc<Node>> = node
        .content
        .iter()
        .map(|child| match sync_node(child, schemas) {
            Some(synced) => {
                changed = true;
                synced
            }
            None => child.clone(),
        })
        .collect();

    let schema = (node.kind == NodeKind::MdxComponent)
        .then(|| node.attrs.get("name").and_then(Value::as_str))
        .flatten()
        .and_then(|name| schemas.get(name));
    if let Some(schema) = schema {
        let has_default = content.iter().any(|slot| slot_name(slot).is_none());
        let before = content.len();
        content.retain(|slot| {
            let declared = match slot_name(slot) {
                None => schema.has_default_slot,
                Some(name) => schema.slots.iter().any(|s| s == name),
            };
            declared || !slot_is_empty(slot)
        });
        changed |= content.len() != before;
        if schema.has_default_slot && !has_default {
            content.insert(0, empty_slot(None));
            changed = true;
        }
        for name in &schema.slots {
            let present = node
                .content
                .iter()
                .any(|slot| slot_name(slot) == Some(name));
            if !present {
                content.push(empty_slot(Some(name)));
                changed = true;
            }
        }
    }
    changed.then(|| {
        let mut next = Node::clone(node);
        next.content = content;
        Arc::new(next)
    })
}

/// Sets every card's `raw` to null, as editing inside it does, so cards
/// serialize from their props and slots instead of their original source.
pub fn clear_component_raw(doc: &Arc<Node>) -> Arc<Node> {
    clear_node(doc).unwrap_or_else(|| doc.clone())
}

fn clear_node(node: &Arc<Node>) -> Option<Arc<Node>> {
    let mut changed = false;
    let content: Vec<Arc<Node>> = node
        .content
        .iter()
        .map(|child| match clear_node(child) {
            Some(cleared) => {
                changed = true;
                cleared
            }
            None => child.clone(),
        })
        .collect();
    let has_raw = node.kind == NodeKind::MdxComponent
        && matches!(node.attrs.get("raw"), Some(Value::String(_)));
    if !changed && !has_raw {
        return None;
    }
    let mut next = Node::clone(node);
    next.content = content;
    if has_raw {
        next.attrs.insert("raw".into(), Value::Null);
    }
    Some(Arc::new(next))
}
