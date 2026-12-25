//! A body as its file has it. Saving writes the blocks that weren't edited the
//! way they were, with what's between them, whatever Markdown they use. The
//! edits to the others are made in their source.

use super::loss::{difference, Loss};
use super::marked::{Lexer, LinkDef, Token};
use super::merge::merge;
use super::parse::Parser;
use super::serialize::{is_empty_paragraph, render};
use super::{clear_component_raw, document, extensions, BodySyntax, Style};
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
    /// What the source was read as, unless it's text without any Markdown.
    token: Option<Token>,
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
    links: Arc<HashMap<String, LinkDef>>,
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
    /// Whether the gap above it is still as it was.
    in_place: bool,
    nodes: Vec<Arc<Node>>,
    text: String,
    /// Whether the text has all that was in the pieces' source.
    merged: bool,
    /// Whether it reads the same as close to the blocks around it as they were.
    fits: bool,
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
        let mut lexer = extensions::lexer(syntax);
        let tokens = lexer.lex(&text);
        let blocks = Parser.parse_document(&tokens);
        let counts: Vec<usize> = blocks.iter().map(Vec::len).collect();
        let doc = document(&text, blocks);
        let mut original = Original {
            syntax,
            style: Style {
                labels: lexer.links().keys().cloned().collect(),
                ..Style::of(&text)
            },
            newline: match (text.find('\n'), breaks.first()) {
                (Some(first), Some((at, kind))) if first == *at => kind,
                _ => "\n",
            },
            text,
            pieces: Vec::new(),
            gaps: Vec::new(),
            links: Arc::new(lexer.links().clone()),
            by_address: HashMap::new(),
            by_hash: OnceCell::new(),
            written: RefCell::default(),
        };
        original.split(tokens, &counts, &doc, &breaks);
        (doc, original)
    }

    /// Finds the source of each block. Each is a token's, and the tokens follow
    /// each other in the text.
    fn split(
        &mut self,
        tokens: Vec<Token>,
        counts: &[usize],
        doc: &Node,
        breaks: &[(usize, &'static str)],
    ) {
        let text = &self.text;
        let mut gap = Gap::default();
        let mut gap_start = 0;
        let mut push = |range: Range<usize>, nodes: &[Arc<Node>], gap: &mut Gap, token| {
            gap.source = source(text, gap_start..range.start, breaks);
            gap_start = range.end;
            self.gaps.push(std::mem::take(gap));
            self.by_address
                .insert(address(&nodes[0]), self.pieces.len());
            self.pieces.push(Piece {
                nodes: nodes.to_vec(),
                source: source(text, range, breaks),
                token,
            });
        };
        let mut nodes = &doc.content[..];
        let mut at = 0;
        let mut tokens = tokens.into_iter().zip(counts);
        let whole = counts.iter().all(|count| *count == 0) && !is_blank(text);
        // Where a token starts. marked leaves out definitions of a name that has
        // one already.
        let find = |token: &Token, at: usize| {
            if text[at..].starts_with(&token.raw) {
                return Some(at);
            }
            let skipped = text[at..].find(&format!("\n{}", token.raw))?;
            text[at..]
                .trim_start()
                .starts_with('[')
                .then_some(at + skipped + 1)
        };
        while let Some((token, count)) = tokens.next().filter(|_| !whole) {
            let Some(from) = find(&token, at) else {
                break;
            };
            gap.hide(&text[at..from]);
            at = from + token.raw.len();
            let (own, rest) = nodes.split_at(nodes.len().min(*count));
            nodes = rest;
            if own.iter().all(|node| is_empty_paragraph(node)) {
                gap.empty += own.len();
                if own.is_empty() && token.kind != "space" {
                    gap.hide(&token.raw);
                }
                continue;
            }
            let raw = token.raw.trim_start_matches('\n');
            let start = at - raw.len();
            let end = start + raw.trim_end_matches([' ', '\t', '\n']).len();
            push(start..end, own, &mut gap, Some(token));
        }
        // Text without any Markdown, or what's after a token that isn't there.
        let rest = &text[at..];
        if nodes.iter().any(|node| !is_empty_paragraph(node)) {
            let start = text.len() - rest.trim_start().len();
            push(start..at + rest.trim_end().len(), nodes, &mut gap, None);
        }
        gap.source = source(text, gap_start..text.len(), breaks);
        self.gaps.push(gap);
    }

    /// How the file writes what Markdown has several ways for.
    pub fn style(&self) -> &Style {
        &self.style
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
        // Gaps that went with the blocks around them can have more to write.
        let written = |at: usize| {
            self.gaps[(*next).min(at)..at]
                .iter()
                .all(|gap| gap.hidden.is_empty())
        };
        if let Some(at) = at.filter(|at| Some(*at) == was && written(*at)) {
            let gap = &self.gaps[at];
            let same = after.is_none() || empty == gap.empty;
            if same && gap.fits(before, after) {
                out.push_str(gap.source.in_file());
                *next = at + 1;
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

    /// The first block that can't be written anew without changing what it says.
    /// One that's never edited stays as it is all the same.
    pub fn loss(&self) -> Option<Loss> {
        let mut lexer = self.lexer();
        self.pieces.iter().find_map(|piece| {
            let before = &piece.source.text;
            let after = self.render_anew(&piece.nodes);
            let after = after.trim_end_matches([' ', '\n']);
            if after == before {
                return None;
            }
            let near = difference(piece.token.as_ref()?, after, &mut lexer)?;
            let at = before.find(&near).filter(|_| !near.is_empty());
            // Without text around it, it's the first line that's different.
            let same = |(a, b): &(&str, &str)| a == b;
            let first = || before.lines().zip(after.lines()).take_while(same).count();
            let line = at.map_or_else(first, |at| before[..at].matches('\n').count());
            Some(Loss {
                line: self.text[..piece.source.range.start].matches('\n').count() + line + 1,
                source: before.lines().nth(line).unwrap_or("").to_string(),
            })
        })
    }

    /// A lexer for part of the body.
    fn lexer(&self) -> Lexer {
        let mut lexer = extensions::lexer(self.syntax);
        lexer.known_links = self.links.clone();
        lexer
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

    fn chunks(&self, nodes: &[Arc<Node>], units: &[Unit]) -> Vec<Chunk<'_>> {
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
                        None => {
                            let was = self.gaps.get(pieces.start).map(|gap| gap.empty);
                            let in_place = was == Some(run[0].empty);
                            Text::Written(self.edited(&nodes[range], &pieces, in_place))
                        }
                    },
                    before: (!pieces.is_empty()).then_some(pieces.start),
                    after: (!pieces.is_empty()).then_some(pieces.end),
                    exact: false,
                    empty: run[0].empty,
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
            let follows = follows && first && units[index].empty == self.gaps[piece].empty;
            let ends = index + 1 == units.len() || piece + 1 < self.pieces.len();
            let source = &self.pieces[piece];
            let fits = (!source.needs_its_place() || follows) && (!source.is_open() || ends);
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
    fn edited(&self, nodes: &[Arc<Node>], pieces: &Range<usize>, in_place: bool) -> Edited {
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
                known.pieces == *pieces
                    && known.in_place == in_place
                    && known.nodes.len() == nodes.len()
                    && same
            })
            .cloned();
        known.unwrap_or_else(|| {
            // Indented code needs what it was below, as in `needs_its_place`.
            let merged = self.merged(nodes, pieces).filter(|text| {
                !text.starts_with([' ', '\t']) || in_place && self.fits(text, nodes, pieces)
            });
            let is_merged = merged.is_some();
            let text = merged.unwrap_or_else(|| self.render(nodes));
            // Space at the end of a text isn't part of it. What the file has
            // there is in the gap.
            let text = text.trim_end_matches([' ', '\n']).to_string();
            Edited {
                pieces: pieces.clone(),
                in_place,
                nodes: nodes.to_vec(),
                merged: is_merged,
                fits: self.fits(&text, nodes, pieces),
                text,
            }
        })
    }

    fn merged(&self, nodes: &[Arc<Node>], pieces: &Range<usize>) -> Option<String> {
        if pieces.is_empty() {
            return None;
        }
        let mut base = Vec::new();
        for piece in pieces.clone() {
            if piece > pieces.start {
                base.extend(vec![empty_paragraph(); self.gaps[piece].empty]);
            }
            base.extend(self.pieces[piece].nodes.iter().cloned());
        }
        let theirs = self.render_anew(nodes);
        let text = merge(&self.render_anew(&base), self.source_of(pieces), &theirs)?;
        let text = text.trim_matches('\n').to_string();
        let hidden = self.gaps[pieces.start + 1..pieces.end].iter();
        let whole = hidden.into_iter().all(|gap| text.contains(&gap.hidden));
        // Text below it has to stay out of it, which code without an end takes in.
        let below = Arc::new(Node::text("below", Vec::new()));
        let below = Node::new(NodeKind::Paragraph, Attrs::new(), vec![below]);
        let mut all = nodes.to_vec();
        all.push(Arc::new(below));
        let ends = || self.reads_as(&format!("{text}\n\nbelow"), &all);
        (whole && !is_blank(&text) && ends()).then_some(text)
    }

    /// Whether `text` can be where `pieces` were, with the same around it.
    fn fits(&self, text: &str, nodes: &[Arc<Node>], pieces: &Range<usize>) -> bool {
        if pieces.is_empty() || is_blank(text) {
            return false;
        }
        // Other tools can see more in how close blocks are than Posto does.
        let kind = |node: Option<&Arc<Node>>| node.map(|node| node.kind);
        let (first, last) = (&self.pieces[pieces.start], &self.pieces[pieces.end - 1]);
        if kind(nodes.first()) != kind(first.nodes.first())
            || kind(nodes.last()) != kind(last.nodes.last())
        {
            return false;
        }
        let (mut whole, mut all) = (String::new(), Vec::new());
        if let Some(before) = pieces.start.checked_sub(1) {
            all.extend(self.pieces[before].nodes.iter().cloned());
            all.extend(vec![empty_paragraph(); self.gaps[pieces.start].empty]);
            whole += &self.pieces[before].source.text;
            whole += &self.gaps[pieces.start].source.text;
        }
        all.extend(nodes.iter().cloned());
        whole += text;
        if let Some(after) = self.pieces.get(pieces.end) {
            all.extend(vec![empty_paragraph(); self.gaps[pieces.end].empty]);
            all.extend(after.nodes.iter().cloned());
            whole += &self.gaps[pieces.end].source.text;
            whole += &after.source.text;
        }
        self.reads_as(&whole, &all)
    }

    /// Whether `text` is Markdown for these blocks.
    fn reads_as(&self, text: &str, nodes: &[Arc<Node>]) -> bool {
        // Tabs are as wide as what's before them leaves.
        let tabs = text.contains('\t');
        let blocks = |text: &str| -> Vec<String> {
            let blocks = text.trim().split("\n\n");
            blocks
                .map(|block| block.trim_end_matches(' ').to_string())
                .collect()
        };
        let same = |a: &str, b: &str| {
            blocks(a) == blocks(b) || tabs && a.split_whitespace().eq(b.split_whitespace())
        };
        let read = |text: &str| {
            let blocks = Parser.parse_document(&self.lexer().lex(text));
            self.render_anew(&document(text, blocks).content)
        };
        let expected = self.render_anew(nodes);
        let result = read(text);
        same(&result, &expected) || same(&result, &read(&expected))
    }

    /// The same as [`Self::render`] with components written from what's in them
    /// rather than as their source.
    fn render_anew(&self, nodes: &[Arc<Node>]) -> String {
        let doc = Node::new(NodeKind::Doc, Attrs::new(), nodes.to_vec());
        render(
            &clear_component_raw(&Arc::new(doc)),
            self.syntax,
            &self.style,
        )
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
                let mark = source.trim_start_matches(' ').chars().next();
                let Some(mark) = mark.filter(|mark| matches!(mark, '`' | '~')) else {
                    return false;
                };
                let fence = |line: &str| line.len() - line.trim_start_matches(mark).len();
                let opening = fence(source.trim_start_matches(' '));
                let last = source.lines().skip(1).last().unwrap_or("").trim();
                fence(last) < opening || fence(last) < last.len()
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
        let blank = |space: &str| space.matches('\n').count() > 1;
        let start = &text[..text.len() - text.trim_start().len()];
        let end = &text[text.trim_end().len()..];
        let ends = before.is_none_or(|chunk| chunk.fits() || blank(start));
        let starts = after.is_none_or(|chunk| chunk.fits() || blank(end));
        ends && starts || before.is_none() && is_blank(text) || after.is_none() && is_blank(text)
    }
}

impl Chunk<'_> {
    fn fits(&self) -> bool {
        match &self.text {
            Text::File(_) => self.exact,
            Text::Written(edited) => self.exact || edited.fits,
        }
    }
}
