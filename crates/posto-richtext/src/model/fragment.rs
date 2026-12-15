//! Operations on a node's children, ProseMirror's `Fragment`. A fragment is
//! a plain `[Arc<Node>]`; these functions never merge or split anything
//! they aren't asked to, so children stay shared between versions.

use super::{Mark, Node};
use std::sync::Arc;

pub type Fragment = Vec<Arc<Node>>;

pub fn size(content: &[Arc<Node>]) -> usize {
    content.iter().map(|child| child.node_size()).sum()
}

/// The index of the child containing `pos` and the offset where it starts.
/// At the very end, returns `(len, size)`.
pub fn find_index(content: &[Arc<Node>], pos: usize) -> (usize, usize) {
    if pos == 0 {
        return (0, 0);
    }
    let mut cur = 0;
    for (index, child) in content.iter().enumerate() {
        let end = cur + child.node_size();
        if end >= pos {
            if end == pos {
                return (index + 1, end);
            }
            return (index, cur);
        }
        cur = end;
    }
    (content.len(), cur)
}

/// Clamps a byte offset to the nearest char boundary at or before it, so a
/// bad position can never split a UTF-8 character.
pub(crate) fn floor_boundary(text: &str, mut offset: usize) -> usize {
    if offset >= text.len() {
        return text.len();
    }
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

pub(crate) fn slice_text(text: &str, from: usize, to: usize) -> &str {
    let from = floor_boundary(text, from);
    let to = floor_boundary(text, to).max(from);
    &text[from..to]
}

pub fn cut(content: &[Arc<Node>], from: usize, to: usize) -> Fragment {
    let total = size(content);
    let to = to.min(total);
    if from == 0 && to == total {
        return content.to_vec();
    }
    let mut result = Vec::new();
    if to <= from {
        return result;
    }
    let mut pos = 0;
    for child in content {
        if pos >= to {
            break;
        }
        let end = pos + child.node_size();
        if end > from {
            if pos < from || end > to {
                if child.is_text() {
                    let text = child.text_str();
                    let start = from.saturating_sub(pos);
                    let stop = (to - pos).min(text.len());
                    result.push(Arc::new(child.with_text(slice_text(text, start, stop))));
                } else {
                    let inner_from = from.saturating_sub(pos + 1);
                    let inner_to = (to - pos - 1).min(child.content_size());
                    result.push(Arc::new(child.copy(cut(
                        &child.content,
                        inner_from,
                        inner_to,
                    ))));
                }
            } else {
                result.push(child.clone());
            }
        }
        pos = end;
    }
    result
}

/// Concatenates, joining text at the seam when the marks match.
pub fn append(a: &[Arc<Node>], b: &[Arc<Node>]) -> Fragment {
    let mut result = Vec::with_capacity(a.len() + b.len());
    result.extend_from_slice(a);
    append_into(&mut result, b);
    result
}

pub fn append_into(target: &mut Fragment, b: &[Arc<Node>]) {
    let mut rest = b;
    if let (Some(last), Some(first)) = (target.last(), b.first()) {
        if last.is_text() && first.is_text() && Mark::same_set(&last.marks, &first.marks) {
            let joined = format!("{}{}", last.text_str(), first.text_str());
            let merged = Arc::new(last.with_text(&joined));
            let index = target.len() - 1;
            target[index] = merged;
            rest = &b[1..];
        }
    }
    target.extend_from_slice(rest);
}

/// Adds one node, merging with a preceding text node of the same marks.
pub fn push_node(target: &mut Fragment, node: Arc<Node>) {
    append_into(target, std::slice::from_ref(&node));
}

pub fn replace_child(content: &[Arc<Node>], index: usize, node: Arc<Node>) -> Fragment {
    let mut copy = content.to_vec();
    copy[index] = node;
    copy
}

/// Builds a fragment from nodes, joining adjacent text with equal marks and
/// dropping empty text, like `Fragment.fromArray`.
pub fn from_array(nodes: Vec<Arc<Node>>) -> Fragment {
    let mut result: Fragment = Vec::with_capacity(nodes.len());
    for node in nodes {
        if node.is_text() && node.text_str().is_empty() {
            continue;
        }
        push_node(&mut result, node);
    }
    result
}

/// Calls `f(node, pos, parent, index)` for every node overlapping
/// `from..to`, descending while `f` returns true. Positions are relative to
/// the start of `content` plus `start`.
pub fn nodes_between<F>(
    content: &[Arc<Node>],
    from: usize,
    to: usize,
    start: usize,
    parent: Option<&Node>,
    f: &mut F,
) -> bool
where
    F: FnMut(&Arc<Node>, usize, Option<&Node>, usize) -> bool,
{
    let mut pos = 0;
    for (index, child) in content.iter().enumerate() {
        if pos >= to {
            break;
        }
        let end = pos + child.node_size();
        if end > from {
            let descend = f(child, start + pos, parent, index);
            if descend && !child.content.is_empty() {
                let inner_from = from.saturating_sub(pos + 1);
                let inner_to = (to - pos - 1).min(child.content_size());
                if !nodes_between(
                    &child.content,
                    inner_from,
                    inner_to,
                    start + pos + 1,
                    Some(child),
                    f,
                ) {
                    return false;
                }
            }
        }
        pos = end;
    }
    true
}

/// Text between two positions, with `block_separator` between textblocks
/// and leaf blocks that have text, and `leaf_text` for leaves (falling back
/// to the schema's leaf text, which gives hard breaks a newline).
pub fn text_between(
    content: &[Arc<Node>],
    from: usize,
    to: usize,
    block_separator: Option<&str>,
    leaf_text: Option<&str>,
) -> String {
    let mut text = String::new();
    let mut first = true;
    nodes_between(content, from, to, 0, None, &mut |node, pos, _, _| {
        let node_text: &str = if node.is_text() {
            let value = node.text_str();
            let start = from.saturating_sub(pos);
            let stop = to.saturating_sub(pos).min(value.len());
            slice_text(value, start, stop)
        } else if !node.is_leaf() {
            ""
        } else if let Some(leaf) = leaf_text {
            leaf
        } else {
            node.kind.leaf_text()
        };
        if node.kind.is_block()
            && ((node.is_leaf() && !node_text.is_empty()) || node.is_textblock())
        {
            if let Some(separator) = block_separator {
                if first {
                    first = false;
                } else {
                    text.push_str(separator);
                }
            }
        }
        text.push_str(node_text);
        true
    });
    text
}

/// First position where two fragments differ, ProseMirror's `findDiffStart`.
pub fn find_diff_start(a: &[Arc<Node>], b: &[Arc<Node>], mut pos: usize) -> Option<usize> {
    let mut index = 0;
    loop {
        if index == a.len() || index == b.len() {
            return if a.len() == b.len() { None } else { Some(pos) };
        }
        let child_a = &a[index];
        let child_b = &b[index];
        if Arc::ptr_eq(child_a, child_b) {
            pos += child_a.node_size();
            index += 1;
            continue;
        }
        if !child_a.same_markup(child_b) {
            return Some(pos);
        }
        if child_a.is_text() && child_a.text != child_b.text {
            let ta = child_a.text_str().as_bytes();
            let tb = child_b.text_str().as_bytes();
            let mut offset = 0;
            while offset < ta.len() && offset < tb.len() && ta[offset] == tb[offset] {
                offset += 1;
            }
            let text = child_a.text_str();
            return Some(pos + floor_boundary(text, offset));
        }
        if !child_a.content.is_empty() || !child_b.content.is_empty() {
            if let Some(inner) = find_diff_start(&child_a.content, &child_b.content, pos + 1) {
                return Some(inner);
            }
        }
        pos += child_a.node_size();
        index += 1;
    }
}
