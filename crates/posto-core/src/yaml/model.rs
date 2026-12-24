//! The value-level meaning of each edit, kept apart from the text splicing in
//! `edit.rs`. Every edit is applied to this model too, and the edited text
//! must parse back to the model's value before the document accepts it.
//!
//! The model keeps anchors and aliases, because an alias reads whatever its
//! anchored node holds: replacing an anchored value keeps its anchor, so the
//! aliases follow the new value, and deleting a node some alias still needs is
//! refused.

use super::scalar::{js_object, key_string, number_value};
use super::tree::{Kind, Node};
use super::EditError;
use crate::types::PathSegment;
use serde_json::{Map, Value};
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub(crate) struct MNode {
    pub anchor: Option<String>,
    pub kind: MKind,
}

#[derive(Clone, Debug)]
pub(crate) enum MKind {
    Scalar(Value),
    Alias(String),
    Map {
        flow: bool,
        pairs: Vec<(String, MNode)>,
    },
    Seq {
        flow: bool,
        items: Vec<MNode>,
    },
}

impl MNode {
    pub fn from_tree(node: &Node, text: &str) -> Self {
        let kind = match &node.kind {
            Kind::Scalar { .. } => MKind::Scalar(node.value.clone()),
            Kind::Alias => {
                MKind::Alias(text.get(node.start + 1..node.end).unwrap_or("").to_string())
            }
            Kind::Map { flow, pairs, .. } => MKind::Map {
                flow: *flow,
                pairs: pairs
                    .iter()
                    .map(|pair| {
                        (
                            key_string(&pair.key.value),
                            Self::from_tree(&pair.value, text),
                        )
                    })
                    .collect(),
            },
            Kind::Seq { flow, items } => MKind::Seq {
                flow: *flow,
                items: items
                    .iter()
                    .map(|item| Self::from_tree(&item.node, text))
                    .collect(),
            },
        };
        Self {
            anchor: node.anchor.clone(),
            kind,
        }
    }

    /// A node for a value the app writes, which always comes out in block
    /// style when it isn't empty.
    pub fn from_value(value: &Value) -> Self {
        let kind = match value {
            Value::Array(items) => MKind::Seq {
                flow: items.is_empty(),
                items: items.iter().map(Self::from_value).collect(),
            },
            Value::Object(map) => MKind::Map {
                flow: map.is_empty(),
                pairs: map
                    .iter()
                    .map(|(k, v)| (k.clone(), Self::from_value(v)))
                    .collect(),
            },
            scalar => MKind::Scalar(normalize(scalar)),
        };
        Self { anchor: None, kind }
    }

    /// The plain value, resolving aliases in document order. `None` when an
    /// alias has no anchor before it.
    pub fn value(&self) -> Option<Value> {
        let mut anchors = HashMap::new();
        self.resolve(&mut anchors)
    }

    fn resolve(&self, anchors: &mut HashMap<String, Value>) -> Option<Value> {
        let value = match &self.kind {
            MKind::Scalar(value) => value.clone(),
            MKind::Alias(name) => anchors.get(name)?.clone(),
            MKind::Map { pairs, .. } => {
                let mut map = Map::new();
                for (key, node) in pairs {
                    let value = node.resolve(anchors)?;
                    map.insert(key.clone(), value);
                }
                Value::Object(js_object(map))
            }
            MKind::Seq { items, .. } => Value::Array(
                items
                    .iter()
                    .map(|item| item.resolve(anchors))
                    .collect::<Option<Vec<_>>>()?,
            ),
        };
        if let Some(anchor) = &self.anchor {
            anchors.insert(anchor.clone(), value.clone());
        }
        Some(value)
    }

    fn child_mut(&mut self, segment: &PathSegment) -> Option<&mut MNode> {
        match (&mut self.kind, segment) {
            (MKind::Map { pairs, .. }, PathSegment::Key(key)) => pairs
                .iter_mut()
                .find(|(k, _)| k == key)
                .map(|(_, node)| node),
            (MKind::Seq { items, .. }, PathSegment::Index(index)) => items.get_mut(*index),
            _ => None,
        }
    }

