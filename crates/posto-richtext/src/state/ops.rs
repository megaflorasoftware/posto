//! `Selection.replace` and `Selection.replaceWith` from prosemirror-state,
//! which differ by selection kind.

use super::selection::{Selection, SelectionKind};
use super::transaction::Transaction;
use crate::model::{Node, Slice};
use crate::transform::{Step, TransformError};
use std::sync::Arc;

pub(crate) fn replace_selection(
    tr: &mut Transaction,
    selection: Selection,
    slice: Slice,
) -> Result<(), TransformError> {
    let doc = tr.doc().clone();
    let is_empty_slice = slice.content.is_empty();
    if selection.kind == SelectionKind::All && is_empty_slice {
        let size = tr.doc().content_size();
        tr.delete(0, size)?;
        let start = Selection::at_start(tr.doc());
        if start != tr.selection() {
            tr.set_selection(start);
        }
        return Ok(());
    }
    // Text selections that delete keep the marks spanning the deletion.
    let marks_across = if selection.kind == SelectionKind::Text && is_empty_slice {
        let from = doc.resolve(selection.from())?;
        let to = doc.resolve(selection.to())?;
        from.marks_across(&to)
    } else {
        None
    };
    let mut last_node = slice.content.last().cloned();
    let mut last_parent: Option<Arc<Node>> = None;
    for _ in 0..slice.open_end {
        last_parent = last_node.clone();
        last_node = last_node.and_then(|node| node.last_child().cloned());
    }
    let map_from = tr.steps.len();
    let mapping = tr.mapping.slice_from(map_from);
    let from = mapping.map(selection.from(), 1);
    let to = mapping.map(selection.to(), 1);
    tr.replace_range(from, to, slice)?;
    let bias = match (&last_node, &last_parent) {
        (Some(node), _) => node.is_inline(),
        (None, Some(parent)) => parent.is_textblock(),
        (None, None) => false,
    };
    selection_to_insertion_end(tr, map_from, if bias { -1 } else { 1 })?;
    if let Some(marks) = marks_across {
        tr.ensure_marks(marks);
    }
    Ok(())
}

pub(crate) fn replace_selection_with(
    tr: &mut Transaction,
    selection: Selection,
    node: Arc<Node>,
) -> Result<(), TransformError> {
    let map_from = tr.steps.len();
    let mapping = tr.mapping.slice_from(map_from);
    let from = mapping.map(selection.from(), 1);
    let to = mapping.map(selection.to(), 1);
    let inline = node.is_inline();
    tr.replace_range_with(from, to, node)?;
    selection_to_insertion_end(tr, map_from, if inline { -1 } else { 1 })?;
    Ok(())
}

/// Puts the caret at the end of what the last step inserted.
pub fn selection_to_insertion_end(
    tr: &mut Transaction,
    start_len: usize,
    bias: isize,
) -> Result<(), TransformError> {
    let Some(last) = tr.steps.len().checked_sub(1) else {
        return Ok(());
    };
    if last < start_len {
        return Ok(());
    }
    if !matches!(
        tr.steps[last],
        Step::Replace { .. } | Step::ReplaceAround { .. }
    ) {
        return Ok(());
    }
    let mut end: Option<usize> = None;
    tr.mapping.maps()[last].for_each(|_, _, _, new_to| {
        if end.is_none() {
            end = Some(new_to);
        }
    });
    let Some(end) = end else {
        return Ok(());
    };
    let doc = tr.doc().clone();
    let resolved = doc.resolve(end)?;
    tr.set_selection(Selection::near(&resolved, bias));
    Ok(())
}
