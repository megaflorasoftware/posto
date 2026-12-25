//! Editable YAML, TOML and JSON behind one interface, for frontmatter and
//! data files. Edits change only the text of what's edited: comments, key
//! order, quoting and keys the schema doesn't know all stay. An edit that
//! can't be written so that it reads back right isn't made.

mod flow;
pub mod json;
mod plain;
mod toml;

use crate::schema::{missing_value, plain_date_field};
use crate::types::{Field, PathSegment};
use crate::yaml::{EditError, StringStyle, YamlDoc};
use json::JsonDoc;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::sync::LazyLock;
use toml::TomlDoc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DocumentFormat {
    Json,
    #[default]
    Yaml,
    Toml,
}

impl DocumentFormat {
    /// Its name in messages.
    pub fn label(self) -> &'static str {
        match self {
            Self::Json => "JSON",
            Self::Yaml => "YAML",
            Self::Toml => "TOML",
        }
    }
}

/// How [`EditableDoc::set`] writes a value.
#[derive(Clone, Copy, Debug, Default)]
pub struct SetOptions {
    /// The path is a schema `date` field.
    pub date_field: bool,
}

/// ISO date / date-time shapes that YAML 1.1 parsers (js-yaml, which Astro
/// and most SSGs read frontmatter with) resolve to real timestamps when left
/// unquoted. Date-times need seconds; without them YAML keeps a string.
static YAML_TIMESTAMP_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\A\d{4}-\d{2}-\d{2}(?:[Tt ]\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}(?::?\d{2})?)?)?\z",
    )
    .expect("timestamp pattern")
});

/// Whether `value` is a timestamp YAML 1.1 readers would turn into a date.
pub fn is_yaml_timestamp(value: &str) -> bool {
    YAML_TIMESTAMP_RE.is_match(value)
}

/// Whether `value` is a date or date-time in some spelling a framework reads
/// as one, such as Jekyll's `2024-02-01 10:00:00 +0000`.
pub fn is_date_text(value: &str) -> bool {
    static DATE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"\A\d{4}-\d{1,2}-\d{1,2}(?:(?:[Tt]|[ \t]+)\d{1,2}:\d{2}(?::\d{2}(?:\.\d*)?)?(?:[ \t]*(?:Z|[+-]\d{1,2}(?::?\d{2})?))?)?\z",
        )
        .expect("date pattern")
    });
    DATE.is_match(value)
}

/// One change to a document's text.
enum Edit {
    /// The value at `path`, whose container exists.
    Set {
        path: Vec<PathSegment>,
        value: Value,
        date: bool,
    },
    Delete {
        path: Vec<PathSegment>,
    },
    Push {
        path: Vec<PathSegment>,
        value: Value,
    },
    Move {
        path: Vec<PathSegment>,
        from: usize,
        to: usize,
    },
}

/// A document edited by splicing its text.
trait SpliceDoc: Clone {
    fn value(&self) -> Value;
    fn reparse(&self, text: String) -> Option<Self>;
    /// The texts that could be the result, best first.
    fn splice(&self, edit: &Edit) -> Result<Vec<String>, EditError>;

    fn same(actual: &Value, expected: &Value) -> bool {
        actual == expected
    }

    /// Makes an edit if it reads back as what it means.
    fn run(&mut self, edit: Edit) -> Result<(), EditError> {
        let mut expected = self.value();
        plain::apply(&mut expected, &edit)?;
        for text in self.splice(&edit)? {
            if let Some(next) = self.reparse(text) {
                if Self::same(&next.value(), &expected) {
                    *self = next;
                    return Ok(());
                }
            }
        }
        Err(EditError::Unverified)
    }

    /// Writes a value, making the containers on its path. An edit that fails
    /// partway leaves nothing behind.
    fn set(&mut self, path: &[PathSegment], value: &Value, date: bool) -> Result<(), EditError> {
        let before = self.clone();
        let result = self.merge(path, value, date);
        if result.is_err() {
            *self = before;
        }
        result
    }