    pub fn at_mut(&mut self, path: &[PathSegment]) -> Option<&mut MNode> {
        match path.split_first() {
            None => Some(self),
            Some((first, rest)) => self.child_mut(first)?.at_mut(rest),
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(&self.kind, MKind::Scalar(Value::Null))
    }

    /// `doc.setIn(path, node)`, except that a null in the way is replaced
    /// rather than an error, and a block collection set to a non-empty value
    /// of its own kind is updated in place (see `YamlDoc::set`).
    pub fn set(&mut self, path: &[PathSegment], value: &Value) -> Result<(), EditError> {
        let Some((first, rest)) = path.split_first() else {
            self.replace(value);
            return Ok(());
        };
        if self.is_null() {
            self.replace(&nest(path, value)?);
            return Ok(());
        }
        if let Some(child) = self.child_mut(first) {
            return child.set(rest, value);
        }
        match (&mut self.kind, first) {
            (MKind::Map { pairs, .. }, PathSegment::Key(key)) => {
                pairs.push((key.clone(), MNode::from_value(&nest(rest, value)?)));
                Ok(())
            }
            (MKind::Seq { items, .. }, PathSegment::Index(index)) if *index == items.len() => {
                items.push(MNode::from_value(&nest(rest, value)?));
                Ok(())
            }
            (MKind::Seq { .. }, PathSegment::Index(_)) => Err(EditError::OutOfRange),
            _ => Err(EditError::NotACollection),
        }
    }

    /// Replaces this node's value, keeping its anchor so aliases follow, and
    /// updating a block collection in place when the new value has the same
    /// shape.
    fn replace(&mut self, value: &Value) {
        match (&mut self.kind, value) {
            (MKind::Map { flow: false, pairs }, Value::Object(map))
                if !pairs.is_empty() && !map.is_empty() =>
            {
                pairs.retain(|(key, _)| map.contains_key(key));
                for (key, item) in map {
                    match pairs.iter_mut().find(|(k, _)| k == key) {
                        Some((_, node)) => node.replace(item),
                        None => pairs.push((key.clone(), MNode::from_value(item))),
                    }
                }
            }
            (MKind::Seq { flow: false, items }, Value::Array(values))
                if !items.is_empty() && !values.is_empty() =>
            {
                items.truncate(values.len());
                for (index, item) in values.iter().enumerate() {
                    match items.get_mut(index) {
                        Some(node) => node.replace(item),
                        None => items.push(MNode::from_value(item)),
                    }
                }
            }
            _ => {
                let anchor = self.anchor.take();
                *self = MNode::from_value(value);
                self.anchor = anchor;
            }
        }
    }

    /// `doc.deleteIn(path)`: nothing happens when the path is absent.
    pub fn delete(&mut self, path: &[PathSegment]) {
        let Some((last, parent_path)) = path.split_last() else {
            return;
        };
        let Some(parent) = self.at_mut(parent_path) else {
            return;
        };
        match (&mut parent.kind, last) {
            (MKind::Map { pairs, .. }, PathSegment::Key(key)) => {
                if let Some(index) = pairs.iter().position(|(k, _)| k == key) {
                    pairs.remove(index);
                }
            }
            (MKind::Seq { items, .. }, PathSegment::Index(index)) if *index < items.len() => {
                items.remove(*index);
            }
            _ => {}
        }
    }

    pub fn seq_mut(&mut self, path: &[PathSegment]) -> Option<&mut Vec<MNode>> {
        match &mut self.at_mut(path)?.kind {
            MKind::Seq { items, .. } => Some(items),
            _ => None,
        }
    }
}

/// The value `doc.setIn` creates for a missing path: maps for keys, a
/// one-item list for index 0.
pub(crate) fn nest(path: &[PathSegment], value: &Value) -> Result<Value, EditError> {
    let mut value = value.clone();
    for segment in path.iter().rev() {
        value = match segment {
            PathSegment::Key(key) => {
                let mut map = Map::new();
                map.insert(key.clone(), value);
                Value::Object(map)
            }
            PathSegment::Index(0) => Value::Array(vec![value]),
            PathSegment::Index(_) => return Err(EditError::OutOfRange),
        };
    }
    Ok(value)
}

/// Numbers as the parser produces them, so a written `1.0` compares equal to
/// the `1` it reads back.
pub(crate) fn normalize(value: &Value) -> Value {
    match value {
        Value::Number(number) => number.as_f64().map_or(Value::Null, number_value),
        Value::Array(items) => Value::Array(items.iter().map(normalize).collect()),
        Value::Object(map) => {
            Value::Object(map.iter().map(|(k, v)| (k.clone(), normalize(v))).collect())
        }
        other => other.clone(),
    }
}
