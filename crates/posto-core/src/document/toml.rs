//! TOML documents. `toml_edit` parses and says where everything is; edits are
//! text splices, so comments, order, dotted keys, inline tables and line
//! breaks elsewhere stay as they are. TOML has no null: one is left out.

use super::flow::{self, Entry, Flow, Padding};
use super::plain::{self, key_text};
use super::{Edit, SpliceDoc};
use crate::types::PathSegment;
use crate::yaml::{js_value, EditError};
use serde_json::{Map, Number, Value};
use std::ops::Range;
use toml_edit::{
    Array, ArrayOfTables, Datetime, Document, InlineTable, Item, Key, Table, TableLike,
};

#[derive(Clone, Debug)]
pub struct TomlDoc {
    text: String,
    tree: Document<String>,
    error: Option<String>,
}

/// What a path leads to.
#[derive(Clone, Copy)]
enum Node<'a> {
    Table(&'a Table),
    Tables(&'a ArrayOfTables),
    Value(&'a toml_edit::Value),
}

impl<'a> Node<'a> {
    fn of(item: &'a Item) -> Option<Self> {
        match item {
            Item::None => None,
            Item::Table(table) => Some(Self::Table(table)),
            Item::ArrayOfTables(tables) => Some(Self::Tables(tables)),
            Item::Value(value) => Some(Self::Value(value)),
        }
    }

    fn child(self, segment: &PathSegment) -> Option<Self> {
        match (self, segment) {
            (Self::Table(table), segment) => Self::of(table.get(&key_text(segment))?),
            (Self::Tables(tables), PathSegment::Index(index)) => {
                tables.get(*index).map(Self::Table)
            }
            (Self::Value(toml_edit::Value::Array(items)), PathSegment::Index(index)) => {
                items.get(*index).map(Self::Value)
            }
            (Self::Value(toml_edit::Value::InlineTable(table)), segment) => {
                table.get(&key_text(segment)).map(Self::Value)
            }
            _ => None,
        }
    }
}

/// A `[table]` or one of `[[tables]]`, with the comment above it.
struct Section {
    path: Vec<PathSegment>,
    start: usize,
    /// After its last value's line.
    values_end: usize,
    /// Where the next one starts.
    end: usize,
}

fn owned(keys: &[&Key]) -> Vec<PathSegment> {
    keys.iter()
        .map(|key| PathSegment::Key(key.get().to_string()))
        .collect()
}

fn joined(path: &[PathSegment], rest: &[PathSegment]) -> Vec<PathSegment> {
    [path, rest].concat()
}

/// `a.b` with quotes where a key needs them. List indices aren't written.
fn dotted(path: &[PathSegment]) -> String {
    path.iter()
        .filter_map(|segment| match segment {
            PathSegment::Key(key) => Some(Key::new(key).to_string()),
            PathSegment::Index(_) => None,
        })
        .collect::<Vec<_>>()
        .join(".")
}

fn span(range: Option<Range<usize>>) -> Result<Range<usize>, EditError> {
    range.ok_or(EditError::Unsupported)
}

/// Where a `key = value` is, from the last part of its key to its value's end.
/// `a.x` and `a.y` share an `a`, so the rest of the key isn't known.
fn pair_span(keys: &[&Key], value: &toml_edit::Value) -> Result<Range<usize>, EditError> {
    let key = span(keys.last().and_then(|key| key.span()))?;
    Ok(key.start..span(value.span())?.end)
}

/// Where the next entry between brackets starts in `gap`, past the comma and
/// comments before it.
fn entry_start(gap: &str) -> usize {
    let mut comment = false;
    gap.find(|c: char| {
        match c {
            '#' => comment = true,
            '\n' => comment = false,
            _ => {}
        }
        !comment && !c.is_whitespace() && c != ','
    })
    .unwrap_or(gap.len())
}

/// Whether `value` is written as `[[tables]]`.
fn as_tables(value: &Value) -> bool {
    matches!(value, Value::Array(items) if !items.is_empty() && items.iter().all(Value::is_object))
}

impl TomlDoc {
    pub fn parse(source: &str) -> Self {
        let (tree, error) = match source.parse::<Document<String>>() {
            Ok(tree) => (tree, None),
            Err(error) => (
                "".parse().expect("empty TOML"),
                Some(error.to_string().trim_end().to_string()),
            ),
        };
        Self {
            text: source.to_string(),
            tree,
            error,
        }
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn source(&self) -> &str {
        &self.text
    }

    pub fn to_value(&self) -> Value {
        if self.error.is_some() {
            return Value::Null;
        }
        js_value(&table_value(self.tree.as_table(), &self.text))
    }

    fn newline(&self) -> &'static str {
        if self.text.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        }
    }

    fn locate(&self, path: &[PathSegment]) -> Option<Node<'_>> {
        path.iter()
            .try_fold(Node::Table(self.tree.as_table()), Node::child)
    }

    /// Whether the value at `path` is a date, as opposed to text.
    pub fn is_date(&self, path: &[PathSegment]) -> bool {
        matches!(
            self.locate(path),
            Some(Node::Value(toml_edit::Value::Datetime(_)))
        )
    }

    fn line_start(&self, at: usize) -> usize {
        self.text[..at].rfind('\n').map_or(0, |at| at + 1)
    }

    fn line_end(&self, at: usize) -> usize {
        self.text[at..]
            .find('\n')
            .map_or(self.text.len(), |end| at + end + 1)
    }

    /// Every table with a header, in the order they're written.
    fn sections(&self) -> Result<Vec<Section>, EditError> {
        fn walk<'a>(
            table: &'a Table,
            path: Vec<PathSegment>,
            out: &mut Vec<(Vec<PathSegment>, &'a Table)>,
        ) {
            if !path.is_empty() && !table.is_implicit() && !table.is_dotted() {
                out.push((path.clone(), table));
            }
            for (key, item) in table.iter() {
                let path = joined(&path, &[key.into()]);
                match item {
                    Item::Table(table) => walk(table, path, out),
                    Item::ArrayOfTables(tables) => {
                        for (index, table) in tables.iter().enumerate() {
                            walk(table, joined(&path, &[index.into()]), out);
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut tables = Vec::new();
        walk(self.tree.as_table(), Vec::new(), &mut tables);
        let mut sections = tables
            .into_iter()
            .map(|(path, table)| {
                let header = span(table.span())?;
                let mut values_end = header.end;
                for (keys, value) in table.get_values() {
                    values_end = values_end.max(pair_span(&keys, value)?.end);
                }
                let mut start = self.line_start(header.start);
                while start > 0 {
                    let above = self.line_start(start - 1);
                    if !self.text[above..start].trim_start().starts_with('#') {
                        break;
                    }
                    start = above;
                }
                Ok(Section {
                    path,
                    start,
                    values_end: self.line_end(values_end),
                    end: self.text.len(),
                })
            })
            .collect::<Result<Vec<_>, EditError>>()?;
        sections.sort_by_key(|section| section.start);
        for index in 1..sections.len() {
            sections[index - 1].end = sections[index].start;
        }
        Ok(sections)
    }

    /// `text` with a whole line put in at the start of one.
    fn insert_line(&self, at: usize, line: &str) -> String {
        let (before, after) = self.text.split_at(at);
        let newline = self.newline();
        let gap = if before.is_empty() || before.ends_with('\n') {
            ""
        } else {
            newline
        };
        format!("{before}{gap}{line}{newline}{after}")
    }

    /// `text` with sections put in, set off by blank lines.
    fn insert_sections(&self, at: usize, sections: &str) -> String {
        let newline = self.newline();
        let (before, after) = self.text.split_at(at);
        let mut out = before.to_string();
        if !before.is_empty() {
            if !before.ends_with('\n') {
                out.push_str(newline);
            }
            let last_line = out[..out.len() - 1].rfind('\n').map_or(0, |at| at + 1);
            if !out[last_line..].trim().is_empty() {
                out.push_str(newline);
            }
        }
        out.push_str(sections);
        if !after.is_empty() {
            out.push_str(newline);
        }
        out.push_str(after);
        out
    }

    fn without(&self, ranges: &[Range<usize>]) -> String {
        let mut out = String::new();
        let mut at = 0;
        for range in ranges {
            out.push_str(&self.text[at..range.start.max(at)]);
            at = at.max(range.end);
        }
        out.push_str(&self.text[at..]);
        // The blank line above a removed last section goes with it.
        if ranges
            .last()
            .is_some_and(|last| last.end == self.text.len())
        {
            let content = out.trim_end_matches(['\r', '\n']).len();
            if content < out.len() {
                out.truncate(content);
                out.push_str(self.newline());
            }
            if out.trim().is_empty() {
                out.clear();
            }
        }
        out
    }

    fn render(&self, value: &Value, date: bool) -> Result<String, EditError> {
        if let (true, Value::String(text)) = (date, value) {
            return Ok(text.clone());
        }
        let text = new_value(value).ok_or(EditError::Unsupported)?.to_string();
        // Multi-line strings break lines like the rest of the file.
        Ok(match self.newline() {
            "\r\n" => text.replace("\r\n", "\n").replace('\n', "\r\n"),
            _ => text,
        })
    }

    /// `value` as tables with headers.
    fn render_sections(&self, path: &[PathSegment], value: &Value) -> Result<String, EditError> {
        let newline = self.newline();
        let name = dotted(path);
        let mut out: Vec<String> = Vec::new();
        let mut table = |header: String, map: &Map<String, Value>| {
            let mut text = format!("{header}{newline}");
            let mut nested = Vec::new();
            for (key, item) in map {
                if item.is_object() || as_tables(item) {
                    let path = joined(path, &[key.as_str().into()]);
                    nested.push(self.render_sections(&path, item)?);
                } else {
                    text.push_str(&format!(
                        "{} = {}{newline}",
                        Key::new(key),
                        self.render(item, false)?
                    ));
                }
            }
            out.push(text);
            out.append(&mut nested);
            Ok::<(), EditError>(())
        };
        match value {
            Value::Object(map) => table(format!("[{name}]"), map)?,
            Value::Array(items) => {
                for item in items.iter().filter_map(Value::as_object) {
                    table(format!("[[{name}]]"), item)?;
                }
            }
            _ => return Err(EditError::Unsupported),
        }
        Ok(out.join(newline))
    }

    /// The innermost brackets around what's at `path`, and how many steps of
    /// the path lead to them.
    fn flow_above(&self, path: &[PathSegment]) -> Option<(Node<'_>, usize)> {
        (0..=path.len())
            .rev()
            .find_map(|depth| match self.locate(&path[..depth])? {
                node @ Node::Value(toml_edit::Value::Array(_)) => Some((node, depth)),
                node @ Node::Value(toml_edit::Value::InlineTable(table)) => {
                    (!table.is_dotted()).then_some((node, depth))
                }
                _ => None,
            })
    }

    /// Whether the value at `path` is inside brackets, where a table with a
    /// header can't be.
    fn is_inline(&self, path: &[PathSegment]) -> bool {
        path.split_last()
            .is_none_or(|(_, parent)| self.flow_above(parent).is_some())
    }

    fn edit_flow(
        &self,
        node: Node<'_>,
        edit: impl FnOnce(&mut Vec<Entry>, &[Vec<PathSegment>]),
    ) -> Result<String, EditError> {
        let mut names = Vec::new();
        let (whole, entries, space) = match node {
            Node::Value(toml_edit::Value::Array(items)) => (
                span(items.span())?,
                items
                    .iter()
                    .map(|item| span(item.span()))
                    .collect::<Result<Vec<_>, _>>()?,
                "",
            ),
            Node::Value(toml_edit::Value::InlineTable(table)) => {
                let values = table.get_values();
                names.extend(values.iter().map(|(keys, _)| owned(keys)));
                let entries = values
                    .iter()
                    .map(|(keys, value)| pair_span(keys, value))
                    .collect::<Result<Vec<_>, _>>()?;
                (span(table.span())?, entries, " ")
            }
            _ => return Err(EditError::NotACollection),
        };
        // `a.x = 1, b = 2, a.y = 3` lists `a`'s values together.
        let mut order: Vec<usize> = (0..entries.len()).collect();
        order.sort_by_key(|index| entries[*index].start);
        let names: Vec<Vec<PathSegment>> = order
            .iter()
            .filter_map(|index| names.get(*index).cloned())
            .collect();
        let inside = whole.start + 1..whole.end - 1;
        let mut from = inside.start;
        let entries = order
            .iter()
            .map(|index| {
                let Range { start, end } = entries[*index];
                let start = from + entry_start(&self.text[from..start]);
                from = end;
                start..end
            })
            .collect();
        let flow = Flow { inside, entries };
        let padding = Padding {
            lead: space.to_string(),
            end: space.to_string(),
        };
        Ok(flow::edit(
            &self.text,
            &flow,
            &padding,
            self.newline(),
            |entries| edit(entries, &names),
        ))
    }

    fn insert(
        &self,
        path: &[PathSegment],
        value: &Value,
        date: bool,
    ) -> Result<Vec<String>, EditError> {
        let (last, parent) = path.split_last().ok_or(EditError::Unsupported)?;
        let key = Key::new(key_text(last));
        let table = match self.locate(parent) {
            Some(Node::Table(table)) => table,
            Some(Node::Value(toml_edit::Value::InlineTable(_))) => {
                let (flow, depth) = self.flow_above(parent).ok_or(EditError::Unsupported)?;
                let name = dotted(&path[depth..]);
                let entry = format!("{name} = {}", self.render(value, date)?);
                return self
                    .edit_flow(flow, |entries, _| entries.push(Entry::new(entry)))
                    .map(|text| vec![text]);
            }
            _ => return Err(EditError::NotACollection),
        };
        let sections = self.sections()?;
        let mut attempts = Vec::new();
        if value.is_object() || as_tables(value) {
            let rendered = self.render_sections(path, value)?;
            let at = if parent.is_empty() {
                self.text.len()
            } else {
                sections
                    .iter()
                    .rfind(|section| section.path.starts_with(parent))
                    .or_else(|| {
                        // A table made of dotted keys, in another's section.
                        sections
                            .iter()
                            .rfind(|section| parent.starts_with(&section.path))
                    })
                    .map_or(self.text.len(), |section| section.end)
            };
            attempts.push(self.insert_sections(at, &rendered));
        }

        // `key = value`, after the table's last one.
        let values = table.get_values();
        let mut last_value: Option<Range<usize>> = None;
        for (keys, value) in &values {
            let range = pair_span(keys, value)?;
            if last_value.as_ref().is_none_or(|last| last.end < range.end) {
                last_value = Some(range);
            }
        }
        let header = sections.iter().rfind(|section| section.path == parent);
        // The keys a dotted table's own are written after.
        let home = sections
            .iter()
            .filter(|section| parent.starts_with(&section.path))
            .map(|section| section.path.len())
            .max()
            .unwrap_or(0);
        let name = if table.is_dotted() {
            format!("{}.{key}", dotted(&parent[home..]))
        } else {
            key.to_string()
        };
        let line = format!("{name} = {}", self.render(value, date)?);
        attempts.push(match (last_value, header) {
            (Some(range), _) => {
                let start = self.line_start(range.start);
                let indent: String = self.text[start..range.start]
                    .chars()
                    .take_while(|c| matches!(c, ' ' | '\t'))
                    .collect();
                self.insert_line(self.line_end(range.end), &format!("{indent}{line}"))
            }
            (None, Some(header)) => self.insert_line(header.values_end, &line),
            (None, None) if parent.is_empty() => match sections.first() {
                Some(first) => self.insert_line(first.start, &format!("{line}{}", self.newline())),
                None => self.insert_line(self.text.len(), &line),
            },
            // `[a.b]` alone makes `a`, which has no header to write under.
            (None, None) => {
                let at = sections
                    .iter()
                    .find(|section| section.path.starts_with(parent))
                    .map_or(self.text.len(), |section| section.start);
                let table = format!(
                    "[{}]{newline}{line}{newline}",
                    dotted(parent),
                    newline = self.newline()
                );
                self.insert_sections(at, &table)
            }
        });
        Ok(attempts)
    }

    fn delete(&self, path: &[PathSegment]) -> Result<String, EditError> {
        let node = self.locate(path).ok_or(EditError::OutOfRange)?;
        let parent = &path[..path.len() - 1];
        if let Some((flow, depth)) = self.flow_above(parent) {
            let rest = &path[depth..];
            return self.edit_flow(flow, |entries, names| {
                if let (Some(PathSegment::Index(index)), true) = (rest.first(), names.is_empty()) {
                    entries.remove(*index);
                } else {
                    let mut names = names.iter();
                    entries.retain(|_| names.next().is_none_or(|name| !name.starts_with(rest)));
                }
            });
        }
        let line = |range: Range<usize>| self.line_start(range.start)..self.line_end(range.end);
        let mut ranges = Vec::new();
        match node {
            Node::Value(_) => {
                let Some(Node::Table(table)) = self.locate(parent) else {
                    return Err(EditError::Unsupported);
                };
                let name = &path[parent.len()..];
                for (keys, value) in table.get_values() {
                    if owned(&keys) == name {
                        ranges.push(line(pair_span(&keys, value)?));
                    }
                }
            }
            Node::Table(table) if table.is_dotted() => {
                for (keys, value) in table.get_values() {
                    ranges.push(line(pair_span(&keys, value)?));
                }
            }
            _ => {}
        }
        for section in self.sections()? {
            if section.path.starts_with(path) {
                let after = &self.text[section.values_end..section.end];
                let kept = after.trim_start_matches(['\r', '\n']).len();
                ranges.push(section.start..section.end - kept);
            }
        }
        ranges.sort_by_key(|range| range.start);
        Ok(self.without(&ranges))
    }

    /// Writes a value where one of another shape was.
    fn replace(
        &self,
        path: &[PathSegment],
        value: &Value,
        date: bool,
    ) -> Result<Vec<String>, EditError> {
        let doc = Self::parse(&self.delete(path)?);
        // Tables that were only there to hold the old one went with it.
        let depth = (0..path.len())
            .rfind(|depth| doc.locate(&path[..*depth]).is_some())
            .unwrap_or(0);
        let value = plain::nest(&path[depth + 1..], value)?;
        doc.insert(&path[..=depth], &value, date && depth + 1 == path.len())
    }

    /// Moves one of `[[path]]`'s tables, with the tables in it.
    fn move_table(
        &self,
        path: &[PathSegment],
        from: usize,
        to: usize,
    ) -> Result<String, EditError> {
        let sections = self.sections()?;
        let mine = |section: &Section| section.path.starts_with(path);
        let first = sections
            .iter()
            .position(mine)
            .ok_or(EditError::OutOfRange)?;
        let last = sections.iter().rposition(mine).unwrap_or(first);
        let mut chunks: Vec<Range<usize>> = Vec::new();
        for section in &sections[first..=last] {
            // Another table in between would end up in the wrong item.
            let Some(PathSegment::Index(index)) =
                section.path.get(path.len()).filter(|_| mine(section))
            else {
                return Err(EditError::Unsupported);
            };
            match chunks.get_mut(*index) {
                Some(chunk) => chunk.end = section.end,
                None => chunks.push(section.start..section.end),
            }
        }
        let newline = self.newline();
        // The blank lines between them stay where they are.
        let split = |range: &Range<usize>| {
            let text = &self.text[range.clone()];
            let content = text.trim_end_matches(['\r', '\n']);
            (content.to_string(), text[content.len()..].to_string())
        };
        let (mut contents, gaps): (Vec<String>, Vec<String>) = chunks.iter().map(split).unzip();
        let content = contents.remove(from);
        contents.insert(to, content);
        let mut out = self.text[..chunks[0].start].to_string();
        for (index, (content, gap)) in contents.iter().zip(&gaps).enumerate() {
            out.push_str(content);
            if gap.is_empty() && index + 1 < contents.len() {
                out.push_str(newline);
            }
            out.push_str(gap);
        }
        out.push_str(&self.text[chunks[chunks.len() - 1].end..]);
        Ok(out)
    }
}

impl SpliceDoc for TomlDoc {
    fn value(&self) -> Value {
        self.to_value()
    }

    fn reparse(&self, text: String) -> Option<Self> {
        Some(Self::parse(&text)).filter(|doc| doc.error.is_none())
    }

    /// A table made only of dotted keys is gone with its last one, and strings
    /// over several lines read back with the file's line breaks.
    fn same(actual: &Value, expected: &Value) -> bool {
        fn normal(value: &Value) -> Value {
            match value {
                Value::String(text) => Value::String(text.replace("\r\n", "\n")),
                Value::Array(items) => Value::Array(items.iter().map(normal).collect()),
                Value::Object(map) => Value::Object(
                    map.iter()
                        .map(|(key, item)| (key.clone(), normal(item)))
                        .filter(|(_, item)| !matches!(item, Value::Object(map) if map.is_empty()))
                        .collect(),
                ),
                other => other.clone(),
            }
        }
        normal(actual) == normal(expected)
    }

    fn splice(&self, edit: &Edit) -> Result<Vec<String>, EditError> {
        Ok(match edit {
            Edit::Set { path, value, date } => match self.locate(path) {
                // `a.b` in an inline table is written in more than one place.
                Some(Node::Value(old))
                    if !old.as_inline_table().is_some_and(InlineTable::is_dotted) =>
                {
                    let mut rendered = self.render(value, *date)?;
                    // A float that happens to be whole stays a float.
                    if matches!(old, toml_edit::Value::Float(_)) && value.as_i64().is_some() {
                        rendered.push_str(".0");
                    }
                    let mut text = self.text.clone();
                    text.replace_range(span(old.span())?, &rendered);
                    let mut attempts = Vec::new();
                    let empty = old.as_array().is_some_and(Array::is_empty);
                    if empty && as_tables(value) && !self.is_inline(path) {
                        attempts = self.replace(path, value, false)?;
                    }
                    attempts.push(text);
                    attempts
                }
                Some(_) => self.replace(path, value, *date)?,
                None => self.insert(path, value, *date)?,
            },
            Edit::Delete { path } => {
                let (last, parent) = path.split_last().ok_or(EditError::Unsupported)?;
                let text = self.delete(path)?;
                // The last of `[[tables]]` leaves an empty list.
                match (self.locate(parent), last) {
                    (Some(Node::Tables(tables)), PathSegment::Index(_)) if tables.len() == 1 => {
                        Self::parse(&text).insert(parent, &Value::Array(Vec::new()), false)?
                    }
                    _ => vec![text],
                }
            }
            Edit::Push { path, value } => match self.locate(path) {
                Some(Node::Tables(_)) => {
                    let sections = self.sections()?;
                    let at = sections
                        .iter()
                        .rfind(|section| section.path.starts_with(path))
                        .map_or(self.text.len(), |section| section.end);
                    let item = Value::Array(vec![value.clone()]);
                    if !value.is_object() {
                        return Err(EditError::NotACollection);
                    }
                    vec![self.insert_sections(at, &self.render_sections(path, &item)?)]
                }
                Some(node @ Node::Value(toml_edit::Value::Array(items))) => {
                    let mut attempts = Vec::new();
                    if items.is_empty() && value.is_object() && !self.is_inline(path) {
                        // Room to edit it as a table of its own.
                        let list = Value::Array(vec![value.clone()]);
                        attempts = self.replace(path, &list, false)?;
                    }
                    let item = self.render(value, false)?;
                    attempts
                        .push(self.edit_flow(node, |entries, _| entries.push(Entry::new(item)))?);
                    attempts
                }
                _ => return Err(EditError::NotACollection),
            },
            Edit::Move { path, from, to } => match self.locate(path) {
                Some(Node::Tables(_)) => vec![self.move_table(path, *from, *to)?],
                Some(node) => vec![self.edit_flow(node, |entries, _| {
                    let entry = entries.remove(*from);
                    entries.insert(*to, entry);
                })?],
                None => return Err(EditError::NotACollection),
            },
            Edit::Wrap { path } => match self.locate(path) {
                Some(Node::Value(value)) => {
                    let span = span(value.span())?;
                    let mut text = self.text.clone();
                    text.replace_range(span.clone(), &format!("[{}]", &self.text[span]));
                    vec![text]
                }
                _ => return Err(EditError::NotACollection),
            },
        })
    }
}

/// `text` as a TOML date or date-time, if it can be one. TOML 1.0, which most
/// parsers read, needs the seconds.
pub(super) fn date_text(text: &str) -> Option<String> {
    let date: Datetime = text.parse().ok()?;
    date.date?;
    let minutes = "0000-00-00T00:00".len();
    if date.time.is_some() && text.as_bytes().get(minutes) != Some(&b':') {
        return Some(format!("{}:00{}", &text[..minutes], &text[minutes..]));
    }
    Some(text.to_string())
}

/// `value` without its nulls.
pub(super) fn without_nulls(value: &Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(
            items
                .iter()
                .filter(|item| !item.is_null())
                .map(without_nulls)
                .collect(),
        ),
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(_, item)| !item.is_null())
                .map(|(key, item)| (key.clone(), without_nulls(item)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn table_value(table: &dyn TableLike, source: &str) -> Value {
    let mut map = Map::new();
    for (key, item) in table.iter() {
        if let Some(value) = item_value(item, source) {
            map.insert(key.to_string(), value);
        }
    }
    Value::Object(map)
}

fn item_value(item: &Item, source: &str) -> Option<Value> {
    match item {
        Item::None => None,
        Item::Value(value) => Some(value_value(value, source)),
        Item::Table(table) => Some(table_value(table, source)),
        Item::ArrayOfTables(tables) => Some(Value::Array(
            tables.iter().map(|t| table_value(t, source)).collect(),
        )),
    }
}

fn value_value(value: &toml_edit::Value, source: &str) -> Value {
    match value {
        toml_edit::Value::String(text) => Value::String(text.value().clone()),
        toml_edit::Value::Integer(int) => Value::Number(Number::from(*int.value())),
        toml_edit::Value::Float(float) => {
            Number::from_f64(*float.value()).map_or(Value::Null, Value::Number)
        }
        toml_edit::Value::Boolean(flag) => Value::Bool(*flag.value()),
        // As it's spelled, which `T` or a space in the middle can both be.
        toml_edit::Value::Datetime(datetime) => {
            let spelled = datetime.span().and_then(|span| source.get(span));
            Value::String(spelled.map_or_else(|| datetime.value().to_string(), str::to_string))
        }
        toml_edit::Value::Array(items) => {
            Value::Array(items.iter().map(|item| value_value(item, source)).collect())
        }
        toml_edit::Value::InlineTable(table) => table_value(table, source),
    }
}

fn new_value(value: &Value) -> Option<toml_edit::Value> {
    Some(match value {
        Value::Null => return None,
        Value::Bool(flag) => toml_edit::Value::from(*flag),
        Value::Number(number) => match number.as_i64() {
            Some(int) => toml_edit::Value::from(int),
            None => toml_edit::Value::from(number.as_f64().unwrap_or(f64::NAN)),
        },
        Value::String(text) => toml_edit::Value::from(text.as_str()),
        Value::Array(items) => {
            toml_edit::Value::Array(items.iter().filter_map(new_value).collect::<Array>())
        }
        Value::Object(map) => {
            let mut table = InlineTable::new();
            for (key, item) in map {
                if let Some(item) = new_value(item) {
                    table.insert(key, item);
                }
            }
            toml_edit::Value::InlineTable(table)
        }
    })
}