    fn merge(&mut self, path: &[PathSegment], value: &Value, date: bool) -> Result<(), EditError> {
        let root = self.value();
        // A list of maps can be tables, which nothing else can be put among.
        let all_maps = |items: &[Value]| items.iter().all(Value::is_object);
        let child = |segment: PathSegment| {
            let mut child = path.to_vec();
            child.push(segment);
            child
        };
        match (plain::get(&root, path), value) {
            (Some(current), value) if current == value && !date => Ok(()),
            // What's inside keeps its comments and formatting.
            (Some(Value::Object(old)), Value::Object(new)) => {
                for (key, item) in new {
                    self.merge(&child(key.as_str().into()), item, false)?;
                }
                for key in old.keys().filter(|key| !new.contains_key(*key)) {
                    self.delete(&child(key.as_str().into()))?;
                }
                Ok(())
            }
            (Some(Value::Array(old)), Value::Array(new))
                if !old.is_empty() && (new.is_empty() || all_maps(old) == all_maps(new)) =>
            {
                for (index, item) in new.iter().enumerate() {
                    if index < old.len() {
                        self.merge(&child(index.into()), item, false)?;
                    } else {
                        self.push(path, item)?;
                    }
                }
                for index in (new.len()..old.len()).rev() {
                    self.delete(&child(index.into()))?;
                }
                Ok(())
            }
            (Some(_), value) => self.run(Edit::Set {
                path: path.to_vec(),
                value: value.clone(),
                date,
            }),
            (None, value) => {
                // The deepest step there is, and what goes in it.
                let depth = (0..path.len())
                    .rfind(|depth| plain::get(&root, &path[..*depth]).is_some())
                    .ok_or(EditError::Unsupported)?;
                match (plain::get(&root, &path[..depth]), &path[depth]) {
                    (Some(Value::Array(items)), PathSegment::Index(index)) => {
                        if *index != items.len() {
                            return Err(EditError::OutOfRange);
                        }
                        let value = plain::nest(&path[depth + 1..], value)?;
                        self.push(&path[..depth], &value)
                    }
                    (Some(Value::Object(_)), _) => self.run(Edit::Set {
                        path: path[..=depth].to_vec(),
                        value: plain::nest(&path[depth + 1..], value)?,
                        date: date && depth + 1 == path.len(),
                    }),
                    (Some(Value::Null), _) if depth > 0 => self.run(Edit::Set {
                        path: path[..depth].to_vec(),
                        value: plain::nest(&path[depth..], value)?,
                        date: false,
                    }),
                    _ => Err(EditError::NotACollection),
                }
            }
        }
    }

    fn delete(&mut self, path: &[PathSegment]) -> Result<(), EditError> {
        if path.is_empty() || plain::get(&self.value(), path).is_none() {
            return Ok(());
        }
        self.run(Edit::Delete {
            path: path.to_vec(),
        })
    }

    fn push(&mut self, path: &[PathSegment], value: &Value) -> Result<(), EditError> {
        match plain::get(&self.value(), path) {
            Some(Value::Array(_)) => self.run(Edit::Push {
                path: path.to_vec(),
                value: value.clone(),
            }),
            _ => self.set(path, &Value::Array(vec![value.clone()]), false),
        }
    }

    fn move_item(&mut self, path: &[PathSegment], from: usize, to: usize) -> Result<(), EditError> {
        match plain::get(&self.value(), path) {
            Some(Value::Array(items)) if from != to && from.max(to) < items.len() => {
                self.run(Edit::Move {
                    path: path.to_vec(),
                    from,
                    to,
                })
            }
            _ => Ok(()),
        }
    }
}

/// A document in any of the formats.
#[derive(Clone, Debug)]
// A form holds one document; boxing its biggest variant buys nothing.
#[allow(clippy::large_enum_variant)]
pub enum EditableDoc {
    Yaml(YamlDoc),
    Toml(TomlDoc),
    Json(JsonDoc),
}

impl EditableDoc {
    pub fn parse(source: &str, format: DocumentFormat) -> Self {
        match format {
            DocumentFormat::Yaml => Self::Yaml(YamlDoc::parse(source)),
            DocumentFormat::Toml => Self::Toml(TomlDoc::parse(source)),
            DocumentFormat::Json => Self::Json(JsonDoc::parse(source)),
        }
    }

    /// A document with no fields yet.
    pub fn empty(format: DocumentFormat) -> Self {
        match format {
            DocumentFormat::Yaml => Self::Yaml(YamlDoc::empty_map()),
            DocumentFormat::Toml => Self::Toml(TomlDoc::parse("")),
            DocumentFormat::Json => Self::Json(JsonDoc::parse("{}")),
        }
    }

    pub fn format(&self) -> DocumentFormat {
        match self {
            Self::Yaml(_) => DocumentFormat::Yaml,
            Self::Toml(_) => DocumentFormat::Toml,
            Self::Json(_) => DocumentFormat::Json,
        }
    }

