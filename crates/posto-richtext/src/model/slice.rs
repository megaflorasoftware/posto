//! Slices and the model-level replace, ProseMirror's `replace.ts`.

use super::content::{compatible_content, valid_content};
use super::fragment::{self, find_index, Fragment};
use super::resolved::ResolvedPos;
use super::Node;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// A piece of a document: content plus how many levels are open at each
/// side.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Slice {
    #[serde(default)]
    pub content: Fragment,
    #[serde(default)]
    pub open_start: usize,
    #[serde(default)]
    pub open_end: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplaceError(pub String);

impl std::fmt::Display for ReplaceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ReplaceError {}

impl Slice {
    pub fn new(content: Fragment, open_start: usize, open_end: usize) -> Slice {
        Slice {
            content,
            open_start,
            open_end,
        }
    }

    pub fn empty() -> Slice {
        Slice::default()
    }

    pub fn size(&self) -> usize {
        fragment::size(&self.content) - self.open_start - self.open_end
    }

    pub fn content_size(&self) -> usize {
        fragment::size(&self.content)
    }

    /// The slice with every level opened as far as it goes.
    pub fn max_open(content: Fragment, open_isolating: bool) -> Slice {
        let mut open_start = 0;
        let mut node = content.first().cloned();
        while let Some(current) = node {
            if current.is_leaf() || (!open_isolating && current.kind.is_isolating()) {
                break;
            }
            open_start += 1;
            node = current.first_child().cloned();
        }
        let mut open_end = 0;
        let mut node = content.last().cloned();
        while let Some(current) = node {
            if current.is_leaf() || (!open_isolating && current.kind.is_isolating()) {
                break;
            }
            open_end += 1;
            node = current.last_child().cloned();
        }
        Slice::new(content, open_start, open_end)
    }

    pub fn insert_at(&self, pos: usize, insert: &[Arc<Node>]) -> Option<Slice> {
        let content = insert_into(
            &self.content,
            pos + self.open_start,
            insert,
            self.open_start as isize + 1,
            self.open_end as isize + 1,
            None,
        )?;
        Some(Slice::new(content, self.open_start, self.open_end))
    }

    pub fn remove_between(&self, from: usize, to: usize) -> Result<Slice, ReplaceError> {
        let content = remove_range(&self.content, from + self.open_start, to + self.open_start)?;
        Ok(Slice::new(content, self.open_start, self.open_end))
    }
}

fn remove_range(content: &[Arc<Node>], from: usize, to: usize) -> Result<Fragment, ReplaceError> {
    let (index, offset) = find_index(content, from);
    let child = content.get(index);
    let (index_to, offset_to) = find_index(content, to);
    if offset == from || child.is_some_and(|child| child.is_text()) {
        if offset_to != to && !content.get(index_to).is_some_and(|child| child.is_text()) {
            return Err(ReplaceError("Removing non-flat range".into()));
        }
        let total = fragment::size(content);
        return Ok(fragment::append(
            &fragment::cut(content, 0, from),
            &fragment::cut(content, to, total),
        ));
    }
    if index != index_to {
        return Err(ReplaceError("Removing non-flat range".into()));
    }
    let Some(child) = child else {
        return Err(ReplaceError("Removing non-flat range".into()));
    };
    let inner = remove_range(&child.content, from - offset - 1, to - offset - 1)?;
    Ok(fragment::replace_child(
        content,
        index,
        Arc::new(child.copy(inner)),
    ))
}

fn insert_into(
    content: &[Arc<Node>],
    dist: usize,
    insert: &[Arc<Node>],
    open_start: isize,
    open_end: isize,
    parent: Option<&Node>,
) -> Option<Fragment> {
    let (index, offset) = find_index(content, dist);
    let child = content.get(index);
    if offset == dist || child.is_some_and(|child| child.is_text()) {
        if let Some(parent) = parent {
            if open_start <= 0 && open_end <= 0 && !parent.can_replace(index, index, insert) {
                return None;
            }
        }
        let total = fragment::size(content);
        let mut result = fragment::cut(content, 0, dist);
        fragment::append_into(&mut result, insert);
        fragment::append_into(&mut result, &fragment::cut(content, dist, total));
        return Some(result);
    }
    let child = child?;
    let last = content.len() - 1;
    let inner = insert_into(
        &child.content,
        dist - offset - 1,
        insert,
        if index == 0 { open_start - 1 } else { 0 },
        if index == last { open_end - 1 } else { 0 },
        Some(child),
    )?;
    Some(fragment::replace_child(
        content,
        index,
        Arc::new(child.copy(inner)),
    ))
}

/// Replaces `from..to` with `slice`, returning the new document. The slice's
/// open depths must fit the positions exactly; [`crate::transform`] does the
/// fitting.
pub fn replace(
    from: &ResolvedPos,
    to: &ResolvedPos,
    slice: &Slice,
) -> Result<Arc<Node>, ReplaceError> {
    if slice.open_start > from.depth() {
        return Err(ReplaceError(
            "Inserted content deeper than insertion position".into(),
        ));
    }
    if from.depth() as isize - slice.open_start as isize
        != to.depth() as isize - slice.open_end as isize
    {
        return Err(ReplaceError("Inconsistent open depths".into()));
    }
    replace_outer(from, to, slice, 0)
}

