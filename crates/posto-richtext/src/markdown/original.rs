//! A body as its file has it. Saving writes the blocks that weren't edited the
//! way they were, with what's between them, whatever Markdown they use. The
//! edits to the others are made in their source.

use super::js::js_re;
use super::loss::{difference, Loss};
use super::marked::{Lexer, LinkDef, Token};
use super::merge::merge;
use super::parse::Parser;
use super::serialize::{is_empty_paragraph, other_marker, render, Rendering};
use super::{clear_component_raw, document, extensions, BodySyntax, Style};
use crate::model::{Attrs, Node, NodeKind};
use serde_json::Value;
use std::cell::{OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;

/// Blocks that belong together in the source.
#[derive(Clone, Debug)]
struct Piece {
    nodes: Vec<Arc<Node>>,
    source: Source,
    /// Link definitions inside of it, which are for the whole document.
    definitions: Vec<(String, String)>,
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
    nodes: &'a [Arc<Node>],
}

enum Text<'a> {
    File(&'a str),
    Written(Edited),
    /// With another list marker than the file has. The number is the first gap
    /// that isn't in it, as in [`Edited::merged`].
    Marked(String, Option<usize>),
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
    pub fn read(file: &str, syntax: &BodySyntax) -> (Arc<Node>, Original) {
        let (text, breaks) = line_breaks(file);
        let mut lexer = extensions::lexer(syntax);
        let tokens = lexer.lex(&text);
        let blocks = Parser.parse_document(&tokens);
        let counts: Vec<usize> = blocks.iter().map(Vec::len).collect();
        let doc = document(&text, blocks);
        let mut original = Original {
            syntax: syntax.clone(),
            style: Style::of(&text, lexer.links().keys().cloned()),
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
        let mut push =
            |range: Range<usize>, nodes: &[Arc<Node>], gap: &mut Gap, token: Option<Token>| {
                gap.source = source(text, gap_start..range.start, breaks);
                gap_start = range.end;
                self.gaps.push(std::mem::take(gap));
                self.by_address
                    .insert(address(&nodes[0]), self.pieces.len());
                self.pieces.push(Piece {
                    nodes: nodes.to_vec(),
                    source: source(text, range, breaks),
                    definitions: token.as_ref().map_or(Vec::new(), nested_definitions),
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
                Text::Marked(text, whole) => {
                    self.push(text, &mut out);
                    next = next.max(whole.unwrap_or(0));
                }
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
            Text::File(_) | Text::Marked(..) => None,
        });
        self.written.replace(edited.collect());
        self.write_definitions(&mut out);
        out
    }

    /// Adds the definitions that went with the blocks they were in, if they're
    /// still used.
    fn write_definitions(&self, out: &mut String) {
        for (label, definition) in self.pieces.iter().flat_map(|piece| &piece.definitions) {
            let text = out.replace("\r\n", "\n");
            if text.contains(definition.as_str()) || !uses_label(&text, label) {
                continue;
            }
            let end = out.trim_end().len();
            let space = out.split_off(end);
            self.push(&format!("\n\n{definition}"), out);
            out.push_str(&space);
        }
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
        let mut lexer = extensions::lexer(&self.syntax);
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
                        None => {
                            let was = self.gaps.get(pieces.start).map(|gap| gap.empty);
                            let in_place = was == Some(run[0].empty);
                            Text::Written(self.edited(&nodes[range.clone()], &pieces, in_place))
                        }
                    },
                    before: (!pieces.is_empty()).then_some(pieces.start),
                    after: (!pieces.is_empty()).then_some(pieces.end),
                    exact: false,
                    empty: run[0].empty,
                    nodes: &nodes[range],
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
                    nodes: &nodes[kept.nodes.clone()],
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
        self.separate_lists(&mut chunks);
        chunks
    }

    /// Gives lists that are right below another like it a different marker, or
    /// they'd be one.
    fn separate_lists(&self, chunks: &mut [Chunk]) {
        let list =
            |node: Option<&Arc<Node>>| node.map(|node| node.kind).filter(|kind| kind.is_list());
        for at in 1..chunks.len() {
            let (above, rest) = chunks.split_at_mut(at);
            let (above, chunk) = (&above[at - 1], &mut rest[0]);
            let kind = list(chunk.nodes.first());
            if kind.is_none() || kind != list(above.nodes.last()) {
                continue;
            }
            // Something that isn't shown is between them, or they're two in the
            // file already, with the same between them.
            let gap = above.after.filter(|_| above.after == chunk.before);
            let gap = gap.map(|gap| &self.gaps[gap]);
            let apart = |gap: &Gap| {
                let same = chunk.empty == gap.empty;
                let exact = above.exact && chunk.exact;
                !gap.hidden.is_empty() || same && (exact || !is_blank(&gap.source.text))
            };
            if gap.is_some_and(apart) {
                continue;
            }
            let (Some(kind), Some(marker)) = (kind, last_marker(above.text())) else {
                continue;
            };
            if first_marker(chunk.text()) != Some(marker) {
                continue;
            }
            let below = chunks
                .get(at + 1)
                .filter(|below| list(below.nodes.first()) == Some(kind));
            let avoid = [
                Some(marker),
                below.and_then(|below| first_marker(below.text())),
            ];
            let avoid: Vec<char> = avoid.into_iter().flatten().collect();
            let marker = other_marker(kind, &avoid);
            let chunk = &mut chunks[at];
            // In its source, if that comes to the same.
            let ours = chunk.text().replace("\r\n", "\n");
            let theirs = self.render_marked(chunk.nodes, Some(marker));
            let base = self.render_marked(chunk.nodes, first_marker(&ours));
            let merged = merge(&base, &ours, &theirs);
            let merged = merged.filter(|text| {
                first_marker(text) == Some(marker) && self.reads_as(text, chunk.nodes)
            });
            let whole = match &chunk.text {
                Text::Written(edited) if edited.merged => Some(edited.pieces.end),
                _ => None,
            };
            let whole = whole.filter(|_| merged.is_some());
            let text = merged.unwrap_or_else(|| self.render(chunk.nodes, Some(marker)));
            chunk.text = Text::Marked(text.trim_end().to_string(), whole);
        }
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
            let text = merged.unwrap_or_else(|| {
                let was = (!pieces.is_empty()).then(|| self.source_of(pieces));
                self.render(nodes, was.and_then(first_marker))
            });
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
        let hidden = self.gaps[pieces.start + 1..pieces.end].iter();
        let hidden: Vec<_> = hidden.map(|gap| &gap.hidden).collect();
        // Text below it has to stay out of it, which code without an end takes in.
        let below = Arc::new(Node::text("below", Vec::new()));
        let below = Node::new(NodeKind::Paragraph, Attrs::new(), vec![below]);
        let mut all = nodes.to_vec();
        all.push(Arc::new(below));
        let try_merge = |base: &str, theirs: &str| {
            let text = merge(base, self.source_of(pieces), theirs)?;
            let text = text.trim_matches('\n').to_string();
            let whole = hidden.iter().all(|gap| text.contains(gap.as_str()));
            let ends = || self.reads_as(&format!("{text}\n\nbelow"), &all);
            (whole && !is_blank(&text) && ends()).then_some(text)
        };
        // Components within that weren't edited go as the file has them, so one
        // that was moved stays the same.
        let mut sources = HashSet::new();
        nodes
            .iter()
            .for_each(|node| collect_sources(node, &mut sources));
        let was = self.source_of(pieces);
        let sources: HashMap<&str, String> = sources
            .into_iter()
            .map(|source| (source, indented(source, was)))
            .collect();
        let kept = (!sources.is_empty()).then(|| {
            let with_sources = |nodes: &[Arc<Node>]| {
                let nodes: Vec<_> = nodes
                    .iter()
                    .map(|node| keep_sources(node, &sources))
                    .collect();
                (self.render(&nodes, None), nodes)
            };
            let (base, base_nodes) = with_sources(&base);
            let (theirs, their_nodes) = with_sources(nodes);
            // With as much space between them as the file has.
            let space = space_between(&base_nodes, was);
            let spaced = |text: String, nodes: &[Arc<Node>]| match space {
                Some(space) => with_space_between(text, nodes, space),
                None => text,
            };
            try_merge(&spaced(base, &base_nodes), &spaced(theirs, &their_nodes))
        });
        kept.flatten()
            .or_else(|| try_merge(&self.render_anew(&base), &self.render_anew(nodes)))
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
        self.render_marked(nodes, None)
    }

    fn render_marked(&self, nodes: &[Arc<Node>], marker: Option<char>) -> String {
        let doc = Node::new(NodeKind::Doc, Attrs::new(), nodes.to_vec());
        self.write_doc(&clear_component_raw(&Arc::new(doc)), marker)
    }

    fn write_doc(&self, doc: &Node, marker: Option<char>) -> String {
        let rendering = Rendering {
            syntax: &self.syntax,
            style: &self.style,
            marker,
        };
        render(doc, rendering)
    }

    /// `marker` is the one for a list they start with.
    fn render(&self, nodes: &[Arc<Node>], marker: Option<char>) -> String {
        let doc = Node::new(NodeKind::Doc, Attrs::new(), nodes.to_vec());
        self.write_doc(&doc, marker)
    }
}

/// The sources of the outermost components in a node that weren't edited.
fn collect_sources<'a>(node: &'a Node, sources: &mut HashSet<&'a str>) {
    let source = node.attrs.get("raw").and_then(Value::as_str);
    match source.filter(|_| node.kind == NodeKind::MdxComponent) {
        Some(source) => {
            sources.insert(source);
        }
        None => (node.content.iter()).for_each(|node| collect_sources(node, sources)),
    }
}

/// A component's source with the indentation it has in the text around it,
/// which reading what's in a component takes off.
fn indented(source: &str, text: &str) -> String {
    let wanted: Vec<&str> = source.trim().lines().map(str::trim).collect();
    let lines: Vec<&str> = text.lines().collect();
    let found = lines.windows(wanted.len().max(1)).find(|lines| {
        let lines = lines.iter().map(|line| line.trim());
        lines.eq(wanted.iter().copied())
    });
    match found {
        Some(lines) => lines.join("\n").trim_end().to_string(),
        None => source.to_string(),
    }
}

/// The sources of components that follow each other in one that holds them.
fn neighbors<'a>(node: &'a Node, pairs: &mut Vec<(&'a str, &'a str)>) {
    let source = |node: &'a Arc<Node>| node.attrs.get("raw").and_then(Value::as_str);
    if node.kind == NodeKind::MdxSlot {
        let next = node.content.windows(2);
        pairs.extend(next.filter_map(|pair| Some((source(&pair[0])?, source(&pair[1])?))));
    }
    node.content.iter().for_each(|node| neighbors(node, pairs));
}

