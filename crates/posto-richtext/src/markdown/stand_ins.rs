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
    /// By the source a component has in the document.
    chars: HashMap<&'a str, char>,
    /// What each stands for: the source with its indentation in the file.
    texts: Vec<String>,
    /// Those of components that aren't in another, which stay as they are.
    by_themselves: HashSet<&'a str>,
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
    /// For the components in `nodes` that `text` has, and the text with those in
    /// place of them. `None` when there are none.
    pub fn new(nodes: &'a [Arc<Node>], text: &str) -> Option<(Self, String)> {
        let mut sources = Vec::new();
        let mut seen = HashSet::new();
        for node in nodes {
            // One that stands by itself isn't merged with anything.
            let inside = node.content.iter();
            match source(node) {
                Some(_) => {}
                None => inside.for_each(|node| collect(node, &mut seen, &mut sources)),
            }
        }
        let room = (LAST - FIRST) as usize;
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
            chars: HashMap::new(),
            texts: Vec::new(),
            by_themselves: nodes.iter().filter_map(|node| source(node)).collect(),
        };
        // From which line to which, and what's there instead.
        let mut places: Vec<(usize, usize, char)> = Vec::new();
        let mut within = Vec::new();
        for source in sources {
            let wanted: Vec<&str> = source.trim().split('\n').map(str::trim).collect();
            let found = starts.get(wanted[0]).into_iter().flatten().copied();
            let mut found = found.filter(|at| {
                let lines = lines.get(*at..at + wanted.len());
                lines.is_some_and(|lines| {
                    lines
                        .iter()
                        .map(|line| line.trim())
                        .eq(wanted.iter().copied())
                })
            });
            let Some(first) = found.next() else {
                within.push(source);
                continue;
            };
            let same = |at: usize| {
                lines[at..at + wanted.len()]
                    .join("\n")
                    .trim_end()
                    .to_string()
            };
            let text = same(first);
            let char = stand_ins.add(source, text.clone())?;
            places.push((first, first + wanted.len(), char));
            let others = found.filter(|at| same(*at) == text);
            places.extend(others.map(|at| (at, at + wanted.len(), char)));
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
                let char = stand_ins.add(source, source.to_string())?;
                out = out.replace(source, char.encode_utf8(&mut [0; 4]));
            }
        }
        (!stand_ins.texts.is_empty()).then_some((stand_ins, out))
    }

    fn add(&mut self, source: &'a str, text: String) -> Option<char> {
        let char = char::from_u32(FIRST + self.texts.len() as u32)?;
        self.chars.insert(source, char);
        self.texts.push(text);
        Some(char)
    }

    /// The nodes with those characters as the sources of the components in them.
    /// Other components are written from what's in them.
    pub fn put_in(&self, nodes: &[Arc<Node>]) -> Vec<Arc<Node>> {
        let by_itself = |node: &Arc<Node>| {
            let stays = source(node).is_some_and(|source| self.by_themselves.contains(source));
            stays.then(|| node.clone())
        };
        nodes
            .iter()
            .map(|node| by_itself(node).unwrap_or_else(|| self.put_in_node(node)))
            .collect()
    }

    fn put_in_node(&self, node: &Arc<Node>) -> Arc<Node> {
        let is_component = node.kind == NodeKind::MdxComponent;
        if node.content.is_empty() && !is_component {
            return node.clone();
        }
        let mut attrs: Attrs = node.attrs.clone();
        let mut content = node.content.clone();
        let char = source(node).and_then(|source| self.chars.get(source));
        match char {
            Some(char) => {
                attrs.insert("raw".into(), char.to_string().into());
            }
            None => {
                if is_component {
                    attrs.insert("raw".into(), Value::Null);
                }
                content = content.iter().map(|node| self.put_in_node(node)).collect();
            }
        }
        let mut put = Node::new(node.kind, attrs, content);
        put.marks = node.marks.clone();
        put.text = node.text.clone();
        Arc::new(put)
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

/// What a text has between components that follow each other, if that's the same
/// everywhere.
pub(super) fn space_between(text: &str) -> Option<&str> {
    let mut found = None;
    let mut after: Option<usize> = None;
    for (at, char) in text.char_indices() {
        if is_stand_in(char) {
            if let Some(from) = after {
                let space = &text[from..at];
                if *found.get_or_insert(space) != space {
                    return None;
                }
            }
            after = Some(at + char.len_utf8());
        } else if !char.is_whitespace() {
            after = None;
        }
    }
    found
}

/// The text with that between them, rather than the blank line it's written
/// with.
pub(super) fn with_space_between(text: &str, space: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(is_stand_in) {
        let end = at + rest[at..].chars().next().map_or(0, char::len_utf8);
        out.push_str(&rest[..end]);
        rest = &rest[end..];
        let next = rest.strip_prefix("\n\n");
        if let Some(next) = next.filter(|next| next.starts_with(is_stand_in)) {
            out.push_str(space);
            rest = next;
        }
    }
    out + rest
}

/// Whether text got onto the line of a component's closing tag. MDX can't read
/// that when the opening one is on a line of its own.
pub(super) fn joins_closing_tag(text: &str, before: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim();
        let Some(at) = line.rfind("</").filter(|_| line.ends_with('>')) else {
            return false;
        };
        let name = &line[at + 2..line.len() - 1];
        let is_component = name.starts_with(|char: char| char.is_ascii_uppercase());
        let opens = || line[..at].contains(&format!("<{name}"));
        is_component && at > 0 && !opens() && !before.lines().any(|old| old.trim() == line)
    })
}
