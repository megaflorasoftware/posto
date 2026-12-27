//! What a form shows that its document doesn't have: values the schema
//! rejects, and list items without a value yet.
//!
//! The document only ever takes values it can be saved with, so one bad value
//! never keeps the body or the other fields from being saved. What the user
//! typed is held here instead, in place, until it's valid. Paths in a form are
//! the ones the user sees, held items included; [`Form::file_path`] gives the
//! document's.

use super::{key_of, only_shows, update_prop, value_in, Document, Form, FormChange};
use crate::form_model::{field_for, values_at};
use posto_core::document::{EditableDoc, SetOptions};
use posto_core::schema::validate::{field_label, validate_form, validate_value, Errors};
use posto_core::schema::values::{empty_value, new_block, new_object};
use posto_core::schema::{field_applies, is_nothing, list_items};
use posto_core::{Field, PathSegment};
use serde_json::{Map, Value};
use std::cmp::Ordering;

/// Why a value isn't in a document whose format can't take it.
pub(super) const REFUSED: &str = "Posto can't write this here. Use the raw file view";

#[derive(Clone, Debug)]
pub(super) struct Held {
    path: Vec<PathSegment>,
    /// `None` when the user cleared it.
    value: Option<Value>,
    /// The document has no such list item at all.
    item: bool,
    /// Why it isn't in the document. An item without a value yet has nothing
    /// wrong with it.
    error: Option<String>,
}

/// A value the user gave that isn't in the document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unsaved {
    /// The field's path, as errors are keyed.
    pub key: String,
    /// The field's label.
    pub label: String,
    pub error: String,
}

/// An error away from its field, so it has to say which one it's about.
pub fn named_error(label: &str, error: &str) -> String {
    match error.starts_with(label) {
        true => error.to_string(),
        false => format!("{label}: {error}"),
    }
}

/// Whether the key has to be there, if only as `null`.
fn is_expected(field: &Field) -> bool {
    field.required == Some(true) || field.options.empty_as_null == Some(true)
}

fn is_index(segment: Option<&PathSegment>) -> bool {
    matches!(segment, Some(PathSegment::Index(_)))
}

/// Items in a list go in the order they have in it.
fn by_place(a: &Held, b: &Held) -> Ordering {
    let segments = a.path.iter().zip(&b.path);
    segments
        .map(|(a, b)| match (a, b) {
            (PathSegment::Index(a), PathSegment::Index(b)) => a.cmp(b),
            (PathSegment::Key(a), PathSegment::Key(b)) => a.cmp(b),
            (PathSegment::Index(_), _) => Ordering::Less,
            (PathSegment::Key(_), _) => Ordering::Greater,
        })
        .find(|order| order.is_ne())
        .unwrap_or(a.path.len().cmp(&b.path.len()))
}

/// What has to be at `prefix`, which isn't there, before something in it can
/// be: the default the build uses, or an object with what it requires.
fn container(
    fields: &[Field],
    values: &Map<String, Value>,
    prefix: &[PathSegment],
) -> Option<(Field, Value)> {
    let field = field_for(fields, values, prefix).filter(|_| !is_index(prefix.last()))?;
    let value = match &field.options.build_default {
        Some(default) => default.clone(),
        None if field.kind == "object" && !field.is_list() => {
            let mut object = new_object(field);
            // The user is filling in one field, not adding an object.
            object.retain(|key, _| {
                let mut children = field.fields.iter().flatten();
                children.any(|child| child.name == *key && is_expected(child))
            });
            Value::Object(object)
        }
        None => return None,
    };
    let empty = value.as_object().is_some_and(Map::is_empty);
    (!empty).then(|| (field.clone(), value))
}

fn same(written: &Value, value: &Value) -> bool {
    written == value || (value.is_number() && written.as_f64() == value.as_f64())
}

impl Form {
    /// The document edits go to, and where in it the form's values are.
    /// Component props have none.
    fn doc(&self) -> Option<(&EditableDoc, &[PathSegment])> {
        match &self.document {
            Document::Frontmatter { parsed, .. } => Some((&parsed.doc, &[])),
            Document::Data { parsed, entry, .. } => Some((&parsed.doc, &entry.path)),
            Document::Draft { doc, .. } => Some((doc, &[])),
            Document::Props { .. } => None,
        }
    }

