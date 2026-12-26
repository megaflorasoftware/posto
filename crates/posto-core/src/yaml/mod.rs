//! YAML documents that keep comments, key order and quoting across edits: the
//! part of the npm `yaml` package's `Document` that Posto uses.
//!
//! Values resolve with npm `yaml`'s YAML 1.2 core schema (`scalar.rs`). Edits
//! are text splices (`edit.rs`): bytes outside the edited node never change,
//! and new values are written the way npm `yaml` writes them. Each edit is
//! checked before it is kept: the new text must parse back to exactly the
//! value the edit means (`model.rs`). If a splice ever fails that check, the
//! document is rewritten from that value instead (losing comments, never
//! data), and if even that fails the edit is refused.
//!
//! Differences from npm `yaml`, all in favor of leaving the user's bytes
//! alone: untouched parts are not reformatted (npm `yaml` re-indents
//! sequences, rewrites `007` as `7` and `1e3` as `1e+3`, and turns CRLF into
//! LF); a comment on a replaced value's line is kept; comment lines above a
//! deleted key stay; a value that aliases elsewhere stand for can be edited,
//! moved and deleted, and they get the value it had (`aliases.rs`; npm `yaml`
//! drops the anchor and then can't serialize); setting a key under a null value (`parent:` with nothing after it) replaces the null
//! with a map instead of throwing; and replacing a block list or map with a
//! non-empty value of the same kind updates it entry by entry so comments
//! between entries survive (keys that stay keep their order).
//!
//! A few written values differ from npm `yaml` so they read back the same
//! everywhere: strings inside a flow collection stay on one line; a string
//! with a byte order mark is double-quoted; a root block scalar followed by a
//! comment or `...` is double-quoted instead; and a comment that followed a
//! value replaced by a block scalar moves onto the `|` header line.

mod aliases;
mod edit;
mod empties;
mod model;
mod render;
mod scalar;
mod tree;

use crate::types::PathSegment;
use edit::{child, deepest, locate, Editor, Place, Spliced};
use empties::BlockEmpties;
use model::{MKind, MNode};
use saphyr_parser::ScalarStyle;
use serde_json::{Map, Value};
use std::fmt;
use tree::{Kind, Tree};

/// Parses YAML 1.2 (core schema) into plain values, like `YAML.parse`.
pub fn parse_value(source: &str) -> Result<Value, String> {
    tree::parse(source)
        .map(|tree| tree.value())
        .map_err(|error| error.message)
}

/// A JSON value as JavaScript holds it: numbers as doubles (integral ones
/// stored as integers, so they print the same) and object keys in JavaScript
/// order, array-index keys first.
pub fn js_value(value: &Value) -> Value {
    match value {
        Value::Number(number) => number.as_f64().map_or(Value::Null, scalar::number_value),
        Value::Array(items) => Value::Array(items.iter().map(js_value).collect()),
        Value::Object(map) => Value::Object(scalar::js_object(
            map.iter()
                .map(|(key, item)| (key.clone(), js_value(item)))
                .collect(),
        )),
        other => other.clone(),
    }
}

/// `YAML.stringify(value, { lineWidth: 0 })`.
pub fn stringify_value(value: &Value) -> String {
    render::document(value, StringStyle::Plain)
}

/// How strings in a written value are styled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StringStyle {
    /// Every string value is double-quoted; map keys stay plain.
    DoubleQuoted,
    /// npm `yaml`'s default: plain unless that would read back differently.
    Plain,
}

/// Why an edit was not made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditError {
    /// The document doesn't parse, so it can't be edited safely.
    Invalid,
    /// The path runs through a scalar or an alias.
    NotACollection,
    /// A list index past the end.
    OutOfRange,
    /// An alias elsewhere refers to the node, and can't be written out.
    AliasInUse,
    /// The splice can't express this edit (the document is rewritten instead).
    Unsupported,
    /// No text could be produced that reads back as the edited value.
    Unverified,
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Invalid => "The YAML can't be edited until its errors are fixed",
            Self::NotACollection => "Expected a YAML map or list on the path",
            Self::OutOfRange => "The list index is out of range",
            Self::AliasInUse => "An alias still refers to this value",
            Self::Unsupported => "This edit isn't supported in this YAML layout",
            Self::Unverified => "The edit couldn't be written without changing other values",
        })
    }
}

impl std::error::Error for EditError {}

