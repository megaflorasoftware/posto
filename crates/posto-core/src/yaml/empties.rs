//! Empty lists and maps that npm `yaml` would still write in block style.
//!
//! An empty collection can only be written as `[]` or `{}`. npm `yaml` keeps
//! a node's block style in memory, though, so a list the app emptied (or
//! created empty) gets its next item as `- item` on a new line, while one
//! that was `[]` in the file stays `[ item ]`. The text can't tell the two
//! apart, so the document remembers the paths of the ones that are block in
//! spirit, for as long as it lives (npm `yaml` forgets too once the file is
//! read again).

use crate::types::PathSegment;
use serde_json::Value;

#[derive(Clone, Debug, Default)]
pub(crate) struct BlockEmpties(Vec<Vec<PathSegment>>);

fn starts_with(path: &[PathSegment], prefix: &[PathSegment]) -> bool {
    path.len() >= prefix.len() && path[..prefix.len()] == *prefix
}

impl BlockEmpties {
    pub fn contains(&self, path: &[PathSegment]) -> bool {
        self.0.iter().any(|known| known == path)
    }

    /// A value was written at `path`: what was there is gone, and the new
    /// value's empty collections are block ones.
    pub fn on_set(&mut self, path: &[PathSegment], value: &Value) {
        self.0.retain(|known| !starts_with(known, path));
        self.add_value(path.to_vec(), value);
    }

    fn add_value(&mut self, path: Vec<PathSegment>, value: &Value) {
        match value {
            Value::Array(items) if items.is_empty() => self.0.push(path),
            Value::Object(map) if map.is_empty() => self.0.push(path),
            Value::Array(items) => {
                for (index, item) in items.iter().enumerate() {
                    let mut child = path.clone();
                    child.push(PathSegment::Index(index));
                    self.add_value(child, item);
                }
            }
            Value::Object(map) => {
                for (key, item) in map {
                    let mut child = path.clone();
                    child.push(PathSegment::Key(key.clone()));
                    self.add_value(child, item);
                }
            }
            _ => {}
        }
    }

    /// A block collection at `path` lost its last entry.
    pub fn add(&mut self, path: &[PathSegment]) {
        if !self.contains(path) {
            self.0.push(path.to_vec());
        }
    }

    /// The entry at `path` was deleted; later list items move up.
    pub fn on_delete(&mut self, path: &[PathSegment]) {
        self.0.retain(|known| !starts_with(known, path));
        let Some((PathSegment::Index(removed), parent)) = path.split_last() else {
            return;
        };
        for known in &mut self.0 {
            if starts_with(known, parent) && known.len() > parent.len() {
                if let PathSegment::Index(index) = &mut known[parent.len()] {
                    if *index > *removed {
                        *index -= 1;
                    }
                }
            }
        }
    }

    /// The list at `parent` moved an item from `from` to `to`.
    pub fn on_move(&mut self, parent: &[PathSegment], from: usize, to: usize) {
        for known in &mut self.0 {
            if starts_with(known, parent) && known.len() > parent.len() {
                if let PathSegment::Index(index) = &mut known[parent.len()] {
                    *index = moved_index(*index, from, to);
                }
            }
        }
    }
}

/// Where the item at `index` ends up after `splice(from, 1)` and
/// `splice(to, 0, item)`.
fn moved_index(index: usize, from: usize, to: usize) -> usize {
    if index == from {
        to
    } else if from < index && index <= to {
        index - 1
    } else if to <= index && index < from {
        index + 1
    } else {
        index
    }
}

#[cfg(test)]
mod tests {
    use super::moved_index;

    #[test]
    fn moved_indexes_follow_splice() {
        let mut items = vec![0, 1, 2, 3];
        let item = items.remove(1);
        items.insert(3, item);
        for (position, original) in items.iter().enumerate() {
            assert_eq!(moved_index(*original, 1, 3), position);
        }
        let mut items = vec![0, 1, 2, 3];
        let item = items.remove(3);
        items.insert(0, item);
        for (position, original) in items.iter().enumerate() {
            assert_eq!(moved_index(*original, 3, 0), position);
        }
    }
}
