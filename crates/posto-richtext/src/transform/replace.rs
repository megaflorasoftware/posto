//! Replacing with slice fitting, a port of prosemirror-transform's
//! `replace.ts`: `replace_step` with its `Fitter`, `replace_range`,
//! `replace_range_with` and `delete_range`.

use super::step::{Step, StepError};
use super::structure::insert_point;
use super::{Transform, TransformError};
use crate::model::content::{compatible_content, ContentMatch};
use crate::model::{fragment, Fragment, Node, NodeKind, ResolvedPos, Slice};
use crate::model::{Attrs, PositionError};
use std::sync::Arc;

pub type ReplaceStepError = TransformError;

/// The step that replaces `from..to` with `slice`, fitting the slice into
/// the document's structure, or `None` when nothing would change.
pub fn replace_step(
    doc: &Arc<Node>,
    from: usize,
    to: usize,
    slice: Slice,
) -> Result<Option<Step>, TransformError> {
    if from == to && slice.size() == 0 {
        return Ok(None);
    }
    let start = doc.resolve(from)?;
    let end = doc.resolve(to)?;
    if fits_trivially(&start, &end, &slice) {
        return Ok(Some(Step::Replace {
            from,
            to,
            slice,
            structure: false,
        }));
    }
    Fitter::new(start, end, slice).fit()
}

fn fits_trivially(start: &ResolvedPos, end: &ResolvedPos, slice: &Slice) -> bool {
    slice.open_start == 0
        && slice.open_end == 0
        && start.start(start.depth()) == end.start(end.depth())
        && start.parent().can_replace(
            start.index(start.depth()),
            end.index(end.depth()),
            &slice.content,
        )
}

#[derive(Clone, Debug)]
struct FrontierLevel {
    kind: NodeKind,
    matched: ContentMatch,
}

struct Fittable {
    slice_depth: usize,
    frontier_depth: usize,
    parent: Option<Arc<Node>>,
    inject: Option<Fragment>,
    wrap: Option<Vec<NodeKind>>,
}

struct CloseLevel {
    depth: usize,
    fit: Fragment,
    to: ResolvedPos,
}

struct Fitter {
    from: ResolvedPos,
    to: ResolvedPos,
    unplaced: Slice,
    frontier: Vec<FrontierLevel>,
    placed: Fragment,
}

fn content_at(content: &[Arc<Node>], depth: usize) -> Fragment {
    let mut current = content.to_vec();
    for _ in 0..depth {
        current = match current.first() {
            Some(first) => first.content.clone(),
            None => Vec::new(),
        };
    }
    current
}

fn drop_from_fragment(content: &[Arc<Node>], depth: usize, count: usize) -> Fragment {
    if depth == 0 {
        return content.get(count..).unwrap_or(&[]).to_vec();
    }
    let Some(first) = content.first() else {
        return Vec::new();
    };
    let inner = drop_from_fragment(&first.content, depth - 1, count);
    fragment::replace_child(content, 0, Arc::new(first.copy(inner)))
}

fn add_to_fragment(content: &[Arc<Node>], depth: usize, add: &[Arc<Node>]) -> Fragment {
    if depth == 0 {
        return fragment::append(content, add);
    }
    let Some(last) = content.last() else {
        return content.to_vec();
    };
    let inner = add_to_fragment(&last.content, depth - 1, add);
    fragment::replace_child(content, content.len() - 1, Arc::new(last.copy(inner)))
}

fn allowed_marks(kind: NodeKind, node: &Arc<Node>) -> Arc<Node> {
    if node.marks.iter().all(|mark| kind.allows_mark(mark.kind)) {
        return node.clone();
    }
    let marks = node
        .marks
        .iter()
        .filter(|mark| kind.allows_mark(mark.kind))
        .cloned()
        .collect();
    Arc::new(node.with_marks(marks))
}

fn close_node_start(node: &Arc<Node>, open_start: isize, open_end: isize) -> Arc<Node> {
    if open_start <= 0 {
        return node.clone();
    }
    let mut content = node.content.clone();
    if open_start > 1 {
        if let Some(first) = content.first().cloned() {
            let inner_end = if content.len() == 1 { open_end - 1 } else { 0 };
            content = fragment::replace_child(
                &content,
                0,
                close_node_start(&first, open_start - 1, inner_end),
            );
        }
    }
    let start = ContentMatch::start(node.kind);
    if let Some(before) = start.fill_before(&content, false, 0) {
        content = fragment::append(&before, &content);
    }
    if open_end <= 0 {
        if let Some(after) = start
            .match_fragment(&content)
            .and_then(|m| m.fill_before(&[], true, 0))
        {
            content = fragment::append(&content, &after);
        }
    }
    Arc::new(node.copy(content))
}

