//! JSON documents. Values read as JavaScript reads them: keys in JavaScript
//! object order and numbers as doubles. Edits are text splices, so everything
//! else keeps its formatting, order and digits.

use super::flow::{self, Entry, Flow, Padding};
use super::plain::key_text;
use super::{Edit, SpliceDoc};
use crate::js::number_string;
use crate::types::PathSegment;
use crate::yaml::{js_value, EditError};
use serde_json::Value;
use std::ops::Range;

#[derive(Clone, Debug, Default)]
pub struct JsonDoc {
    text: String,
    value: Value,
    root: Node,
    error: Option<String>,
}

#[derive(Clone, Debug, Default)]
struct Node {
    span: Range<usize>,
    kind: Kind,
}

#[derive(Clone, Debug, Default)]
enum Kind {
    #[default]
    Scalar,
    Array(Vec<Node>),
    Object(Vec<Member>),
}

#[derive(Clone, Debug)]
struct Member {
    key: String,
    key_span: Range<usize>,
    value: Node,
}

impl JsonDoc {
    pub fn parse(source: &str) -> Self {
        match serde_json::from_str::<Value>(source) {
            Ok(value) => Self {
                text: source.to_string(),
                value: js_value(&value),
                root: Scanner {
                    text: source,
                    at: 0,
                }
                .node(),
                error: None,
            },
            Err(error) => Self {
                text: source.to_string(),
                error: Some(capitalize(&error.to_string())),
                ..Self::default()
            },
        }
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn source(&self) -> &str {
        &self.text
    }

    pub fn to_value(&self) -> Value {
        self.value.clone()
    }

    fn newline(&self) -> &'static str {
        if self.text.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        }
    }

    fn locate(&self, path: &[PathSegment]) -> Option<&Node> {
        path.iter()
            .try_fold(&self.root, |node, segment| match (&node.kind, segment) {
                (Kind::Array(items), PathSegment::Index(index)) => items.get(*index),
                // A repeated key's last value is the one that counts.
                (Kind::Object(members), segment) => {
                    let key = key_text(segment);
                    let member = members.iter().rfind(|member| member.key == key)?;
                    Some(&member.value)
                }
                _ => None,
            })
    }

    /// The white space the line around `at` starts with.
    fn indent_at(&self, at: usize) -> &str {
        let line = &self.text[self.text[..at].rfind('\n').map_or(0, |at| at + 1)..];
        &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
    }

    /// One level of indentation, or `None` for a document on one line.
    fn indent_unit(&self) -> Option<&str> {
        if !self.text.trim().contains('\n') {
            return (self.text.trim() == "{}").then_some("  ");
        }
        let first = match &self.root.kind {
            Kind::Object(members) => members.first().map(|member| member.key_span.start),
            Kind::Array(items) => items.first().map(|item| item.span.start),
            Kind::Scalar => None,
        };
        let unit = first.map_or("", |at| self.indent_at(at));
        Some(if unit.is_empty() { "  " } else { unit })
    }

    fn render(&self, value: &Value, indent: &str) -> String {
        let mut out = String::new();
        match self.indent_unit() {
            Some(unit) => write(
                &mut out,
                value,
                &format!("{}{indent}", self.newline()),
                unit,
            ),
            None => out = compact(value),
        }
        out
    }

    fn flow(node: &Node) -> Option<Flow> {
        let entries = match &node.kind {
            Kind::Scalar => return None,
            Kind::Array(items) => items.iter().map(|item| item.span.clone()).collect(),
            Kind::Object(members) => members
                .iter()
                .map(|member| member.key_span.start..member.value.span.end)
                .collect(),
        };
        Some(Flow {
            inside: node.span.start + 1..node.span.end - 1,
            entries,
        })
    }

    fn edit_flow(
        &self,
        node: &Node,
        edit: impl FnOnce(&mut Vec<Entry>),
    ) -> Result<String, EditError> {
        let flow = Self::flow(node).ok_or(EditError::NotACollection)?;
        let end = format!("{}{}", self.newline(), self.indent_at(node.span.start));
        let padding = match self.indent_unit() {
            Some(unit) => Padding {
                lead: format!("{end}{unit}"),
                end,
            },
            None => Padding {
                lead: String::new(),
                end: String::new(),
            },
        };
        Ok(flow::edit(
            &self.text,
            &flow,
            &padding,
            self.newline(),
            edit,
        ))
    }

    /// The indentation of an entry added to a list or object.
    fn entry_indent(&self, node: &Node) -> String {
        let own = self.indent_at(node.span.start);
        match Self::flow(node).and_then(|flow| flow.entries.last().cloned()) {
            Some(last) => self.indent_at(last.start).to_string(),
            None => format!("{own}{}", self.indent_unit().unwrap_or_default()),
        }
    }
}

impl SpliceDoc for JsonDoc {
    fn value(&self) -> Value {
        self.to_value()
    }

    fn reparse(&self, text: String) -> Option<Self> {
        Some(Self::parse(&text)).filter(|doc| doc.error.is_none())
    }