    fn doc_mut(&mut self) -> Option<(&mut EditableDoc, &[PathSegment])> {
        match &mut self.document {
            Document::Frontmatter { parsed, .. } => Some((&mut parsed.doc, &[])),
            Document::Data { parsed, entry, .. } => Some((&mut parsed.doc, &entry.path)),
            Document::Draft { doc, .. } => Some((doc, &[])),
            Document::Props { .. } => None,
        }
    }

    /// The document's values, without what's held.
    pub(super) fn file_values(&self) -> Map<String, Value> {
        match self.doc() {
            Some((doc, base)) => values_at(doc, base),
            None => self.values.clone(),
        }
    }

    fn file_value(&self, path: &[PathSegment]) -> Option<Value> {
        let (doc, base) = self.doc()?;
        doc.get(&[base, &self.file_path(path)].concat())
    }

    /// Where an item of the list at `list` is in the document, which lacks the
    /// held ones before it.
    pub(super) fn file_index(&self, list: &[PathSegment], index: usize) -> usize {
        let held = self.held.iter().filter(|held| {
            held.item
                && held.path.split_last().is_some_and(|(last, parent)| {
                    parent == list && matches!(last, PathSegment::Index(at) if *at < index)
                })
        });
        index - held.count()
    }

    pub(super) fn file_path(&self, path: &[PathSegment]) -> Vec<PathSegment> {
        path.iter()
            .enumerate()
            .map(|(depth, segment)| match segment {
                PathSegment::Index(index) => self.file_index(&path[..depth], *index).into(),
                key => key.clone(),
            })
            .collect()
    }

    /// Whether the document lacks the item at `path`.
    pub(super) fn is_held_item(&self, path: &[PathSegment]) -> bool {
        self.held.iter().any(|held| held.item && held.path == path)
    }

    pub(super) fn is_unsaved(&self, path: &[PathSegment]) -> bool {
        self.held
            .iter()
            .any(|held| held.error.is_some() && held.path == path)
    }

    /// The values that aren't in the document, and why.
    pub fn unsaved(&self) -> Vec<Unsaved> {
        self.held
            .iter()
            .filter_map(|held| {
                let error = held.error.clone()?;
                let label = self.field(&held.path);
                Some(Unsaved {
                    key: key_of(&held.path),
                    label: label.map_or_else(
                        || key_of(&held.path),
                        |field| field_label(&field).to_string(),
                    ),
                    error,
                })
            })
            .collect()
    }

    /// Opens the list items that values which aren't in the document are in.
    pub fn open_unsaved(&mut self) {
        let held = self.held.iter().filter(|held| held.error.is_some());
        let paths: Vec<_> = held.map(|held| held.path.clone()).collect();
        for path in paths {
            for (depth, segment) in path.iter().enumerate() {
                if let PathSegment::Index(index) = segment {
                    self.set_item_expanded(&path[..depth], *index, true);
                }
            }
        }
    }

    fn put(&mut self, held: Held) {
        self.held.retain(|other| other.path != held.path);
        self.held.push(held);
        self.held.sort_by(by_place);
    }

    /// Shows an empty item at the end of a list, for the user to fill in.
    pub(super) fn hold_item(&mut self, list: &[PathSegment], index: usize) {
        self.put(Held {
            path: super::joined(list, index),
            value: None,
            item: true,
            error: None,
        });
    }

