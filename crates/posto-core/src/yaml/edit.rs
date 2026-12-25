//! Edits as text splices. Everything outside the edited node keeps its bytes:
//! comments, quoting, indentation, blank lines and line endings. New text
//! follows npm `yaml`'s output (see `render.rs`) at the indentation the
//! surrounding block already uses.

use super::model::nest;
use super::render::{self, after_indicator, block_lines, is_inline, key_text, Ctx};
use super::tree::{line_end, Kind, Node, TokKind, Tree};
use super::{EditError, StringStyle};
use crate::types::PathSegment;
use serde_json::{Map, Value};

/// Where a node sits.
#[derive(Clone, Copy)]
pub(crate) enum Place<'t> {
    Root,
    Pair { map: &'t Node, index: usize },
    Item { seq: &'t Node, index: usize },
}

/// A finished edit.
pub(crate) struct Spliced {
    pub text: String,
    /// The root map lost its last key: the text no longer has a map, but the
    /// document is still an (empty) map, like npm `yaml`'s.
    pub emptied_root_map: bool,
}

pub(crate) struct Editor<'a> {
    pub text: &'a str,
    pub tree: &'a Tree,
    pub newline: &'a str,
    pub style: StringStyle,
}

fn key_matches(node: &Node, key: &str) -> bool {
    super::scalar::key_string(&node.value) == key
}

/// The child of `node` at `segment`.
pub(crate) fn child<'t>(node: &'t Node, segment: &PathSegment) -> Option<(&'t Node, Place<'t>)> {
    match (&node.kind, segment) {
        (Kind::Map { pairs, .. }, PathSegment::Key(key)) => pairs
            .iter()
            .position(|pair| key_matches(&pair.key, key))
            .map(|index| (&pairs[index].value, Place::Pair { map: node, index })),
        (Kind::Seq { items, .. }, PathSegment::Index(index)) => items.get(*index).map(|item| {
            (
                &item.node,
                Place::Item {
                    seq: node,
                    index: *index,
                },
            )
        }),
        _ => None,
    }
}

/// The node at `path` and where it sits.
pub(crate) fn locate<'t>(tree: &'t Tree, path: &[PathSegment]) -> Option<(&'t Node, Place<'t>)> {
    let mut current = (tree.root.as_ref()?, Place::Root);
    for segment in path {
        current = child(current.0, segment)?;
    }
    Some(current)
}

/// The deepest node along `path` and how many segments lead to it.
pub(crate) fn deepest<'t>(
    tree: &'t Tree,
    path: &[PathSegment],
) -> Option<(&'t Node, Place<'t>, usize)> {
    let mut current = (tree.root.as_ref()?, Place::Root);
    for (depth, segment) in path.iter().enumerate() {
        match child(current.0, segment) {
            Some(next) => current = next,
            None => return Some((current.0, current.1, depth)),
        }
    }
    Some((current.0, current.1, path.len()))
}

fn is_bracketed(node: &Node) -> bool {
    matches!(
        node.kind,
        Kind::Map {
            flow: true,
            bare: false,
            ..
        } | Kind::Seq { flow: true, .. }
    )
}