fn content_after_fits(
    to: &ResolvedPos,
    depth: usize,
    kind: NodeKind,
    matched: ContentMatch,
    open: bool,
) -> Option<Fragment> {
    let node = to.node(depth);
    let index = if open {
        to.index_after(depth)
    } else {
        to.index(depth)
    };
    if index == node.child_count() && !compatible_content(kind, node.kind) {
        return None;
    }
    let fit = matched.fill_before(&node.content, true, index)?;
    if invalid_marks(kind, &node.content, index) {
        return None;
    }
    Some(fit)
}

fn invalid_marks(kind: NodeKind, content: &[Arc<Node>], start: usize) -> bool {
    content
        .iter()
        .skip(start)
        .any(|child| !kind.allows_marks(&child.marks))
}

impl Fitter {
    fn new(from: ResolvedPos, to: ResolvedPos, unplaced: Slice) -> Fitter {
        let mut frontier = Vec::new();
        for depth in 0..=from.depth() {
            let node = from.node(depth);
            frontier.push(FrontierLevel {
                kind: node.kind,
                matched: node
                    .content_match_at(from.index_after(depth))
                    .unwrap_or_else(|| ContentMatch::start(node.kind)),
            });
        }
        let mut placed: Fragment = Vec::new();
        for depth in (1..=from.depth()).rev() {
            placed = vec![Arc::new(from.node(depth).copy(placed))];
        }
        Fitter {
            from,
            to,
            unplaced,
            frontier,
            placed,
        }
    }

    fn depth(&self) -> usize {
        self.frontier.len() - 1
    }

    fn fit(mut self) -> Result<Option<Step>, TransformError> {
        // Every round places, opens or drops something, so this terminates;
        // the bound guards against a porting mistake looping forever.
        let mut rounds = 0usize;
        while self.unplaced.size() > 0 {
            rounds += 1;
            if rounds > 100_000 {
                return Err(StepError("Fitter did not converge".into()));
            }
            if let Some(fit) = self.find_fittable() {
                self.place_nodes(fit);
            } else if !self.open_more() {
                self.drop_node();
            }
        }
        let move_inline = self.must_move_inline();
        let placed_size = fragment::size(&self.placed) as isize
            - self.depth() as isize
            - self.from.depth() as isize;
        let from = self.from.clone();
        let close_target = match move_inline {
            Some(pos) => from.doc().resolve(pos)?,
            None => self.to.clone(),
        };
        let Some(to) = self.close(close_target)? else {
            return Ok(None);
        };
        let mut content = self.placed.clone();
        let mut open_start = from.depth();
        let mut open_end = to.depth();
        while open_start > 0 && open_end > 0 && content.len() == 1 {
            content = content[0].content.clone();
            open_start -= 1;
            open_end -= 1;
        }
        let slice = Slice::new(content, open_start, open_end);
        if let Some(move_inline) = move_inline {
            return Ok(Some(Step::ReplaceAround {
                from: from.pos,
                to: move_inline,
                gap_from: self.to.pos,
                gap_to: self.to.end(self.to.depth()),
                slice,
                insert: placed_size.max(0) as usize,
                structure: false,
            }));
        }
        if slice.size() > 0 || from.pos != self.to.pos {
            return Ok(Some(Step::Replace {
                from: from.pos,
                to: to.pos,
                slice,
                structure: false,
            }));
        }
        Ok(None)
    }

