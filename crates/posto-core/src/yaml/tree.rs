//! A YAML document's node tree with exact byte positions, built from
//! saphyr-parser's events.
//!
//! saphyr is spec-compliant but its spans are approximate (a quoted scalar's
//! span runs into a trailing comment, a block scalar's into the following
//! blank lines). So the tree takes only start positions from it, works out
//! where each scalar ends from its style, and lexes everything between scalars
//! itself. Between scalars a document holds only whitespace, comments,
//! indicators (`-`, `?`, `:`, `,`, brackets) and properties (`&anchor`,
//! `!tag`), so that lexer is small, and anything else it meets means a position
//! is wrong: the document then fails to parse instead of being edited blind.

use super::scalar::{js_object, key_string, resolve_plain, resolve_tagged};
use saphyr_parser::{Event, Parser, ScalarStyle, Span};
use serde_json::{Map, Value};
use std::collections::HashMap;

/// Copies of anchored values an alias may expand to before the document is
/// treated as hostile (a "billion laughs" file).
const MAX_ALIAS_NODES: usize = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TokKind {
    Dash,
    Question,
    Colon,
    Comma,
    Open,
    Close,
    Props,
    Comment,
    DocStart,
    DocEnd,
    Directive,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Token {
    pub kind: TokKind,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct Node {
    pub kind: Kind,
    /// Byte range of the node's anchor and tag, when it has any.
    pub props: Option<(usize, usize)>,
    pub anchor: Option<String>,
    /// The node's own text: a scalar's characters (quotes and block header
    /// included), a flow collection's brackets, a block collection's first
    /// indicator or key through its last value.
    pub start: usize,
    pub end: usize,
    /// Where the node's text really stops: after the kept trailing blank lines
    /// of a `|+` block scalar, otherwise `end`.
    pub tail: usize,
    pub value: Value,
}

#[derive(Clone, Debug)]
pub(crate) enum Kind {
    Scalar {
        style: ScalarStyle,
        source: String,
    },
    Alias,
    Map {
        flow: bool,
        /// A single-pair map written without braces inside a flow sequence.
        bare: bool,
        pairs: Vec<Pair>,
    },
    Seq {
        flow: bool,
        items: Vec<Item>,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct Pair {
    pub question: Option<usize>,
    pub key: Node,
    pub colon: Option<usize>,
    pub value: Node,
}

#[derive(Clone, Debug)]
pub(crate) struct Item {
    pub dash: Option<usize>,
    pub node: Node,
}

impl Node {
    /// Where the node begins, properties included.
    pub fn entry_start(&self) -> usize {
        self.props
            .map_or(self.start, |(start, _)| start.min(self.start))
    }

    pub fn is_block_collection(&self) -> bool {
        match &self.kind {
            Kind::Map { flow, .. } | Kind::Seq { flow, .. } => !flow,
            _ => false,
        }
    }

    pub fn is_empty_scalar(&self) -> bool {
        matches!(&self.kind, Kind::Scalar { style: ScalarStyle::Plain, source } if source.is_empty())
    }
}

impl Pair {
    pub fn start(&self) -> usize {
        self.question.unwrap_or_else(|| self.key.entry_start())
    }

    pub fn end(&self) -> usize {
        self.value
            .tail
            .max(self.value.end)
            .max(self.colon.map_or(0, |c| c + 1))
            .max(self.key.end)
    }
}

impl Item {
    pub fn start(&self) -> usize {
        self.dash.unwrap_or_else(|| self.node.entry_start())
    }

    pub fn end(&self) -> usize {
        self.node
            .tail
            .max(self.node.end)
            .max(self.dash.map_or(0, |d| d + 1))
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Tree {
    pub root: Option<Node>,
    pub tokens: Vec<Token>,
    /// Byte offset of an explicit `---` start marker.
    pub doc_start: Option<usize>,
}

impl Tree {
    /// No content: nothing at all, or only an empty plain scalar (a lone
    /// `---`).
    pub fn is_blank(&self) -> bool {
        self.root
            .as_ref()
            .is_none_or(|root| root.is_empty_scalar() && root.props.is_none())
    }

    pub fn value(&self) -> Value {
        self.root
            .as_ref()
            .map_or(Value::Null, |root| root.value.clone())
    }
}

/// A parse failure with its 1-based line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ParseError {
    pub message: String,
    pub line: usize,
}

impl ParseError {
    fn at(text: &str, offset: usize, message: impl Into<String>) -> Self {
        let line = text[..offset.min(text.len())].matches('\n').count() + 1;
        let column = offset.min(text.len())
            - text[..offset.min(text.len())]
                .rfind('\n')
                .map_or(0, |n| n + 1);
        let message = format!("{} at line {line}, column {}", message.into(), column + 1);
        Self { message, line }
    }
}

struct Building {
    node: Node,
    anchor_id: usize,
    pending_key: Option<(Node, Option<usize>)>,
    /// Indicators before this offset belong to earlier children or parents.
    floor: usize,
}

struct Builder<'a> {
    text: &'a str,
    bytes: Vec<usize>,
    cursor: usize,
    tokens: Vec<Token>,
    stack: Vec<Building>,
    anchors: HashMap<usize, (Value, usize)>,
    alias_nodes: usize,
    root: Option<Node>,
    doc_start: Option<usize>,
    documents: usize,
}

pub(crate) fn parse(text: &str) -> Result<Tree, ParseError> {
    // saphyr-parser 0.4 wants a closing bracket one column deeper than the
    // block collection holding the flow collection when nothing but quoted
    // scalars came before it (`tags: [\n  "a"\n]`); npm `yaml` and the spec
    // accept the bracket at the block's own column. Padding such a bracket
    // with one space changes nothing else, so retry with it padded, and map
    // every position in the padded text back to the bracket.
    let mut padded: Vec<usize> = Vec::new();
    loop {
        match parse_padded(text, &padded) {
            Err(Retry::Pad(offset)) if !padded.contains(&offset) && padded.len() < 1000 => {
                padded.push(offset);
                padded.sort_unstable();
            }
            Err(Retry::Pad(offset)) => {
                return Err(ParseError::at(text, offset, "Invalid indentation"));
            }
            Err(Retry::Failed(error)) => return Err(error),
            Ok(tree) => return Ok(tree),
        }
    }
}

enum Retry {
    Pad(usize),
    Failed(ParseError),
}

impl From<ParseError> for Retry {
    fn from(error: ParseError) -> Self {
        Retry::Failed(error)
    }
}

/// Parses `text` with a space inserted before each byte offset in `padded`.
fn parse_padded(text: &str, padded: &[usize]) -> Result<Tree, Retry> {
    let mut source = String::with_capacity(text.len() + padded.len());
    let mut bytes = Vec::with_capacity(text.len() + padded.len() + 1);
    let mut pads = padded.iter().peekable();
    for (at, ch) in text.char_indices() {
        if pads.next_if(|&&offset| offset == at).is_some() {
            source.push(' ');
            bytes.push(at);
        }
        source.push(ch);
        bytes.push(at);
    }
    bytes.push(text.len());
    let mut builder = Builder {
        text,
        bytes,
        cursor: 0,
        tokens: Vec::new(),
        stack: Vec::new(),
        anchors: HashMap::new(),
        alias_nodes: 0,
        root: None,
        doc_start: None,
        documents: 0,
    };
    let mut parser = Parser::new_from_str(&source);
    while let Some(next) = parser.next_event() {
        match next {
            Ok((event, span)) => {
                if builder.event(event, span)? {
                    break;
                }
            }
            Err(error) => {
                let offset = builder.byte(error.marker().index());
                let bracket = matches!(text.as_bytes().get(offset), Some(b']' | b'}'));
                if error.info() == "invalid indentation" && bracket {
                    return Err(Retry::Pad(offset));
                }
                return Err(Retry::Failed(ParseError::at(
                    text,
                    offset,
                    capitalize(error.info()),
                )));
            }
        }
    }
    Ok(Tree {
        root: builder.root,
        tokens: builder.tokens,
        doc_start: builder.doc_start,
    })
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

fn is_blank(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r' | b'\n')
}

impl Builder<'_> {
    fn byte(&self, char_index: usize) -> usize {
        self.bytes
            .get(char_index)
            .copied()
            .unwrap_or(self.text.len())
    }

    fn error(&self, offset: usize, message: &str) -> ParseError {
        ParseError::at(self.text, offset, message)
    }

    /// Handles one event; true at the end of the stream.
    fn event(&mut self, event: Event, span: Span) -> Result<bool, ParseError> {
        let raw = self.byte(span.start.index());
        let raw_end = self.byte(span.end.index());
        match event {
            Event::StreamStart | Event::Nothing | Event::DocumentEnd => {}
            Event::StreamEnd => {
                self.lex_to(self.text.len())?;
                return Ok(true);
            }
            Event::DocumentStart(explicit) => {
                self.documents += 1;
                if self.documents > 1 {
                    return Err(self.error(
                        raw,
                        "Source contains multiple documents; please use YAML.parseAllDocuments()",
                    ));
                }
                if explicit {
                    self.lex_to(raw)?;
                    let marker = self.text[raw..].starts_with("---");
                    if marker {
                        self.lex_to(raw + 3)?;
                        self.doc_start = Some(raw);
                    }
                }
            }
            Event::Alias(id) => {
                self.lex_to(raw)?;
                self.cursor = self.cursor.max(raw_end);
                let Some((value, size)) = self.anchors.get(&id).cloned() else {
                    return Err(self.error(raw, "Unresolved alias"));
                };
                self.alias_nodes += size;
                if self.alias_nodes > MAX_ALIAS_NODES {
                    return Err(self.error(
                        raw,
                        "Excessive alias count indicates a resource exhaustion attack",
                    ));
                }
                let node = Node {
                    kind: Kind::Alias,
                    props: None,
                    anchor: None,
                    start: raw,
                    end: raw_end,
                    tail: raw_end,
                    value,
                };
                self.attach(node, raw)?;
            }
            Event::Scalar(text, style, anchor_id, tag) => {
                let empty = text.is_empty() && style == ScalarStyle::Plain;
                let (props, anchor) = if anchor_id > 0 || tag.is_some() {
                    self.props_at(raw)?
                } else {
                    (None, None)
                };
                let start = match props {
                    Some((_, end)) if empty => end,
                    Some((_, end)) => self.skip_space_and_comments(end),
                    None => raw,
                };
                let (end, tail) = self.scalar_end(style, start, raw_end.max(start), empty)?;
                self.lex_to(start)?;
                if empty && props.is_none() && self.text.as_bytes().get(raw) == Some(&b':') {
                    // saphyr places an empty value on its own `:`.
                    self.lex_to(raw + 1)?;
                }
                self.cursor = self.cursor.max(tail);
                let value = match &tag {
                    // A lone `!` makes the scalar a string.
                    Some(tag) if tag.handle == "!" && tag.suffix.is_empty() => {
                        Value::String(text.to_string())
                    }
                    Some(tag) => resolve_tagged(&text, &format!("{}{}", tag.handle, tag.suffix)),
                    None if style == ScalarStyle::Plain => resolve_plain(&text),
                    None => Value::String(text.to_string()),
                };
                if anchor_id > 0 {
                    self.anchors.insert(anchor_id, (value.clone(), 1));
                }
                let node = Node {
                    kind: Kind::Scalar {
                        style,
                        source: text.into_owned(),
                    },
                    props,
                    anchor,
                    start,
                    end,
                    tail,
                    value,
                };
                self.attach(node, raw)?;
            }
            Event::SequenceStart(anchor_id, tag) => {
                self.start_collection(false, anchor_id, tag.is_some(), raw, raw_end)?;
            }
            Event::MappingStart(anchor_id, tag) => {
                self.start_collection(true, anchor_id, tag.is_some(), raw, raw_end)?;
            }
            Event::SequenceEnd | Event::MappingEnd => self.end_collection(raw)?,
        }
        Ok(false)
    }

    fn start_collection(
        &mut self,
        is_map: bool,
        anchor_id: usize,
        tagged: bool,
        raw: usize,
        raw_end: usize,
    ) -> Result<(), ParseError> {
        // Whoever goes through it needs more room for each level, and the app ends when
        // there's none left.
        const DEEPEST: usize = 100;
        if self.stack.len() >= DEEPEST {
            return Err(self.error(raw, "This is in too many lists or maps"));
        }
        let (props, anchor) = if anchor_id > 0 || tagged {
            self.props_at(raw)?
        } else {
            (None, None)
        };
        let content = match props {
            Some((_, end)) => self.skip_space_and_comments(end),
            None => raw,
        };
        let opener = self.text.as_bytes().get(content).copied();
        // A block map whose first key is a flow map also starts at `{`, but
        // its event's span is empty; a flow collection's covers the bracket.
        let flow = opener == Some(if is_map { b'{' } else { b'[' }) && raw_end > content;
        let in_flow = self.stack.last().is_some_and(|b| match &b.node.kind {
            Kind::Map { flow, .. } | Kind::Seq { flow, .. } => *flow,
            _ => false,
        });
        if flow {
            self.lex_to(content + 1)?;
        }
        let kind = if is_map {
            Kind::Map {
                flow: flow || in_flow,
                bare: !flow && in_flow,
                pairs: Vec::new(),
            }
        } else {
            Kind::Seq {
                flow,
                items: Vec::new(),
            }
        };
        let floor = if flow { content + 1 } else { self.cursor };
        self.stack.push(Building {
            node: Node {
                kind,
                props,
                anchor,
                start: content,
                end: content,
                tail: content,
                value: Value::Null,
            },
            anchor_id,
            pending_key: None,
            floor,
        });
        Ok(())
    }

    fn end_collection(&mut self, raw: usize) -> Result<(), ParseError> {
        let Some(building) = self.stack.pop() else {
            return Err(self.error(raw, "Unbalanced collection"));
        };
        let mut node = building.node;
        if let Some((key, _)) = building.pending_key {
            return Err(self.error(key.start, "Map key without a value"));
        }
        let bracketed = matches!(
            node.kind,
            Kind::Map {
                flow: true,
                bare: false,
                ..
            } | Kind::Seq { flow: true, .. }
        );
        if bracketed {
            // saphyr may place the end on a trailing comma before the bracket.
            let mut close = raw.max(self.cursor);
            let bytes = self.text.as_bytes();
            while let Some(&byte) = bytes.get(close) {
                match byte {
                    b']' | b'}' => break,
                    b',' => close += 1,
                    b'#' => close = line_end(self.text, close),
                    _ if is_blank(byte) => close += 1,
                    _ => return Err(self.error(raw, "Unexpected end of a flow collection")),
                }
            }
            if close >= bytes.len() {
                return Err(self.error(raw, "Unexpected end of a flow collection"));
            }
            self.lex_to(close + 1)?;
            node.end = close + 1;
        } else {
            let (first, last) = match &node.kind {
                Kind::Map { pairs, .. } => {
                    (pairs.first().map(Pair::start), pairs.last().map(Pair::end))
                }
                Kind::Seq { items, .. } => {
                    (items.first().map(Item::start), items.last().map(Item::end))
                }
                _ => (None, None),
            };
            node.start = first.unwrap_or(node.start);
            node.end = last.unwrap_or(node.start);
        }
        node.tail = node.end;
        node.value = self.collection_value(&node)?;
        if building.anchor_id > 0 {
            let size = value_size(&node.value);
            self.anchors
                .insert(building.anchor_id, (node.value.clone(), size));
        }
        self.attach(node, raw)
    }

    /// Adds a finished node to its parent. `raw` is saphyr's position for it,
    /// which places an empty scalar among the indicators.
    fn attach(&mut self, mut node: Node, raw: usize) -> Result<(), ParseError> {
        let tokens = &self.tokens;
        let Some(parent) = self.stack.last_mut() else {
            if self.root.is_some() {
                return Err(ParseError::at(self.text, raw, "Unexpected content"));
            }
            self.root = Some(node);
            return Ok(());
        };
        let bare_empty = node.is_empty_scalar() && node.props.is_none();
        // An empty scalar can sit on its own indicator (see `event`), whose
        // token is then the last one lexed.
        let limit = if bare_empty {
            raw.max(node.start) + 1
        } else {
            node.entry_start()
        };
        match &mut parent.node.kind {
            Kind::Seq { flow, items } => {
                let dash = if *flow {
                    None
                } else {
                    last_token(tokens, TokKind::Dash, parent.floor, limit)
                };
                if bare_empty {
                    if let Some(dash) = dash {
                        place(&mut node, dash + 1);
                    }
                }
                let item = Item { dash, node };
                parent.floor = item.end().max(parent.floor);
                items.push(item);
            }
            Kind::Map { pairs, .. } => match parent.pending_key.take() {
                None => {
                    let question = last_token(tokens, TokKind::Question, parent.floor, limit);
                    if bare_empty {
                        if let Some(question) = question {
                            place(&mut node, question + 1);
                        }
                    }
                    parent.floor = node.end.max(parent.floor);
                    parent.pending_key = Some((node, question));
                }
                Some((key, question)) => {
                    let colon = first_token(tokens, TokKind::Colon, key.end, limit.max(key.end));
                    if bare_empty {
                        if let Some(colon) = colon {
                            place(&mut node, colon + 1);
                        }
                    }
                    let pair = Pair {
                        question,
                        key,
                        colon,
                        value: node,
                    };
                    parent.floor = pair.end().max(parent.floor);
                    pairs.push(pair);
                }
            },
            _ => return Err(ParseError::at(self.text, raw, "Unexpected content")),
        }
        Ok(())
    }

    fn collection_value(&self, node: &Node) -> Result<Value, ParseError> {
        match &node.kind {
            Kind::Seq { items, .. } => Ok(Value::Array(
                items.iter().map(|item| item.node.value.clone()).collect(),
            )),
            Kind::Map { pairs, .. } => {
                let mut map = Map::new();
                for (index, pair) in pairs.iter().enumerate() {
                    if pairs[..index]
                        .iter()
                        .any(|earlier| same_key(&earlier.key.value, &pair.key.value))
                    {
                        return Err(self.error(pair.key.start, "Map keys must be unique"));
                    }
                    map.insert(key_string(&pair.key.value), pair.value.value.clone());
                }
                Ok(Value::Object(js_object(map)))
            }
            _ => Ok(node.value.clone()),
        }
    }

    /// Reads `&anchor` and `!tag` starting at `at`.
    #[allow(clippy::type_complexity)]
    fn props_at(&self, at: usize) -> Result<(Option<(usize, usize)>, Option<String>), ParseError> {
        let bytes = self.text.as_bytes();
        let mut pos = at;
        let mut anchor = None;
        let mut last_end = None;
        while let Some(b'&' | b'!') = bytes.get(pos) {
            let end = prop_end(bytes, pos);
            if let Some(name) = self.text[pos..end].strip_prefix('&') {
                anchor = Some(name.to_string());
            }
            last_end = Some(end);
            pos = end;
            while matches!(bytes.get(pos), Some(b' ' | b'\t')) {
                pos += 1;
            }
        }
        match last_end {
            Some(end) => Ok((Some((at, end)), anchor)),
            None => Err(self.error(at, "Unexpected node properties")),
        }
    }

    fn skip_space_and_comments(&self, mut pos: usize) -> usize {
        let bytes = self.text.as_bytes();
        while let Some(&byte) = bytes.get(pos) {
            if is_blank(byte) {
                pos += 1;
            } else if byte == b'#' {
                pos = line_end(self.text, pos);
            } else {
                break;
            }
        }
        pos
    }

    /// Where a scalar's text ends, and where its kept trailing lines end.
    fn scalar_end(
        &self,
        style: ScalarStyle,
        start: usize,
        raw_end: usize,
        empty: bool,
    ) -> Result<(usize, usize), ParseError> {
        let bytes = self.text.as_bytes();
        if empty {
            return Ok((start, start));
        }
        match style {
            ScalarStyle::Plain => {
                let mut end = raw_end;
                while end > start && is_blank(bytes[end - 1]) {
                    end -= 1;
                }
                if end == start {
                    return Err(self.error(start, "Unexpected scalar position"));
                }
                Ok((end, end))
            }
            ScalarStyle::DoubleQuoted | ScalarStyle::SingleQuoted => {
                let quote = if style == ScalarStyle::DoubleQuoted {
                    b'"'
                } else {
                    b'\''
                };
                if bytes.get(start) != Some(&quote) {
                    return Err(self.error(start, "Unexpected scalar position"));
                }
                let mut pos = start + 1;
                while let Some(&byte) = bytes.get(pos) {
                    if quote == b'"' && byte == b'\\' {
                        pos += 2;
                    } else if byte == quote {
                        if quote == b'\'' && bytes.get(pos + 1) == Some(&b'\'') {
                            pos += 2;
                        } else {
                            return Ok((pos + 1, pos + 1));
                        }
                    } else {
                        pos += 1;
                    }
                }
                Err(self.error(start, "Missing closing quote"))
            }
            ScalarStyle::Literal | ScalarStyle::Folded => {
                if !matches!(bytes.get(start), Some(b'|') | Some(b'>')) {
                    return Err(self.error(start, "Unexpected scalar position"));
                }
                let mut end = raw_end.min(bytes.len());
                while end > start && is_blank(bytes[end - 1]) {
                    end -= 1;
                }
                let header_end = line_end(self.text, start);
                let header = &self.text[start..header_end];
                let header = header.split('#').next().unwrap_or("");
                let tail = if header.contains('+') {
                    match self.text[end..raw_end.min(bytes.len())].rfind('\n') {
                        Some(at) => end + at + 1,
                        None => raw_end.min(bytes.len()),
                    }
                } else {
                    end
                };
                Ok((end, tail))
            }
        }
    }

    fn push_token(&mut self, kind: TokKind, start: usize, end: usize) {
        self.tokens.push(Token { kind, start, end });
    }

    /// Lexes the text between scalars up to `to`.
    fn lex_to(&mut self, to: usize) -> Result<(), ParseError> {
        let to = to.min(self.text.len());
        let bytes = self.text.as_bytes();
        let mut pos = self.cursor;
        while pos < to {
            let byte = bytes[pos];
            let at_line_start = pos == 0 || bytes[pos - 1] == b'\n';
            let next_blank = bytes.get(pos + 1).is_none_or(|&b| is_blank(b));
            let (kind, end) = match byte {
                b' ' | b'\t' | b'\r' | b'\n' => {
                    pos += 1;
                    continue;
                }
                b'#' => (TokKind::Comment, line_end(self.text, pos)),
                b'-' if at_line_start
                    && self.text[pos..].starts_with("---")
                    && bytes.get(pos + 3).is_none_or(|&b| is_blank(b)) =>
                {
                    (TokKind::DocStart, pos + 3)
                }
                b'.' if at_line_start
                    && self.text[pos..].starts_with("...")
                    && bytes.get(pos + 3).is_none_or(|&b| is_blank(b)) =>
                {
                    (TokKind::DocEnd, pos + 3)
                }
                b'%' if at_line_start => (TokKind::Directive, line_end(self.text, pos)),
                b'-' if next_blank => (TokKind::Dash, pos + 1),
                b'?' => (TokKind::Question, pos + 1),
                b':' => (TokKind::Colon, pos + 1),
                b',' => (TokKind::Comma, pos + 1),
                b'[' | b'{' => (TokKind::Open, pos + 1),
                b']' | b'}' => (TokKind::Close, pos + 1),
                b'&' | b'!' => (TokKind::Props, prop_end(bytes, pos)),
                _ if self.text[pos..].starts_with('\u{feff}') => {
                    pos += '\u{feff}'.len_utf8();
                    continue;
                }
                _ => return Err(self.error(pos, "Unexpected YAML structure")),
            };
            if end > to && kind != TokKind::Comment {
                return Err(self.error(pos, "Unexpected YAML structure"));
            }
            self.push_token(kind, pos, end);
            pos = end;
        }
        self.cursor = self.cursor.max(pos);
        Ok(())
    }
}

fn place(node: &mut Node, at: usize) {
    node.start = at;
    node.end = at;
    node.tail = at;
}

fn prop_end(bytes: &[u8], start: usize) -> usize {
    let mut pos = start + 1;
    if bytes.get(start) == Some(&b'!') && bytes.get(pos) == Some(&b'<') {
        while let Some(&byte) = bytes.get(pos) {
            pos += 1;
            if byte == b'>' {
                return pos;
            }
        }
        return pos;
    }
    while let Some(&byte) = bytes.get(pos) {
        if is_blank(byte) || matches!(byte, b',' | b'[' | b']' | b'{' | b'}') {
            break;
        }
        pos += 1;
    }
    pos
}

/// The offset of the line break ending the line that contains `pos` (or the
/// end of the text).
pub(crate) fn line_end(text: &str, pos: usize) -> usize {
    text[pos.min(text.len())..]
        .find(['\n', '\r'])
        .map_or(text.len(), |at| pos + at)
}

fn last_token(tokens: &[Token], kind: TokKind, from: usize, before: usize) -> Option<usize> {
    tokens
        .iter()
        .rev()
        .take_while(|token| token.start >= from)
        .find(|token| token.kind == kind && token.start < before)
        .map(|token| token.start)
}

fn first_token(tokens: &[Token], kind: TokKind, from: usize, before: usize) -> Option<usize> {
    let index = tokens.partition_point(|token| token.start < from);
    tokens[index..]
        .iter()
        .take_while(|token| token.start < before)
        .find(|token| token.kind == kind)
        .map(|token| token.start)
}

/// npm `yaml`'s duplicate-key test: the same resolved scalar (`1` and `"1"`
/// differ, as `===` does).
fn same_key(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(_) | Value::Object(_), _) | (_, Value::Array(_) | Value::Object(_)) => false,
        _ => a == b,
    }
}

fn value_size(value: &Value) -> usize {
    match value {
        Value::Array(items) => 1 + items.iter().map(value_size).sum::<usize>(),
        Value::Object(map) => 1 + map.values().map(value_size).sum::<usize>(),
        _ => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::parse;

    /// Going through one that's deeper ended the app.
    #[test]
    fn only_so_many_lists_are_in_each_other() {
        assert!(parse(&"- ".repeat(90)).is_ok());
        for text in ["- ".repeat(20_000), "[".repeat(20_000), "? ".repeat(20_000)] {
            assert!(parse(&text).is_err());
        }
    }
}