/// What a text has between those, if that's the same everywhere.
fn space_between<'a>(nodes: &[Arc<Node>], text: &'a str) -> Option<&'a str> {
    let mut pairs = Vec::new();
    nodes.iter().for_each(|node| neighbors(node, &mut pairs));
    let mut spaces = pairs.into_iter().map(|(a, b)| {
        let mut after = text.match_indices(a).map(|(at, _)| &text[at + a.len()..]);
        after.find_map(|rest| rest[..rest.find(b)?].into())
    });
    let first: &str = spaces.next()??;
    let same = first.trim().is_empty() && spaces.all(|space| space == Some(first));
    same.then_some(first)
}

fn with_space_between(mut text: String, nodes: &[Arc<Node>], space: &str) -> String {
    let mut pairs = Vec::new();
    nodes.iter().for_each(|node| neighbors(node, &mut pairs));
    for (a, b) in pairs {
        text = text.replacen(&format!("{a}\n\n{b}"), &format!("{a}{space}{b}"), 1);
    }
    text
}

/// The node with only these sources left on its components, each as it's given.
fn keep_sources(node: &Arc<Node>, sources: &HashMap<&str, String>) -> Arc<Node> {
    let is_component = node.kind == NodeKind::MdxComponent;
    if node.content.is_empty() && !is_component {
        return node.clone();
    }
    let mut attrs = node.attrs.clone();
    if is_component {
        let source = node.attrs.get("raw").and_then(Value::as_str);
        let source = source.and_then(|source| sources.get(source));
        let source = source.map_or(Value::Null, |source| Value::from(source.as_str()));
        attrs.insert("raw".into(), source);
    }
    let content = node.content.iter();
    let content = content.map(|node| keep_sources(node, sources)).collect();
    let mut kept = Node::new(node.kind, attrs, content);
    kept.marks = node.marks.clone();
    kept.text = node.text.clone();
    Arc::new(kept)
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

/// The marker of the list that `text` starts with.
fn first_marker(text: &str) -> Option<char> {
    let found = js_re!(r"^ {0,3}(?:([-*+])|\d{1,9}([.)]))(?:\s|$)").captures(text)?;
    found.get(1).or(found.get(2))?.as_str().chars().next()
}

/// The marker of the list that `text` ends with.
fn last_marker(text: &str) -> Option<char> {
    let first = first_marker(text).map(|_| text.len() - text.trim_start().len());
    let mut lines = text.lines().rev();
    lines.find_map(|line| {
        let indent = line.len() - line.trim_start().len();
        first_marker(line).filter(|_| indent <= first.unwrap_or(0))
    })
}

/// The definitions somewhere inside a token, with their names.
fn nested_definitions(token: &Token) -> Vec<(String, String)> {
    let inside = token.tokens.iter().chain(&token.items).chain(&token.nested);
    let each = inside.flatten().flat_map(|token| {
        let label = token.tag.clone().filter(|_| token.kind == "def");
        let own = label.map(|label| (label, token.raw.trim().to_string()));
        own.into_iter().chain(nested_definitions(token))
    });
    each.collect()
}

fn uses_label(text: &str, label: &str) -> bool {
    let label = regex::escape(label).replace(' ', r"\s+");
    regex::Regex::new(&format!(r"(?i)\[{label}\]")).is_ok_and(|used| used.is_match(text))
}

impl Chunk<'_> {
    fn text(&self) -> &str {
        match &self.text {
            Text::File(text) => text,
            Text::Written(edited) => &edited.text,
            Text::Marked(text, _) => text,
        }
    }

    fn fits(&self) -> bool {
        match &self.text {
            Text::File(_) | Text::Marked(..) => self.exact,
            Text::Written(edited) => self.exact || edited.fits,
        }
    }
}