impl Editor<'_> {
    fn splice(&self, start: usize, end: usize, insert: &str) -> String {
        let insert = if self.newline == "\n" {
            insert.to_string()
        } else {
            insert.replace('\n', self.newline)
        };
        let mut out = String::with_capacity(self.text.len() + insert.len());
        out.push_str(&self.text[..start]);
        out.push_str(&insert);
        out.push_str(&self.text[end..]);
        out
    }

    fn done(&self, start: usize, end: usize, insert: &str) -> Result<Spliced, EditError> {
        Ok(Spliced {
            text: self.splice(start, end, insert),
            emptied_root_map: false,
        })
    }

    fn line_start(&self, pos: usize) -> usize {
        self.text[..pos].rfind('\n').map_or(0, |at| at + 1)
    }

    pub fn column(&self, pos: usize) -> usize {
        self.text[self.line_start(pos)..pos].chars().count()
    }

    fn first_on_line(&self, pos: usize) -> bool {
        self.text[self.line_start(pos)..pos]
            .bytes()
            .all(|b| b == b' ' || b == b'\t')
    }

    fn at_line_start(&self, pos: usize) -> bool {
        pos == 0 || self.text.as_bytes().get(pos - 1) == Some(&b'\n')
    }

    /// The start of the line after the one holding `end`; `end` itself when
    /// it already starts a line.
    fn after_line(&self, end: usize) -> usize {
        if end > 0 && self.at_line_start(end) {
            return end;
        }
        let stop = line_end(self.text, end);
        let bytes = self.text.as_bytes();
        match bytes.get(stop) {
            Some(b'\r') if bytes.get(stop + 1) == Some(&b'\n') => stop + 2,
            Some(_) => stop + 1,
            None => stop,
        }
    }

    /// A comment between `from` and `to`, as text.
    fn comment_between(&self, from: usize, to: usize) -> Option<(usize, usize)> {
        self.tree
            .tokens
            .iter()
            .find(|t| t.kind == TokKind::Comment && t.start >= from && t.start < to)
            .map(|t| (t.start, t.end))
    }

    /// A comment after `pos` on the same line.
    fn trailing_comment(&self, pos: usize) -> Option<(usize, usize)> {
        let stop = line_end(self.text, pos);
        self.comment_between(pos, stop)
    }

    fn anchor_prefix(node: &Node) -> String {
        node.anchor
            .as_ref()
            .map_or_else(String::new, |a| format!("&{a} "))
    }

    pub fn set(&self, path: &[PathSegment], value: &Value) -> Result<Spliced, EditError> {
        if self.tree.is_blank() {
            // Nothing but markers and comments: the new content goes after
            // any `---` and before any `...`.
            return self.insert_into_empty(&nest(path, value)?);
        }
        let Some((node, place, depth)) = deepest(self.tree, path) else {
            return self.insert_into_empty(&nest(path, value)?);
        };
        if depth == path.len() {
            return self.replace(node, place, value);
        }
        let rest = &path[depth..];
        match (&node.kind, &rest[0]) {
            (Kind::Map { .. }, PathSegment::Key(key)) => {
                self.insert_pair(node, key, &nest(&rest[1..], value)?)
            }
            (Kind::Seq { items, .. }, PathSegment::Index(index)) if *index == items.len() => {
                self.push(node, &nest(&rest[1..], value)?)
            }
            (Kind::Seq { .. }, PathSegment::Index(_)) => Err(EditError::OutOfRange),
            (Kind::Scalar { .. }, _) if node.value.is_null() => {
                self.replace(node, place, &nest(rest, value)?)
            }
            _ => Err(EditError::NotACollection),
        }
    }

    /// Replaces a node's value, keeping its anchor and the comments around it.
    pub fn replace(&self, node: &Node, place: Place, value: &Value) -> Result<Spliced, EditError> {
        let anchor = Self::anchor_prefix(node);
        match place {
            Place::Root => self.replace_root(node, value, &anchor),
            Place::Pair { map, index } if !matches!(map.kind, Kind::Map { flow: true, .. }) => {
                let Kind::Map { pairs, .. } = &map.kind else {
                    return Err(EditError::Unsupported);
                };
                let pair = &pairs[index];
                let column = self.column(pair.start());
                let Some(colon) = pair.colon else {
                    // `? key` with no value yet: the value goes on its own
                    // `:` line under the `?`.
                    if pair.question.is_none() || !node.is_empty_scalar() {
                        return Err(EditError::Unsupported);
                    }
                    let at = line_end(self.text, pair.key.tail.max(pair.key.end));
                    let line = format!(
                        "\n{}:{}",
                        " ".repeat(column),
                        after_indicator(value, column, self.style, true)
                    );
                    return self.done(at, at, &line);
                };
                self.replace_after_indicator(node, colon, column, value, &anchor, true)
            }
            Place::Item { seq, index } if !is_bracketed(seq) => {
                let Kind::Seq { items, .. } = &seq.kind else {
                    return Err(EditError::Unsupported);
                };
                let dash = items[index].dash.ok_or(EditError::Unsupported)?;
                let column = self.column(dash);
                self.replace_after_indicator(node, dash, column, value, &anchor, false)
            }
            Place::Pair { .. } | Place::Item { .. } => {
                let ctx = Ctx {
                    style: self.style,
                    indent: 0,
                    in_flow: true,
                };
                let text = format!("{anchor}{}", render::flow(value, ctx));
                if let Place::Pair { map, index } = place {
                    if let (Kind::Map { pairs, .. }, true) =
                        (&map.kind, node.is_empty_scalar() && node.props.is_none())
                    {
                        // `{ key, other: 1 }` or `{ key:, … }`: a missing value.
                        let pair = &pairs[index];
                        return match pair.colon {
                            Some(colon) => self.done(colon + 1, colon + 1, &format!(" {text}")),
                            None => self.done(pair.key.end, pair.key.end, &format!(": {text}")),
                        };
                    }
                }
                self.done(node.entry_start(), node.end, &text)
            }
        }
    }

    /// Replaces the value after `key:` or `-` (the indicator at `indicator`,
    /// its line's key or dash at `column`).
    fn replace_after_indicator(
        &self,
        node: &Node,
        indicator: usize,
        column: usize,
        value: &Value,
        anchor: &str,
        after_key: bool,
    ) -> Result<Spliced, EditError> {
        let after = indicator + 1;
        let block_node = node.is_block_collection();
        // A comment between the indicator and a value on a later line.
        let head_comment = self.comment_between(after, node.entry_start());
        if is_inline(value) {
            let rendered = render::inline(value, Ctx::at(column, self.style));
            if block_node || node.entry_start() > line_end(self.text, after) {
                // Replacing through the old value's first line keeps the
                // value on the indicator's line.
                // A collection's span can reach past its last line break
                // (`? - a` with no value ends where its null value would be).
                let content = self.text[node.start..node.end]
                    .trim_end_matches([' ', '\t', '\r', '\n'])
                    .len();
                let mut end = node.start + content;
                let mut comments: Vec<&str> = head_comment
                    .iter()
                    .map(|&(s, e)| &self.text[s..e])
                    .collect();
                if is_block_scalar(&rendered) {
                    // A comment after the old value would end up inside the
                    // block scalar's text.
                    if let Some((s, e)) = self.trailing_comment(end) {
                        comments.push(&self.text[s..e]);
                        end = e;
                    }
                }
                let comment = (!comments.is_empty()).then(|| comments.join(" "));
                let text = with_comment(&format!(" {anchor}{rendered}"), comment.as_deref());
                return self.done(after, end, &text);
            }
            let empty = node.start == node.end && node.props.is_none();
            let (start, prefix) = if empty {
                (after, " ")
            } else {
                (node.entry_start(), "")
            };
            let end = if empty { after } else { node.end };
            if is_block_scalar(&rendered) {
                // A comment after the old value would end up inside the
                // block scalar's text: it moves to the header line.
                if let Some((s, e)) = self.trailing_comment(end) {
                    let text = with_comment(
                        &format!("{prefix}{anchor}{rendered}"),
                        Some(&self.text[s..e]),
                    );
                    return self.done(start, e, &text);
                }
            }
            return self.done(start, end, &format!("{prefix}{anchor}{rendered}"));
        }
        let nested_column = if block_node && self.column(node.start) > column {
            self.column(node.start)
        } else {
            column + 2
        };
        let (comment, end) = match head_comment {
            Some(comment) => (Some(comment), node.end),
            None if block_node => (None, node.end),
            None => match self.trailing_comment(node.end) {
                Some(comment) => (Some(comment), comment.1),
                None => (None, node.end),
            },
        };
        let comment_text =
            comment.map_or_else(String::new, |(s, e)| format!(" {}", &self.text[s..e]));
        let anchor = anchor.trim_end();
        let lines = block_lines(value, nested_column, self.style);
        if !after_key && anchor.is_empty() && comment.is_none() && nested_column == column + 2 {
            // `- a: 1`: the first line shares the dash's line.
            let joined = lines.join("\n");
            return self.done(after, end, &format!(" {}", joined.trim_start()));
        }
        let anchor = if anchor.is_empty() {
            String::new()
        } else {
            format!(" {anchor}")
        };
        self.done(
            after,
            end,
            &format!("{anchor}{comment_text}\n{}", lines.join("\n")),
        )
    }

    fn replace_root(&self, node: &Node, value: &Value, anchor: &str) -> Result<Spliced, EditError> {
        let start = node.entry_start();
        let lead = if self.at_line_start(start) { "" } else { "\n" };
        if is_inline(value) {
            let rendered = self.root_inline(value, node.end);
            return self.done(start, node.end, &format!("{anchor}{rendered}"));
        }
        let anchor = anchor.trim_end();
        let anchor = if anchor.is_empty() {
            String::new()
        } else {
            format!("{anchor}\n")
        };
        let lines = block_lines(value, 0, self.style).join("\n");
        self.done(start, node.end, &format!("{lead}{anchor}{lines}"))
    }

    /// A root scalar or empty collection that ends at `end`. npm `yaml`
    /// writes a root block scalar's lines unindented, which would take in a
    /// comment or `...` after it, so then the string is double-quoted.
    fn root_inline(&self, value: &Value, end: usize) -> String {
        let ctx = Ctx {
            style: self.style,
            indent: 0,
            in_flow: false,
        };
        let rendered = render::inline(value, ctx);
        let followed = !self.text[end.min(self.text.len())..].trim().is_empty();
        match value {
            Value::String(text) if followed && is_block_scalar(&rendered) => {
                render::double_quoted(text, "  ", false)
            }
            _ => rendered,
        }
    }

    /// Writes a map into a document with no content (empty, or comments
    /// only).
    fn insert_into_empty(&self, value: &Value) -> Result<Spliced, EditError> {
        let pos = self
            .tree
            .tokens
            .iter()
            .find(|t| t.kind == TokKind::DocEnd)
            .map_or(self.text.len(), |t| t.start);
        let lines = if is_inline(value) {
            self.root_inline(value, pos)
        } else {
            block_lines(value, 0, self.style).join("\n")
        };
        let before = &self.text[..pos];
        let mut lead = String::new();
        if !before.is_empty() && !before.ends_with('\n') {
            lead.push('\n');
        }
        // npm `yaml` leaves a blank line between leading comments and content.
        let has_text = !before.trim().is_empty();
        if has_text
            && self.tree.doc_start.is_none()
            && !before.ends_with("\n\n")
            && !before.ends_with("\n\r\n")
        {
            lead.push('\n');
        }
        self.done(pos, pos, &format!("{lead}{lines}\n"))
    }

    /// Adds `key: value` at the end of a map.
    pub fn insert_pair(&self, map: &Node, key: &str, value: &Value) -> Result<Spliced, EditError> {
        let Kind::Map { pairs, flow, bare } = &map.kind else {
            return Err(EditError::NotACollection);
        };
        if *bare {
            return Err(EditError::Unsupported);
        }
        if *flow {
            let ctx = Ctx {
                style: self.style,
                indent: 0,
                in_flow: true,
            };
            let entry = format!("{}: {}", key_text(key, ctx), render::flow(value, ctx));
            return match pairs.last() {
                None => self.done(map.start, map.end, &format!("{{ {entry} }}")),
                Some(last) => self.done(last.end(), last.end(), &format!(", {entry}")),
            };
        }
        let (first, last) = match (pairs.first(), pairs.last()) {
            (Some(first), Some(last)) => (first, last),
            _ => return Err(EditError::Unsupported),
        };
        let column = self.column(first.start());
        let ctx = Ctx::at(column, self.style);
        let line = format!(
            "{}{}:{}",
            " ".repeat(column),
            key_text(key, ctx),
            after_indicator(value, column, self.style, true)
        );
        self.append_line(last.end(), &line)
    }

    /// Adds an item at the end of a sequence.
    pub fn push(&self, seq: &Node, value: &Value) -> Result<Spliced, EditError> {
        let Kind::Seq { items, flow } = &seq.kind else {
            return Err(EditError::NotACollection);
        };
        if *flow {
            let ctx = Ctx {
                style: self.style,
                indent: 0,
                in_flow: true,
            };
            let entry = render::flow(value, ctx);
            return match items.last() {
                None => self.done(seq.start, seq.end, &format!("[ {entry} ]")),
                Some(last) => self.done(last.end(), last.end(), &format!(", {entry}")),
            };
        }
        let (Some(first), Some(last)) = (items.first(), items.last()) else {
            return Err(EditError::Unsupported);
        };
        let dash = first.dash.ok_or(EditError::Unsupported)?;
        let column = self.column(dash);
        let line = format!(
            "{}-{}",
            " ".repeat(column),
            after_indicator(value, column, self.style, false)
        );
        self.append_line(last.end(), &line)
    }

    /// Inserts a line after the line where a block entry ends.
    fn append_line(&self, end: usize, line: &str) -> Result<Spliced, EditError> {
        if end > 0 && self.at_line_start(end) {
            return self.done(end, end, &format!("{line}\n"));
        }
        let stop = line_end(self.text, end);
        self.done(stop, stop, &format!("\n{line}"))
    }

    /// Removes the pair or item at `index` of the collection `parent`.
    pub fn remove_child(
        &self,
        parent: &Node,
        place: Place,
        index: usize,
    ) -> Result<Spliced, EditError> {
        let spans: Vec<(usize, usize)> = match &parent.kind {
            Kind::Map {
                pairs, bare: false, ..
            } => pairs.iter().map(|p| (p.start(), p.end())).collect(),
            Kind::Seq { items, .. } => items.iter().map(|i| (i.start(), i.end())).collect(),
            _ => return Err(EditError::Unsupported),
        };
        let Some(&(start, end)) = spans.get(index) else {
            return Err(EditError::OutOfRange);
        };
        if spans.len() == 1 {
            let is_map = matches!(parent.kind, Kind::Map { .. });
            if is_map && matches!(place, Place::Root) && !is_bracketed(parent) {
                let from = self.line_start(start);
                let to = self.after_line(end);
                if !self.first_on_line(start) {
                    return Err(EditError::Unsupported);
                }
                return Ok(Spliced {
                    text: self.splice(from, to, ""),
                    emptied_root_map: true,
                });
            }
            let empty = if is_map {
                Value::Object(Map::new())
            } else {
                Value::Array(Vec::new())
            };
            return self.replace(parent, place, &empty);
        }
        if is_bracketed(parent) {
            return if index + 1 < spans.len() {
                self.done(start, spans[index + 1].0, "")
            } else {
                self.done(spans[index - 1].1, end, "")
            };
        }
        if self.first_on_line(start) {
            return self.done(self.line_start(start), self.after_line(end), "");
        }
        // The first entry shares its line with a parent indicator
        // (`- a: 1`): the next entry moves up to take its place.
        if index == 0 {
            let next = spans[1].0;
            if self.comment_between(end, next).is_some() {
                // Comment lines come before the next entry, so it can't move
                // up; the indicator is left alone on its line instead, and
                // the next entry stays where it is.
                let from = self.text[..start].trim_end_matches([' ', '\t']).len();
                return self.done(from, line_end(self.text, end), "");
            }
            return self.done(start, next, "");
        }
        Err(EditError::Unsupported)
    }

    /// Moves a sequence item. In a block sequence an item takes the comment
    /// lines above it along, as npm `yaml` does (except the first item's,
    /// which belong to the sequence).
    pub fn move_item(&self, seq: &Node, from: usize, to: usize) -> Result<Spliced, EditError> {
        let Kind::Seq { items, flow } = &seq.kind else {
            return Err(EditError::NotACollection);
        };
        if from >= items.len() || to >= items.len() {
            return Err(EditError::OutOfRange);
        }
        if from == to {
            return self.done(0, 0, "");
        }
        let whole_lines = !flow
            && items
                .iter()
                .all(|item| item.dash.is_some_and(|dash| self.first_on_line(dash)));
        let mut pieces: Vec<String>;
        let (region_start, region_end);
        let mut separators: Vec<String> = Vec::new();
        if whole_lines {
            let ends: Vec<usize> = items
                .iter()
                .map(|item| self.after_line(item.end()))
                .collect();
            region_start = self.line_start(items[0].start());
            region_end = ends[ends.len() - 1];
            let mut starts = vec![region_start];
            starts.extend(ends.iter().take(ends.len() - 1).copied());
            pieces = starts
                .iter()
                .zip(&ends)
                .map(|(&s, &e)| self.text[s..e].to_string())
                .collect();
            let missing_newline = !self.text[..region_end].ends_with('\n');
            if missing_newline {
                if let Some(last) = pieces.last_mut() {
                    last.push_str(self.newline);
                }
            }
            let piece = pieces.remove(from);
            pieces.insert(to, piece);
            let mut joined: String = pieces.concat();
            if missing_newline {
                joined.truncate(joined.len() - self.newline.len());
            }
            return Ok(Spliced {
                text: format!(
                    "{}{}{}",
                    &self.text[..region_start],
                    joined,
                    &self.text[region_end..]
                ),
                emptied_root_map: false,
            });
        }
        // Otherwise the items trade places and what lies between them stays.
        let spans: Vec<(usize, usize)> = items
            .iter()
            .map(|i| (i.node.entry_start(), i.node.end))
            .collect();
        region_start = spans[0].0;
        region_end = spans[spans.len() - 1].1;
        pieces = spans
            .iter()
            .map(|&(s, e)| self.text[s..e].to_string())
            .collect();
        for pair in spans.windows(2) {
            separators.push(self.text[pair[0].1..pair[1].0].to_string());
        }
        let piece = pieces.remove(from);
        pieces.insert(to, piece);
        let mut joined = String::new();
        for (index, piece) in pieces.iter().enumerate() {
            joined.push_str(piece);
            if let Some(separator) = separators.get(index) {
                joined.push_str(separator);
            }
        }
        Ok(Spliced {
            text: format!(
                "{}{}{}",
                &self.text[..region_start],
                joined,
                &self.text[region_end..]
            ),
            emptied_root_map: false,
        })
    }
}

/// A `|` or `>` block scalar, whose header line ends the value's first line.
fn is_block_scalar(rendered: &str) -> bool {
    rendered.starts_with(['|', '>'])
}

/// `text` with `comment` on its first line when that line opens a block
/// scalar, or at its end otherwise.
fn with_comment(text: &str, comment: Option<&str>) -> String {
    let Some(comment) = comment else {
        return text.to_string();
    };
    // Past the anchor, if any, the value starts with its block header.
    let mut value = text.trim_start();
    if value.starts_with('&') {
        value = value
            .split_once(' ')
            .map_or("", |(_, rest)| rest.trim_start());
    }
    let opens_block = is_block_scalar(value);
    match text.find('\n') {
        Some(at) if opens_block => format!("{} {comment}{}", &text[..at], &text[at..]),
        _ => format!("{text} {comment}"),
    }
}