    fn find_fittable(&self) -> Option<Fittable> {
        let mut start_depth = self.unplaced.open_start;
        {
            let mut current = self.unplaced.content.clone();
            let mut open_end = self.unplaced.open_end;
            for depth in 0..start_depth {
                let Some(node) = current.first().cloned() else {
                    break;
                };
                if current.len() > 1 {
                    open_end = 0;
                }
                if node.kind.is_isolating() && open_end <= depth {
                    start_depth = depth;
                    break;
                }
                current = node.content.clone();
            }
        }
        for pass in 1..=2 {
            let top = if pass == 1 {
                start_depth
            } else {
                self.unplaced.open_start
            };
            for slice_depth in (0..=top).rev() {
                let (content, parent) = if slice_depth > 0 {
                    let parent = content_at(&self.unplaced.content, slice_depth - 1)
                        .first()
                        .cloned();
                    let content = parent
                        .as_ref()
                        .map(|p| p.content.clone())
                        .unwrap_or_default();
                    (content, parent)
                } else {
                    (self.unplaced.content.clone(), None)
                };
                let first = content.first();
                for frontier_depth in (0..=self.depth()).rev() {
                    let FrontierLevel { kind, matched } = self.frontier[frontier_depth];
                    if pass == 1 {
                        let found = match first {
                            Some(first) => {
                                if matched.match_type(first.kind).is_some() {
                                    Some(None)
                                } else {
                                    matched
                                        .fill_before(std::slice::from_ref(first), false, 0)
                                        .map(Some)
                                }
                            }
                            None => parent
                                .as_ref()
                                .filter(|parent| compatible_content(kind, parent.kind))
                                .map(|_| None),
                        };
                        if let Some(inject) = found {
                            return Some(Fittable {
                                slice_depth,
                                frontier_depth,
                                parent,
                                inject,
                                wrap: None,
                            });
                        }
                    } else if let Some(first) = first {
                        if let Some(wrap) = matched.find_wrapping(first.kind) {
                            return Some(Fittable {
                                slice_depth,
                                frontier_depth,
                                parent,
                                inject: None,
                                wrap: Some(wrap),
                            });
                        }
                    }
                    if let Some(parent) = &parent {
                        if matched.match_type(parent.kind).is_some() {
                            break;
                        }
                    }
                }
            }
        }
        None
    }

    fn open_more(&mut self) -> bool {
        let Slice {
            content,
            open_start,
            open_end,
        } = self.unplaced.clone();
        let inner = content_at(&content, open_start);
        match inner.first() {
            None => return false,
            Some(first) if first.is_leaf() => return false,
            _ => {}
        }
        let inner_size = fragment::size(&inner);
        let total = fragment::size(&content);
        let new_end = if inner_size + open_start >= total - open_end {
            open_start + 1
        } else {
            0
        };
        self.unplaced = Slice::new(content, open_start + 1, open_end.max(new_end));
        true
    }

    fn drop_node(&mut self) {
        let Slice {
            content,
            open_start,
            open_end,
        } = self.unplaced.clone();
        let inner = content_at(&content, open_start);
        if inner.len() <= 1 && open_start > 0 {
            let open_at_end =
                fragment::size(&content) - open_start <= open_start + fragment::size(&inner);
            self.unplaced = Slice::new(
                drop_from_fragment(&content, open_start - 1, 1),
                open_start - 1,
                if open_at_end {
                    open_start - 1
                } else {
                    open_end
                },
            );
        } else {
            self.unplaced = Slice::new(
                drop_from_fragment(&content, open_start, 1),
                open_start,
                open_end,
            );
        }
    }

    fn place_nodes(&mut self, fit: Fittable) {
        let Fittable {
            slice_depth,
            frontier_depth,
            parent,
            inject,
            wrap,
        } = fit;
        while self.depth() > frontier_depth {
            self.close_frontier_node();
        }
        if let Some(wrap) = &wrap {
            for kind in wrap {
                self.open_frontier_node(*kind, &Attrs::new(), Vec::new());
            }
        }
        let slice = self.unplaced.clone();
        let content = match &parent {
            Some(parent) => parent.content.clone(),
            None => slice.content.clone(),
        };
        let open_start = slice.open_start as isize - slice_depth as isize;
        let mut taken = 0usize;
        let mut add: Fragment = Vec::new();
        let FrontierLevel { kind, mut matched } = self.frontier[frontier_depth];
        if let Some(inject) = &inject {
            add.extend(inject.iter().cloned());
            if let Some(next) = matched.match_fragment(inject) {
                matched = next;
            }
        }
        let mut open_end_count = (fragment::size(&content) + slice_depth) as isize
            - (slice.content_size() as isize - slice.open_end as isize);
        while taken < content.len() {
            let next = &content[taken];
            let Some(matches) = matched.match_type(next.kind) else {
                break;
            };
            taken += 1;
            if taken > 1 || open_start == 0 || next.content_size() > 0 {
                matched = matches;
                let node = allowed_marks(kind, next);
                let start = if taken == 1 { open_start } else { 0 };
                let end = if taken == content.len() {
                    open_end_count
                } else {
                    -1
                };
                add.push(close_node_start(&node, start, end));
            }
        }
        let to_end = taken == content.len();
        if !to_end {
            open_end_count = -1;
        }
        self.placed = add_to_fragment(&self.placed, frontier_depth, &fragment::from_array(add));
        self.frontier[frontier_depth].matched = matched;
        if to_end && open_end_count < 0 {
            if let Some(parent) = &parent {
                if parent.kind == self.frontier[self.depth()].kind && self.frontier.len() > 1 {
                    self.close_frontier_node();
                }
            }
        }
        let mut current = content.clone();
        for _ in 0..open_end_count.max(0) {
            let Some(node) = current.last().cloned() else {
                break;
            };
            self.frontier.push(FrontierLevel {
                kind: node.kind,
                matched: node
                    .content_match_at(node.child_count())
                    .unwrap_or_else(|| ContentMatch::start(node.kind)),
            });
            current = node.content.clone();
        }
        self.unplaced = if !to_end {
            Slice::new(
                drop_from_fragment(&slice.content, slice_depth, taken),
                slice.open_start,
                slice.open_end,
            )
        } else if slice_depth == 0 {
            Slice::empty()
        } else {
            Slice::new(
                drop_from_fragment(&slice.content, slice_depth - 1, 1),
                slice_depth - 1,
                if open_end_count < 0 {
                    slice.open_end
                } else {
                    slice_depth - 1
                },
            )
        };
    }