/// An editable document. Parsing never fails: `error` holds the first problem.
#[derive(Clone, Debug)]
pub struct YamlDoc {
    text: String,
    tree: Tree,
    error: Option<String>,
    error_line: Option<usize>,
    newline: &'static str,
    /// The root is a map with no text yet: a new document, or one whose last
    /// key was deleted.
    implicit_map: bool,
    block_empties: BlockEmpties,
    fallbacks: usize,
}

impl YamlDoc {
    /// `new Document({})`.
    pub fn empty_map() -> Self {
        let mut doc = Self::parse("");
        doc.implicit_map = true;
        doc
    }

    /// `new Document(value)` with npm `yaml`'s default (plain) strings.
    pub fn from_value(value: &Value, style: StringStyle) -> Self {
        if matches!(value, Value::Object(map) if map.is_empty()) {
            return Self::empty_map();
        }
        Self::parse(&render::document(value, style))
    }

    pub fn parse(source: &str) -> Self {
        let newline = match source.find('\n') {
            Some(at) if at > 0 && source.as_bytes()[at - 1] == b'\r' => "\r\n",
            _ => "\n",
        };
        let (tree, error, error_line) = match tree::parse(source) {
            Ok(tree) => (tree, None, None),
            Err(error) => (Tree::default(), Some(error.message), Some(error.line)),
        };
        Self {
            text: source.to_string(),
            tree,
            error,
            error_line,
            newline,
            implicit_map: false,
            block_empties: BlockEmpties::default(),
            fallbacks: 0,
        }
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The 1-based line of the parse error, relative to this document's text.
    pub fn error_line(&self) -> Option<usize> {
        self.error_line
    }

    /// The whole document as plain values (`toJS`).
    pub fn to_value(&self) -> Value {
        if self.error.is_some() {
            return Value::Null;
        }
        value_of(&self.tree, self.implicit_map)
    }

    /// `None` when absent; `Some(Null)` for an explicit null.
    pub fn get(&self, path: &[PathSegment]) -> Option<Value> {
        if path.is_empty() && self.tree.is_blank() {
            return self.implicit_map.then(|| Value::Object(Map::new()));
        }
        let (node, _, depth) = deepest(&self.tree, path)?;
        // An alias has the parts of what it stands for.
        crate::document::value_at(&node.value, &path[depth..]).cloned()
    }

    /// A scalar's source text, e.g. `007`.
    pub fn scalar_source(&self, path: &[PathSegment]) -> Option<String> {
        match locate(&self.tree, path) {
            Some((node, _)) => match &node.kind {
                Kind::Scalar { source, .. } => Some(source.clone()),
                _ => None,
            },
            None => None,
        }
    }

    /// Whether the scalar at `path` is written without quotes.
    pub fn is_plain(&self, path: &[PathSegment]) -> bool {
        locate(&self.tree, path).is_some_and(|(node, _)| {
            matches!(&node.kind, Kind::Scalar { style, .. } if *style == ScalarStyle::Plain)
        })
    }

    pub fn set(&mut self, path: &[PathSegment], value: &Value, style: StringStyle) {
        let _ = self.try_set(path, value, style);
    }

    pub fn delete(&mut self, path: &[PathSegment]) {
        let _ = self.try_delete(path);
    }

    pub fn list_len(&self, path: &[PathSegment]) -> Option<usize> {
        match locate(&self.tree, path).map(|(node, _)| &node.kind) {
            Some(Kind::Seq { items, .. }) => Some(items.len()),
            _ => None,
        }
    }

    pub fn push(&mut self, path: &[PathSegment], value: &Value, style: StringStyle) {
        let _ = self.try_push(path, value, style);
    }

    pub fn remove_item(&mut self, path: &[PathSegment], index: usize) {
        let _ = self.try_remove_item(path, index);
    }

    /// Moves an item with its comments.
    pub fn move_item(&mut self, path: &[PathSegment], from: usize, to: usize) {
        let _ = self.try_move_item(path, from, to);
    }

    pub fn is_empty(&self) -> bool {
        if self.tree.is_blank() {
            return true;
        }
        match &self.tree.root {
            None => true,
            Some(root) => match &root.kind {
                Kind::Map { pairs, .. } => pairs.is_empty(),
                Kind::Seq { items, .. } => items.is_empty(),
                _ => false,
            },
        }
    }

    /// `toString({ lineWidth: 0 })`: the text, ending in a line break.
    pub fn to_yaml(&self) -> String {
        let mut text = self.text.clone();
        if self.error.is_none() && self.implicit_map && self.tree.is_blank() {
            // The `{}` goes before a `...` document end, if there is one.
            let doc_end = self
                .tree
                .tokens
                .iter()
                .find(|t| t.kind == tree::TokKind::DocEnd);
            match doc_end {
                Some(token) => text.insert_str(token.start, &format!("{{}}{}", self.newline)),
                None => {
                    if !text.is_empty() && !text.ends_with('\n') {
                        text.push_str(self.newline);
                    }
                    text.push_str("{}");
                }
            }
        }
        if !text.is_empty() && !text.ends_with('\n') {
            text.push_str(self.newline);
        }
        if text.is_empty() {
            // npm `yaml` writes an empty document as `null`.
            return "null\n".into();
        }
        text
    }

    /// The source text as it stands, without the final line break
    /// `to_yaml` adds.
    pub fn source(&self) -> &str {
        &self.text
    }

    /// How many edits had to rewrite the whole document because a splice
    /// didn't read back right. Tests expect zero.
    #[doc(hidden)]
    pub fn fallback_count(&self) -> usize {
        self.fallbacks
    }

    pub fn try_set(
        &mut self,
        path: &[PathSegment],
        value: &Value,
        style: StringStyle,
    ) -> Result<(), EditError> {
        if self.error.is_some() {
            return Err(EditError::Invalid);
        }
        if let Some((node, _)) = locate(&self.tree, path) {
            if let Some(merge) = merge_plan(node, value) {
                return self.merge(path, value, merge, style);
            }
        }
        if let Some((node, _, depth)) = deepest(&self.tree, path) {
            let into_block_empty = depth < path.len()
                && self.block_empties.contains(&path[..depth])
                && match (&node.kind, &path[depth]) {
                    (Kind::Map { pairs, .. }, PathSegment::Key(_)) => pairs.is_empty(),
                    (Kind::Seq { items, .. }, PathSegment::Index(0)) => items.is_empty(),
                    _ => false,
                };
            if into_block_empty {
                let whole = model::nest(&path[depth..], value)?;
                return self.try_set(&path[..depth], &whole, style);
            }
        }
        self.run(
            path,
            style,
            |model| model.set(path, value),
            |editor| editor.set(path, value),
        )?;
        self.block_empties.on_set(path, value);
        Ok(())
    }

    /// Whether removing the entry at `path` empties a block collection.
    fn empties_block(&self, path: &[PathSegment]) -> bool {
        let Some((_, parent_path)) = path.split_last() else {
            return false;
        };
        match locate(&self.tree, parent_path).map(|(node, _)| &node.kind) {
            Some(Kind::Map {
                flow: false, pairs, ..
            }) => pairs.len() == 1 && !parent_path.is_empty(),
            Some(Kind::Seq { flow: false, items }) => items.len() == 1,
            _ => false,
        }
    }

    /// Updates a block collection entry by entry (see the module comment).
    fn merge(
        &mut self,
        path: &[PathSegment],
        value: &Value,
        merge: Merge,
        style: StringStyle,
    ) -> Result<(), EditError> {
        let mut child_path = path.to_vec();
        child_path.push(PathSegment::Index(0));
        match (merge, value) {
            (Merge::Map(old_keys), Value::Object(map)) => {
                for (key, item) in map {
                    *child_path.last_mut().expect("pushed above") = PathSegment::Key(key.clone());
                    self.try_set(&child_path, item, style)?;
                }
                for key in old_keys.iter().filter(|key| !map.contains_key(*key)) {
                    *child_path.last_mut().expect("pushed above") = PathSegment::Key(key.clone());
                    self.try_delete(&child_path)?;
                }
            }
            (Merge::Seq(old_len), Value::Array(items)) => {
                for (index, item) in items.iter().enumerate() {
                    if index < old_len {
                        *child_path.last_mut().expect("pushed above") = PathSegment::Index(index);
                        self.try_set(&child_path, item, style)?;
                    } else {
                        self.try_push(path, item, style)?;
                    }
                }
                for index in (items.len()..old_len).rev() {
                    self.try_remove_item(path, index)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub fn try_delete(&mut self, path: &[PathSegment]) -> Result<(), EditError> {
        if self.error.is_some() {
            return Err(EditError::Invalid);
        }
        let Some((last, parent_path)) = path.split_last() else {
            return Ok(());
        };
        let Some((parent, _)) = locate(&self.tree, parent_path) else {
            return Ok(());
        };
        let Some(index) = child_index(parent, last) else {
            return Ok(());
        };
        let empties_block = self.empties_block(path);
        self.run(
            path,
            StringStyle::DoubleQuoted,
            |model| {
                model.delete(path);
                Ok(())
            },
            |editor| {
                let (parent, place) =
                    locate(editor.tree, parent_path).ok_or(EditError::Unsupported)?;
                editor.remove_child(parent, place, index)
            },
        )?;
        self.block_empties.on_delete(path);
        if empties_block {
            self.block_empties.add(parent_path);
        }
        Ok(())
    }

    pub fn try_push(
        &mut self,
        path: &[PathSegment],
        value: &Value,
        style: StringStyle,
    ) -> Result<(), EditError> {
        if self.error.is_some() {
            return Err(EditError::Invalid);
        }
        let len = match locate(&self.tree, path).map(|(n, _)| &n.kind) {
            Some(Kind::Seq { items, .. }) => items.len(),
            _ => return self.try_set(path, &Value::Array(vec![value.clone()]), style),
        };
        if len == 0 && self.block_empties.contains(path) {
            return self.try_set(path, &Value::Array(vec![value.clone()]), style);
        }
        let mut item_path = path.to_vec();
        item_path.push(PathSegment::Index(len));
        self.run(
            &item_path,
            style,
            |model| {
                model
                    .seq_mut(path)
                    .ok_or(EditError::NotACollection)?
                    .push(MNode::from_value(value));
                Ok(())
            },
            |editor| {
                let (seq, _) = locate(editor.tree, path).ok_or(EditError::Unsupported)?;
                editor.push(seq, value)
            },
        )?;
        self.block_empties.on_set(&item_path, value);
        Ok(())
    }

    /// Puts the scalar at `path` in a list, as it's written.
    pub(crate) fn try_wrap(&mut self, path: &[PathSegment]) -> Result<(), EditError> {
        let (node, _) = locate(&self.tree, path).ok_or(EditError::NotACollection)?;
        if !matches!(node.kind, Kind::Scalar { .. }) {
            return Err(EditError::Unsupported);
        }
        let mut expected = self.to_value();
        crate::document::wrap_value(&mut expected, path)?;
        let (before, rest) = self.text.split_at(node.entry_start());
        let (scalar, after) = rest.split_at(node.end - node.entry_start());
        let text = format!("{before}[{scalar}]{after}");
        match self.accept(text, false, &expected) {
            true => Ok(()),
            false => Err(EditError::Unverified),
        }
    }

    pub fn try_remove_item(&mut self, path: &[PathSegment], index: usize) -> Result<(), EditError> {
        if self.error.is_some() {
            return Err(EditError::Invalid);
        }
        match self.list_len(path) {
            Some(len) if index < len => {}
            _ => return Ok(()),
        }
        let mut item_path = path.to_vec();
        item_path.push(PathSegment::Index(index));
        let empties_block = self.empties_block(&item_path);
        self.run(
            &item_path,
            StringStyle::DoubleQuoted,
            |model| {
                model
                    .seq_mut(path)
                    .ok_or(EditError::NotACollection)?
                    .remove(index);
                Ok(())
            },
            |editor| {
                let (seq, place) = locate(editor.tree, path).ok_or(EditError::Unsupported)?;
                editor.remove_child(seq, place, index)
            },
        )?;
        self.block_empties.on_delete(&item_path);
        if empties_block {
            self.block_empties.add(path);
        }
        Ok(())
    }

    pub fn try_move_item(
        &mut self,
        path: &[PathSegment],
        from: usize,
        to: usize,
    ) -> Result<(), EditError> {
        if self.error.is_some() {
            return Err(EditError::Invalid);
        }
        match self.list_len(path) {
            Some(len) if from < len && to < len && from != to => {}
            _ => return Ok(()),
        }
        self.run(
            path,
            StringStyle::DoubleQuoted,
            |model| {
                let items = model.seq_mut(path).ok_or(EditError::NotACollection)?;
                let item = items.remove(from);
                items.insert(to, item);
                Ok(())
            },
            |editor| {
                let (seq, _) = locate(editor.tree, path).ok_or(EditError::Unsupported)?;
                editor.move_item(seq, from, to)
            },
        )?;
        self.block_empties.on_move(path, from, to);
        Ok(())
    }

    fn model(&self) -> MNode {
        match &self.tree.root {
            Some(root) if !(self.implicit_map && self.tree.is_blank()) => {
                MNode::from_tree(root, &self.text)
            }
            _ if self.implicit_map => MNode {
                anchor: None,
                kind: MKind::Map {
                    flow: false,
                    pairs: Vec::new(),
                },
            },
            _ => MNode {
                anchor: None,
                kind: MKind::Scalar(Value::Null),
            },
        }
    }

    /// Applies an edit to the model and to the text, and keeps the text only
    /// if it reads back as the model's value.
    /// `path` is what the edit changes.
    fn run(
        &mut self,
        path: &[PathSegment],
        style: StringStyle,
        on_model: impl Fn(&mut MNode) -> Result<(), EditError>,
        on_text: impl Fn(&Editor) -> Result<Spliced, EditError>,
    ) -> Result<(), EditError> {
        let mut model = self.model();
        on_model(&mut model)?;
        let expected = model.value();
        if self.has_aliases() {
            let mut plain = MNode::from_value(&self.to_value());
            on_model(&mut plain)?;
            if plain.value() != expected {
                let before = self.clone();
                let result = self
                    .write_out_aliases(path)
                    .and_then(|()| self.run(path, style, on_model, on_text));
                if result.is_err() {
                    *self = before;
                }
                return result;
            }
        }
        let expected = expected.ok_or(EditError::AliasInUse)?;
        let editor = Editor {
            text: &self.text,
            tree: &self.tree,
            newline: self.newline,
            style,
        };
        let attempt = on_text(&editor);
        if let Ok(spliced) = attempt {
            if self.accept(spliced.text, spliced.emptied_root_map, &expected) {
                return Ok(());
            }
        }
        // The splice didn't read back right: write the value out whole.
        self.fallbacks += 1;
        let text = self.rewrite(&expected);
        if self.accept(text, false, &expected) {
            return Ok(());
        }
        Err(EditError::Unverified)
    }

    fn rewrite(&self, value: &Value) -> String {
        let body = match value {
            Value::Object(map) if map.is_empty() => String::new(),
            _ => render::document(value, StringStyle::DoubleQuoted),
        };
        let body = if self.newline == "\n" {
            body
        } else {
            body.replace('\n', self.newline)
        };
        match self.tree.doc_start {
            Some(_) => format!("---{}{body}", self.newline),
            None => body,
        }
    }

    fn accept(&mut self, text: String, emptied_root_map: bool, expected: &Value) -> bool {
        let Ok(tree) = tree::parse(&text) else {
            return false;
        };
        // With no root left, only an implicit map can read as `{}`.
        let implicit = tree.is_blank()
            && (emptied_root_map || matches!(expected, Value::Object(map) if map.is_empty()));
        if value_of(&tree, implicit) != *expected {
            return false;
        }
        self.text = text;
        self.tree = tree;
        self.implicit_map = implicit;
        true
    }
}

fn value_of(tree: &Tree, implicit_map: bool) -> Value {
    if implicit_map && tree.is_blank() {
        Value::Object(Map::new())
    } else {
        tree.value()
    }
}

fn child_index(parent: &tree::Node, segment: &PathSegment) -> Option<usize> {
    match child(parent, segment)? {
        (_, Place::Pair { index, .. }) | (_, Place::Item { index, .. }) => Some(index),
        (_, Place::Root) => None,
    }
}

enum Merge {
    Map(Vec<String>),
    Seq(usize),
}

/// Whether `value` updates the block collection `node` in place.
fn merge_plan(node: &tree::Node, value: &Value) -> Option<Merge> {
    match (&node.kind, value) {
        (
            Kind::Map {
                flow: false, pairs, ..
            },
            Value::Object(map),
        ) if !pairs.is_empty() && !map.is_empty() => Some(Merge::Map(
            pairs
                .iter()
                .map(|pair| scalar::key_string(&pair.key.value))
                .collect(),
        )),
        (Kind::Seq { flow: false, items }, Value::Array(values))
            if !items.is_empty() && !values.is_empty() =>
        {
            Some(Merge::Seq(items.len()))
        }
        _ => None,
    }
}
