//! Stands a character in for each component that wasn't edited, while the block
//! around it is merged. A merge can't change what it doesn't see, so such a
//! component keeps its source, wherever it was moved to.

use crate::model::{Attrs, Node, NodeKind};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Private use characters, of which each is a word to the merge.
const FIRST: u32 = 0xF0000;
const LAST: u32 = 0xFFFFD;

pub(super) struct StandIns<'a> {
    /// By the source a component has in the document, for one in another.
    inside: HashMap<&'a str, char>,
    /// The same for one that isn't, which has no indentation.
    outside: HashMap<&'a str, char>,
    /// What each stands for, as the file has it.
    texts: Vec<String>,
}

fn source(node: &Node) -> Option<&str> {
    let source = node.attrs.get("raw").and_then(Value::as_str);
    source.filter(|_| node.kind == NodeKind::MdxComponent)
}

/// The sources of the outermost components in a node that weren't edited.
fn collect<'a>(node: &'a Node, seen: &mut HashSet<&'a str>, sources: &mut Vec<&'a str>) {
    match source(node) {
        Some(source) if seen.insert(source) => sources.push(source),
        Some(_) => {}
        None => (node.content.iter()).for_each(|node| collect(node, seen, sources)),
    }
}

fn is_stand_in(char: char) -> bool {
    (FIRST..=LAST).contains(&(char as u32))
}

impl<'a> StandIns<'a> {
    /// For the components in `nodes` that weren't edited, and `text` with those
    /// in place of them. `None` when there are none.
    pub fn new(nodes: &'a [Arc<Node>], text: &str) -> Option<(Self, String)> {
        let mut sources = Vec::new();
        let mut seen = HashSet::new();
        (nodes.iter()).for_each(|node| collect(node, &mut seen, &mut sources));
        let alone: HashSet<&str> = nodes.iter().filter_map(|node| source(node)).collect();
        // Each can need several, for as many ways to indent it.
        let room = (LAST - FIRST) as usize / 4;
        if sources.is_empty() || sources.len() > room || text.chars().any(is_stand_in) {
            return None;
        }
        let lines: Vec<&str> = text.split('\n').collect();
        // Reading what's in a component takes its indentation off, so lines are
        // the same without it.
        let mut starts: HashMap<&str, Vec<usize>> = HashMap::new();
        for (at, line) in lines.iter().enumerate() {
            starts.entry(line.trim()).or_default().push(at);
        }
        let mut stand_ins = Self {
            inside: HashMap::new(),
            outside: HashMap::new(),
            texts: Vec::new(),
        };
        // From which line to which, and what's there instead.
        let mut places: Vec<(usize, usize, char)> = Vec::new();
        let mut within = Vec::new();
        for source in sources {
            let wanted: Vec<&str> = source.trim().split('\n').map(str::trim).collect();
            let found = starts.get(wanted[0]).into_iter().flatten().copied();
            let found = found.filter(|at| {
                let lines = lines.get(*at..at + wanted.len());
                let lines = lines.into_iter().flatten().map(|line| line.trim());
                lines.eq(wanted.iter().copied())
            });
            // The ways it's indented.
            let mut ways: Vec<(String, char)> = Vec::new();
            for at in found {
                let to = at + wanted.len();
                let text = lines[at..to].join("\n").trim_end().to_string();
                let known = ways.iter().find(|(way, _)| *way == text);
                let char = match known {
                    Some((_, char)) => *char,
                    None => {
                        let char = stand_ins.add(text.clone())?;
                        ways.push((text, char));
                        char
                    }
                };
                places.push((at, to, char));
            }
            match ways.first() {
                Some((_, char)) => {
                    stand_ins.inside.insert(source, *char);
                }
                None => within.push(source),
            }
            if alone.contains(source) {
                let own = source.trim();
                let way = ways.iter().find(|(way, _)| way == own);
                let char = match way {
                    Some((_, char)) => *char,
                    None => stand_ins.add(own.to_string())?,
                };
                stand_ins.outside.insert(source, char);
            }
        }
        // The outermost, where one is in another.
        places.sort_by_key(|(from, to, _)| (*from, std::cmp::Reverse(*to)));
        let mut out = Vec::with_capacity(lines.len());
        let mut at = 0;
        for (from, to, char) in places {
            if from >= at {
                out.extend(lines[at..from].iter().map(|line| line.to_string()));
                out.push(char.to_string());
                at = to;
            }
        }
        out.extend(lines[at..].iter().map(|line| line.to_string()));
        let mut out = out.join("\n");
        // Those that share a line with something else.
        within.sort_by_key(|source| std::cmp::Reverse(source.len()));
        for source in within {
            if out.contains(source) {
                let char = match stand_ins.outside.get(source) {
                    Some(char) => *char,
                    None => stand_ins.add(source.to_string())?,
                };
                stand_ins.inside.insert(source, char);
                out = out.replace(source, char.encode_utf8(&mut [0; 4]));
            }
        }
        (!stand_ins.texts.is_empty()).then_some((stand_ins, out))
    }

    fn add(&mut self, text: String) -> Option<char> {
        let char = char::from_u32(FIRST + self.texts.len() as u32).filter(|c| is_stand_in(*c))?;
        self.texts.push(text);
        Some(char)
    }