fn replace_outer(
    from: &ResolvedPos,
    to: &ResolvedPos,
    slice: &Slice,
    depth: usize,
) -> Result<Arc<Node>, ReplaceError> {
    let index = from.index(depth);
    let node = from.node(depth);
    if index == to.index(depth) && depth < from.depth() - slice.open_start {
        let inner = replace_outer(from, to, slice, depth + 1)?;
        return Ok(Arc::new(node.copy(fragment::replace_child(
            &node.content,
            index,
            inner,
        ))));
    }
    if slice.content.is_empty() || slice.content_size() == 0 {
        let content = replace_two_way(from, to, depth)?;
        return close(node, content);
    }
    if slice.open_start == 0 && slice.open_end == 0 && from.depth() == depth && to.depth() == depth
    {
        let parent = from.parent();
        let content = &parent.content;
        let mut result = fragment::cut(content, 0, from.parent_offset);
        fragment::append_into(&mut result, &slice.content);
        fragment::append_into(
            &mut result,
            &fragment::cut(content, to.parent_offset, parent.content_size()),
        );
        return close(parent, result);
    }
    let (start, end) = prepare_slice_for_replace(slice, from)?;
    let content = replace_three_way(from, &start, &end, to, depth)?;
    close(node, content)
}

fn check_join(main: &Node, sub: &Node) -> Result<(), ReplaceError> {
    if !compatible_content(sub.kind, main.kind) {
        return Err(ReplaceError(format!(
            "Cannot join {} onto {}",
            sub.kind.name(),
            main.kind.name()
        )));
    }
    Ok(())
}

fn joinable(
    before: &ResolvedPos,
    after: &ResolvedPos,
    depth: usize,
) -> Result<Arc<Node>, ReplaceError> {
    let node = before.node(depth);
    check_join(node, after.node(depth))?;
    Ok(node.clone())
}

fn add_node(child: Arc<Node>, target: &mut Fragment) {
    fragment::push_node(target, child);
}

fn add_range(
    start: Option<&ResolvedPos>,
    end: Option<&ResolvedPos>,
    depth: usize,
    target: &mut Fragment,
) {
    let Some(reference) = end.or(start) else {
        return;
    };
    let node = reference.node(depth);
    let mut start_index = 0;
    let end_index = end.map_or(node.child_count(), |end| end.index(depth));
    if let Some(start) = start {
        start_index = start.index(depth);
        if start.depth() > depth {
            start_index += 1;
        } else if start.text_offset() > 0 {
            if let Some(after) = start.node_after() {
                add_node(after, target);
            }
            start_index += 1;
        }
    }
    for child in node.content.iter().take(end_index).skip(start_index) {
        add_node(child.clone(), target);
    }
    if let Some(end) = end {
        if end.depth() == depth && end.text_offset() > 0 {
            if let Some(before) = end.node_before() {
                add_node(before, target);
            }
        }
    }
}

fn close(node: &Node, content: Fragment) -> Result<Arc<Node>, ReplaceError> {
    if !valid_content(node.kind, &content) {
        return Err(ReplaceError(format!(
            "Invalid content for node {}",
            node.kind.name()
        )));
    }
    Ok(Arc::new(node.copy(content)))
}

fn replace_three_way(
    from: &ResolvedPos,
    start: &ResolvedPos,
    end: &ResolvedPos,
    to: &ResolvedPos,
    depth: usize,
) -> Result<Fragment, ReplaceError> {
    let open_start = if from.depth() > depth {
        Some(joinable(from, start, depth + 1)?)
    } else {
        None
    };
    let open_end = if to.depth() > depth {
        Some(joinable(end, to, depth + 1)?)
    } else {
        None
    };
    let mut content = Vec::new();
    add_range(None, Some(from), depth, &mut content);
    match (&open_start, &open_end) {
        (Some(open_start), Some(open_end)) if start.index(depth) == end.index(depth) => {
            check_join(open_start, open_end)?;
            let inner = replace_three_way(from, start, end, to, depth + 1)?;
            add_node(close(open_start, inner)?, &mut content);
        }
        _ => {
            if let Some(open_start) = &open_start {
                let inner = replace_two_way(from, start, depth + 1)?;
                add_node(close(open_start, inner)?, &mut content);
            }
            add_range(Some(start), Some(end), depth, &mut content);
            if let Some(open_end) = &open_end {
                let inner = replace_two_way(end, to, depth + 1)?;
                add_node(close(open_end, inner)?, &mut content);
            }
        }
    }
    add_range(Some(to), None, depth, &mut content);
    Ok(content)
}

fn replace_two_way(
    from: &ResolvedPos,
    to: &ResolvedPos,
    depth: usize,
) -> Result<Fragment, ReplaceError> {
    let mut content = Vec::new();
    add_range(None, Some(from), depth, &mut content);
    if from.depth() > depth {
        let kind = joinable(from, to, depth + 1)?;
        let inner = replace_two_way(from, to, depth + 1)?;
        add_node(close(&kind, inner)?, &mut content);
    }
    add_range(Some(to), None, depth, &mut content);
    Ok(content)
}

fn prepare_slice_for_replace(
    slice: &Slice,
    along: &ResolvedPos,
) -> Result<(ResolvedPos, ResolvedPos), ReplaceError> {
    let extra = along.depth() - slice.open_start;
    let parent = along.node(extra);
    let mut node = Arc::new(parent.copy(slice.content.clone()));
    for depth in (0..extra).rev() {
        node = Arc::new(along.node(depth).copy(vec![node]));
    }
    let start = ResolvedPos::resolve(&node, slice.open_start + extra)
        .map_err(|err| ReplaceError(err.to_string()))?;
    let end = ResolvedPos::resolve(&node, node.content_size() - slice.open_end - extra)
        .map_err(|err| ReplaceError(err.to_string()))?;
    Ok((start, end))
}