    fn splice(&self, edit: &Edit) -> Result<Vec<String>, EditError> {
        let find = |path: &[PathSegment]| self.locate(path).ok_or(EditError::NotACollection);
        let text = match edit {
            Edit::Set { path, value, .. } => match self.locate(path) {
                Some(node) => {
                    let mut text = self.text.clone();
                    let indent = self.indent_at(node.span.start);
                    text.replace_range(node.span.clone(), &self.render(value, indent));
                    text
                }
                None => {
                    let (key, parent) = path.split_last().ok_or(EditError::Unsupported)?;
                    let parent = find(parent)?;
                    let mut entry = String::new();
                    string(&mut entry, &key_text(key));
                    // Written `"key":value` where the others are.
                    let colon = match &parent.kind {
                        Kind::Object(members) => members
                            .last()
                            .map(|last| &self.text[last.key_span.end..last.value.span.start]),
                        _ => return Err(EditError::NotACollection),
                    };
                    entry.push_str(colon.filter(|colon| !colon.contains('\n')).unwrap_or(": "));
                    entry.push_str(&self.render(value, &self.entry_indent(parent)));
                    self.edit_flow(parent, |entries| entries.push(Entry::new(entry)))?
                }
            },
            Edit::Delete { path } => {
                let (last, parent) = path.split_last().ok_or(EditError::Unsupported)?;
                let parent = find(parent)?;
                self.edit_flow(parent, |entries| match (&parent.kind, last) {
                    (Kind::Array(_), PathSegment::Index(index)) => {
                        entries.remove(*index);
                    }
                    (Kind::Object(members), segment) => {
                        let key = key_text(segment);
                        let mut members = members.iter();
                        entries.retain(|_| members.next().is_none_or(|member| member.key != key));
                    }
                    _ => {}
                })?
            }
            Edit::Push { path, value } => {
                let list = find(path)?;
                let item = self.render(value, &self.entry_indent(list));
                self.edit_flow(list, |entries| entries.push(Entry::new(item)))?
            }
            Edit::Move { path, from, to } => self.edit_flow(find(path)?, |entries| {
                let entry = entries.remove(*from);
                entries.insert(*to, entry);
            })?,
            Edit::Wrap { path } => {
                let span = find(path)?.span.clone();
                let mut text = self.text.clone();
                text.replace_range(span.clone(), &format!("[{}]", &self.text[span]));
                text
            }
        };
        Ok(vec![text])
    }
}

/// Finds where each value is in text already known to be valid JSON.
struct Scanner<'a> {
    text: &'a str,
    at: usize,
}

impl Scanner<'_> {
    fn peek(&mut self) -> u8 {
        let bytes = self.text.as_bytes();
        while bytes.get(self.at).is_some_and(u8::is_ascii_whitespace) {
            self.at += 1;
        }
        bytes.get(self.at).copied().unwrap_or_default()
    }

    fn string(&mut self) -> Range<usize> {
        self.peek();
        let start = self.at;
        self.at += 1;
        let bytes = self.text.as_bytes();
        while bytes.get(self.at).is_some_and(|byte| *byte != b'"') {
            self.at += if bytes[self.at] == b'\\' { 2 } else { 1 };
        }
        self.at += 1;
        start..self.at
    }

    fn node(&mut self) -> Node {
        let first = self.peek();
        let start = self.at;
        let kind = match first {
            b'[' | b'{' => {
                self.at += 1;
                let close = first + 2;
                let mut items = Vec::new();
                let mut members = Vec::new();
                while !matches!(self.peek(), 0) && self.peek() != close {
                    if first == b'{' {
                        let key_span = self.string();
                        self.peek();
                        self.at += 1;
                        members.push(Member {
                            key: serde_json::from_str(&self.text[key_span.clone()])
                                .unwrap_or_default(),
                            key_span,
                            value: self.node(),
                        });
                    } else {
                        items.push(self.node());
                    }
                    if self.peek() == b',' {
                        self.at += 1;
                    }
                }
                self.at += 1;
                if first == b'{' {
                    Kind::Object(members)
                } else {
                    Kind::Array(items)
                }
            }
            b'"' => {
                self.string();
                Kind::Scalar
            }
            _ => {
                let rest = &self.text[self.at..];
                self.at += rest
                    .find(|c: char| c.is_ascii_whitespace() || ",]}".contains(c))
                    .unwrap_or(rest.len());
                Kind::Scalar
            }
        };
        Node {
            span: start..self.at,
            kind,
        }
    }
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// `JSON.stringify(value, null, 2)`.
pub fn stringify(value: &Value) -> String {
    let mut out = String::new();
    write(&mut out, value, "\n", "  ");
    out
}

fn scalar(out: &mut String, value: &Value) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(value) => out.push_str(if *value { "true" } else { "false" }),
        Value::Number(number) => {
            let double = number.as_f64().unwrap_or(f64::NAN);
            if double.is_finite() {
                out.push_str(&number_string(double));
            } else {
                out.push_str("null");
            }
        }
        Value::String(text) => string(out, text),
        Value::Array(_) => out.push_str("[]"),
        Value::Object(_) => out.push_str("{}"),
    }
}

/// Writes a value whose own line starts with `line`, a line break and the
/// line's indentation.
fn write(out: &mut String, value: &Value, line: &str, unit: &str) {
    let inner = format!("{line}{unit}");
    match value {
        Value::Array(items) if !items.is_empty() => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(&inner);
                write(out, item, &inner, unit);
            }
            out.push_str(line);
            out.push(']');
        }
        Value::Object(map) if !map.is_empty() => {
            out.push('{');
            for (index, (key, item)) in map.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(&inner);
                string(out, key);
                out.push_str(": ");
                write(out, item, &inner, unit);
            }
            out.push_str(line);
            out.push('}');
        }
        other => scalar(out, other),
    }
}

/// A value on one line.
fn compact(value: &Value) -> String {
    let mut out = String::new();
    match value {
        Value::Array(items) => {
            let items: Vec<String> = items.iter().map(compact).collect();
            out = format!("[{}]", items.join(", "));
        }
        Value::Object(map) => {
            let members: Vec<String> = map
                .iter()
                .map(|(key, item)| {
                    let mut member = String::new();
                    string(&mut member, key);
                    format!("{member}: {}", compact(item))
                })
                .collect();
            out = format!("{{{}}}", members.join(", "));
        }
        other => scalar(&mut out, other),
    }
    out
}

fn string(out: &mut String, text: &str) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}