    /// Takes a value the user gave. Returns what the document has to say at
    /// `path` for it, or `None` when nothing is left to write: the value is
    /// held, or is a new item, which is in the document now.
    pub(super) fn accept(
        &mut self,
        path: &[PathSegment],
        field: Option<&Field>,
        value: Option<Value>,
    ) -> Option<Option<Value>> {
        let object = field.is_some_and(|field| field.kind == "object");
        let item = is_index(path.last()) && !object;
        let new_item = self.is_held_item(path);
        let schema = field.filter(|_| !self.infers_fields());
        let hold = |value, item, error| Held {
            path: path.to_vec(),
            value,
            item,
            error,
        };
        let value = match (value, schema) {
            // An empty item stays in the form for the user to fill in again.
            (None, _) if item => {
                if !new_item {
                    self.before_edit(&path[..path.len() - 1]);
                    let mut at = self.file_path(path);
                    if let (Some(PathSegment::Index(index)), Some((doc, base))) =
                        (at.pop(), self.doc_mut())
                    {
                        doc.remove_item(&[base, &at].concat(), index);
                    }
                }
                self.put(hold(None, true, None));
                return None;
            }
            (None, Some(field)) => {
                if let Some(blank) = self.blank_without(path) {
                    self.held.retain(|held| held.path != path);
                    let at = self.file_path(&blank);
                    if let Some((doc, base)) = self.doc_mut() {
                        doc.delete(&[base, &at].concat());
                    }
                    return None;
                }
                let parent = &path[..path.len() - 1];
                // What isn't there needs nothing, whatever it requires.
                let expected =
                    is_expected(field) && (parent.is_empty() || self.file_value(parent).is_some());
                match empty_value(field).filter(|_| expected) {
                    Some(value) => Some(value),
                    None if self.file_value(path).is_none() => {
                        self.held.retain(|held| held.path != path);
                        return None;
                    }
                    None if expected => {
                        let error = format!("{} is required", field_label(field));
                        self.put(hold(None, false, Some(error)));
                        return None;
                    }
                    None => None,
                }
            }
            (Some(value), Some(field)) if !object && (item || !field.is_list()) => {
                if let Some(error) = validate_value(field, &value) {
                    self.put(hold(Some(value), new_item, Some(error)));
                    return None;
                }
                Some(value)
            }
            (value, _) => value,
        };
        if let (true, Some(value)) = (new_item, &value) {
            self.insert_item(path, field, value);
            return None;
        }
        self.held.retain(|held| held.path != path);
        Some(value)
    }

    /// Puts a held item in the document, where it is in the list.
    fn insert_item(&mut self, path: &[PathSegment], field: Option<&Field>, value: &Value) {
        let Some((PathSegment::Index(index), list)) = path.split_last() else {
            return;
        };
        self.before_edit(list);
        let (index, at) = (self.file_index(list, *index), self.file_path(list));
        self.held.retain(|held| held.path != path);
        if let Some((doc, base)) = self.doc_mut() {
            let list = [base, &at].concat();
            let end = doc.list_len(&list);
            match field {
                Some(field) => doc.push_field(&list, field, value),
                None => doc.push(&list, value),
            }
            if doc.list_len(&list) > end {
                return doc.move_item(&list, end, index);
            }
        }
        self.refuse(path, value, true);
    }

    fn refuse(&mut self, path: &[PathSegment], value: &Value, item: bool) {
        self.put(Held {
            path: path.to_vec(),
            value: Some(value.clone()),
            item,
            error: REFUSED.to_string().into(),
        });
    }

    /// Holds a value the document's format couldn't take, which it refuses
    /// rather than write something else.
    pub(super) fn confirm(&mut self, path: &[PathSegment], value: Option<&Value>) {
        let Some(value) = value.filter(|value| !value.is_array() && !value.is_object()) else {
            return;
        };
        let date = self.field(path).is_some_and(|field| field.kind == "date");
        let kept = match self.file_value(path) {
            // A date can be spelled another way in the document.
            Some(written) => date || same(&written, value),
            None => value.is_null(),
        };
        if !kept {
            self.refuse(path, value, false);
        }
    }

