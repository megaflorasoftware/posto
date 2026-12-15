//! Undo history, a port of prosemirror-history. Changes group into one undo
//! step while they come within 500 ms of each other and touch adjacent
//! ranges; undo restores the selection from before the group.

use crate::state::{Bookmark, EditorState, HistoryMeta, Transaction};
use crate::transform::{Mapping, Step, StepMap, Transform};
use std::sync::Arc;

const DEPTH_OVERFLOW: usize = 20;

#[derive(Clone, Copy, Debug)]
pub struct HistoryOptions {
    pub depth: usize,
    pub new_group_delay: u64,
}

impl Default for HistoryOptions {
    fn default() -> Self {
        HistoryOptions {
            depth: 100,
            new_group_delay: 500,
        }
    }
}

#[derive(Clone, Debug)]
struct Item {
    map: StepMap,
    step: Option<Step>,
    selection: Option<Bookmark>,
    mirror_offset: Option<usize>,
}

impl Item {
    fn merge(&self, other: &Item) -> Option<Item> {
        let (Some(step), Some(other_step)) = (&self.step, &other.step) else {
            return None;
        };
        if other.selection.is_some() {
            return None;
        }
        let merged = other_step.merge(step)?;
        Some(Item {
            map: merged.get_map().invert(),
            step: Some(merged),
            selection: self.selection,
            mirror_offset: None,
        })
    }
}

/// One side of the history (done or undone): items oldest first. Items are
/// shared so cloning a branch on every transaction stays cheap.
#[derive(Clone, Debug, Default)]
struct Branch {
    items: Vec<Arc<Item>>,
    event_count: usize,
}

struct Popped {
    remaining: Branch,
    transform: Transform,
    selection: Bookmark,
}

impl Branch {
    fn pop_event(&self, doc: &Arc<crate::model::Node>) -> Option<Popped> {
        if self.event_count == 0 {
            return None;
        }
        let mut end = self.items.len();
        loop {
            if end == 0 {
                return None;
            }
            if self.items[end - 1].selection.is_some() {
                end -= 1;
                break;
            }
            end -= 1;
        }
        let mut remap: Option<Mapping> = None;
        let mut map_from = 0usize;
        let mut transform = Transform::new(doc.clone());
        let mut add_before: Vec<Arc<Item>> = Vec::new();
        let mut add_after: Vec<Arc<Item>> = Vec::new();
        for index in (0..self.items.len()).rev() {
            let item = &self.items[index];
            let Some(step) = &item.step else {
                if remap.is_none() {
                    let mapping = self.remapping(end, index + 1);
                    map_from = mapping.maps().len();
                    remap = Some(mapping);
                }
                map_from = map_from.saturating_sub(1);
                add_before.push(item.clone());
                continue;
            };
            if let Some(mapping) = remap.as_mut() {
                add_before.push(Arc::new(Item {
                    map: item.map.clone(),
                    step: None,
                    selection: None,
                    mirror_offset: None,
                }));
                let mapped = step.map(&mapping.slice_from(map_from));
                let mut new_map = None;
                if let Some(mapped) = mapped {
                    if transform.maybe_step(mapped) {
                        let map =
                            transform.mapping.maps()[transform.mapping.maps().len() - 1].clone();
                        add_after.push(Arc::new(Item {
                            map: map.clone(),
                            step: None,
                            selection: None,
                            mirror_offset: Some(add_after.len() + add_before.len()),
                        }));
                        new_map = Some(map);
                    }
                }
                map_from = map_from.saturating_sub(1);
                if let Some(map) = new_map {
                    mapping.append_map(map, Some(map_from));
                }
            } else {
                transform.maybe_step(step.clone());
            }
            if let Some(selection) = item.selection {
                let selection = match &remap {
                    Some(mapping) => selection.map(&mapping.slice_from(map_from)),
                    None => selection,
                };
                add_before.reverse();
                let mut items = self.items[..end].to_vec();
                items.extend(add_before);
                items.extend(add_after);
                return Some(Popped {
                    remaining: Branch {
                        items,
                        event_count: self.event_count - 1,
                    },
                    transform,
                    selection,
                });
            }
        }
        None
    }

