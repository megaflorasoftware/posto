//! A body as its file has it. Saving writes the blocks that weren't edited the
//! way they were, with what's between them, whatever Markdown they use. The
//! edits to the others are made in their source.

use super::js::js_re;
use super::marked::Token;
use super::merge::merge;
use super::parse::Parser;
use super::serialize::{is_tag, render};
use super::{document, extensions, BodySyntax, Style};
use crate::model::{Attrs, Node, NodeKind};
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;

/// Blocks that belong together in the source.
#[derive(Clone, Debug)]
struct Piece {
    nodes: Vec<Arc<Node>>,
    source: Source,
}

/// What's between two pieces, or at the start or end.
#[derive(Clone, Debug, Default)]
struct Gap {
    source: Source,
    /// How many empty paragraphs the editor has for it.
    empty: usize,
    /// Markdown in it that the editor doesn't show, such as link definitions.
    hidden: String,
}

#[derive(Clone, Debug, Default)]
struct Source {
    /// Where it is, with every line break one character.
    range: Range<usize>,
    text: String,
    /// The text in the file, if its line breaks are different.
    file: Option<String>,
}

impl Source {
    fn in_file(&self) -> &str {
        self.file.as_deref().unwrap_or(&self.text)
    }
}

#[derive(Clone, Debug)]
pub struct Original {
    syntax: BodySyntax,
    style: Style,
    /// The body, with every line break one character.
    text: String,
    newline: &'static str,
    pieces: Vec<Piece>,
    /// What's before each piece, and after the last.
    gaps: Vec<Gap>,
    /// Link definitions, which any block can use.
    definitions: String,
    /// The piece each first node is in, by its address.
    by_address: HashMap<usize, usize>,
    by_hash: OnceCell<HashMap<u64, Vec<usize>>>,
    /// The edited parts as last written, as most changes are to one of them.
    written: RefCell<Vec<Edited>>,
}

/// Blocks in the place of some pieces.
#[derive(Clone, Debug)]
struct Edited {
    pieces: Range<usize>,
    nodes: Vec<Arc<Node>>,
    text: String,
    /// Whether the text has all that was in the pieces' source.
    merged: bool,
}

/// Part of the document: a piece, or another block.
struct Unit {
    nodes: Range<usize>,
    piece: Option<usize>,
    /// How many empty paragraphs are above it.
    empty: usize,
}

/// Part of the file to write.
struct Chunk<'a> {
    text: Text<'a>,
    /// The gaps that were around it.
    before: Option<usize>,
    after: Option<usize>,
    /// It's as it was, so what's around it can be too.
    exact: bool,
    empty: usize,
    first: &'a Node,
    last: &'a Node,
}

enum Text<'a> {
    File(&'a str),
    Written(Edited),
}

fn address(node: &Arc<Node>) -> usize {
    Arc::as_ptr(node) as usize
}

fn hash(node: &Node, state: &mut impl Hasher) {
    (node.kind, &node.text, node.content.len(), node.marks.len()).hash(state);
    for child in &node.content {
        hash(child, state);
    }
}

fn hash_of(node: &Node) -> u64 {
    let mut state = DefaultHasher::new();
    hash(node, &mut state);
    state.finish()
}

fn is_empty_paragraph(node: &Node) -> bool {
    node.kind == NodeKind::Paragraph && node.content.is_empty()
}

fn is_blank(text: &str) -> bool {
    text.trim().is_empty()
}