    /// Why the text doesn't parse. Such a document has no values and refuses
    /// edits.
    pub fn error(&self) -> Option<&str> {
        match self {
            Self::Yaml(doc) => doc.error(),
            Self::Toml(doc) => doc.error(),
            Self::Json(doc) => doc.error(),
        }
    }

    /// The document's text as it stands.
    pub fn source(&self) -> &str {
        match self {
            Self::Yaml(doc) => doc.source(),
            Self::Toml(doc) => doc.source(),
            Self::Json(doc) => doc.source(),
        }
    }

    /// The whole document as plain values. Dates are their text.
    pub fn to_value(&self) -> Value {
        match self {
            Self::Yaml(doc) => doc.to_value(),
            Self::Toml(doc) => doc.to_value(),
            Self::Json(doc) => doc.to_value(),
        }
    }

    /// The document's fields; empty for anything but a map.
    pub fn plain_values(&self) -> Map<String, Value> {
        match self.to_value() {
            Value::Object(values) => values,
            _ => Map::new(),
        }
    }

    /// `None` when absent; `Some(Null)` for an explicit null.
    pub fn get(&self, path: &[PathSegment]) -> Option<Value> {
        match self {
            Self::Yaml(doc) => doc.get(path),
            _ => plain::get(&self.to_value(), path).cloned(),
        }
    }