    /// The optional object that has nothing left in it once the value at
    /// `path` is cleared. An object with required fields would otherwise stay
    /// behind, half filled in, with no way to be rid of it.
    fn blank_without(&self, path: &[PathSegment]) -> Option<Vec<PathSegment>> {
        let mut found = None;
        let mut path = path;
        while let Some((PathSegment::Key(leaf), parent)) = path.split_last() {
            let optional =
                |field: &Field| !is_expected(field) && field.options.build_default.is_none();
            let Some(field) = self.field(parent).filter(optional) else {
                break;
            };
            let holds = |held: &Held| {
                held.path.len() > parent.len()
                    && held.path.starts_with(parent)
                    && !held.path.starts_with(path)
            };
            let Some(Value::Object(object)) = self.file_value(parent) else {
                break;
            };
            let new = new_object(&field);
            let blank = object
                .iter()
                .all(|(key, value)| key == leaf || new.get(key) == Some(value));
            // Which kind of block it is was a choice.
            let is_block = field.options.block_key.is_some();
            if is_index(parent.last()) || is_block || !blank || self.held.iter().any(holds) {
                break;
            }
            found = Some(parent.to_vec());
            path = parent;
        }
        found
    }

    /// Gives a block that gets another kind what one of that kind starts with,
    /// for as long as it has nothing else than what the kind before started
    /// with. After that, all of it stays: what the user gave is in the file, and
    /// in the form again with the kind it was for.
    pub(super) fn restart_block(&mut self, path: &[PathSegment], kind: Option<&Value>) {
        let (Some(kind), Some((PathSegment::Key(key), block))) = (kind, path.split_last()) else {
            return;
        };
        let is_block = |field: &Field| field.options.block_key.as_ref() == Some(key);
        let Some(field) = self.field(block).filter(is_block) else {
            return;
        };
        let before = match self.file_value(block) {
            None | Some(Value::Null) => None,
            Some(Value::Object(before)) => Some(before),
            Some(_) => return,
        };
        let is_new = |before: &Map<String, Value>| match before.get(key) {
            Some(kind) => *before == new_block(&field, kind),
            None => before.is_empty(),
        };
        let holds = |held: &Held| held.path != path && held.path.starts_with(block);
        if !before.as_ref().is_none_or(is_new) || self.held.iter().any(holds) {
            return;
        }
        let next = new_block(&field, kind);
        self.before_edit(&block[..block.len() - 1]);
        let at = self.file_path(block);
        let Some((doc, base)) = self.doc_mut() else {
            return;
        };
        let at = [base, &at].concat();
        let Some(before) = before else {
            return doc.set_field(&at, &field, &Value::Object(next));
        };
        let inside = |name: &str| super::joined(&at, name);
        for name in before.keys().filter(|name| !next.contains_key(*name)) {
            doc.delete(&inside(name));
        }
        for (name, value) in &next {
            let mut children = field.fields.iter().flatten();
            let child = children.find(|child| child.name == *name && field_applies(child, &next));
            // Also one that was there: this kind can have a date where the one
            // before had text.
            if let Some(child) = child {
                doc.set_field(&inside(name), child, value);
            }
        }
    }

    /// Makes a list of a single value that stands for one, now that an edit is
    /// `inside` of it, and lets go of `""` where an object belongs.
    pub(super) fn make_lists(&mut self, inside: &[PathSegment]) {
        for end in 1..=inside.len() {
            let prefix = &inside[..end];
            let Some(field) = self.field(prefix).filter(|_| !is_index(prefix.last())) else {
                continue;
            };
            let props = matches!(self.document, Document::Props { .. });
            let value = match props {
                true => value_in(&self.values, prefix).cloned(),
                false => self.file_value(prefix),
            };
            let Some(value) = value.filter(|value| !value.is_null() && !value.is_array()) else {
                continue;
            };
            let items = list_items(&field, &value).filter(|_| field.is_list());
            let at = self.file_path(prefix);
            match (items, self.doc_mut()) {
                (Some(items), Some((doc, base))) => {
                    doc.make_list(&[base, &at].concat(), &items);
                }
                (Some(items), None) => {
                    let items = Value::Array(items.into_owned());
                    update_prop(&mut self.values, prefix, |_| Some(items));
                }
                (None, Some((doc, base))) if is_nothing(&value) => {
                    doc.set(&[base, &at].concat(), &Value::Null, SetOptions::default());
                }
                _ => {}
            }
        }
    }