    /// The nodes with those characters as the sources of the components in them.
    /// Other components are written from what's in them.
    pub fn put_in(&self, nodes: &[Arc<Node>]) -> Vec<Arc<Node>> {
        let outside = |node: &Arc<Node>| {
            let char = self.outside.get(source(node)?)?;
            Some(with_source(node, *char))
        };
        nodes
            .iter()
            .map(|node| outside(node).unwrap_or_else(|| self.put_in_node(node)))
            .collect()
    }

    fn put_in_node(&self, node: &Arc<Node>) -> Arc<Node> {
        if let Some(char) = source(node).and_then(|source| self.inside.get(source)) {
            return with_source(node, *char);
        }
        let is_component = node.kind == NodeKind::MdxComponent;
        if node.content.is_empty() && !is_component {
            return node.clone();
        }
        let mut attrs: Attrs = node.attrs.clone();
        if is_component {
            attrs.insert("raw".into(), Value::Null);
        }
        let content = node.content.iter().map(|node| self.put_in_node(node));
        let mut put = Node::new(node.kind, attrs, content.collect());
        put.marks = node.marks.clone();
        put.text = node.text.clone();
        Arc::new(put)
    }

    /// Whether these are next to each other in the page rather than in another
    /// component.
    fn are_outside(&self, a: char, b: char) -> bool {
        let is_outside = |char| self.outside.values().any(|outside| *outside == char);
        is_outside(a) && is_outside(b)
    }

    /// The text with the components back in it, if they're all there: as many of
    /// each as in `expected`.
    pub fn take_out(&self, text: &str, expected: &str) -> Option<String> {
        let count = |text: &str| {
            let mut counts = vec![0usize; self.texts.len()];
            for char in text.chars().filter(|char| is_stand_in(*char)) {
                *counts.get_mut((char as u32 - FIRST) as usize)? += 1;
            }
            Some(counts)
        };
        if count(text)? != count(expected)? {
            return None;
        }
        let mut out = String::with_capacity(text.len());
        for char in text.chars() {
            match is_stand_in(char) {
                true => out.push_str(&self.texts[(char as u32 - FIRST) as usize]),
                false => out.push(char),
            }
        }
        Some(out)
    }
}

/// A component with a character for its source.
fn with_source(node: &Arc<Node>, char: char) -> Arc<Node> {
    let mut attrs = node.attrs.clone();
    attrs.insert("raw".into(), char.to_string().into());
    Arc::new(Node::new(node.kind, attrs, node.content.clone()))
}

impl StandIns<'_> {
    /// What a text has between components that follow each other in another, if
    /// that's the same everywhere.
    pub fn space_between<'t>(&self, text: &'t str) -> Option<&'t str> {
        let mut found = None;
        let mut before: Option<(char, usize)> = None;
        for (at, char) in text.char_indices() {
            if is_stand_in(char) {
                if let Some((_, from)) = before.filter(|(a, _)| !self.are_outside(*a, char)) {
                    let space = &text[from..at];
                    if *found.get_or_insert(space) != space {
                        return None;
                    }
                }
                before = Some((char, at + char.len_utf8()));
            } else if !char.is_whitespace() {
                before = None;
            }
        }
        found
    }

    /// The text with that between them, rather than the blank line it's written
    /// with.
    pub fn with_space_between(&self, text: &str, space: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(at) = rest.find(is_stand_in) {
            let Some(char) = rest[at..].chars().next() else {
                break;
            };
            let end = at + char.len_utf8();
            out.push_str(&rest[..end]);
            rest = &rest[end..];
            let next = rest.strip_prefix("\n\n");
            let inside = |next: &&str| {
                let next = next.chars().next().filter(|next| is_stand_in(*next));
                next.is_some_and(|next| !self.are_outside(char, next))
            };
            if let Some(next) = next.filter(inside) {
                out.push_str(space);
                rest = next;
            }
        }
        out + rest
    }
}

/// How many lines have a component's opening or closing tag and text beside it,
/// but not its other tag. MDX can't read a component with only one of its tags
/// on a line of its own.
pub(super) fn joined_tags(text: &str) -> usize {
    let is_component = |name: &str| name.starts_with(|char: char| char.is_ascii_uppercase());
    let closes = |line: &str| {
        let at = line.rfind("</").filter(|_| line.ends_with('>'))?;
        let name = &line[at + 2..line.len() - 1];
        let joined = is_component(name) && at > 0 && !line[..at].contains(&format!("<{name}"));
        joined.then_some(())
    };
    let opens = |line: &str| {
        let rest = line.strip_prefix('<').filter(|rest| is_component(rest))?;
        let name = rest
            .split(|char: char| !char.is_alphanumeric() && char != '.')
            .next()?;
        let end = tag_end(line)?;
        let after = line[end..].trim();
        let joined = !line[..end].ends_with("/>") && !after.is_empty();
        (joined && !after.contains(&format!("</{name}"))).then_some(())
    };
    let lines = text.lines().map(str::trim);
    lines
        .filter(|line| closes(line).or_else(|| opens(line)).is_some())
        .count()
}

/// Where the tag that a line starts with ends, if it does on it.
fn tag_end(line: &str) -> Option<usize> {
    let (mut depth, mut quote) = (0, None);
    for (at, char) in line.char_indices() {
        match (quote, char) {
            (Some(open), _) if open == char => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'' | '`') => quote = Some(char),
            (None, '{') => depth += 1,
            (None, '}') => depth -= 1,
            (None, '>') if depth == 0 => return Some(at + 1),
            _ => {}
        }
    }
    None
}
