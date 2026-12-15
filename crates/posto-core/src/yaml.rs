//! YAML documents that keep comments, key order and quoting across edits: the
//! part of the npm `yaml` package's `Document` that Posto uses.

use crate::types::PathSegment;
use serde_json::Value;

/// Parses YAML 1.2 (core schema) into plain values, like `YAML.parse`.
pub fn parse_value(_source: &str) -> Result<Value, String> {
    todo!("posto-core documents")
}

/// How strings in a written value are styled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StringStyle {
    /// Every string value is double-quoted; map keys stay plain.
    DoubleQuoted,
    Plain,
}

/// An editable document. Parsing never fails: `error` holds the first problem.
#[derive(Clone, Debug)]
pub struct YamlDoc {
    _private: (),
}

impl YamlDoc {
    pub fn empty_map() -> Self {
        todo!()
    }
    pub fn parse(_source: &str) -> Self {
        todo!()
    }
    pub fn error(&self) -> Option<&str> {
        todo!()
    }
    /// The whole document as plain values (`toJS`).
    pub fn to_value(&self) -> Value {
        todo!()
    }
    /// `None` when absent; `Some(Null)` for an explicit null.
    pub fn get(&self, _path: &[PathSegment]) -> Option<Value> {
        todo!()
    }
    /// A scalar's source text, e.g. `007`.
    pub fn scalar_source(&self, _path: &[PathSegment]) -> Option<String> {
        todo!()
    }
    pub fn set(&mut self, _path: &[PathSegment], _value: &Value, _style: StringStyle) {
        todo!()
    }
    pub fn delete(&mut self, _path: &[PathSegment]) {
        todo!()
    }
    pub fn list_len(&self, _path: &[PathSegment]) -> Option<usize> {
        todo!()
    }
    pub fn push(&mut self, _path: &[PathSegment], _value: &Value, _style: StringStyle) {
        todo!()
    }
    pub fn remove_item(&mut self, _path: &[PathSegment], _index: usize) {
        todo!()
    }
    /// Moves an item with its comments.
    pub fn move_item(&mut self, _path: &[PathSegment], _from: usize, _to: usize) {
        todo!()
    }
    pub fn is_empty(&self) -> bool {
        todo!()
    }
    /// `toString({ lineWidth: 0 })`.
    pub fn to_yaml(&self) -> String {
        todo!()
    }
}
