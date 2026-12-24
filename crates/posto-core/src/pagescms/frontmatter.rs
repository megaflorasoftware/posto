//! Frontmatter round-tripping, ported from
//! `packages/core/src/pagescms/frontmatter.ts`. Edits go through the retained
//! YAML document so comments, key order, quoting style, and keys the schema
//! doesn't know about all survive a form edit.

use crate::types::PathSegment;
use crate::yaml::{StringStyle, YamlDoc};
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

#[derive(Clone, Debug)]
pub struct ParsedFile {
    pub doc: YamlDoc,
    pub body: String,
    pub had_frontmatter: bool,
    /// Set when a frontmatter block exists but is not valid YAML.
    pub error: Option<String>,
    /// The file's frontmatter fences used CRLF. The TypeScript always writes
    /// `---\n`; keeping CRLF avoids mixing line endings in a CRLF file.
    pub crlf: bool,
}

impl ParsedFile {
    /// A file with no frontmatter yet (`{ doc: new Document({}), body }`).
    pub fn new(body: impl Into<String>) -> Self {
        Self {
            doc: YamlDoc::empty_map(),
            body: body.into(),
            had_frontmatter: false,
            error: None,
            crlf: false,
        }
    }
}

static FRONTMATTER_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A---\r?\n((?s:.)*?)\r?\n?---(\r?\n|\z)").expect("frontmatter pattern")
});

/// ISO date / date-time shapes that YAML 1.1 parsers (js-yaml, which Astro
/// and most SSGs read frontmatter with) resolve to real timestamps when left
/// unquoted. Date-times need seconds — without them YAML keeps a string.
static YAML_TIMESTAMP_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\A\d{4}-\d{2}-\d{2}(?:[Tt ]\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}(?::?\d{2})?)?)?\z",
    )
    .expect("timestamp pattern")
});

pub fn parse_file(content: &str) -> ParsedFile {
    let Some(captures) = FRONTMATTER_RE.captures(content) else {
        return ParsedFile::new(content);
    };
    let whole = captures.get(0).map_or(0, |m| m.end());
    let yaml = captures.get(1).map_or("", |m| m.as_str());
    let crlf = content.starts_with("---\r\n");
    let doc = if crlf {
        YamlDoc::parse(yaml).in_crlf_file()
    } else {
        YamlDoc::parse(yaml)
    };
    let error = doc.error().map(str::to_string);
    ParsedFile {
        doc,
        body: content[whole..].to_string(),
        had_frontmatter: true,
        error,
        crlf,
    }
}

pub fn serialize_file(parsed: &ParsedFile) -> String {
    let empty = parsed.doc.error().is_none() && parsed.doc.is_empty();
    if !parsed.had_frontmatter && empty {
        return parsed.body.clone();
    }
    let newline = if parsed.crlf { "\r\n" } else { "\n" };
    // An empty document writes nothing, unless comments are all it has: the
    // TypeScript drops those, but they are the user's.
    let keeps_comments = parsed
        .doc
        .source()
        .lines()
        .any(|line| line.trim_start().starts_with('#'));
    let yaml = if empty && !keeps_comments {
        String::new()
    } else if empty {
        let mut text = parsed.doc.source().to_string();
        if !text.ends_with('\n') {
            text.push_str(newline);
        }
        text
    } else {
        // An unparsable block is written back exactly as it was read; the
        // document refuses edits until it parses.
        parsed.doc.to_yaml()
    };
    format!("---{newline}{yaml}---{newline}{}", parsed.body)
}

pub fn get_value(doc: &YamlDoc, path: &[PathSegment]) -> Option<Value> {
    doc.get(path)
}

/// Options for [`set_value`].
#[derive(Clone, Copy, Debug, Default)]
pub struct SetOptions {
    /// The path is a schema `date` field.
    pub date_field: bool,
}

/// Whether `value` is a timestamp YAML 1.1 readers would turn into a date.
pub fn is_yaml_timestamp(value: &str) -> bool {
    YAML_TIMESTAMP_RE.is_match(value)
}

/// Writes a value at `path`. Strings are double-quoted, so saved strings
/// aren't reparsed as YAML numbers, booleans or dates — except when
/// `date_field` marks a schema `date` field and the value is a well-formed
/// timestamp: those stay plain, so date-typed collection schemas (Astro's zod
/// `z.date()`) receive a real date, not a string.
pub fn set_value(doc: &mut YamlDoc, path: &[PathSegment], value: &Value, options: SetOptions) {
    let plain_date = options.date_field && value.as_str().is_some_and(is_yaml_timestamp);
    let style = if plain_date {
        StringStyle::Plain
    } else {
        StringStyle::DoubleQuoted
    };
    doc.set(path, value, style);
}

pub fn delete_value(doc: &mut YamlDoc, path: &[PathSegment]) {
    doc.delete(path);
}

/// Number of items in the list at `path` (0 when absent or not a list).
pub fn list_length(doc: &YamlDoc, path: &[PathSegment]) -> usize {
    doc.list_len(path).unwrap_or(0)
}

pub fn append_list_item(doc: &mut YamlDoc, path: &[PathSegment], value: &Value) {
    doc.push(path, value, StringStyle::DoubleQuoted);
}

pub fn remove_list_item(doc: &mut YamlDoc, path: &[PathSegment], index: usize) {
    doc.remove_item(path, index);
}

/// Moves an item; whole items move, so their comments go along.
pub fn move_list_item(doc: &mut YamlDoc, path: &[PathSegment], from: usize, to: usize) {
    doc.move_item(path, from, to);
}