    fn add_transform(
        &self,
        transform: &Transform,
        selection: Option<Bookmark>,
        options: &HistoryOptions,
    ) -> Branch {
        let mut new_items: Vec<Arc<Item>> = Vec::new();
        let mut event_count = self.event_count;
        let mut old_items = self.items.clone();
        let mut last_item: Option<Arc<Item>> = old_items.last().cloned();
        let mut selection = selection;
        for (index, step) in transform.steps.iter().enumerate() {
            let Ok(inverted) = step.invert(&transform.docs[index]) else {
                continue;
            };
            let mut item = Arc::new(Item {
                map: transform.mapping.maps()[index].clone(),
                step: Some(inverted),
                selection,
                mirror_offset: None,
            });
            if let Some(merged) = last_item.as_ref().and_then(|last| last.merge(&item)) {
                item = Arc::new(merged);
                if index > 0 {
                    new_items.pop();
                } else {
                    old_items.pop();
                }
            }
            new_items.push(item.clone());
            if selection.is_some() {
                event_count += 1;
                selection = None;
            }
            last_item = Some(item);
        }
        let overflow = event_count.saturating_sub(options.depth);
        if overflow > DEPTH_OVERFLOW {
            old_items = cut_off_events(&old_items, overflow);
            event_count -= overflow;
        }
        old_items.extend(new_items);
        Branch {
            items: old_items,
            event_count,
        }
    }

    fn remapping(&self, from: usize, to: usize) -> Mapping {
        let mut maps = Mapping::new();
        for (index, item) in self.items.iter().enumerate().take(to).skip(from) {
            let mirror = item
                .mirror_offset
                .filter(|offset| index >= *offset && index - offset >= from)
                .map(|offset| maps.maps().len() - offset);
            maps.append_map(item.map.clone(), mirror);
        }
        maps
    }

    fn add_maps(&self, maps: &[StepMap]) -> Branch {
        if self.event_count == 0 {
            return self.clone();
        }
        let mut items = self.items.clone();
        items.extend(maps.iter().map(|map| {
            Arc::new(Item {
                map: map.clone(),
                step: None,
                selection: None,
                mirror_offset: None,
            })
        }));
        Branch {
            items,
            event_count: self.event_count,
        }
    }
}

fn cut_off_events(items: &[Arc<Item>], n: usize) -> Vec<Arc<Item>> {
    let mut n = n;
    for (index, item) in items.iter().enumerate() {
        if item.selection.is_some() {
            if n == 0 {
                return items[index..].to_vec();
            }
            n -= 1;
        }
    }
    items.to_vec()
}

#[derive(Clone, Debug, Default)]
pub struct HistoryState {
    done: Branch,
    undone: Branch,
    prev_ranges: Option<Vec<usize>>,
    prev_time: u64,
    prev_composition: Option<u64>,
}

impl HistoryState {
    pub fn undo_depth(&self) -> usize {
        self.done.event_count
    }

    pub fn redo_depth(&self) -> usize {
        self.undone.event_count
    }
}

fn ranges_for(maps: &[StepMap]) -> Vec<usize> {
    let mut result = Vec::new();
    for map in maps.iter().rev() {
        if !result.is_empty() {
            break;
        }
        map.for_each(|_, _, from, to| {
            result.push(from);
            result.push(to);
        });
    }
    result
}

fn map_ranges(ranges: &Option<Vec<usize>>, mapping: &Mapping) -> Option<Vec<usize>> {
    let ranges = ranges.as_ref()?;
    let mut result = Vec::new();
    for pair in ranges.chunks(2) {
        let from = mapping.map(pair[0], 1);
        let to = mapping.map(pair[1], -1);
        if from <= to {
            result.push(from);
            result.push(to);
        }
    }
    Some(result)
}

fn is_adjacent_to(transform: &Transform, prev_ranges: &Option<Vec<usize>>) -> bool {
    let Some(prev) = prev_ranges else {
        return false;
    };
    if !transform.doc_changed() {
        return true;
    }
    let mut adjacent = false;
    transform.mapping.maps()[0].for_each(|start, end, _, _| {
        for pair in prev.chunks(2) {
            if start <= pair[1] && end >= pair[0] {
                adjacent = true;
            }
        }
    });
    adjacent
}

