//! Edits on plain values: what a text edit has to read back as.

use super::Edit;
use crate::types::PathSegment;
use crate::yaml::EditError;
use serde_json::{Map, Value};

fn child<'v>(value: &'v Value, segment: &PathSegment) -> Option<&'v Value> {
    match (value, segment) {
        (Value::Object(map), PathSegment::Key(key)) => map.get(key),
        (Value::Object(map), PathSegment::Index(index)) => map.get(&index.to_string()),
        (Value::Array(items), PathSegment::Index(index)) => items.get(*index),
        _ => None,
    }
}

fn child_mut<'v>(value: &'v mut Value, segment: &PathSegment) -> Option<&'v mut Value> {
    match (value, segment) {
        (Value::Object(map), PathSegment::Key(key)) => map.get_mut(key),
        (Value::Object(map), PathSegment::Index(index)) => map.get_mut(&index.to_string()),
        (Value::Array(items), PathSegment::Index(index)) => items.get_mut(*index),
        _ => None,
    }
}

pub(crate) fn get<'v>(root: &'v Value, path: &[PathSegment]) -> Option<&'v Value> {
    path.iter().try_fold(root, child)
}

fn get_mut<'v>(root: &'v mut Value, path: &[PathSegment]) -> Option<&'v mut Value> {
    path.iter().try_fold(root, child_mut)
}

/// A path step as an object's key.
pub(super) fn key_text(segment: &PathSegment) -> String {
    match segment {
        PathSegment::Key(key) => key.clone(),
        PathSegment::Index(index) => index.to_string(),
    }
}

/// `value` inside the containers `path` names: lists before an index, maps
/// before a key.
pub(super) fn nest(path: &[PathSegment], value: &Value) -> Result<Value, EditError> {
    path.iter()
        .rev()
        .try_fold(value.clone(), |inner, segment| match segment {
            PathSegment::Key(key) => Ok(Value::Object(Map::from_iter([(key.clone(), inner)]))),
            PathSegment::Index(0) => Ok(Value::Array(vec![inner])),
            PathSegment::Index(_) => Err(EditError::OutOfRange),
        })
}

/// Puts the value at `path` in a list.
pub(crate) fn wrap(root: &mut Value, path: &[PathSegment]) -> Result<(), EditError> {
    let value = get_mut(root, path).ok_or(EditError::NotACollection)?;
    *value = Value::Array(vec![value.take()]);
    Ok(())
}

pub(super) fn apply(root: &mut Value, edit: &Edit) -> Result<(), EditError> {
    match edit {
        Edit::Set { path, value, .. } => {
            let (last, parent) = path.split_last().ok_or(EditError::Unsupported)?;
            match (get_mut(root, parent), last) {
                (Some(Value::Object(map)), segment) => {
                    map.insert(key_text(segment), value.clone());
                }
                (Some(Value::Array(items)), PathSegment::Index(index)) => {
                    *items.get_mut(*index).ok_or(EditError::OutOfRange)? = value.clone();
                }
                _ => return Err(EditError::NotACollection),
            }
        }
        Edit::Delete { path } => {
            let (last, parent) = path.split_last().ok_or(EditError::Unsupported)?;
            match (get_mut(root, parent), last) {
                (Some(Value::Object(map)), segment) => {
                    map.shift_remove(&key_text(segment));
                }
                (Some(Value::Array(items)), PathSegment::Index(index)) if *index < items.len() => {
                    items.remove(*index);
                }
                _ => return Err(EditError::OutOfRange),
            }
        }
        Edit::Push { path, value } => match get_mut(root, path) {
            Some(Value::Array(items)) => items.push(value.clone()),
            _ => return Err(EditError::NotACollection),
        },
        Edit::Move { path, from, to } => match get_mut(root, path) {
            Some(Value::Array(items)) if *from < items.len() && *to < items.len() => {
                let item = items.remove(*from);
                items.insert(*to, item);
            }
            _ => return Err(EditError::OutOfRange),
        },
        Edit::Wrap { path } => wrap(root, path)?,
    }
    Ok(())
}
