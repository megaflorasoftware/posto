//! Steps, ProseMirror's atomic document changes. Each one applies to a
//! document, inverts against the document it applied to, maps through
//! other changes, and reports how it moves positions.

use super::map::{Mappable, StepMap};
use crate::model::{fragment, slice, Mark, Node, ResolvedPos, Slice};
use serde_json::Value;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// Replaces `from..to` with `slice`. With `structure`, refuses to
    /// overwrite content (used by split, join and the like).
    Replace {
        from: usize,
        to: usize,
        slice: Slice,
        structure: bool,
    },
    /// Replaces `from..to` with `slice`, keeping `gap_from..gap_to` and
    /// putting it back at `insert` inside the slice. Wrapping and lifting.
    ReplaceAround {
        from: usize,
        to: usize,
        gap_from: usize,
        gap_to: usize,
        slice: Slice,
        insert: usize,
        structure: bool,
    },
    AddMark {
        from: usize,
        to: usize,
        mark: Mark,
    },
    RemoveMark {
        from: usize,
        to: usize,
        mark: Mark,
    },
    /// Sets one attribute on the node at `pos`.
    Attr {
        pos: usize,
        attr: String,
        value: Value,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepError(pub String);

impl std::fmt::Display for StepError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for StepError {}

impl From<slice::ReplaceError> for StepError {
    fn from(err: slice::ReplaceError) -> Self {
        StepError(err.0)
    }
}

impl From<crate::model::PositionError> for StepError {
    fn from(err: crate::model::PositionError) -> Self {
        StepError(err.to_string())
    }
}

pub(crate) fn replace_doc(
    doc: &Arc<Node>,
    from: usize,
    to: usize,
    slice: &Slice,
) -> Result<Arc<Node>, StepError> {
    let start = ResolvedPos::resolve(doc, from)?;
    let end = ResolvedPos::resolve(doc, to)?;
    Ok(slice::replace(&start, &end, slice)?)
}

/// `doc.slice(from, to)`: the content between two positions, open as deep
/// as the positions are relative to their shared ancestor.
pub fn doc_slice(doc: &Arc<Node>, from: usize, to: usize) -> Result<Slice, StepError> {
    if from == to {
        return Ok(Slice::empty());
    }
    let start = ResolvedPos::resolve(doc, from)?;
    let end = ResolvedPos::resolve(doc, to)?;
    let depth = start.shared_depth(to);
    let offset = start.start(depth);
    let node = start.node(depth);
    let content = fragment::cut(&node.content, start.pos - offset, end.pos - offset);
    Ok(Slice::new(
        content,
        start.depth() - depth,
        end.depth() - depth,
    ))
}

fn content_between(doc: &Arc<Node>, from: usize, to: usize) -> Result<bool, StepError> {
    let start = ResolvedPos::resolve(doc, from)?;
    let mut dist = to - from;
    let mut depth = start.depth();
    while dist > 0 && depth > 0 && start.index_after(depth) == start.node(depth).child_count() {
        depth -= 1;
        dist -= 1;
    }
    if dist > 0 {
        let mut next = start
            .node(depth)
            .maybe_child(start.index_after(depth))
            .cloned();
        while dist > 0 {
            match next {
                Some(node) if !node.is_leaf() => next = node.first_child().cloned(),
                _ => return Ok(true),
            }
            dist -= 1;
        }
    }
    Ok(false)
}

/// Applies `f` to every inline node in `content`, rebuilding the parents.
fn map_inline(
    content: &[Arc<Node>],
    parent: &Node,
    f: &dyn Fn(&Arc<Node>, &Node) -> Arc<Node>,
) -> Vec<Arc<Node>> {
    let mut mapped = Vec::with_capacity(content.len());
    for child in content {
        let mut child = child.clone();
        if !child.content.is_empty() {
            let inner = map_inline(&child.content, &child, f);
            child = Arc::new(child.copy(inner));
        }
        if child.is_inline() {
            child = f(&child, parent);
        }
        mapped.push(child);
    }
    fragment::from_array(mapped)
}

impl Step {
    pub fn apply(&self, doc: &Arc<Node>) -> Result<Arc<Node>, StepError> {
        match self {
            Step::Replace {
                from,
                to,
                slice,
                structure,
            } => {
                if *structure && content_between(doc, *from, *to)? {
                    return Err(StepError(
                        "Structure replace would overwrite content".into(),
                    ));
                }
                replace_doc(doc, *from, *to, slice)
            }
            Step::ReplaceAround {
                from,
                to,
                gap_from,
                gap_to,
                slice,
                insert,
                structure,
            } => {
                if *structure
                    && (content_between(doc, *from, *gap_from)?
                        || content_between(doc, *gap_to, *to)?)
                {
                    return Err(StepError(
                        "Structure gap-replace would overwrite content".into(),
                    ));
                }
                let gap = doc_slice(doc, *gap_from, *gap_to)?;
                if gap.open_start > 0 || gap.open_end > 0 {
                    return Err(StepError("Gap is not a flat range".into()));
                }
                let Some(inserted) = slice.insert_at(*insert, &gap.content) else {
                    return Err(StepError("Content does not fit in gap".into()));
                };
                replace_doc(doc, *from, *to, &inserted)
            }
            Step::AddMark { from, to, mark } => {
                let old = doc_slice(doc, *from, *to)?;
                let start = ResolvedPos::resolve(doc, *from)?;
                let parent = start.node(start.shared_depth(*to)).clone();
                let mark = mark.clone();
                let content = map_inline(&old.content, &parent, &|node, parent| {
                    if !node.is_atom() || !parent.kind.allows_mark(mark.kind) {
                        return node.clone();
                    }
                    Arc::new(node.with_marks(mark.add_to_set(&node.marks)))
                });
                replace_doc(
                    doc,
                    *from,
                    *to,
                    &Slice::new(content, old.open_start, old.open_end),
                )
            }
            Step::RemoveMark { from, to, mark } => {
                let old = doc_slice(doc, *from, *to)?;
                let mark = mark.clone();
                let content = map_inline(&old.content, doc, &|node, _| {
                    Arc::new(node.with_marks(mark.remove_from_set(&node.marks)))
                });
                replace_doc(
                    doc,
                    *from,
                    *to,
                    &Slice::new(content, old.open_start, old.open_end),
                )
            }
            Step::Attr { pos, attr, value } => {
                let Some(node) = doc.node_at(*pos) else {
                    return Err(StepError("No node at attribute step's position".into()));
                };
                let mut attrs = node.attrs.clone();
                attrs.insert(attr.clone(), value.clone());
                let updated = Arc::new(node.with_attrs(attrs));
                replace_node_at(doc, *pos, updated)
            }
        }
    }

    pub fn get_map(&self) -> StepMap {
        match self {
            Step::Replace {
                from, to, slice, ..
            } => StepMap::new(vec![[*from, to - from, slice.size()]]),
            Step::ReplaceAround {
                from,
                to,
                gap_from,
                gap_to,
                slice,
                insert,
                ..
            } => StepMap::new(vec![
                [*from, gap_from - from, *insert],
                [*gap_to, to - gap_to, slice.size() - insert],
            ]),
            _ => StepMap::empty(),
        }
    }

    /// The step that undoes this one, given the document it applied to.
    pub fn invert(&self, doc: &Arc<Node>) -> Result<Step, StepError> {
        Ok(match self {
            Step::Replace {
                from, to, slice, ..
            } => Step::Replace {
                from: *from,
                to: from + slice.size(),
                slice: doc_slice(doc, *from, *to)?,
                structure: false,
            },
            Step::ReplaceAround {
                from,
                to,
                gap_from,
                gap_to,
                slice,
                insert,
                structure,
            } => {
                let gap = gap_to - gap_from;
                Step::ReplaceAround {
                    from: *from,
                    to: from + slice.size() + gap,
                    gap_from: from + insert,
                    gap_to: from + insert + gap,
                    slice: doc_slice(doc, *from, *to)?
                        .remove_between(gap_from - from, gap_to - from)?,
                    insert: gap_from - from,
                    structure: *structure,
                }
            }
            Step::AddMark { from, to, mark } => Step::RemoveMark {
                from: *from,
                to: *to,
                mark: mark.clone(),
            },
            Step::RemoveMark { from, to, mark } => Step::AddMark {
                from: *from,
                to: *to,
                mark: mark.clone(),
            },
            Step::Attr { pos, attr, .. } => {
                let Some(node) = doc.node_at(*pos) else {
                    return Err(StepError("No node at attribute step's position".into()));
                };
                Step::Attr {
                    pos: *pos,
                    attr: attr.clone(),
                    value: node.attrs.get(attr).cloned().unwrap_or(Value::Null),
                }
            }
        })
    }

    /// The step adjusted to apply after `mapping`, or `None` when the
    /// content it touched was deleted.
    pub fn map(&self, mapping: &dyn Mappable) -> Option<Step> {
        match self {
            Step::Replace {
                from,
                to,
                slice,
                structure,
            } => {
                let to_result = mapping.map_pos_result(*to, -1);
                let from_result = mapping.map_pos_result(*from, 1);
                if from_result.deleted_across() && to_result.deleted_across() {
                    return None;
                }
                Some(Step::Replace {
                    from: from_result.pos,
                    to: from_result.pos.max(to_result.pos),
                    slice: slice.clone(),
                    structure: *structure,
                })
            }
            Step::ReplaceAround {
                from,
                to,
                gap_from,
                gap_to,
                slice,
                insert,
                structure,
            } => {
                let from_result = mapping.map_pos_result(*from, 1);
                let to_result = mapping.map_pos_result(*to, -1);
                let new_gap_from = if from == gap_from {
                    from_result.pos
                } else {
                    mapping.map_pos(*gap_from, -1)
                };
                let new_gap_to = if to == gap_to {
                    to_result.pos
                } else {
                    mapping.map_pos(*gap_to, 1)
                };
                if (from_result.deleted_across() && to_result.deleted_across())
                    || new_gap_from < from_result.pos
                    || new_gap_to > to_result.pos
                {
                    return None;
                }
                Some(Step::ReplaceAround {
                    from: from_result.pos,
                    to: to_result.pos,
                    gap_from: new_gap_from,
                    gap_to: new_gap_to,
                    slice: slice.clone(),
                    insert: *insert,
                    structure: *structure,
                })
            }
            Step::AddMark { from, to, mark } | Step::RemoveMark { from, to, mark } => {
                let from_result = mapping.map_pos_result(*from, 1);
                let to_result = mapping.map_pos_result(*to, -1);
                if (from_result.deleted() && to_result.deleted())
                    || from_result.pos >= to_result.pos
                {
                    return None;
                }
                let (from, to, mark) = (from_result.pos, to_result.pos, mark.clone());
                Some(if matches!(self, Step::AddMark { .. }) {
                    Step::AddMark { from, to, mark }
                } else {
                    Step::RemoveMark { from, to, mark }
                })
            }
            Step::Attr { pos, attr, value } => {
                let result = mapping.map_pos_result(*pos, 1);
                if result.deleted_after() {
                    return None;
                }
                Some(Step::Attr {
                    pos: result.pos,
                    attr: attr.clone(),
                    value: value.clone(),
                })
            }
        }
    }

    /// Combines this step with one applied directly after it, if they can
    /// be expressed as one.
    pub fn merge(&self, other: &Step) -> Option<Step> {
        match (self, other) {
            (
                Step::Replace {
                    from,
                    to,
                    slice,
                    structure: false,
                },
                Step::Replace {
                    from: other_from,
                    to: other_to,
                    slice: other_slice,
                    structure: false,
                },
            ) => {
                if from + slice.size() == *other_from
                    && slice.open_end == 0
                    && other_slice.open_start == 0
                {
                    let merged = if slice.size() + other_slice.size() == 0 {
                        Slice::empty()
                    } else {
                        Slice::new(
                            fragment::append(&slice.content, &other_slice.content),
                            slice.open_start,
                            other_slice.open_end,
                        )
                    };
                    Some(Step::Replace {
                        from: *from,
                        to: to + (other_to - other_from),
                        slice: merged,
                        structure: false,
                    })
                } else if *other_to == *from && slice.open_start == 0 && other_slice.open_end == 0 {
                    let merged = if slice.size() + other_slice.size() == 0 {
                        Slice::empty()
                    } else {
                        Slice::new(
                            fragment::append(&other_slice.content, &slice.content),
                            other_slice.open_start,
                            slice.open_end,
                        )
                    };
                    Some(Step::Replace {
                        from: *other_from,
                        to: *to,
                        slice: merged,
                        structure: false,
                    })
                } else {
                    None
                }
            }
            (
                Step::AddMark { from, to, mark },
                Step::AddMark {
                    from: of,
                    to: ot,
                    mark: om,
                },
            ) if mark == om && from <= ot && to >= of => Some(Step::AddMark {
                from: (*from).min(*of),
                to: (*to).max(*ot),
                mark: mark.clone(),
            }),
            (
                Step::RemoveMark { from, to, mark },
                Step::RemoveMark {
                    from: of,
                    to: ot,
                    mark: om,
                },
            ) if mark == om && from <= ot && to >= of => Some(Step::RemoveMark {
                from: (*from).min(*of),
                to: (*to).max(*ot),
                mark: mark.clone(),
            }),
            _ => None,
        }
    }
}

/// Replaces the node starting at `pos` with `node`, rebuilding ancestors.
pub(crate) fn replace_node_at(
    doc: &Arc<Node>,
    pos: usize,
    node: Arc<Node>,
) -> Result<Arc<Node>, StepError> {
    fn go(parent: &Arc<Node>, pos: usize, node: Arc<Node>) -> Result<Arc<Node>, StepError> {
        let (index, offset) = fragment::find_index(&parent.content, pos);
        let Some(child) = parent.content.get(index) else {
            return Err(StepError("No node at position".into()));
        };
        let replacement = if offset == pos {
            node
        } else {
            go(child, pos - offset - 1, node)?
        };
        Ok(Arc::new(parent.copy(fragment::replace_child(
            &parent.content,
            index,
            replacement,
        ))))
    }
    go(doc, pos, node)
}