/// The history after `tr`, given the state before it. `root` is the
/// transaction that `tr` was appended to, if it was appended.
pub(crate) fn apply_transaction(
    history: &Arc<HistoryState>,
    state: &EditorState,
    tr: &Transaction,
    root: Option<&RootInfo>,
    options: &HistoryOptions,
) -> Arc<HistoryState> {
    if let Some(meta) = &tr.meta.history {
        return meta.state.clone();
    }
    let mut history: HistoryState = (**history).clone();
    if tr.meta.close_history {
        history = HistoryState {
            done: history.done,
            undone: history.undone,
            prev_ranges: None,
            prev_time: 0,
            prev_composition: None,
        };
    }
    if tr.steps.is_empty() {
        return Arc::new(history);
    }
    if let Some(root) = root.filter(|root| root.history_redo.is_some()) {
        let redo = root.history_redo.unwrap_or(false);
        return Arc::new(if redo {
            HistoryState {
                done: history.done.add_transform(tr, None, options),
                undone: history.undone,
                prev_ranges: Some(ranges_for(tr.mapping.maps())),
                prev_time: history.prev_time,
                prev_composition: history.prev_composition,
            }
        } else {
            HistoryState {
                done: history.done,
                undone: history.undone.add_transform(tr, None, options),
                prev_ranges: None,
                prev_time: history.prev_time,
                prev_composition: history.prev_composition,
            }
        });
    }
    let root_blocks = root.is_some_and(|root| root.add_to_history == Some(false));
    if tr.meta.add_to_history != Some(false) && !root_blocks {
        let composition = tr.meta.composition;
        let new_group = history.prev_time == 0
            || (root.is_none()
                // ProseMirror compares against -1 and `undefined`, so only
                // two transactions of the same composition count as equal.
                && !(composition.is_some() && composition == history.prev_composition)
                && (history.prev_time + options.new_group_delay < tr.time || !is_adjacent_to(tr, &history.prev_ranges)));
        let prev_ranges = if root.is_some() {
            map_ranges(&history.prev_ranges, &tr.mapping)
        } else {
            Some(ranges_for(tr.mapping.maps()))
        };
        let bookmark = new_group.then(|| state.selection.bookmark());
        return Arc::new(HistoryState {
            done: history.done.add_transform(tr, bookmark, options),
            undone: Branch::default(),
            prev_ranges,
            prev_time: tr.time,
            prev_composition: composition.or(history.prev_composition),
        });
    }
    Arc::new(HistoryState {
        done: history.done.add_maps(tr.mapping.maps()),
        undone: history.undone.add_maps(tr.mapping.maps()),
        prev_ranges: map_ranges(&history.prev_ranges, &tr.mapping),
        prev_time: history.prev_time,
        prev_composition: history.prev_composition,
    })
}

/// What the history needs to know about the transaction an appended one
/// follows.
#[derive(Clone, Debug)]
pub(crate) struct RootInfo {
    pub history_redo: Option<bool>,
    pub add_to_history: Option<bool>,
}

fn hist_transaction(state: &EditorState, redo: bool) -> Option<Transaction> {
    let history = &state.history;
    let branch = if redo { &history.undone } else { &history.done };
    let popped = branch.pop_event(&state.doc)?;
    let selection = popped.selection.resolve(&popped.transform.doc);
    let other = if redo { &history.done } else { &history.undone };
    let added = other.add_transform(
        &popped.transform,
        Some(state.selection.bookmark()),
        &state.config.history,
    );
    let new_history = HistoryState {
        done: if redo {
            added.clone()
        } else {
            popped.remaining.clone()
        },
        undone: if redo { popped.remaining } else { added },
        prev_ranges: None,
        prev_time: 0,
        prev_composition: None,
    };
    let mut tr = Transaction::new(state);
    for (index, step) in popped.transform.steps.iter().enumerate() {
        let doc = popped
            .transform
            .docs
            .get(index + 1)
            .cloned()
            .unwrap_or_else(|| popped.transform.doc.clone());
        tr.add_step(step.clone(), doc);
    }
    tr.set_selection(selection);
    tr.meta.history = Some(HistoryMeta {
        redo,
        state: Arc::new(new_history),
    });
    tr.scroll_into_view();
    Some(tr)
}

/// Undoes the last group of changes. Returns `None` when there is nothing
/// to undo.
pub fn undo(state: &EditorState) -> Option<Transaction> {
    if state.history.done.event_count == 0 {
        return None;
    }
    hist_transaction(state, false)
}

pub fn redo(state: &EditorState) -> Option<Transaction> {
    if state.history.undone.event_count == 0 {
        return None;
    }
    hist_transaction(state, true)
}

pub fn can_undo(state: &EditorState) -> bool {
    state.history.done.event_count > 0
}

pub fn can_redo(state: &EditorState) -> bool {
    state.history.undone.event_count > 0
}

/// Makes the next change start a new undo group.
pub fn close_history(tr: &mut Transaction) {
    tr.meta.close_history = true;
}
