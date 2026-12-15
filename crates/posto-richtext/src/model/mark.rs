//! Mark sets, as ProseMirror's `Mark`: kept sorted by rank, without
//! duplicates, and without pairs where one excludes the other.

use super::{Attrs, Mark, MarkKind};

impl Mark {
    /// A mark with its attributes completed from the schema defaults.
    pub fn new(kind: MarkKind, attrs: &Attrs) -> Mark {
        Mark {
            kind,
            attrs: kind.compute_attrs(attrs),
        }
    }

    pub fn of(kind: MarkKind) -> Mark {
        Mark::new(kind, &Attrs::new())
    }

    pub fn link(href: &str) -> Mark {
        let mut attrs = Attrs::new();
        attrs.insert("href".into(), href.into());
        Mark::new(MarkKind::Link, &attrs)
    }

    pub fn add_to_set(&self, set: &[Mark]) -> Vec<Mark> {
        let mut copy: Option<Vec<Mark>> = None;
        let mut placed = false;
        for (index, other) in set.iter().enumerate() {
            if self == other {
                return set.to_vec();
            }
            if self.kind.excludes(other.kind) {
                if copy.is_none() {
                    copy = Some(set[..index].to_vec());
                }
            } else if other.kind.excludes(self.kind) {
                return set.to_vec();
            } else {
                if !placed && other.kind.rank() > self.kind.rank() {
                    let list = copy.get_or_insert_with(|| set[..index].to_vec());
                    list.push(self.clone());
                    placed = true;
                }
                if let Some(list) = copy.as_mut() {
                    list.push(other.clone());
                }
            }
        }
        let mut copy = copy.unwrap_or_else(|| set.to_vec());
        if !placed {
            copy.push(self.clone());
        }
        copy
    }

    pub fn remove_from_set(&self, set: &[Mark]) -> Vec<Mark> {
        set.iter().filter(|mark| *mark != self).cloned().collect()
    }

    pub fn is_in_set(&self, set: &[Mark]) -> bool {
        set.iter().any(|mark| mark == self)
    }

    pub fn same_set(a: &[Mark], b: &[Mark]) -> bool {
        a == b
    }

    /// Sorts marks into rank order, as `Mark.setFrom`.
    pub fn set_from(marks: &[Mark]) -> Vec<Mark> {
        let mut copy = marks.to_vec();
        copy.sort_by_key(|mark| mark.kind.rank());
        copy
    }
}

/// The mark of `kind` in `set`, if any.
pub fn find_mark(set: &[Mark], kind: MarkKind) -> Option<&Mark> {
    set.iter().find(|mark| mark.kind == kind)
}

pub fn remove_kind(set: &[Mark], kind: MarkKind) -> Vec<Mark> {
    set.iter()
        .filter(|mark| mark.kind != kind)
        .cloned()
        .collect()
}