    fn must_move_inline(&self) -> Option<usize> {
        if !self.to.parent().is_textblock() {
            return None;
        }
        let top = &self.frontier[self.depth()];
        if !top.kind.is_textblock()
            || content_after_fits(&self.to, self.to.depth(), top.kind, top.matched, false).is_none()
        {
            return None;
        }
        if self.to.depth() == self.depth() {
            if let Some(level) = self.find_close_level(&self.to) {
                if level.depth == self.depth() {
                    return None;
                }
            }
        }
        let mut depth = self.to.depth();
        let mut after = self.to.after(depth);
        while depth > 1 {
            depth -= 1;
            if after == self.to.end(depth) {
                after += 1;
            } else {
                break;
            }
        }
        Some(after)
    }

    fn find_close_level(&self, to: &ResolvedPos) -> Option<CloseLevel> {
        'scan: for depth in (0..=self.depth().min(to.depth())).rev() {
            let FrontierLevel { kind, matched } = self.frontier[depth];
            let drop_inner =
                depth < to.depth() && to.end(depth + 1) == to.pos + (to.depth() - (depth + 1));
            let Some(fit) = content_after_fits(to, depth, kind, matched, drop_inner) else {
                continue;
            };
            for outer in (0..depth).rev() {
                let FrontierLevel { kind, matched } = self.frontier[outer];
                match content_after_fits(to, outer, kind, matched, true) {
                    Some(fill) if fill.is_empty() => {}
                    _ => continue 'scan,
                }
            }
            let target = if drop_inner {
                to.doc().resolve(to.after(depth + 1)).ok()?
            } else {
                to.clone()
            };
            return Some(CloseLevel {
                depth,
                fit,
                to: target,
            });
        }
        None
    }

    fn close(&mut self, to: ResolvedPos) -> Result<Option<ResolvedPos>, PositionError> {
        let Some(level) = self.find_close_level(&to) else {
            return Ok(None);
        };
        while self.depth() > level.depth {
            self.close_frontier_node();
        }
        if !level.fit.is_empty() {
            self.placed = add_to_fragment(&self.placed, level.depth, &level.fit);
        }
        let to = level.to;
        for depth in level.depth + 1..=to.depth() {
            let node = to.node(depth).clone();
            let add = ContentMatch::start(node.kind)
                .fill_before(&node.content, true, to.index(depth))
                .unwrap_or_default();
            self.open_frontier_node(node.kind, &node.attrs, add);
        }
        Ok(Some(to))
    }

    fn open_frontier_node(&mut self, kind: NodeKind, attrs: &Attrs, content: Fragment) {
        let depth = self.depth();
        let top = &mut self.frontier[depth];
        if let Some(next) = top.matched.match_type(kind) {
            top.matched = next;
        }
        let node = Arc::new(Node::create(kind, attrs, content));
        self.placed = add_to_fragment(&self.placed, depth, &[node]);
        self.frontier.push(FrontierLevel {
            kind,
            matched: ContentMatch::start(kind),
        });
    }

    fn close_frontier_node(&mut self) {
        let Some(open) = self.frontier.pop() else {
            return;
        };
        let add = open.matched.fill_before(&[], true, 0).unwrap_or_default();
        if !add.is_empty() {
            self.placed = add_to_fragment(&self.placed, self.frontier.len(), &add);
        }
    }
}