    /// Makes the lists and objects `inside` that aren't in the document yet.
    pub(super) fn open_containers(&mut self, inside: &[PathSegment]) {
        if self.infers_fields() {
            return;
        }
        let fields = self.fields();
        for end in 1..=inside.len() {
            let prefix = &inside[..end];
            if self
                .file_value(prefix)
                .is_some_and(|value| !value.is_null())
            {
                continue;
            }
            let found = container(&fields, &self.values, prefix);
            let at = self.file_path(prefix);
            if let (Some((field, value)), Some((doc, base))) = (found, self.doc_mut()) {
                doc.set_field(&[base, &at].concat(), &field, &value);
            }
        }
    }

    /// Reads the values again, puts what's held in place, and validates them.
    pub(super) fn refresh(&mut self) {
        let fields = self.fields();
        let mut values = self.file_values();
        for held in &self.held {
            for end in 1..held.path.len() {
                let prefix = &held.path[..end];
                let field = field_for(&fields, &values, prefix);
                match value_in(&values, prefix).filter(|value| !is_nothing(value)) {
                    // What's held goes in the list that this stands for.
                    Some(value) if !value.is_array() && !is_index(prefix.last()) => {
                        let field = field.filter(|field| field.is_list());
                        let items = field.and_then(|field| list_items(field, value));
                        if let Some(items) = items.map(|items| items.into_owned()) {
                            update_prop(&mut values, prefix, |_| Some(items.into()));
                        }
                        continue;
                    }
                    Some(_) => continue,
                    None => {}
                }
                if let Some((_, value)) = container(&fields, &values, prefix) {
                    update_prop(&mut values, prefix, |_| Some(value));
                }
            }
            match held.path.split_last() {
                Some((PathSegment::Index(index), list)) if held.item => {
                    let value = held.value.clone().unwrap_or_default();
                    update_prop(&mut values, list, |items| {
                        let mut items = match items {
                            Some(Value::Array(items)) => items,
                            _ => Vec::new(),
                        };
                        items.insert((*index).min(items.len()), value);
                        Some(Value::Array(items))
                    });
                }
                _ => update_prop(&mut values, &held.path, |_| held.value.clone()),
            }
        }
        // Fields read from the values have nothing to say about them.
        self.errors = match self.infers_fields() {
            true => Errors::default(),
            false => validate_form(&fields, &values),
        };
        self.needs_raw = only_shows(&fields, &values)
            || self
                .held
                .iter()
                .any(|held| held.error.as_deref() == Some(REFUSED));
        self.values = values;
        for held in &self.held {
            if let Some(error) = &held.error {
                self.errors.set(&key_of(&held.path), error.clone());
            }
        }
    }

    /// What's held in a list follows the items when they move.
    pub(super) fn remap_held(
        &mut self,
        list: &[PathSegment],
        remap: impl Fn(usize) -> Option<usize>,
    ) {
        self.held.retain_mut(|held| {
            if held.path.len() <= list.len() || !held.path.starts_with(list) {
                return true;
            }
            let PathSegment::Index(index) = &mut held.path[list.len()] else {
                return true;
            };
            let next = remap(*index);
            next.map(|next| *index = next).is_some()
        });
        self.held.sort_by(by_place);
    }

    /// The document was read again, and had the values `before`. What's held
    /// in a list that changed may belong to another item now, so it goes.
    pub(super) fn keep_held(&mut self, before: &Map<String, Value>) {
        let after = self.file_values();
        self.held.retain(|held| {
            let list = held.path.iter().position(|part| is_index(Some(part)));
            list.is_none_or(|end| {
                value_in(before, &held.path[..end]) == value_in(&after, &held.path[..end])
            })
        });
    }

    /// Tries what's held once more, such as after the schema changed. Returns
    /// a change when some of it is in the document now.
    pub fn retry_unsaved(&mut self) -> Option<FormChange> {
        let before = self.content();
        for held in self.held.clone() {
            if held.error.is_some() {
                self.edit(&held.path, held.value);
            }
        }
        (self.content() != before).then(|| self.change())
    }
}
