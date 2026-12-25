//! Escapes in the text of a paragraph or heading, where it would otherwise be
//! read as Markdown. TypeScript escapes every character that could ever be
//! special, which breaks the syntax of other tools: `[[a link]]`, `$a_1$`.

use super::entities;
use super::js::js_re;
use super::sources::is_stand_in;
use super::Style;
use crate::model::{MarkKind, Node, NodeKind};
use std::collections::BTreeMap;
use std::sync::Arc;

/// `node` with its text escaped, or `None` if none of it has to be.
pub(super) fn escape(node: &Node, parent: Option<&Node>, jsx: bool, style: &Style) -> Option<Node> {
    if node.kind == NodeKind::CodeBlock {
        return None;
    }
    let mut escaped: Option<Node> = None;
    if node.content.iter().any(|child| child.is_text()) {
        let first = parent.is_some_and(|parent| {
            parent.kind == NodeKind::ListItem
                && parent
                    .content
                    .first()
                    .is_some_and(|first| std::ptr::eq(&**first, node))
        });
        let mut text = Text::new(node, jsx, style);
        text.escape_characters();
        text.escape_line_starts(node.kind, first);
        text.escape_brackets();
        if node.kind == NodeKind::Paragraph {
            text.escape_definition();
        }
        text.escape_code();
        for delimiter in ['*', '_', '~'] {
            text.escape_formatting(delimiter);
        }
        escaped = text.finish(node);
    }
    for (index, child) in node.content.iter().enumerate() {
        if let Some(child) = escape(child, Some(node), jsx, style) {
            escaped.get_or_insert_with(|| node.clone()).content[index] = Arc::new(child);
        }
    }
    escaped
}

/// What's written at a place in the text.
#[derive(Clone, Copy, PartialEq)]
enum Cell {
    Char(char),
    /// Inline code, as one.
    Code,
    /// An image, HTML or a component.
    Atom,
    Break,
}

struct Text<'a> {
    nodes: &'a [Arc<Node>],
    /// Each with its node, and where it is in that.
    cells: Vec<(Cell, usize, usize)>,
    /// What to write in the place of a character, by its cell.
    escapes: BTreeMap<usize, String>,
    jsx: bool,
    style: &'a Style,
}

impl<'a> Text<'a> {
    fn new(node: &'a Node, jsx: bool, style: &'a Style) -> Self {
        let mut cells = Vec::new();
        for (index, node) in node.content.iter().enumerate() {
            let code = node.marks.iter().any(|mark| mark.kind == MarkKind::Code);
            match &node.text {
                Some(text) if !code => {
                    let chars = text.char_indices();
                    cells.extend(chars.map(|(at, ch)| (Cell::Char(ch), index, at)));
                }
                Some(_) => cells.push((Cell::Code, index, 0)),
                None if node.kind == NodeKind::HardBreak => cells.push((Cell::Break, index, 0)),
                None => cells.push((Cell::Atom, index, 0)),
            }
        }
        Self {
            nodes: &node.content,
            cells,
            escapes: BTreeMap::new(),
            jsx,
            style,
        }
    }

    fn char(&self, at: usize) -> Option<char> {
        match self.cells.get(at)?.0 {
            Cell::Char(ch) => Some(ch),
            _ => None,
        }
    }

    fn has(&self, at: usize, kind: MarkKind) -> bool {
        self.mark(at, kind).is_some()
    }

