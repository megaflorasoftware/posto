//! Keeping hold of an entry of a data document while its file changes, whether
//! by the user, in another window or on disk.

use crate::data_entries::document_format;
use posto_core::project::data_document::{parse_data_document, ParsedDataDocument};
use posto_core::project::entry_identity::{
    entry_at, find_entry, follow_edit, follow_entry, EntryProblem,
};
use posto_core::DataEntryRef;
use std::collections::VecDeque;

fn parse(text: &str, entry: &DataEntryRef) -> ParsedDataDocument {
    parse_data_document(text, document_format(entry.format))
}

/// The open entry.
#[derive(Clone, Debug)]
pub(super) struct OpenEntry {
    /// Where it is in `document`.
    entry: DataEntryRef,
    /// The last version of the file that had it. A file that's being typed as
    /// text often doesn't parse.
    document: ParsedDataDocument,
    /// Why it isn't in the file as it is now.
    problem: Option<EntryProblem>,
}

impl OpenEntry {
    pub fn find(content: &str, wanted: &DataEntryRef) -> Result<Self, EntryProblem> {
        let document = parse(content, wanted);
        // The form says what's wrong with the file.
        let entry = match document.error {
            Some(_) => wanted.clone(),
            None => find_entry(&document, wanted)?,
        };
        Ok(Self {
            entry,
            document,
            problem: None,
        })
    }

    pub fn entry(&self) -> &DataEntryRef {
        &self.entry
    }

    pub fn found(&self) -> Result<DataEntryRef, EntryProblem> {
        match self.problem {
            Some(problem) => Err(problem),
            None => Ok(self.entry.clone()),
        }
    }

    /// The user changed the file here. A form says which entry it changed.
    pub fn edited(&mut self, content: &str, entry: Option<DataEntryRef>) {
        let next = parse(content, &self.entry);
        let found = match (entry, self.problem) {
            (Some(entry), _) => Ok(entry),
            (None, Some(EntryProblem::Ambiguous)) => Err(EntryProblem::Ambiguous),
            (None, None) if self.document.error.is_none() => {
                follow_edit(&self.document, &next, &self.entry)
            }
            (None, _) => find_entry(&next, &self.entry),
        };
        self.follow(next, found);
    }

    /// What's on disk took the place of the content, which was made from
    /// `base`. Edits the user gives up with that don't tell the entry apart.
    pub fn replaced(&mut self, base: Option<&str>, content: &str) {
        let next = parse(content, &self.entry);
        let found = match self.problem {
            // The one that's left later can be the other one.
            Some(EntryProblem::Ambiguous) => Err(EntryProblem::Ambiguous),
            // One that was gone is only back if it's as it was.
            Some(EntryProblem::Gone) => find_entry(&next, &self.entry),
            None if self.document.error.is_some() => find_entry(&next, &self.entry),
            None => {
                let base = base.map(|base| parse(base, &self.entry));
                let through_base = base.and_then(|base| {
                    let before = follow_edit(&self.document, &base, &self.entry).ok()?;
                    follow_entry(&base, &next, &before).ok()
                });
                match through_base {
                    Some(entry) => Ok(entry),
                    None => follow_entry(&self.document, &next, &self.entry),
                }
            }
        };
        self.follow(next, found);
    }

    /// The user's edits, made from `base`, were put in what's on disk, which
    /// moves no entries.
    pub fn kept(&mut self, base: &str, disk: &str, content: &str) {
        self.replaced(Some(base), disk);
        if self.problem.is_some() {
            return;
        }
        let next = parse(content, &self.entry);
        let place = self.entry.path.last().cloned();
        let found = follow_edit(&self.document, &next, &self.entry).or_else(|problem| {
            let same = place.and_then(|place| entry_at(&next, &self.entry, place));
            same.ok_or(problem)
        });
        self.follow(next, found);
    }

    fn follow(&mut self, next: ParsedDataDocument, found: Result<DataEntryRef, EntryProblem>) {
        if next.error.is_some() {
            return;
        }
        self.problem = found.as_ref().err().copied();
        if let Ok(entry) = found {
            (self.entry, self.document) = (entry, next);
        }
    }

    /// Whether `wanted`, as someone saw it on disk, is this one.
    pub fn is(&self, wanted: &DataEntryRef, base: Option<&String>) -> bool {
        if self.problem.is_some() || wanted.collection != self.entry.collection {
            return false;
        }
        if let Ok(found) = find_entry(&self.document, wanted) {
            return found.path == self.entry.path;
        }
        // What was typed since isn't on disk yet.
        let before = base.map(|base| parse(base, &self.entry));
        before.is_some_and(|before| {
            let open = follow_edit(&self.document, &before, &self.entry);
            let wanted = find_entry(&before, wanted);
            matches!((open, wanted), (Ok(open), Ok(wanted)) if open.path == wanted.path)
        })
    }
}

/// How many saves to remember. The sidebar catches up after each.
const REMEMBERED: usize = 100;

/// Entries before and after saves, by the path of their file. The sidebar knows
/// an entry as it was when it last read the file, and in a list without IDs an
/// edited one can't be recognized by that.
#[derive(Clone, Debug, Default)]
pub(super) struct Trail(VecDeque<(String, DataEntryRef, DataEntryRef)>);

impl Trail {
    /// Notes that `entry` was edited, from `base` to `content`, and which one
    /// it is if the file was then merged.
    pub fn saved(
        &mut self,
        path: &str,
        base: &str,
        content: &str,
        merged: Option<&String>,
        entry: &DataEntryRef,
    ) {
        let (before, after) = (parse(base, entry), parse(content, entry));
        // One that's gone only has a place that's another's.
        let place = entry.path.last().cloned();
        let there = place.and_then(|place| entry_at(&after, entry, place));
        if !there.is_some_and(|there| there.identity.is_same(&entry.identity)) {
            return;
        }
        let Ok(from) = follow_edit(&after, &before, entry) else {
            return;
        };
        let to = match merged {
            Some(merged) => follow_entry(&after, &parse(merged, entry), entry),
            None => find_entry(&after, entry),
        };
        let Ok(to) = to else { return };
        if from != to {
            self.0.push_back((path.to_string(), from, to));
        }
        if self.0.len() > REMEMBERED {
            self.0.pop_front();
        }
    }

    /// Files have other paths now.
    pub fn moved(&mut self, renamed: impl Fn(String) -> String) {
        for (path, ..) in &mut self.0 {
            *path = renamed(std::mem::take(path));
        }
    }

    /// The entry as the last save that edited it left it. Only for one seen in
    /// the very file that a save started from, so it can't be another that
    /// looked like it.
    pub fn latest(&self, path: &str, seen: &DataEntryRef) -> DataEntryRef {
        let mut latest = seen.clone();
        for (file, from, to) in &self.0 {
            let same = from.path == latest.path && from.identity == latest.identity;
            if file == path && from.collection == latest.collection && same {
                latest = to.clone();
            }
        }
        latest
    }
}