/// `file` with every line break as `\n`, and where the others were.
fn line_breaks(file: &str) -> (String, Vec<(usize, &'static str)>) {
    let mut text = String::with_capacity(file.len());
    let mut breaks = Vec::new();
    let mut rest = file;
    while let Some(at) = rest.find('\r') {
        text.push_str(&rest[..at]);
        let kind = match rest[at..].starts_with("\r\n") {
            true => "\r\n",
            false => "\r",
        };
        breaks.push((text.len(), kind));
        text.push('\n');
        rest = &rest[at + kind.len()..];
    }
    text.push_str(rest);
    (text, breaks)
}

fn source(text: &str, range: Range<usize>, breaks: &[(usize, &'static str)]) -> Source {
    let from = breaks.partition_point(|(at, _)| *at < range.start);
    let to = breaks.partition_point(|(at, _)| *at < range.end);
    let file = (from < to).then(|| {
        let mut file = String::with_capacity(range.len() + to - from);
        let mut start = range.start;
        for (at, kind) in &breaks[from..to] {
            file.push_str(&text[start..*at]);
            file.push_str(kind);
            start = at + 1;
        }
        file + &text[start..range.end]
    });
    Source {
        text: text[range.clone()].to_string(),
        range,
        file,
    }
}

impl Original {
    /// Reads a body, and the document for it.
    pub fn read(file: &str, syntax: BodySyntax) -> (Arc<Node>, Original) {
        let (text, breaks) = line_breaks(file);
        let tokens = extensions::lexer(syntax).lex(&text);
        let blocks = Parser.parse_document(&tokens);
        let counts: Vec<usize> = blocks.iter().map(Vec::len).collect();
        let doc = document(&text, blocks);
        let mut original = Original {
            syntax,
            style: Style::of(&text),
            newline: match (text.find('\n'), breaks.first()) {
                (Some(first), Some((at, kind))) if first == *at => kind,
                _ => "\n",
            },
            text,
            pieces: Vec::new(),
            gaps: Vec::new(),
            definitions: String::new(),
            by_address: HashMap::new(),
            by_hash: OnceCell::new(),
            written: RefCell::default(),
        };
        original.split(&tokens, &counts, &doc, &breaks);
        (doc, original)
    }

    /// Finds the source of each block. Each is a token's, and the tokens follow
    /// each other in the text.
    fn split(
        &mut self,
        tokens: &[Token],
        counts: &[usize],
        doc: &Node,
        breaks: &[(usize, &'static str)],
    ) {
        let text = &self.text;
        let mut gap = Gap::default();
        let mut gap_start = 0;
        let mut at = 0;
        let mut nodes = doc.content.iter();
        let mut push =
            |range: Range<usize>, nodes: Vec<Arc<Node>>, gap: &mut Gap, start: &mut usize| {
                gap.source = source(text, *start..range.start, breaks);
                *start = range.end;
                self.gaps.push(std::mem::take(gap));
                self.by_address
                    .insert(address(&nodes[0]), self.pieces.len());
                self.pieces.push(Piece {
                    nodes,
                    source: source(text, range, breaks),
                });
            };
        if counts.iter().all(|count| *count == 0) && !is_blank(text) {
            // It's shown as the text it is.
            let shown: Vec<_> = doc.content.to_vec();
            let start = text.len() - text.trim_start().len();
            if !shown.iter().all(|node| is_empty_paragraph(node)) {
                push(
                    start..text.trim_end().len(),
                    shown,
                    &mut gap,
                    &mut gap_start,
                );
            }
        } else {
            for (token, count) in tokens.iter().zip(counts) {
                let from = match text[at..].starts_with(&token.raw) {
                    true => at,
                    // marked leaves out definitions of a name that has one.
                    false => match text[at..].find(&format!("\n{}", token.raw)) {
                        Some(skipped) => {
                            gap.hide(&text[at..at + skipped]);
                            at + skipped + 1
                        }
                        None => at,
                    },
                };
                at = (from + token.raw.len()).min(text.len());
                let nodes: Vec<_> = nodes.by_ref().take(*count).cloned().collect();
                if nodes.iter().all(|node| is_empty_paragraph(node)) {
                    gap.empty += nodes.len();
                    if nodes.is_empty() && token.kind != "space" {
                        gap.hide(&token.raw);
                        if token.kind == "def" {
                            self.definitions.push_str(&token.raw);
                            self.definitions.push('\n');
                        }
                    }
                    continue;
                }
                let raw = token.raw.trim_start_matches('\n');
                let start = at - raw.len();
                let end = start + raw.trim_end_matches([' ', '\t', '\n']).len();
                push(start..end, nodes, &mut gap, &mut gap_start);
            }
        }
        gap.source = source(text, gap_start..text.len(), breaks);
        self.gaps.push(gap);
    }

    /// The Markdown to save for a document that started out as this one.
    pub fn write(&self, doc: &Node) -> String {
        let nodes = &doc.content;
        let units = self.units(nodes);
        if units.is_empty() {
            // Nothing is left, unless there was nothing to begin with.
            return match self.pieces.is_empty() {
                true => self.gaps[0].source.in_file().to_string(),
                false => String::new(),
            };
        }
        let chunks = self.chunks(nodes, &units);
        let mut out = String::new();
        // The first gap whose hidden Markdown isn't written yet.
        let mut next = 0;
        let mut previous: Option<&Chunk> = None;
        for chunk in &chunks {
            self.write_gap(previous, Some(chunk), &mut next, &mut out);
            match &chunk.text {
                Text::File(text) => out.push_str(text),
                Text::Written(edited) => {
                    self.push(&edited.text, &mut out);
                    if edited.merged {
                        next = next.max(edited.pieces.end);
                    }
                }
            }
            previous = Some(chunk);
        }
        self.write_gap(previous, None, &mut next, &mut out);
        let edited = chunks.into_iter().filter_map(|chunk| match chunk.text {
            Text::Written(edited) => Some(edited),
            Text::File(_) => None,
        });
        self.written.replace(edited.collect());
        out
    }

    /// Writes what's between two chunks, or before the first or after the last.
    fn write_gap(
        &self,
        before: Option<&Chunk>,
        after: Option<&Chunk>,
        next: &mut usize,
        out: &mut String,
    ) {
        let at = match (before, after) {
            (_, Some(after)) => after.before,
            (_, None) => Some(self.pieces.len()),
        };
        let was = before.map_or(Some(0), |before| before.after);
        let empty = after.map_or(0, |after| after.empty);
        if let Some(gap) = at.filter(|_| at == was).map(|at| &self.gaps[at]) {
            let same = after.is_none() || empty == gap.empty;
            if same && gap.fits(before, after) {
                out.push_str(gap.source.in_file());
                *next = at.map_or(*next, |at| at + 1);
                return;
            }
        }
        let mut hidden = String::new();
        if let Some(at) = at {
            for gap in self.gaps[*next..(at + 1).max(*next)].iter() {
                if !gap.hidden.is_empty() {
                    hidden.push_str("\n\n");
                    hidden.push_str(&gap.hidden);
                }
            }
            *next = (at + 1).max(*next);
        }
        let mut text = hidden;
        if after.is_some() {
            text.push_str("\n\n");
            for index in 0..empty {
                text.push_str(if index > 0 { "&nbsp;\n\n" } else { "\n\n" });
            }
        } else if self.gaps[self.pieces.len()].source.text.ends_with('\n') {
            text.push('\n');
        }
        // At the start there's nothing to keep a distance from.
        let text = match before {
            Some(_) => text.as_str(),
            None => text.strip_prefix("\n\n").unwrap_or(&text),
        };
        self.push(text, out);
    }

    fn push(&self, text: &str, out: &mut String) {
        match self.newline {
            "\n" => out.push_str(text),
            newline => out.push_str(&text.replace('\n', newline)),
        }
    }

    fn units(&self, nodes: &[Arc<Node>]) -> Vec<Unit> {
        let mut units = Vec::new();
        let (mut at, mut empty, mut expected) = (0, 0, 0);
        while at < nodes.len() {
            let piece = self.find(&nodes[at..], expected);
            if piece.is_none() && is_empty_paragraph(&nodes[at]) {
                empty += 1;
                at += 1;
                continue;
            }
            let length = piece.map_or(1, |piece| self.pieces[piece].nodes.len());
            expected = piece.map_or(expected, |piece| piece + 1);
            units.push(Unit {
                nodes: at..at + length,
                piece,
                empty: std::mem::take(&mut empty),
            });
            at += length;
        }
        units
    }

    /// The piece that `nodes` start with. Several can be the same, so it's the
    /// one closest to where it's expected.
    fn find(&self, nodes: &[Arc<Node>], expected: usize) -> Option<usize> {
        let first = &nodes[0];
        let is = |piece: &usize| {
            self.pieces.get(*piece).is_some_and(|piece| {
                nodes.len() >= piece.nodes.len()
                    && piece
                        .nodes
                        .iter()
                        .zip(nodes)
                        .all(|(a, b)| Arc::ptr_eq(a, b) || a == b)
            })
        };
        let known = self.by_address.get(&address(first)).copied().filter(is);
        if known.is_some() || is_empty_paragraph(first) {
            return known;
        }
        [expected, expected + 1].into_iter().find(is).or_else(|| {
            let by_hash = self.by_hash.get_or_init(|| {
                let mut pieces: HashMap<u64, Vec<usize>> = HashMap::new();
                for (index, piece) in self.pieces.iter().enumerate() {
                    pieces
                        .entry(hash_of(&piece.nodes[0]))
                        .or_default()
                        .push(index);
                }
                pieces
            });
            let same = by_hash.get(&hash_of(first))?.iter().copied().filter(is);
            same.min_by_key(|piece| piece.abs_diff(expected))
        })
    }

    fn chunks<'a>(&'a self, nodes: &'a [Arc<Node>], units: &[Unit]) -> Vec<Chunk<'a>> {
        let mut chunks: Vec<Chunk> = Vec::new();
        let kept = self.kept(units);
        // How far the units and pieces are covered.
        let (mut unit, mut piece) = (0, 0);
        for at in kept.iter().copied().chain([units.len()]) {
            let end = units
                .get(at)
                .and_then(|unit| unit.piece)
                .unwrap_or(self.pieces.len());
            // Pieces that were moved here keep their source.
            let moved = |unit: &Unit| {
                unit.piece.is_some_and(|piece| {
                    let piece = &self.pieces[piece];
                    !piece.needs_its_place() && !piece.is_open()
                })
            };
            let edited = &units[unit..at];
            let pieces = match edited.iter().any(moved) {
                true => piece..piece,
                false => piece..end,
            };
            for run in edited.chunk_by(|a, b| !moved(a) && !moved(b)) {
                let range = run[0].nodes.start..run[run.len() - 1].nodes.end;
                let chunk = Chunk {
                    text: match run[0].piece.filter(|_| moved(&run[0])) {
                        Some(piece) => Text::File(self.pieces[piece].source.in_file()),
                        None => Text::Written(self.edited(&nodes[range.clone()], &pieces)),
                    },
                    before: (!pieces.is_empty()).then_some(pieces.start),
                    after: (!pieces.is_empty()).then_some(pieces.end),
                    exact: false,
                    empty: run[0].empty,
                    first: &nodes[range.start],
                    last: &nodes[range.end - 1],
                };
                let exact = matches!(&chunk.text, Text::Written(edited)
                    if !pieces.is_empty() && edited.text == self.source_of(&pieces));
                chunks.push(Chunk { exact, ..chunk });
            }
            if let Some(kept) = units.get(at) {
                chunks.push(Chunk {
                    text: Text::File(self.pieces[end].source.in_file()),
                    before: Some(end),
                    after: Some(end + 1),
                    exact: true,
                    empty: kept.empty,
                    first: &nodes[kept.nodes.start],
                    last: &nodes[kept.nodes.end - 1],
                });
            }
            (unit, piece) = (at + 1, end + 1);
        }
        // Text that comes to nothing, such as an empty heading.
        let mut empty = 0;
        chunks.retain_mut(|chunk| {
            chunk.empty += std::mem::take(&mut empty);
            let blank = matches!(&chunk.text, Text::Written(edited) if is_blank(&edited.text));
            if blank {
                empty = chunk.empty + 1;
            }
            !blank
        });
        chunks
    }

    /// The units that are still in their place: the most pieces that come in
    /// the order they had.
    fn kept(&self, units: &[Unit]) -> Vec<usize> {
        // The unit that ends the best run of each length, and the one before
        // each unit in its run.
        let mut ends: Vec<usize> = Vec::new();
        let mut before: Vec<Option<usize>> = vec![None; units.len()];
        for (index, unit) in units.iter().enumerate() {
            let Some(piece) = unit.piece else { continue };
            let length = ends.partition_point(|end| units[*end].piece < Some(piece));
            before[index] = length.checked_sub(1).map(|length| ends[length]);
            match ends.get_mut(length) {
                Some(end) => *end = index,
                None => ends.push(index),
            }
        }
        let mut kept = Vec::new();
        let mut at = ends.last().copied();
        while let Some(index) = at {
            kept.push(index);
            at = before[index];
        }
        kept.reverse();
        let mut previous: Option<(usize, usize)> = None;
        kept.retain(|&index| {
            let Some(piece) = units[index].piece else {
                return false;
            };
            let follows =
                previous.is_none_or(|(unit, before)| unit + 1 == index && before + 1 == piece);
            let first = previous.is_some() || index == 0 && piece == 0;
            let ends = index + 1 == units.len() || piece + 1 < self.pieces.len();
            let source = &self.pieces[piece];
            let fits =
                (!source.needs_its_place() || follows && first) && (!source.is_open() || ends);
            if fits {
                previous = Some((index, piece));
            }
            fits
        });
        kept
    }

    fn source_of(&self, pieces: &Range<usize>) -> &str {
        let start = self.pieces[pieces.start].source.range.start;
        &self.text[start..self.pieces[pieces.end - 1].source.range.end]
    }

    /// The Markdown for blocks in the place of some pieces, which is those
    /// pieces' own with the edits made in it if that comes to the same.
    fn edited(&self, nodes: &[Arc<Node>], pieces: &Range<usize>) -> Edited {
        let known = self
            .written
            .borrow()
            .iter()
            .find(|known| {
                let same = known
                    .nodes
                    .iter()
                    .zip(nodes)
                    .all(|(a, b)| Arc::ptr_eq(a, b));
                known.pieces == *pieces && known.nodes.len() == nodes.len() && same
            })
            .cloned();
        known.unwrap_or_else(|| {
            let theirs = self.render(nodes);
            let merged = self.merged(&theirs, pieces);
            Edited {
                pieces: pieces.clone(),
                nodes: nodes.to_vec(),
                merged: merged.is_some(),
                text: merged.unwrap_or(theirs),
            }
        })
    }

    fn merged(&self, theirs: &str, pieces: &Range<usize>) -> Option<String> {
        if pieces.is_empty() || is_blank(theirs) {
            return None;
        }
        let ours = self.source_of(pieces);
        let base: Vec<_> = pieces
            .clone()
            .flat_map(|piece| {
                let empty = match piece == pieces.start {
                    true => 0,
                    false => self.gaps[piece].empty,
                };
                let empty = std::iter::repeat_with(empty_paragraph).take(empty);
                empty.chain(self.pieces[piece].nodes.iter().cloned())
            })
            .collect();
        let text = merge(&self.render(&base), ours, theirs)?;
        let hidden = self.gaps[pieces.start + 1..pieces.end]
            .iter()
            .map(|gap| &gap.hidden);
        if hidden
            .into_iter()
            .any(|hidden| !text.contains(hidden.as_str()))
        {
            return None;
        }
        let read = |text: &str| {
            let doc = super::parse(&format!("{text}\n\n{}", self.definitions), self.syntax);
            render(&doc, self.syntax, &self.style)
        };
        let result = read(&text);
        let same = result.trim_end() == theirs.trim_end();
        (same || result == read(theirs)).then_some(text)
    }

    fn render(&self, nodes: &[Arc<Node>]) -> String {
        let doc = Node::new(NodeKind::Doc, Attrs::new(), nodes.to_vec());
        render(&doc, self.syntax, &self.style)
    }
}

fn empty_paragraph() -> Arc<Node> {
    Arc::new(Node::new(NodeKind::Paragraph, Attrs::new(), Vec::new()))
}

impl Piece {
    /// Indented code, for one, belongs to a list if it comes after one.
    fn needs_its_place(&self) -> bool {
        self.source.text.starts_with([' ', '\t'])
    }

    /// Whether what follows would be part of it, as with code without an end.
    fn is_open(&self) -> bool {
        let source = &self.source.text;
        match self.nodes.last().map(|node| node.kind) {
            Some(NodeKind::CodeBlock) => {
                let last = source.lines().skip(1).last().unwrap_or("").trim();
                !source.starts_with([' ', '\t']) && !js_re!(r"^(`{3,}|~{3,})$").is_match(last)
            }
            Some(NodeKind::HtmlBlock) => {
                source.rfind("<!--") > source.rfind("-->") && source.contains("<!--")
            }
            _ => false,
        }
    }
}

impl Gap {
    fn hide(&mut self, markdown: &str) {
        let markdown = markdown.trim_matches('\n');
        if !self.hidden.is_empty() && !markdown.is_empty() {
            self.hidden.push('\n');
        }
        self.hidden.push_str(markdown);
    }

    /// Whether it can stay when what's around it changed. Text that's on the
    /// next line can become part of what's above it.
    fn fits(&self, before: Option<&Chunk>, after: Option<&Chunk>) -> bool {
        let text = &self.source.text;
        let exact = |chunk: Option<&Chunk>| chunk.is_none_or(|chunk| chunk.exact);
        if exact(before) && exact(after) {
            return true;
        }
        let blank = |space: &str| space.matches('\n').count() > 1;
        let start = &text[..text.len() - text.trim_start().len()];
        let end = &text[text.trim_end().len()..];
        if (before.is_none() || blank(start)) && (after.is_none() || blank(end)) {
            return true;
        }
        let (Some(before), Some(after)) = (before, after) else {
            return is_blank(text);
        };
        let heading =
            before.first.kind == NodeKind::Heading && std::ptr::eq(before.first, before.last);
        let interrupts = ["#", "```", "~~~"]
            .iter()
            .any(|start| after.text().starts_with(start));
        is_blank(text)
            && text.contains('\n')
            && (heading || interrupts || is_tag(before.last) || is_tag(after.first))
    }
}

impl Chunk<'_> {
    fn text(&self) -> &str {
        match &self.text {
            Text::File(text) => text,
            Text::Written(edited) => &edited.text,
        }
    }
}