fn defines_content(kind: NodeKind) -> bool {
    kind.is_defining()
}

/// Depths at which `from..to` covers the whole content of the ancestor.
fn covered_depths(from: &ResolvedPos, to: &ResolvedPos) -> Vec<usize> {
    let mut result = Vec::new();
    let min_depth = from.depth().min(to.depth());
    for depth in (0..=min_depth).rev() {
        let start = from.start(depth);
        if start + (from.depth() - depth) < from.pos
            || to.end(depth) > to.pos + (to.depth() - depth)
            || from.node(depth).kind.is_isolating()
            || to.node(depth).kind.is_isolating()
        {
            break;
        }
        if start == to.start(depth)
            || (depth == from.depth()
                && depth == to.depth()
                && from.parent().inline_content()
                && to.parent().inline_content()
                && depth > 0
                && to.start(depth - 1) + 1 == start)
        {
            result.push(depth);
        }
    }
    result
}

fn close_fragment(
    content: &[Arc<Node>],
    depth: usize,
    old_open: usize,
    new_open: usize,
    parent: Option<&Node>,
) -> Fragment {
    let mut content = content.to_vec();
    if depth < old_open {
        if let Some(first) = content.first().cloned() {
            let inner = close_fragment(&first.content, depth + 1, old_open, new_open, Some(&first));
            content = fragment::replace_child(&content, 0, Arc::new(first.copy(inner)));
        }
    }
    if depth > new_open {
        if let Some(parent) = parent {
            let matched = ContentMatch::start(parent.kind);
            if let Some(before) = matched.fill_before(&content, false, 0) {
                let start = fragment::append(&before, &content);
                let after = matched
                    .match_fragment(&start)
                    .and_then(|m| m.fill_before(&[], true, 0))
                    .unwrap_or_default();
                content = fragment::append(&start, &after);
            }
        }
    }
    content
}

pub(super) fn replace_range(
    tr: &mut Transform,
    from: usize,
    to: usize,
    slice: Slice,
) -> Result<(), TransformError> {
    if slice.size() == 0 {
        return delete_range(tr, from, to);
    }
    let start = tr.doc.resolve(from)?;
    let end = tr.doc.resolve(to)?;
    if fits_trivially(&start, &end, &slice) {
        tr.step(Step::Replace {
            from,
            to,
            slice,
            structure: false,
        })?;
        return Ok(());
    }
    let mut target_depths: Vec<isize> = covered_depths(&start, &end)
        .into_iter()
        .map(|d| d as isize)
        .collect();
    if target_depths.last() == Some(&0) {
        target_depths.pop();
    }
    let mut preferred_target = -(start.depth() as isize + 1);
    target_depths.insert(0, preferred_target);
    let mut pos = start.pos as isize - 1;
    for depth in (1..=start.depth()).rev() {
        let kind = start.node(depth).kind;
        if kind.is_defining() || kind.is_isolating() {
            break;
        }
        if target_depths.contains(&(depth as isize)) {
            preferred_target = depth as isize;
        } else if start.before(depth) as isize == pos {
            target_depths.insert(1, -(depth as isize));
        }
        pos -= 1;
    }
    let preferred_index = target_depths
        .iter()
        .position(|d| *d == preferred_target)
        .unwrap_or(0);
    let mut left_nodes: Vec<Arc<Node>> = Vec::new();
    let mut preferred_depth = slice.open_start;
    {
        let mut content = slice.content.clone();
        let mut index = 0;
        while let Some(node) = content.first().cloned() {
            left_nodes.push(node.clone());
            if index == slice.open_start {
                break;
            }
            content = node.content.clone();
            index += 1;
        }
    }
    for depth in (0..preferred_depth).rev() {
        let Some(left) = left_nodes.get(depth) else {
            continue;
        };
        let defines = defines_content(left.kind);
        let target_node = start.node((preferred_target.unsigned_abs()).saturating_sub(1));
        if defines && !left.same_markup(target_node) {
            preferred_depth = depth;
        } else if defines || !left.kind.is_textblock() {
            break;
        }
    }
    for j in (0..=slice.open_start).rev() {
        let open_depth = (j + preferred_depth + 1) % (slice.open_start + 1);
        let Some(insert) = left_nodes.get(open_depth) else {
            continue;
        };
        for i in 0..target_depths.len() {
            let mut target_depth = target_depths[(i + preferred_index) % target_depths.len()];
            let mut expand = true;
            if target_depth < 0 {
                expand = false;
                target_depth = -target_depth;
            }
            let target_depth = target_depth as usize;
            let parent = start.node(target_depth - 1);
            let index = start.index(target_depth - 1);
            if parent.can_replace_with(index, index, insert.kind, Some(&insert.marks)) {
                let new_slice = Slice::new(
                    close_fragment(&slice.content, 0, slice.open_start, open_depth, None),
                    open_depth,
                    slice.open_end,
                );
                let replace_to = if expand { end.after(target_depth) } else { to };
                tr.replace(start.before(target_depth), replace_to, new_slice)?;
                return Ok(());
            }
        }
    }
    let start_steps = tr.steps.len();
    let (mut from, mut to) = (from, to);
    for i in (0..target_depths.len()).rev() {
        tr.replace(from, to, slice.clone())?;
        if tr.steps.len() > start_steps {
            break;
        }
        let depth = target_depths[i];
        if depth <= 0 {
            continue;
        }
        from = start.before(depth as usize);
        to = end.after(depth as usize);
    }
    Ok(())
}

