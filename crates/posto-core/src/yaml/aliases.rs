//! Writing aliases out. An alias reads whatever its anchor holds, so an edit of
//! an anchored value would change values elsewhere that nobody asked to change,
//! and deleting one would leave its aliases without a value.

use super::edit::{child, deepest, locate, Editor, Place};
use super::tree::{line_end, Kind, Node, TokKind, Tree};
use super::{value_of, EditError, StringStyle, YamlDoc};
use crate::types::PathSegment;
use std::collections::HashSet;

type Path = Vec<PathSegment>;

/// Calls back for every node with its path, in document order.
fn visit<'t>(node: &'t Node, at: &mut Path, found: &mut dyn FnMut(&'t Node, &Path)) {
    found(node, at);
    let mut inside = |segment: PathSegment, child: &'t Node| {
        at.push(segment);
        visit(child, at, found);
        at.pop();
    };
    match &node.kind {
        Kind::Map { pairs, .. } => {
            for pair in pairs {
                let key = super::scalar::key_string(&pair.key.value);
                inside(PathSegment::Key(key), &pair.value);
            }
        }
        Kind::Seq { items, .. } => {
            for (index, item) in items.iter().enumerate() {
                inside(index.into(), &item.node);
            }
        }
        Kind::Scalar { .. } | Kind::Alias => {}
    }
}

fn nodes(tree: &Tree) -> Vec<(&Node, Path)> {
    let mut nodes = Vec::new();
    if let Some(root) = &tree.root {
        visit(root, &mut Vec::new(), &mut |node, path| {
            nodes.push((node, path.clone()));
        });
    }
    nodes
}

/// The anchors of what's at `path`, in it, and around it.
fn anchors_at(tree: &Tree, path: &[PathSegment]) -> HashSet<String> {
    let mut names = HashSet::new();
    let mut around = tree.root.as_ref();
    for segment in path {
        let Some(node) = around else { break };
        names.extend(node.anchor.clone());
        around = child(node, segment).map(|(node, _)| node);
    }
    if let Some(node) = around {
        visit(node, &mut Vec::new(), &mut |node, _| {
            names.extend(node.anchor.clone());
        });
    }
    names
}

impl YamlDoc {
    pub(super) fn has_aliases(&self) -> bool {
        self.text.contains('*')
            && nodes(&self.tree)
                .iter()
                .any(|(node, _)| matches!(node.kind, Kind::Alias))
    }

    /// Gives the aliases of what's at `path` the values they have now.
    pub(super) fn write_out_aliases(&mut self, path: &[PathSegment]) -> Result<(), EditError> {
        let names = anchors_at(&self.tree, path);
        let mut written = false;
        loop {
            let nodes = nodes(&self.tree);
            let is_one = |node: &Node| {
                matches!(node.kind, Kind::Alias)
                    && names.contains(&self.text[node.start + 1..node.end])
            };
            let Some((_, at)) = nodes.iter().find(|(node, _)| is_one(node)) else {
                return match written {
                    true => Ok(()),
                    false => Err(EditError::AliasInUse),
                };
            };
            let at = at.clone();
            self.write_out(&at)?;
            written = true;
        }
    }

    /// Writes out the aliases that `path` leads through, so what's in them can
    /// be edited here alone.
    pub(crate) fn write_out_around(&mut self, path: &[PathSegment]) -> Result<(), EditError> {
        while let Some((node, _, depth)) = deepest(&self.tree, path) {
            if depth == path.len() || !matches!(node.kind, Kind::Alias) {
                break;
            }
            self.write_out(&path[..depth])?;
        }
        Ok(())
    }

    fn write_out(&mut self, at: &[PathSegment]) -> Result<(), EditError> {
        let (alias, _) = locate(&self.tree, at).ok_or(EditError::AliasInUse)?;
        let name = &self.text[alias.start + 1..alias.end];
        let nodes = nodes(&self.tree);
        let before = nodes.iter().map(|(node, _)| *node);
        let before = before.take_while(|node| node.start < alias.start);
        let original = before
            .filter(|node| node.anchor.as_deref() == Some(name))
            .last();
        let texts = original
            .map(|original| self.written_out(original, alias, at))
            .unwrap_or_default();
        let expected = value_of(&self.tree, self.implicit_map);
        let mut texts = texts.into_iter();
        match texts.any(|text| self.accept(text, false, &expected)) {
            true => Ok(()),
            false => Err(EditError::AliasInUse),
        }
    }

    /// The texts that could be the document's with `alias` replaced by what it
    /// stands for, best first.
    fn written_out(&self, original: &Node, alias: &Node, at: &[PathSegment]) -> Vec<String> {
        let editor = Editor {
            text: &self.text,
            tree: &self.tree,
            newline: self.newline,
            style: StringStyle::Plain,
        };
        let Some((_, place)) = locate(&self.tree, at) else {
            return Vec::new();
        };
        let mut texts = Vec::new();
        if original.is_block_collection() {
            texts.extend(self.copied_block(original, alias, place, &editor));
        } else {
            let mut text = self.text.clone();
            let source = &self.text[original.start..original.end];
            text.replace_range(alias.start..alias.end, source);
            texts.push(text);
        }
        let rendered = editor.replace(alias, place, &alias.value);
        texts.extend(rendered.map(|spliced| spliced.text));
        texts
    }

    /// The same with the lines of a block copied, so its comments and quotes
    /// come along.
    fn copied_block(
        &self,
        original: &Node,
        alias: &Node,
        place: Place,
        editor: &Editor,
    ) -> Option<String> {
        let (indicator, column) = match place {
            Place::Pair { map, index } => match &map.kind {
                Kind::Map {
                    flow: false, pairs, ..
                } => (pairs[index].colon?, editor.column(pairs[index].start())),
                _ => return None,
            },
            Place::Item { seq, index } => match &seq.kind {
                Kind::Seq { flow: false, items } => {
                    let dash = items[index].dash?;
                    (dash, editor.column(dash))
                }
                _ => return None,
            },
            Place::Root => return None,
        };
        let old = " ".repeat(editor.column(original.start));
        let new = " ".repeat(column + 2);
        let source = self.text[original.start..original.end].trim_end();
        let mut lines = Vec::new();
        for (index, line) in source.split('\n').enumerate() {
            let line = match index {
                0 => line,
                // Only a blank line or a comment is indented less.
                _ => line.strip_prefix(old.as_str()).unwrap_or(line.trim_start()),
            };
            lines.push(match line.trim().is_empty() {
                true => line.to_string(),
                false => format!("{new}{line}"),
            });
        }
        let block = lines.join("\n");
        let stop = line_end(&self.text, alias.end);
        let mut comments = self.tree.tokens.iter();
        let has_comment = comments.any(|token| {
            token.kind == TokKind::Comment && (alias.end..stop).contains(&token.start)
        });
        let mut text = self.text.clone();
        if matches!(place, Place::Item { .. }) && !has_comment {
            text.replace_range(alias.start..alias.end, block.trim_start());
            return Some(text);
        }
        text.insert_str(stop, &format!("{}{block}", self.newline));
        text.replace_range(indicator + 1..alias.end, "");
        Some(text)
    }
}