    fn mark(&self, at: usize, kind: MarkKind) -> Option<&'a crate::model::Mark> {
        let (_, node, _) = self.cells.get(at)?;
        self.nodes[*node]
            .marks
            .iter()
            .find(|mark| mark.kind == kind)
    }

    /// The character written between two neighbours, if formatting changes there.
    fn between(&self, before: usize, after: usize) -> Option<char> {
        [
            (MarkKind::Bold, '*'),
            (MarkKind::Italic, '*'),
            (MarkKind::Strike, '~'),
            (MarkKind::Link, '['),
        ]
        .into_iter()
        .find(|(kind, _)| self.mark(before, *kind) != self.mark(after, *kind))
        .map(|(_, ch)| ch)
    }

    fn before(&self, at: usize) -> char {
        let Some(before) = at.checked_sub(1) else {
            return self.edge(at);
        };
        self.between(before, at)
            .unwrap_or(match self.cells[before].0 {
                Cell::Char(ch) => ch,
                Cell::Code => '`',
                Cell::Atom => ')',
                Cell::Break => '\n',
            })
    }

    fn after(&self, at: usize) -> char {
        if at + 1 >= self.cells.len() {
            return self.edge(at);
        }
        self.between(at, at + 1)
            .unwrap_or(match self.cells[at + 1].0 {
                Cell::Char(ch) => ch,
                Cell::Code => '`',
                Cell::Atom => '!',
                Cell::Break => '\n',
            })
    }

    /// What's outside of the text at its start or end.
    fn edge(&self, at: usize) -> char {
        let marks = [
            MarkKind::Bold,
            MarkKind::Italic,
            MarkKind::Strike,
            MarkKind::Link,
        ];
        match marks.into_iter().find(|kind| self.has(at, *kind)) {
            Some(MarkKind::Strike) => '~',
            Some(MarkKind::Link) => '[',
            Some(_) => '*',
            None => '\n',
        }
    }

    fn opens_link(&self, at: usize) -> bool {
        let link = self.mark(at, MarkKind::Link);
        link.is_some() && link != self.mark(at - 1, MarkKind::Link)
    }

    fn backslash(&mut self, at: usize) {
        if let Some(ch) = self.char(at) {
            self.escapes.entry(at).or_insert_with(|| format!("\\{ch}"));
        }
    }

    /// The text from a place up to where something other than text comes.
    fn rest(&self, at: usize) -> &'a str {
        let (_, node, offset) = self.cells[at];
        &self.nodes[node].text.as_deref().unwrap_or("")[offset..]
    }

    /// Those that don't depend on what's around them much.
    fn escape_characters(&mut self) {
        let formatted = self.nodes.iter().any(|node| !node.marks.is_empty());
        let last_close = (0..self.cells.len())
            .rev()
            .find(|at| self.char(*at) == Some('>'));
        for at in 0..self.cells.len() {
            let Some(ch) = self.char(at) else { continue };
            let next = self.after(at);
            match ch {
                '&' => {
                    let rest = self.rest(at);
                    if entities::is_entity(rest) && entities::source_length(rest).is_none() {
                        self.escapes.insert(at, "&amp;".into());
                    }
                }
                '<' => {
                    let opens = next.is_ascii_alphabetic() || "/!?_:[*~".contains(next);
                    // marked formats nothing up to a `>` after it.
                    let skips = formatted && next != ' ' && last_close > Some(at);
                    if opens || skips || self.jsx {
                        self.escapes.insert(at, "&lt;".into());
                    }
                }
                '\\' if next.is_ascii_punctuation() || next == '\n' => self.backslash(at),
                // It would make an image of the link after it.
                '!' if self.opens_link(at + 1) => self.backslash(at),
                _ => {}
            }
        }
    }

    /// Text that would start another block on its line.
    fn escape_line_starts(&mut self, kind: NodeKind, in_item: bool) {
        for at in 0..self.cells.len() {
            let first = at == 0;
            let marked = [
                MarkKind::Bold,
                MarkKind::Italic,
                MarkKind::Strike,
                MarkKind::Link,
            ]
            .into_iter()
            .any(|kind| self.has(at, kind));
            let starts = first
                || self.cells[at - 1].0 == Cell::Break
                || self.cells[at - 1].0 == Cell::Char('\n');
            // A heading is written on one line, after its marker.
            if !starts || marked || self.char(at).is_none() || kind == NodeKind::Heading {
                continue;
            }
            // The line, up to where something other than plain text comes.
            let line: String = self.cells[at..]
                .iter()
                .map_while(|(cell, ..)| match cell {
                    Cell::Char(ch) if *ch != '\n' => Some(*ch),
                    Cell::Char(_) | Cell::Break => None,
                    _ => Some('\u{fffc}'),
                })
                .collect();
            let pattern = match first {
                true => js_re!(
                    r"^ {0,3}(?:(#{1,6}|[-+*])(?:\s|$)|([-_*])[-_* \t]*$|\d{1,9}([.)])(?:\s|$)|(>)|(`{3}|~{3}))"
                ),
                false => js_re!(
                    r"^ {0,3}(?:(#{1,6}|[-+*])(?:\s|$)|([-=_*])[-=_* \t]*$|(-)[-|: \t]*[|:][-|: \t]*$|([|:])[-|: \t]*-[-|: \t]*$|1([.)])\s|(>)|(`{3}|~{3}))"
                ),
            };
            let found = pattern.captures(&line).and_then(|caps| {
                caps.iter()
                    .skip(1)
                    .flatten()
                    .next()
                    .map(|found| found.start())
            });
            let task = (first && in_item && js_re!(r"^\[[ xX]\] ").is_match(&line)).then_some(0);
            let Some(start) = found.or(task) else {
                continue;
            };
            let at = at + line[..start].chars().count();
            if line[start..].starts_with('>') {
                self.escapes.insert(at, "&gt;".into());
                continue;
            }
            self.backslash(at);
            // What's left of a run could go with another one.
            let ch = self.char(at).filter(|ch| "*_~`".contains(*ch));
            let run = (at + 1..self.cells.len()).take_while(|at| self.char(*at) == ch);
            for at in run.collect::<Vec<_>>() {
                if ch.is_some() {
                    self.backslash(at);
                }
            }
        }
        // A heading's closing hashes aren't part of it.
        if kind == NodeKind::Heading && !self.cells.is_empty() {
            let last = self.cells.len() - 1;
            let hashes = (0..=last)
                .rev()
                .take_while(|at| self.char(*at) == Some('#'))
                .count();
            if hashes > 0 && (hashes > last || self.char(last - hashes) == Some(' ')) {
                self.backslash(last);
            }
        }
    }

    /// Brackets that would make a link: before an address, or around the name
    /// of a definition.
    fn escape_brackets(&mut self) {
        let mut open: Vec<usize> = Vec::new();
        let mut pairs: Vec<(usize, usize)> = Vec::new();
        for at in 0..self.cells.len() {
            match self.char(at) {
                Some('[') => open.push(at),
                Some(']') => match open.pop() {
                    Some(start) => pairs.push((start, at)),
                    None if self.has(at, MarkKind::Link) => self.backslash(at),
                    None => {}
                },
                _ => {}
            }
        }
        for at in open {
            if self.has(at, MarkKind::Link) {
                self.backslash(at);
            }
        }
        for (start, end) in pairs {
            // One in a link's text can't go with one outside of it.
            let link = |at: usize| self.mark(at, MarkKind::Link);
            let across = (link(start).is_some() || link(end).is_some())
                && (start..=end).any(|at| link(at) != link(start));
            let label: String = (start + 1..end).filter_map(|at| self.char(at)).collect();
            let named = !self.style.labels.is_empty() && self.style.has_label(&label);
            // In a link's text marked reads the escape of a bracket first.
            let slash = |at: usize| at > 0 && self.char(at - 1) == Some('\\');
            // Nor can it have brackets in brackets.
            let nested = || (start + 1..end).any(|at| self.char(at) == Some('['));
            let unreadable =
                self.has(start, MarkKind::Link) && (slash(start) || slash(end) || nested());
            if across || named || unreadable || self.char(end + 1) == Some('(') {
                self.backslash(start);
                self.backslash(end);
            }
        }
    }

    /// A name and a colon at the start, which define a link. Footnotes do too,
    /// and those are meant to.
    fn escape_definition(&mut self) {
        let start = (0..self.cells.len()).find(|at| self.char(*at) != Some(' '));
        let Some(start) = start.filter(|at| self.char(*at) == Some('[')) else {
            return;
        };
        let end = (start..self.cells.len()).find(|at| self.char(*at) == Some(']'));
        let Some(end) = end.filter(|end| self.char(end + 1) == Some(':')) else {
            return;
        };
        let label: Vec<Option<char>> = (start + 1..end).map(|at| self.char(at)).collect();
        let spaced = label.iter().any(|ch| ch.is_none_or(char::is_whitespace));
        let footnote = label.len() > 1 && label[0] == Some('^') && !spaced;
        // One with a template in it isn't one here.
        let template = (start..self.cells.len()).any(|at| self.char(at).is_some_and(is_stand_in));
        if !footnote && !template {
            self.backslash(start);
        }
    }

    /// Backticks that something closes.
    fn escape_code(&mut self) {
        let runs = self.runs('`');
        let code = self.cells.iter().any(|(cell, ..)| *cell == Cell::Code);
        let all = runs.len() > 1 || code;
        for at in runs.into_iter().flatten() {
            // The text of a link can't have any that aren't closed.
            if all || self.has(at, MarkKind::Link) {
                self.backslash(at);
            }
        }
    }

    fn runs(&self, ch: char) -> Vec<std::ops::Range<usize>> {
        let mut runs: Vec<std::ops::Range<usize>> = Vec::new();
        for at in (0..self.cells.len()).filter(|at| self.char(*at) == Some(ch)) {
            match runs.last_mut() {
                Some(run) if run.end == at && self.between(at - 1, at).is_none() => run.end += 1,
                _ => runs.push(at..at + 1),
            }
        }
        runs
    }

    /// `*`, `_` and `~` that would format what's between two of them.
    fn escape_formatting(&mut self, delimiter: char) {
        let runs: Vec<_> = self
            .runs(delimiter)
            .into_iter()
            .map(|run| {
                let (open, close) = self.flanks(&run, delimiter);
                (run, open, close)
            })
            .collect();
        for (index, (run, open, close)) in runs.iter().enumerate() {
            let inside = match delimiter {
                '~' => self.has(run.start, MarkKind::Strike),
                _ => self.has(run.start, MarkKind::Bold) || self.has(run.start, MarkKind::Italic),
            };
            let touches =
                self.before(run.start) == delimiter || self.after(run.end - 1) == delimiter;
            let paired = *open && runs[index + 1..].iter().any(|(_, _, close)| *close)
                || *close && runs[..index].iter().any(|(_, open, _)| *open);
            let unread = match delimiter {
                // marked takes any pair of these for the end of what's around it.
                '_' => run.len() > 1,
                _ => *open || *close,
            };
            if touches || paired || inside && unread {
                for at in run.clone() {
                    self.backslash(at);
                }
            }
        }
    }

    /// Whether a run can open formatting, and whether it can close it.
    fn flanks(&self, run: &std::ops::Range<usize>, delimiter: char) -> (bool, bool) {
        let (before, after) = (self.before(run.start), self.after(run.end - 1));
        // marked doesn't count tildes as punctuation around stars. Others do.
        [true, false]
            .into_iter()
            .map(|tilde| {
                let punctuation = |ch: char| is_punctuation(ch) && (tilde || ch != '~');
                let (space_before, space_after) = (before.is_whitespace(), after.is_whitespace());
                let (mark_before, mark_after) = (punctuation(before), punctuation(after));
                let left = !space_after && (!mark_after || space_before || mark_before);
                let right = !space_before && (!mark_before || space_after || mark_after);
                match delimiter {
                    '_' => (
                        left && (!right || mark_before),
                        right && (!left || mark_after),
                    ),
                    _ => (left, right),
                }
            })
            .fold((false, false), |all, one| (all.0 || one.0, all.1 || one.1))
    }

    fn finish(self, node: &Node) -> Option<Node> {
        if self.escapes.is_empty() {
            return None;
        }
        let mut escaped = node.clone();
        for (index, child) in node.content.iter().enumerate() {
            let Some(text) = &child.text else { continue };
            let mut out = String::with_capacity(text.len() + 8);
            let mut from = 0;
            for (at, escape) in &self.escapes {
                let (_, node, offset) = self.cells[*at];
                if node == index {
                    out.push_str(&text[from..offset]);
                    out.push_str(escape);
                    from = offset + text[offset..].chars().next().map_or(0, char::len_utf8);
                }
            }
            if from > 0 {
                out.push_str(&text[from..]);
                escaped.content[index] = Arc::new(Node::text(out, child.marks.clone()));
            }
        }
        Some(escaped)
    }
}

fn is_punctuation(ch: char) -> bool {
    if ch.is_ascii() {
        return ch.is_ascii_punctuation();
    }
    js_re!(r"[\p{P}\p{S}]").is_match(ch.encode_utf8(&mut [0; 4]))
}

/// A link's or image's address, in brackets if it has spaces. A template's are
/// its own.
pub(super) fn destination(address: &str, templates: posto_core::TemplateSyntax) -> String {
    let mut sources = super::sources::Sources::default();
    let masked = super::templates::mask(address, templates, &mut sources);
    let plain = masked.as_deref().unwrap_or(address);
    let mut depth = 0i32;
    let mut balanced = true;
    for ch in plain.chars() {
        depth += i32::from(ch == '(') - i32::from(ch == ')');
        balanced &= depth >= 0;
    }
    let bare = balanced
        && depth == 0
        && !plain.starts_with('<')
        && !plain.contains(|ch: char| ch.is_whitespace() || ch.is_control());
    if bare {
        return address.to_string();
    }
    let escaped = plain
        .replace('\n', "%0A")
        .replace('<', "%3C")
        .replace('>', "%3E");
    sources.unmask(format!("<{escaped}>"))
}