    /// Whether the document has no fields. Comments don't count.
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Yaml(doc) => doc.error().is_none() && doc.is_empty(),
            _ => self.error().is_none() && self.plain_values().is_empty(),
        }
    }

    /// Number of items in the list at `path` (0 when absent or not a list).
    pub fn list_len(&self, path: &[PathSegment]) -> usize {
        match self.get(path) {
            Some(Value::Array(items)) => items.len(),
            _ => 0,
        }
    }

    /// Writes a value at `path`.
    ///
    /// A date keeps the kind it had: a plain YAML or TOML date stays one, and
    /// a quoted one stays text. A new value is a date when `date_field` marks
    /// a schema `date` field and the text is one the format can hold, so
    /// date-typed collection schemas (Astro's zod `z.date()`) receive a real
    /// date. Any other string is quoted, so it isn't reread as a number,
    /// boolean or date.
    pub fn set(&mut self, path: &[PathSegment], value: &Value, options: SetOptions) {
        let current = self.get(path);
        let was_date = current
            .as_ref()
            .and_then(Value::as_str)
            .is_some_and(is_date_text);
        // Refused edits leave the document as it was.
        let _ = match self {
            Self::Yaml(doc) => {
                let plain = value.as_str().is_some_and(|text| {
                    if was_date {
                        is_date_text(text) && doc.is_plain(path)
                    } else {
                        options.date_field && is_yaml_timestamp(text)
                    }
                });
                let style = if plain {
                    StringStyle::Plain
                } else {
                    StringStyle::DoubleQuoted
                };
                doc.try_set(path, value, style)
            }
            Self::Toml(doc) => {
                let wanted = doc.is_date(path) || (options.date_field && !was_date);
                let date = value.as_str().filter(|_| wanted).and_then(toml::date_text);
                match (date, value) {
                    (Some(date), _) => doc.set(path, &Value::String(date), true),
                    (None, Value::Null) => doc.delete(path),
                    (None, value) => doc.set(path, &toml::without_nulls(value), false),
                }
            }
            Self::Json(doc) => doc.set(path, value, false),
        };
    }

    /// Writes a field's value: like [`EditableDoc::set`], with the dates in
    /// it, however deep, written as dates.
    pub fn set_field(&mut self, path: &[PathSegment], field: &Field, value: &Value) {
        let options = SetOptions {
            date_field: plain_date_field(Some(field)),
        };
        self.set(path, value, options);
        self.set_nested_dates(path, field, value);
    }

    /// Adds an item to a list field, with the dates in it written as dates.
    pub fn push_field(&mut self, path: &[PathSegment], field: &Field, item: &Value) {
        let mut added = path.to_vec();
        added.push(self.list_len(path).into());
        self.push(path, item);
        self.set_nested_dates(&added, field, item);
    }

    fn set_nested_dates(&mut self, path: &[PathSegment], field: &Field, value: &Value) {
        let child = |segment: PathSegment| {
            let mut child = path.to_vec();
            child.push(segment);
            child
        };
        match value {
            Value::Array(items) if field.is_list() => {
                for (index, item) in items.iter().enumerate() {
                    self.set_nested_dates(&child(index.into()), field, item);
                }
            }
            Value::Object(map) => {
                for field in field.fields.iter().flatten() {
                    if let Some(item) = map.get(&field.name) {
                        self.set_nested_dates(&child(field.name.as_str().into()), field, item);
                    }
                }
            }
            Value::String(text) if plain_date_field(Some(field)) => {
                self.set_date(path, text);
            }
            _ => {}
        }
    }

    /// Makes the text at `path` a date, if it can be one.
    fn set_date(&mut self, path: &[PathSegment], text: &str) {
        let _ = match self {
            Self::Yaml(doc) if is_yaml_timestamp(text) && !doc.is_plain(path) => {
                doc.try_set(path, &Value::String(text.to_string()), StringStyle::Plain)
            }
            Self::Toml(doc) if !doc.is_date(path) => match toml::date_text(text) {
                Some(date) => doc.set(path, &Value::String(date), true),
                None => Ok(()),
            },
            _ => Ok(()),
        };
    }

    /// Removes a key, or an item of a list.
    pub fn delete(&mut self, path: &[PathSegment]) {
        let _ = match self {
            Self::Yaml(doc) => doc.try_delete(path),
            Self::Toml(doc) => doc.delete(path),
            Self::Json(doc) => doc.delete(path),
        };
    }

    /// Adds to the list at `path`, making it when it's missing.
    pub fn push(&mut self, path: &[PathSegment], value: &Value) {
        let _ = match self {
            Self::Yaml(doc) => doc.try_push(path, value, StringStyle::DoubleQuoted),
            Self::Toml(doc) => doc.push(path, &toml::without_nulls(value)),
            Self::Json(doc) => doc.push(path, value),
        };
    }

    pub fn remove_item(&mut self, path: &[PathSegment], index: usize) {
        if let Self::Yaml(doc) = self {
            let _ = doc.try_remove_item(path, index);
        } else if index < self.list_len(path) {
            let mut item = path.to_vec();
            item.push(index.into());
            self.delete(&item);
        }
    }

    /// Moves an item; whole items move, so their comments go along.
    pub fn move_item(&mut self, path: &[PathSegment], from: usize, to: usize) {
        let _ = match self {
            Self::Yaml(doc) => doc.try_move_item(path, from, to),
            Self::Toml(doc) => SpliceDoc::move_item(doc, path, from, to),
            Self::Json(doc) => SpliceDoc::move_item(doc, path, from, to),
        };
    }

    /// Writes schema defaults for absent keys, recursing into present objects
    /// that aren't lists. Forms run this on the first real edit, so opening a
    /// file never changes it.
    pub fn materialize_defaults(&mut self, fields: &[Field], base: &[PathSegment]) {
        let record = match self.get(base) {
            Some(Value::Object(record)) => record,
            _ => Map::new(),
        };
        for field in fields.iter().filter(|field| field.name != "body") {
            let mut path = base.to_vec();
            path.push(field.name.as_str().into());
            if self.get(&path).is_none() {
                if let Some(value) = missing_value(field, &record) {
                    self.set_field(&path, field, &value);
                }
            } else if field.kind == "object" && !field.is_list() {
                if let Some(children) = &field.fields {
                    self.materialize_defaults(children, &path);
                }
            }
        }
    }

    /// Non-empty top-level scalars as the sidebar shows and sorts them, in
    /// document order. Maps, lists and nulls are left out.
    pub fn scalars(&self) -> Vec<(String, String)> {
        self.plain_values()
            .into_iter()
            .filter_map(|(key, value)| {
                let text = match &value {
                    // JavaScript's `trim` also takes the byte order mark.
                    Value::String(text) => text
                        .chars()
                        .any(|c| !c.is_whitespace() && c != '\u{feff}')
                        .then(|| text.clone())?,
                    Value::Number(_) => self
                        .leading_zero_integer(&key)
                        .unwrap_or_else(|| crate::js::scalar_string(&value)),
                    Value::Bool(_) => crate::js::scalar_string(&value),
                    _ => return None,
                };
                Some((key, text))
            })
            .collect()
    }

    /// `007` as written: YAML reads a number, but it's meant as an ID.
    fn leading_zero_integer(&self, key: &str) -> Option<String> {
        let Self::Yaml(doc) = self else { return None };
        let source = doc.scalar_source(&[key.into()])?;
        let digits = source.strip_prefix(['+', '-']).unwrap_or(&source);
        let leading_zero = digits.len() > 1
            && digits.starts_with('0')
            && digits.bytes().all(|byte| byte.is_ascii_digit());
        leading_zero.then_some(source)
    }
}
