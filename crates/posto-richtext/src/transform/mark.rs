//! Mark helpers, a port of prosemirror-transform's `mark.ts`.

use super::step::{Step, StepError};
use super::{MarkFilter, Transform, TransformError};
use crate::model::content::ContentMatch;
use crate::model::{Mark, Node, NodeKind, Slice};
use std::sync::Arc;

pub(super) fn add_mark(
    tr: &mut Transform,
    from: usize,
    to: usize,
    mark: &Mark,
) -> Result<(), TransformError> {
    let mut removed: Vec<(usize, usize, Mark)> = Vec::new();
    let mut added: Vec<(usize, usize)> = Vec::new();
    let mut removing: Option<usize> = None;
    tr.doc.nodes_between(from, to, |node, pos, parent, _| {
        if !node.is_inline() {
            return true;
        }
        let marks = &node.marks;
        let allowed = parent.is_some_and(|parent| parent.kind.allows_mark(mark.kind));
        if !mark.is_in_set(marks) && allowed {
            let start = pos.max(from);
            let end = (pos + node.node_size()).min(to);
            let new_set = mark.add_to_set(marks);
            for existing in marks {
                if !existing.is_in_set(&new_set) {
                    match removing {
                        Some(index)
                            if removed[index].1 == start && removed[index].2 == *existing =>
                        {
                            removed[index].1 = end;
                        }
                        _ => {
                            removed.push((start, end, existing.clone()));
                            removing = Some(removed.len() - 1);
                        }
                    }
                }
            }
            match added.last_mut() {
                Some(last) if last.1 == start => last.1 = end,
                _ => added.push((start, end)),
            }
        }
        false
    });
    for (from, to, mark) in removed {
        tr.step(Step::RemoveMark { from, to, mark })?;
    }
    for (from, to) in added {
        tr.step(Step::AddMark {
            from,
            to,
            mark: mark.clone(),
        })?;
    }
    Ok(())
}

pub(super) fn remove_mark(
    tr: &mut Transform,
    from: usize,
    to: usize,
    filter: MarkFilter,
) -> Result<(), TransformError> {
    struct Matched {
        style: Mark,
        from: usize,
        to: usize,
        step: usize,
    }
    let mut matched: Vec<Matched> = Vec::new();
    let mut step = 0;
    tr.doc.nodes_between(from, to, |node, pos, _, _| {
        if !node.is_inline() {
            return true;
        }
        step += 1;
        let to_remove: Vec<Mark> = match &filter {
            MarkFilter::Kind(kind) => node
                .marks
                .iter()
                .filter(|m| m.kind == *kind)
                .cloned()
                .collect(),
            MarkFilter::Exact(mark) => {
                if mark.is_in_set(&node.marks) {
                    vec![mark.clone()]
                } else {
                    Vec::new()
                }
            }
            MarkFilter::All => node.marks.clone(),
        };
        let end = (pos + node.node_size()).min(to);
        for style in to_remove {
            let found = matched
                .iter()
                .rposition(|m| m.step + 1 == step && m.style == style);
            match found {
                Some(index) => {
                    matched[index].to = end;
                    matched[index].step = step;
                }
                None => matched.push(Matched {
                    style,
                    from: pos.max(from),
                    to: end,
                    step,
                }),
            }
        }
        false
    });
    for m in matched {
        tr.step(Step::RemoveMark {
            from: m.from,
            to: m.to,
            mark: m.style,
        })?;
    }
    Ok(())
}

/// Removes content and marks the node at `pos` couldn't hold as `parent`,
/// replaces newlines with spaces when asked and the type isn't code, and
/// fills in required content at the end.
pub(crate) fn clear_incompatible(
    tr: &mut Transform,
    pos: usize,
    parent: NodeKind,
    matched: Option<ContentMatch>,
    clear_newlines: bool,
) -> Result<(), TransformError> {
    let Some(node) = tr.doc.node_at(pos).cloned() else {
        return Err(StepError("No node at position".into()));
    };
    let mut matched = matched.unwrap_or_else(|| ContentMatch::start(parent));
    let mut repl_steps: Vec<Step> = Vec::new();
    let mut cur = pos + 1;
    for child in &node.content {
        let end = cur + child.node_size();
        match matched.match_type(child.kind) {
            None => repl_steps.push(Step::Replace {
                from: cur,
                to: end,
                slice: Slice::empty(),
                structure: false,
            }),
            Some(allowed) => {
                matched = allowed;
                for mark in &child.marks {
                    if !parent.allows_mark(mark.kind) {
                        tr.step(Step::RemoveMark {
                            from: cur,
                            to: end,
                            mark: mark.clone(),
                        })?;
                    }
                }
                if clear_newlines && child.is_text() && !parent.is_code() {
                    let text = child.text_str();
                    let bytes = text.as_bytes();
                    let mut index = 0;
                    while index < bytes.len() {
                        let len = match bytes[index] {
                            b'\r' if bytes.get(index + 1) == Some(&b'\n') => 2,
                            b'\r' | b'\n' => 1,
                            _ => {
                                index += 1;
                                continue;
                            }
                        };
                        let marks = child
                            .marks
                            .iter()
                            .filter(|m| parent.allows_mark(m.kind))
                            .cloned()
                            .collect();
                        let space = Arc::new(Node::text(" ", marks));
                        repl_steps.push(Step::Replace {
                            from: cur + index,
                            to: cur + index + len,
                            slice: Slice::new(vec![space], 0, 0),
                            structure: false,
                        });
                        index += len;
                    }
                }
            }
        }
        cur = end;
    }
    if !matched.valid_end() {
        if let Some(fill) = matched.fill_before(&[], true, 0) {
            tr.replace(cur, cur, Slice::new(fill, 0, 0))?;
        }
    }
    for step in repl_steps.into_iter().rev() {
        tr.step(step)?;
    }
    Ok(())
}
