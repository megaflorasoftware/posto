//! The slice surgery in prosemirror-view's `clipboard.ts`: fitting parsed
//! siblings into the paste context, closing slices to the open depths the
//! copied HTML recorded, and re-wrapping them in the recorded context.

use crate::model::{fragment, Attrs, ContentMatch, Node, NodeKind, ResolvedPos, Slice};
use serde_json::Value;
use std::sync::Arc;

fn with_wrappers(node: Arc<Node>, wrap: &[NodeKind], from: usize) -> Arc<Node> {
    let mut node = node;
    for kind in wrap[from.min(wrap.len())..].iter().rev() {
        node = Arc::new(Node::create(*kind, &Attrs::new(), vec![node]));
    }
    node
}

fn add_to_sibling(
    wrap: &[NodeKind],
    last_wrap: &[NodeKind],
    node: &Arc<Node>,
    sibling: &Arc<Node>,
    depth: usize,
) -> Option<Arc<Node>> {
    if depth < wrap.len() && depth < last_wrap.len() && wrap[depth] == last_wrap[depth] {
        let last = sibling.last_child()?;
        if let Some(inner) = add_to_sibling(wrap, last_wrap, node, last, depth + 1) {
            let content =
                fragment::replace_child(&sibling.content, sibling.child_count() - 1, inner);
            return Some(Arc::new(sibling.copy(content)));
        }
        let matched = sibling.content_match_at(sibling.child_count())?;
        let next = if depth == wrap.len() - 1 {
            node.kind
        } else {
            wrap[depth + 1]
        };
        if matched.match_type(next).is_some() {
            let content = fragment::append(
                &sibling.content,
                &[with_wrappers(node.clone(), wrap, depth + 1)],
            );
            return Some(Arc::new(sibling.copy(content)));
        }
    }
    None
}

fn close_right(node: &Arc<Node>, depth: usize) -> Arc<Node> {
    if depth == 0 {
        return node.clone();
    }
    let Some(last) = node.last_child() else {
        return node.clone();
    };
    let content = fragment::replace_child(
        &node.content,
        node.child_count() - 1,
        close_right(last, depth - 1),
    );
    let fill = node
        .content_match_at(node.child_count())
        .and_then(|m| m.fill_before(&[], true, 0))
        .unwrap_or_default();
    Arc::new(node.copy(fragment::append(&content, &fill)))
}

/// `normalizeSiblings`: wraps top-level siblings that don't fit together
/// so they can all go into some ancestor of the paste position.
pub(crate) fn normalize_siblings(content: Vec<Arc<Node>>, context: &ResolvedPos) -> Vec<Arc<Node>> {
    if content.len() < 2 {
        return content;
    }
    for depth in (0..=context.depth()).rev() {
        let parent = context.node(depth);
        let Some(mut matched) = parent.content_match_at(context.index(depth)) else {
            continue;
        };
        let mut last_wrap: Vec<NodeKind> = Vec::new();
        let mut result: Option<Vec<Arc<Node>>> = Some(Vec::new());
        for node in &content {
            let Some(list) = result.as_mut() else {
                break;
            };
            let Some(wrap) = matched.find_wrapping(node.kind) else {
                result = None;
                break;
            };
            let in_last = match list.last() {
                Some(last) if !last_wrap.is_empty() => {
                    add_to_sibling(&wrap, &last_wrap, node, last, 0)
                }
                _ => None,
            };
            if let Some(in_last) = in_last {
                if let Some(slot) = list.last_mut() {
                    *slot = in_last;
                }
            } else {
                if let Some(slot) = list.last_mut() {
                    *slot = close_right(slot, last_wrap.len());
                }
                let wrapped = with_wrappers(node.clone(), &wrap, 0);
                let next: Option<ContentMatch> = matched.match_type(wrapped.kind);
                list.push(wrapped);
                match next {
                    Some(next) => matched = next,
                    None => {
                        result = None;
                        break;
                    }
                }
                last_wrap = wrap;
            }
        }
        if let Some(result) = result {
            return fragment::from_array(result);
        }
    }
    content
}

fn close_range(
    content: &[Arc<Node>],
    side: i8,
    from: usize,
    to: usize,
    depth: usize,
    open_end: usize,
) -> Vec<Arc<Node>> {
    let node = if side < 0 {
        content.first()
    } else {
        content.last()
    };
    let Some(node) = node else {
        return content.to_vec();
    };
    let open_end = if content.len() > 1 { 0 } else { open_end };
    let mut inner = node.content.clone();
    if depth + 1 < to {
        inner = close_range(&inner, side, from, to, depth + 1, open_end);
    }
    if depth >= from {
        if side < 0 {
            if let Some(fill) =
                ContentMatch::start(node.kind).fill_before(&inner, open_end <= depth, 0)
            {
                inner = fragment::append(&fill, &inner);
            }
        } else if let Some(fill) = node
            .content_match_at(node.child_count())
            .and_then(|m| m.fill_before(&[], true, 0))
        {
            inner = fragment::append(&inner, &fill);
        }
    }
    let index = if side < 0 { 0 } else { content.len() - 1 };
    fragment::replace_child(content, index, Arc::new(node.copy(inner)))
}

/// `closeSlice`: closes the slice down to the given open depths.
pub(crate) fn close_slice(slice: Slice, open_start: usize, open_end: usize) -> Slice {
    let mut slice = slice;
    if open_start < slice.open_start {
        let content = close_range(
            &slice.content,
            -1,
            open_start,
            slice.open_start,
            0,
            slice.open_end,
        );
        slice = Slice::new(content, open_start, slice.open_end);
    }
    if open_end < slice.open_end {
        let content = close_range(&slice.content, 1, open_end, slice.open_end, 0, 0);
        slice = Slice::new(content, slice.open_start, open_end);
    }
    slice
}

/// `addContext`: wraps the slice in the ancestors the copy recorded in
/// `data-pm-slice`.
pub(crate) fn add_context(slice: Slice, context: &str) -> Slice {
    if slice.size() == 0 {
        return slice;
    }
    let Ok(Value::Array(array)) = serde_json::from_str::<Value>(context) else {
        return slice;
    };
    let mut content = slice.content;
    let mut open_start = slice.open_start;
    let mut open_end = slice.open_end;
    let mut index = array.len();
    while index >= 2 {
        index -= 2;
        let Some(kind) = array[index].as_str().and_then(NodeKind::from_name) else {
            break;
        };
        if kind == NodeKind::Text {
            break;
        }
        let attrs = match &array[index + 1] {
            Value::Object(map) => map.clone(),
            _ => Attrs::new(),
        };
        content = vec![Arc::new(Node::create(kind, &attrs, content))];
        open_start += 1;
        open_end += 1;
    }
    Slice::new(content, open_start, open_end)
}