pub(super) fn replace_range_with(
    tr: &mut Transform,
    from: usize,
    to: usize,
    node: Arc<Node>,
) -> Result<(), TransformError> {
    let (mut from, mut to) = (from, to);
    if !node.is_inline() && from == to && tr.doc.resolve(from)?.parent().content_size() > 0 {
        if let Some(point) = insert_point(&tr.doc, from, node.kind)? {
            from = point;
            to = point;
        }
    }
    replace_range(tr, from, to, Slice::new(vec![node], 0, 0))
}

pub(super) fn delete_range(
    tr: &mut Transform,
    from: usize,
    to: usize,
) -> Result<(), TransformError> {
    let mut start = tr.doc.resolve(from)?;
    let mut end = tr.doc.resolve(to)?;
    let (mut from, mut to) = (from, to);
    if start.parent().is_textblock()
        && end.parent().is_textblock()
        && start.start(start.depth()) != end.start(end.depth())
        && start.parent_offset == 0
        && end.parent_offset == 0
    {
        let shared = start.shared_depth(to);
        let mut isolated = false;
        for depth in (shared + 1..=start.depth()).rev() {
            if start.node(depth).kind.is_isolating() {
                isolated = true;
            }
        }
        for depth in (shared + 1..=end.depth()).rev() {
            if end.node(depth).kind.is_isolating() {
                isolated = true;
            }
        }
        if !isolated {
            let mut depth = start.depth();
            while depth > 0 && from == start.start(depth) {
                from = start.before(depth);
                depth -= 1;
            }
            let mut depth = end.depth();
            while depth > 0 && to == end.start(depth) {
                to = end.before(depth);
                depth -= 1;
            }
            start = tr.doc.resolve(from)?;
            end = tr.doc.resolve(to)?;
        }
    }
    let covered = covered_depths(&start, &end);
    for (i, &depth) in covered.iter().enumerate() {
        let last = i == covered.len() - 1;
        if (last && depth == 0) || ContentMatch::start(start.node(depth).kind).valid_end() {
            tr.delete(start.start(depth), end.end(depth))?;
            return Ok(());
        }
        if depth > 0
            && (last
                || start.node(depth - 1).can_replace(
                    start.index(depth - 1),
                    end.index_after(depth - 1),
                    &[],
                ))
        {
            tr.delete(start.before(depth), end.after(depth))?;
            return Ok(());
        }
    }
    let mut depth = 1;
    while depth <= start.depth() && depth <= end.depth() {
        if from - start.start(depth) == start.depth() - depth
            && to > start.end(depth)
            && end.end(depth) - to != end.depth() - depth
            && start.start(depth - 1) == end.start(depth - 1)
            && start
                .node(depth - 1)
                .can_replace(start.index(depth - 1), end.index(depth - 1), &[])
        {
            tr.delete(start.before(depth), to)?;
            return Ok(());
        }
        depth += 1;
    }
    tr.delete(from, to)?;
    Ok(())
}
