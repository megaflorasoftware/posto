//! The open file: what it holds in memory, when edits reach disk, and how
//! opening, closing, renaming and deleting interleave with saves. Ported from
//! `useCurrentFile.ts`.
//!
//! [`CurrentFile`] is a plain state machine with no threads or timers. The UI
//! tells it about edits and timers, and it hands out one blocking [`Step`] at
//! a time (a write, read, rename or delete). The UI runs the step off the UI
//! thread ([`Step::run`] does it with `posto-backend`) and reports the result
//! with [`CurrentFile::finish`]. Steps run strictly in the order they were
//! queued, so:
//!
//! - saves land in order, and before anything queued after them;
//! - opening another file first writes the pending edit to the old one;
//! - a rename waits for earlier saves, and what's queued behind it follows the
//!   file to its new name, as does everything in a folder that moves;
//! - a reload after an outside change is read after our own saves, and is
//!   dropped if anything was typed since it was asked for;
//! - a save can write other text than the editor has, as the site's formatter
//!   makes it. The editor keeps its own until the file is opened again, so the
//!   caret and undo history stay;
//! - a save never overwrites an outside change: both are kept when they touch
//!   different lines, and otherwise the user chooses
//!   ([`FileEvent::SaveConflict`]);
//! - an open that a later open or close replaced never shows;
//! - an entry of a data document is the same one to the user wherever it is in
//!   the file, so it's looked up in the file as it is, and nothing is written
//!   for one that can't be found (`current_file/entry.rs`).
//!
//! ```ignore
//! let mut file = CurrentFile::new();
//! file.open_file("/site/post.md");
//! // After every call: handle events, run the next step if there is one.
//! let (events, step) = file.poll();
//! if let Some(step) = step {
//!     let result = step.run(); // on a background thread
//!     file.finish(step.id, result);
//! }
//! // Each edit restarts the autosave timer.
//! let token = file.on_edit(new_content);
//! // ...AUTOSAVE_DELAY later, unless another edit came first:
//! file.autosave_elapsed(token);
//! ```

use crate::data_entries::{
    delete_data_document_entry, gone_message, merge_data_documents, save_data_document,
    whole_entry, MergedDocument,
};
use crate::entry_files::{moves_with, rename_entry};
use crate::file_paths::{is_at_or_below, move_entry, moved_key, moved_path};
use crate::form::FormChange;
use entry::{OpenEntry, Trail};
use posto_backend::save::{Base, Formatting, OnConflict, SaveOutcome, Saving};
use posto_core::project::entry_identity::EntryProblem;
use posto_core::project::entry_merge::Both;
use posto_core::{DataEntryRef, FileEntry};
use serde::Serialize;
use std::collections::{BTreeMap, VecDeque};
use std::path::Path;
use std::time::Duration;

mod entry;

/// How long typing has to pause before an edit is saved.
pub const AUTOSAVE_DELAY: Duration = Duration::from_millis(800);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SaveState {
    Saved,
    Saving,
    Error,
}

/// What to open: a path, or a sidebar entry (which may be one of several
/// entries sharing a data document).
#[derive(Clone, Debug, PartialEq)]
pub struct OpenTarget {
    pub path: String,
    pub file: Option<FileEntry>,
}

impl OpenTarget {
    fn key(&self) -> String {
        self.file
            .as_ref()
            .and_then(|file| file.key.clone())
            .unwrap_or_else(|| self.path.clone())
    }
}

/// Whether both ask for the same, as in a double click.
fn is_same_target(one: &OpenTarget, two: &OpenTarget) -> bool {
    let entry = |target: &OpenTarget| target.file.as_ref()?.data_entry.clone();
    one.key() == two.key() && entry(one) == entry(two)
}

impl From<&str> for OpenTarget {
    fn from(path: &str) -> Self {
        Self {
            path: path.to_string(),
            file: None,
        }
    }
}

impl From<String> for OpenTarget {
    fn from(path: String) -> Self {
        Self { path, file: None }
    }
}

impl From<FileEntry> for OpenTarget {
    fn from(file: FileEntry) -> Self {
        Self {
            path: file.path.clone(),
            file: Some(file),
        }
    }
}

/// Identifies a queued step, and the request it belongs to in events.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub struct RequestId(u64);

/// Identifies one start of the autosave timer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub struct AutosaveToken(u64);

#[derive(Clone, Debug, PartialEq)]
pub enum StepKind {
    Write {
        path: String,
        content: String,
        /// What `content` was made from.
        base: Option<Base>,
        /// The entry that was edited, if the file is a data document.
        entry: Option<DataEntryRef>,
        on_conflict: OnConflict,
    },
    Read {
        path: String,
    },
    Rename {
        from: String,
        to: String,
    },
    /// A file, or the folder that is all of an entry, or one entry of a data
    /// document.
    Delete {
        file: FileEntry,
    },
    /// The caller's own work on files the editor may be saving, such as a
    /// git revert. Nothing else runs until it is finished.
    Exclusive,
    /// Puts `content` back in a file that `written` was written to.
    Restore {
        path: String,
        written: String,
        content: String,
    },
}

/// Blocking work for the UI to run off the UI thread.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub id: RequestId,
    pub kind: StepKind,
}

/// What the caller's own work did with files and folders.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileChanges {
    /// By their old and new paths.
    pub moved: Vec<(String, String)>,
    pub removed: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StepOutput {
    Done,
    /// What a read returned.
    Text(String),
    /// The write was formatted, and this is what the file holds.
    Formatted(String),
    /// The file had changed elsewhere; a write kept that change too, and `text`
    /// is what the file holds. It would hold `ours` without the change.
    Merged {
        text: String,
        ours: String,
        /// What it held.
        theirs: String,
    },
    /// The file had changed elsewhere in the same lines, to this. Nothing was
    /// written.
    Conflict(String),
    /// What exclusive work moved and removed.
    Changed(FileChanges),
}

pub type StepResult = Result<StepOutput, String>;

impl Step {
    /// Runs the step with `posto-backend`. Blocks. [`StepKind::Exclusive`]
    /// does nothing here: the caller runs its own work instead.
    pub fn run(&self) -> StepResult {
        use posto_backend::fs;
        match &self.kind {
            StepKind::Write {
                path,
                content,
                base: Some(base),
                entry,
                on_conflict,
            } => {
                let saving = Saving {
                    on_conflict: *on_conflict,
                    format: Formatting::Always,
                };
                let saved = save_any(path, base, content, entry.as_ref(), saving);
                saved.map(|(outcome, _)| match outcome {
                    SaveOutcome::Saved => StepOutput::Done,
                    SaveOutcome::Formatted(text) => StepOutput::Formatted(text),
                    SaveOutcome::Merged { text, ours, theirs } => {
                        StepOutput::Merged { text, ours, theirs }
                    }
                    SaveOutcome::Conflict(disk) => StepOutput::Conflict(disk),
                })
            }
            StepKind::Write { path, content, .. } => {
                fs::write_text_file(path.clone(), content.clone()).map(|()| StepOutput::Done)
            }
            StepKind::Read { path } => fs::read_text_file(path.clone()).map(StepOutput::Text),
            StepKind::Rename { from, to } => rename_entry(from, to).map(|()| StepOutput::Done),
            StepKind::Delete { file } => match (&file.data_entry, &file.folder) {
                (Some(_), _) => delete_data_document_entry(file),
                (None, Some(folder)) => fs::delete_entry_folder(folder, &file.path),
                (None, None) => fs::delete_file(file.path.clone()),
            }
            .map(|()| StepOutput::Done),
            StepKind::Exclusive => Ok(StepOutput::Done),
            StepKind::Restore {
                path,
                written,
                content,
            } if Path::new(path).exists() => {
                let saved = posto_backend::save::save_text_file(path, written, content);
                saved.map(|outcome| match outcome {
                    SaveOutcome::Merged { text, .. } => StepOutput::Text(text),
                    SaveOutcome::Conflict(disk) => StepOutput::Text(disk),
                    _ => StepOutput::Text(content.clone()),
                })
            }
            // It was deleted since then.
            StepKind::Restore { .. } => Ok(StepOutput::Done),
        }
    }
}

/// Writes `content`, which was made by editing `base`, when there's no one to ask: where
/// both changed the same, `content` has it. It's only formatted to merge it, as that can
/// take too long. Returns what the next edits are made from. Blocks.
pub fn save_over(
    path: &str,
    base: &Base,
    content: &str,
    entry: Option<&DataEntryRef>,
) -> Result<Base, String> {
    let saving = Saving {
        on_conflict: OnConflict::KeepOurs,
        format: Formatting::ToMerge,
    };
    match save_any(path, base, content, entry, saving)? {
        (_, true) => Err(gone_message(path)),
        (outcome, false) => Ok(outcome.next_base(content)),
    }
}

fn save_any(
    path: &str,
    base: &Base,
    content: &str,
    entry: Option<&DataEntryRef>,
    saving: Saving,
) -> Result<(SaveOutcome, bool), String> {
    let whole = whole_entry(path, [&base.text, content]);
    match entry.or(whole.as_ref()) {
        Some(entry) => {
            // Those are merged by what they say.
            let format = match saving.format {
                Formatting::ToMerge => Formatting::Never,
                format => format,
            };
            let saving = Saving { format, ..saving };
            save_data_document(path, base, content, entry, saving)
        }
        None => {
            let outcome = posto_backend::save::save(path, base, content, saving)?;
            Ok((outcome, false))
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CloseOutcome {
    Closed,
    /// Some edits couldn't be saved, as a write failed, so the file stays open. The caller asks before discarding them with
    /// [`CurrentFile::close_file`].
    Unsaved,
    /// Another file was opened, or the file was closed, while saving.
    Superseded,
}

/// Something that happened, for the UI to react to.
#[derive(Clone, Debug, PartialEq)]
pub enum FileEvent {
    /// A file finished opening (`onOpened`).
    Opened {
        path: String,
        content: String,
        file: Option<FileEntry>,
    },
    /// Opening failed (`onOpenError`); the previous file stays open.
    OpenFailed {
        path: String,
        error: String,
        file: Option<FileEntry>,
    },
    /// A write reached disk (`onAfterSave`).
    Saved {
        path: String,
        content: String,
    },
    SaveFailed {
        path: String,
        error: String,
    },
    /// A write was held back because the same lines changed elsewhere. Ask,
    /// then call [`CurrentFile::resolve_conflict`].
    SaveConflict {
        path: String,
    },
    /// A file or folder is elsewhere now, with all that's in it. The open file
    /// and what's queued have followed.
    Moved {
        from: String,
        to: String,
    },
    RenameFinished {
        request: RequestId,
        from: String,
        to: String,
        result: Result<(), String>,
    },
    CloseFinished {
        request: RequestId,
        outcome: CloseOutcome,
    },
    /// Every save queued before the flush has finished.
    Flushed {
        request: RequestId,
    },
    /// The open file's content was replaced by what's on disk.
    Reloaded {
        path: String,
        content: String,
    },
    DeleteFinished {
        request: RequestId,
        file: FileEntry,
        result: Result<(), String>,
    },
}

#[derive(Clone, Debug)]
enum Op {
    Save {
        path: String,
        content: String,
        entry: Option<DataEntryRef>,
        on_conflict: OnConflict,
    },
    Rename {
        from: String,
        to: String,
    },
    Open {
        generation: u64,
        target: OpenTarget,
    },
    Reload {
        path: String,
        edits: u64,
    },
    Close {
        generation: u64,
    },
    Flush,
    Restore {
        path: String,
        written: String,
        content: String,
        /// What the editor got in its place.
        chosen: String,
    },
    Delete {
        file: FileEntry,
        /// The deleted entry is the open one.
        open: bool,
    },
    Exclusive,
}

/// A save waiting for the user to choose between two versions.
#[derive(Clone, Debug)]
struct Conflict {
    ours: String,
    disk: String,
    entry: Option<DataEntryRef>,
    /// What `ours` was made from.
    base: Option<Base>,
    /// Where the file was when the user was asked. It can have been renamed since.
    asked_at: String,
}

/// A write for an app that is quitting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unwritten {
    pub path: String,
    pub content: String,
    pub base: Option<Base>,
    pub entry: Option<DataEntryRef>,
}

#[derive(Debug, Default)]
pub struct CurrentFile {
    file_path: Option<String>,
    active_key: Option<String>,
    entry: Option<OpenEntry>,
    /// What this window's saves did to entries, for whoever still knows them as
    /// they were.
    trail: Trail,
    content: String,
    /// The open file's content as last read from or written to disk. Content
    /// still differing after a flush couldn't be saved.
    saved_content: String,
    /// By path, what the latest content was made from, for the open file and any
    /// still being saved.
    bases: BTreeMap<String, Base>,
    conflicts: BTreeMap<String, Conflict>,
    /// Edits to files that aren't open any more, and that couldn't be written.
    unsaved: BTreeMap<String, Conflict>,
    save_failed: bool,
    autosave: Option<AutosaveToken>,
    /// Bumped when another file opens or the file closes, never on renames,
    /// so work that waited on a save can tell whether it still applies.
    generation: u64,
    /// The open in progress and what it opens.
    pending_open: Option<(u64, OpenTarget)>,
    /// Counts edits, so a reload can tell whether anything was typed since
    /// it was asked for.
    edits: u64,
    queue: VecDeque<(RequestId, Op)>,
    in_flight: Option<(RequestId, Op)>,
    /// A running save that has been given up for this text on disk, and what it was made
    /// from.
    given_up: Option<(RequestId, String, Base)>,
    next_id: u64,
    events: Vec<FileEvent>,
}

impl CurrentFile {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn file_path(&self) -> Option<&str> {
        self.file_path.as_deref()
    }

    /// The open entry's key: its path, or for a data-document entry the
    /// entry's own key, unless it's gone.
    pub fn active_key(&self) -> Option<&str> {
        self.active_key.as_deref()
    }

    pub fn data_entry(&self) -> Option<&DataEntryRef> {
        self.entry.as_ref().map(OpenEntry::entry)
    }

    /// Where the open entry of a data document is in [`CurrentFile::content`],
    /// for [`Form::sync_entry`](crate::form::Form::sync_entry).
    pub fn found_entry(&self) -> Option<Result<DataEntryRef, EntryProblem>> {
        self.entry.as_ref().map(OpenEntry::found)
    }

    /// The latest content, including edits not yet saved.
    pub fn content(&self) -> &str {
        &self.content
    }

    pub fn save_state(&self) -> SaveState {
        if self.file_path.is_none() {
            SaveState::Saved
        } else if self.autosave.is_some() || self.saving_current() {
            SaveState::Saving
        } else if self.save_failed {
            SaveState::Error
        } else {
            SaveState::Saved
        }
    }

    /// An edit is waiting for the autosave timer.
    pub fn has_pending_save(&self) -> bool {
        self.autosave.is_some()
    }

    /// The content differs from what was last read or written.
    pub fn has_unsaved_changes(&self) -> bool {
        self.file_path.is_some() && self.content != self.saved_content
    }

    /// The open file's edits couldn't be written, and trying again when the
    /// app quits won't help.
    pub fn could_not_save(&self) -> bool {
        let path = self.file_path.as_ref();
        let asks = path.is_some_and(|path| self.conflicts.contains_key(path));
        self.save_failed && self.has_unsaved_changes() && !asks
    }

    /// A file is being opened.
    pub fn is_opening(&self) -> bool {
        self.pending_open.is_some()
    }

    /// Steps are queued or running.
    pub fn is_busy(&self) -> bool {
        self.in_flight.is_some() || !self.queue.is_empty()
    }

    fn saving_current(&self) -> bool {
        let current = self.file_path.as_deref();
        self.in_flight
            .iter()
            .chain(self.queue.iter())
            .any(|(_, op)| matches!(op, Op::Save { path, .. } if Some(path.as_str()) == current))
    }

    fn next_request(&mut self) -> RequestId {
        self.next_id += 1;
        RequestId(self.next_id)
    }

    fn enqueue(&mut self, op: Op) -> RequestId {
        let id = self.next_request();
        self.queue.push_back((id, op));
        id
    }

    /// Queues a write of the latest content when the autosave timer is
    /// running.
    fn flush_timer(&mut self) {
        if self.autosave.take().is_some() {
            if let Some(path) = self.file_path.clone() {
                self.save(path, self.content.clone());
            }
        }
    }

    /// Queues a write of the open file.
    fn save(&mut self, path: String, content: String) {
        let entry = self.data_entry().cloned();
        self.enqueue(Op::Save {
            path,
            content,
            entry,
            on_conflict: OnConflict::Ask,
        });
    }

    /// The same for files that aren't open any more.
    fn retry_unsaved(&mut self) {
        for (path, edits) in std::mem::take(&mut self.unsaved) {
            self.enqueue(Op::Save {
                path,
                content: edits.ours,
                entry: edits.entry,
                on_conflict: OnConflict::Ask,
            });
        }
    }

    /// Queues another try for edits that couldn't be written.
    pub fn retry_failed_save(&mut self) {
        self.retry_unsaved();
        let path = self.file_path.clone().filter(|_| self.could_not_save());
        if let Some(path) = path.filter(|path| !self.has_queued_save(path)) {
            self.save(path, self.content.clone());
        }
    }

    /// Records an edit and restarts the autosave timer: call
    /// [`CurrentFile::autosave_elapsed`] with the token after
    /// [`AUTOSAVE_DELAY`].
    pub fn on_edit(&mut self, content: String) -> AutosaveToken {
        self.on_form_edit(FormChange {
            content,
            entry: None,
        })
    }

    /// The same for an edit by a form, which knows the entry it's of.
    pub fn on_form_edit(&mut self, change: FormChange) -> AutosaveToken {
        let FormChange { content, entry } = change;
        if let Some(open) = &mut self.entry {
            open.edited(&content, entry);
        }
        self.content = content;
        self.follow_key();
        self.edits += 1;
        self.next_id += 1;
        let token = AutosaveToken(self.next_id);
        self.autosave = Some(token);
        token
    }

    /// The autosave timer ran out. Tokens from timers a later edit replaced
    /// are ignored.
    pub fn autosave_elapsed(&mut self, token: AutosaveToken) {
        if self.autosave == Some(token) {
            self.flush_timer();
        }
    }

    /// Saves a pending edit now. [`FileEvent::Flushed`] follows once it and
    /// every earlier save have finished.
    pub fn flush_pending_save(&mut self) -> RequestId {
        self.retry_unsaved();
        self.flush_timer();
        self.enqueue(Op::Flush)
    }

    /// Drops a pending autosave without writing it, for flows where a late
    /// write would bring back a deleted file or reverted edits.
    pub fn clear_pending_save(&mut self) {
        self.autosave = None;
    }

    /// The writes that may not have reached disk, in order, for an app that is
    /// quitting.
    pub fn unwritten(&mut self) -> Vec<Unwritten> {
        self.flush_timer();
        let writes: Vec<_> = self
            .in_flight
            .iter()
            // The user has chosen what's on disk instead.
            .filter(|(id, _)| {
                self.given_up
                    .as_ref()
                    .is_none_or(|(given_up, ..)| given_up != id)
            })
            .chain(self.queue.iter())
            .filter_map(|(_, op)| match op {
                Op::Save {
                    path,
                    content,
                    entry,
                    ..
                } => Some((path.clone(), content.clone(), entry.clone())),
                _ => None,
            })
            .collect();
        let mut bases = self.bases.clone();
        let mut writes: Vec<_> = writes
            .into_iter()
            .map(|(path, content, entry)| Unwritten {
                base: bases.insert(path.clone(), content.clone().into()),
                path,
                content,
                entry,
            })
            .collect();
        // Questions about files that aren't open, which nobody can answer any more.
        for (path, conflict) in self.conflicts.iter().chain(&self.unsaved) {
            let is_open = self.file_path.as_ref() == Some(path);
            if !is_open && !writes.iter().any(|write| write.path == *path) {
                writes.push(Unwritten {
                    base: bases.remove(path),
                    path: path.clone(),
                    content: conflict.ours.clone(),
                    entry: conflict.entry.clone(),
                });
            }
        }
        // A save that failed earlier gets one more try.
        if let Some(path) = self.file_path.clone() {
            let written = writes.iter().any(|write| write.path == path);
            if self.has_unsaved_changes() && !written {
                writes.push(Unwritten {
                    base: bases.remove(&path),
                    path,
                    content: self.content.clone(),
                    entry: self.data_entry().cloned(),
                });
            }
        }
        writes
    }

    /// Opens a file once pending edits are saved. Opening the entry already
    /// open (or already opening) does nothing.
    pub fn open_file(&mut self, target: impl Into<OpenTarget>) {
        let target = target.into();
        let open = self.is_target_open(&target);
        match &self.pending_open {
            Some((_, pending)) if is_same_target(pending, &target) => return,
            None if open => return,
            _ => {}
        }
        self.generation += 1;
        if open {
            // Back to the open entry before another finished opening.
            self.pending_open = None;
            return;
        }
        self.flush_timer();
        self.retry_failed_save();
        self.pending_open = Some((self.generation, target.clone()));
        let generation = self.generation;
        self.enqueue(Op::Open { generation, target });
    }

    /// Whether this is what's open: not only the file, but for an entry of a
    /// data document that one, wherever either of them says it is.
    pub fn is_open(&self, file: &FileEntry) -> bool {
        let (Some(wanted), Some(open)) = (&file.data_entry, &self.entry) else {
            return self.active_key.as_deref() == Some(file.key());
        };
        if self.file_path.as_ref() != Some(&file.path) {
            return false;
        }
        let wanted = self.trail.latest(&file.path, wanted);
        let base = self.bases.get(&file.path).map(|base| &base.disk);
        open.is(&wanted, base)
    }

    fn is_target_open(&self, target: &OpenTarget) -> bool {
        match &target.file {
            Some(file) => self.is_open(file),
            None => self.active_key.as_ref() == Some(&target.path),
        }
    }

    /// Resets to no file, dropping unsaved edits. Saves already queued still
    /// run.
    pub fn close_file(&mut self) {
        self.generation += 1;
        self.pending_open = None;
        if let Some(path) = self.file_path.take() {
            self.conflicts.remove(&path);
        }
        self.active_key = None;
        self.entry = None;
        self.content.clear();
        self.saved_content.clear();
        self.save_failed = false;
        self.autosave = None;
        self.forget_bases();
    }

    /// Keeps only what a save to come may need.
    fn forget_bases(&mut self) {
        let mut bases = std::mem::take(&mut self.bases);
        bases.retain(|path, _| {
            self.file_path.as_ref() == Some(path)
                || self.conflicts.contains_key(path)
                || self.unsaved.contains_key(path)
                || self.has_queued_save(path)
                || self.running_save(path).is_some()
        });
        self.bases = bases;
    }

    fn has_queued_save(&self, path: &str) -> bool {
        self.queue
            .iter()
            .any(|(_, op)| matches!(op, Op::Save { path: saved, .. } if saved == path))
    }

    /// What the save of a file writes that's running, and the entry it's for.
    fn running_save(&self, path: &str) -> Option<(String, Option<DataEntryRef>)> {
        match &self.in_flight {
            Some((
                _,
                Op::Save {
                    path: saved,
                    content,
                    entry,
                    ..
                },
            )) if saved == path => Some((content.clone(), entry.clone())),
            _ => None,
        }
    }

    /// Whether a save is to come that nobody has to be asked about any more.
    fn is_settled(&self, path: &str) -> bool {
        self.queue.iter().any(|(_, op)| {
            matches!(op, Op::Save { path: saved, on_conflict: OnConflict::KeepOurs, .. }
                if saved == path)
        })
    }

    /// What the last save of a file writes that hasn't started.
    fn queued_save(&self, path: &str) -> Option<String> {
        self.queue.iter().rev().find_map(|(_, op)| match op {
            Op::Save {
                path: saved,
                content,
                ..
            } if saved == path => Some(content.clone()),
            _ => None,
        })
    }

    /// Takes the saves of a file that haven't started, and returns the last.
    fn take_queued_save(&mut self, path: &str) -> Option<(String, Option<DataEntryRef>)> {
        let mut last = None;
        self.queue.retain(|(_, op)| match op {
            Op::Save {
                path: saved,
                content,
                entry,
                ..
            } if saved == path => {
                last = Some((content.clone(), entry.clone()));
                false
            }
            _ => true,
        });
        last
    }

    /// Settles a [`FileEvent::SaveConflict`]: writes the user's version of the
    /// lines that both changed, or gives up all their edits for what's on disk.
    /// `path` is that of the event.
    pub fn resolve_conflict(&mut self, path: &str, keep_ours: bool) {
        let asked = |at: &&String| self.conflicts[*at].asked_at == path;
        // The last that was asked is answered first.
        let here = self.conflicts.get_key_value(path).map(|(at, _)| at);
        let at = here.filter(asked).or(self.conflicts.keys().find(asked));
        let Some((path, conflict)) = at.cloned().and_then(|at| self.conflicts.remove_entry(&at))
        else {
            return;
        };
        let path = path.as_str();
        let Conflict {
            ours, disk, entry, ..
        } = conflict;
        let current = self.file_path.as_deref() == Some(path);
        let (ours, entry) = match keep_ours {
            // What's still to be saved has all of it and more, and is saved with this. By
            // itself, it would undo what others changed.
            true => {
                let queued = self.take_queued_save(path);
                let latest = queued.or_else(|| self.running_save(path));
                latest.unwrap_or((ours, entry))
            }
            false => (ours, entry),
        };
        match (keep_ours, current) {
            (true, _) => {
                // Edits may have gone on while the question was open.
                let ours = match current {
                    true => self.content.clone(),
                    false => ours,
                };
                let entry = match current {
                    true => self.data_entry().cloned(),
                    false => entry,
                };
                let was = self.bases.get(path).cloned().unwrap_or_default();
                let base = &was.text;
                let whole = whole_entry(path, [base, &ours]);
                let Some(edited) = entry.as_ref().or(whole.as_ref()) else {
                    // Like any other save, which knows how to put both together.
                    if current {
                        self.autosave = None;
                    }
                    self.enqueue(Op::Save {
                        path: path.to_string(),
                        content: ours,
                        entry: None,
                        on_conflict: OnConflict::KeepOurs,
                    });
                    return;
                };
                self.bases.insert(path.to_string(), disk.clone().into());
                let merged = merge_data_documents(base, &ours, &disk, edited, Both::KeepOurs);
                let failed = |error| FileEvent::SaveFailed {
                    path: path.to_string(),
                    error,
                };
                let Some(MergedDocument {
                    text: content,
                    gone,
                }) = merged
                else {
                    self.bases.insert(path.to_string(), was);
                    let error = format!("{path} can't take these edits.");
                    return self.events.push(failed(error));
                };
                let kept = |mut open: OpenEntry| {
                    open.kept(base, &disk, &content);
                    open
                };
                let mut entry = entry;
                if current {
                    self.autosave = None;
                    self.entry = self.entry.take().map(kept);
                    entry = self.data_entry().cloned();
                    self.follow_key();
                    self.show(content.clone());
                } else if let Some(entry) = &mut entry {
                    if let Ok(open) = OpenEntry::find(&ours, entry) {
                        *entry = kept(open).entry().clone();
                    }
                }
                // The form says so if it's the one that's open.
                let told = current && matches!(self.found_entry(), Some(Err(_)));
                if gone && !told {
                    self.events.push(failed(gone_message(path)));
                }
                self.enqueue(Op::Save {
                    path: path.to_string(),
                    content,
                    entry,
                    on_conflict: OnConflict::Ask,
                });
            }
            (false, _) => {
                // What's still to be saved is given up too.
                self.take_queued_save(path);
                if self.running_save(path).is_some() {
                    let running = self.in_flight.as_ref().map(|(id, _)| *id);
                    let base = self.bases.get(path).cloned().unwrap_or_default();
                    self.given_up = running.map(|id| (id, disk.clone(), base));
                }
                if current {
                    self.autosave = None;
                    self.set_content_from_disk(disk);
                } else {
                    self.forget_bases();
                }
            }
        }
    }

    /// Saves pending edits, then closes the file;
    /// [`FileEvent::CloseFinished`] reports the outcome.
    pub fn close_file_after_save(&mut self) -> RequestId {
        self.flush_timer();
        let generation = self.generation;
        self.enqueue(Op::Close { generation })
    }

    /// Moves the open file once earlier saves have finished. Saves queued
    /// behind the rename go to the new name. On failure (the target appeared
    /// meanwhile, say) the file keeps its name.
    pub fn rename_open_file(&mut self, from: &str, to: &str) -> RequestId {
        self.enqueue(Op::Rename {
            from: from.to_string(),
            to: to.to_string(),
        })
    }

    /// Replaces the content with what's on disk (already read), as after a
    /// revert.
    pub fn set_content_from_disk(&mut self, content: String) {
        let Some(path) = self.file_path.clone() else {
            return;
        };
        self.conflicts.remove(&path);
        let base = self.bases.insert(path.clone(), content.clone().into());
        if let Some(open) = &mut self.entry {
            open.replaced(base.as_ref().map(|base| base.text.as_str()), &content);
        }
        self.follow_key();
        self.saved_content = content.clone();
        self.save_failed = false;
        self.show(content);
    }

    /// Replaces the open file's content for the editor to show.
    fn show(&mut self, content: String) {
        self.edits += 1;
        if let Some(path) = self.file_path.clone().filter(|_| self.content != content) {
            self.content = content.clone();
            self.events.push(FileEvent::Reloaded { path, content });
        }
    }

    /// Re-reads the open file after an outside change (a pull, another
    /// editor). Never while an edit is pending or unsaved, so the user's
    /// changes are never overwritten.
    pub fn reload_from_disk(&mut self) {
        let Some(path) = self.file_path.clone() else {
            return;
        };
        if self.reload_blocked() {
            return;
        }
        let edits = self.edits;
        self.enqueue(Op::Reload { path, edits });
    }

    fn reload_blocked(&self) -> bool {
        self.autosave.is_some() || self.content != self.saved_content
    }

    /// Deletes a file or data-document entry once earlier saves have
    /// finished. Deleting the open entry drops its pending edit first, so a
    /// late write can't bring it back, and closes it on success.
    pub fn delete_file(&mut self, file: FileEntry) -> RequestId {
        let open = self.goes_with(&file);
        if open {
            self.autosave = None;
        }
        self.enqueue(Op::Delete { file, open })
    }

    /// Whether the open file is the one, or is in the folder that is all of it.
    fn goes_with(&self, file: &FileEntry) -> bool {
        let folder = file.folder.as_ref().map(|folder| format!("{folder}/"));
        let in_folder = |open: &str| {
            let folder = folder.as_ref();
            folder.is_some_and(|folder| open.starts_with(folder.as_str()))
        };
        self.is_open(file) || self.file_path.as_deref().is_some_and(in_folder)
    }

    /// Queues the caller's own work on files: [`CurrentFile::poll`] hands
    /// out a [`StepKind::Exclusive`] step when earlier saves are done, and
    /// nothing else runs until it is finished.
    pub fn run_exclusive(&mut self) -> RequestId {
        self.enqueue(Op::Exclusive)
    }

    /// Events since the last call.
    pub fn take_events(&mut self) -> Vec<FileEvent> {
        std::mem::take(&mut self.events)
    }

    /// The next step to run, unless one is running. Work that needs no file
    /// access (switching between entries of one document, finishing a close
    /// or flush) is done here and reported as events.
    pub fn next_step(&mut self) -> Option<Step> {
        if self.in_flight.is_some() {
            return None;
        }
        while let Some((id, mut op)) = self.queue.pop_front() {
            if let Op::Delete { file, .. } = &mut op {
                // As the saves before it left the entry.
                if let Some(entry) = &mut file.data_entry {
                    *entry = self.trail.latest(&file.path, entry);
                }
            }
            if let Some(kind) = self.start(id, &op) {
                self.in_flight = Some((id, op));
                return Some(Step { id, kind });
            }
        }
        None
    }

    /// Events, then the next step: what the UI does after every call.
    pub fn poll(&mut self) -> (Vec<FileEvent>, Option<Step>) {
        let step = self.next_step();
        (self.take_events(), step)
    }

    /// Reports a step's result. Results for anything but the running step
    /// are ignored.
    pub fn finish(&mut self, id: RequestId, result: StepResult) {
        let Some((running, op)) = self.in_flight.take() else {
            return;
        };
        if running != id {
            self.in_flight = Some((running, op));
            return;
        }
        match op {
            Op::Save {
                path,
                content,
                entry,
                ..
            } => {
                let given_up = self.given_up.take_if(|(given_up, ..)| *given_up == id);
                match (given_up, result) {
                    (None, result) => self.saved(path, content, entry, result),
                    // It wrote nothing.
                    (Some(_), Err(_) | Ok(StepOutput::Conflict(_))) => self.forget_bases(),
                    (Some((_, chosen, base)), Ok(output)) => {
                        // Someone can have changed it again since then.
                        let (written, content) = match output {
                            StepOutput::Merged { text, theirs, .. } => (text, theirs),
                            StepOutput::Formatted(text) => (text, base.disk),
                            _ => (content, base.disk),
                        };
                        self.enqueue(Op::Restore {
                            path,
                            written,
                            content,
                            chosen,
                        });
                    }
                }
            }
            Op::Rename { from, to } => self.renamed(id, from, to, result),
            Op::Open { generation, target } => self.opened(generation, target, result),
            Op::Reload { path, edits } => self.reloaded(path, edits, result),
            Op::Delete { file, open } => self.deleted(id, file, open, result),
            Op::Exclusive => {
                if let Ok(StepOutput::Changed(changes)) = result {
                    for (from, to) in changes.moved {
                        self.moved(from, to);
                    }
                    for path in changes.removed {
                        self.removed(&path);
                    }
                }
            }
            Op::Restore { path, chosen, .. } => self.restored(path, chosen, result),
            Op::Close { .. } | Op::Flush => {}
        }
    }

    /// Runs every step on this thread until the queue is empty, returning
    /// the events. Blocks; for tests and tools without a UI.
    pub fn run_until_idle(&mut self) -> Vec<FileEvent> {
        let mut events = Vec::new();
        loop {
            let (mut new, step) = self.poll();
            events.append(&mut new);
            let Some(step) = step else {
                return events;
            };
            let result = step.run();
            self.finish(step.id, result);
        }
    }

    /// Starts `op`: the step to run, or `None` once it's done without one.
    fn start(&mut self, id: RequestId, op: &Op) -> Option<StepKind> {
        match op {
            Op::Save {
                path,
                content,
                entry,
                on_conflict,
            } => Some(StepKind::Write {
                path: path.clone(),
                content: content.clone(),
                base: self.bases.get(path).cloned(),
                entry: entry.clone(),
                on_conflict: *on_conflict,
            }),
            Op::Rename { from, to } => Some(StepKind::Rename {
                from: from.clone(),
                to: to.clone(),
            }),
            Op::Open { generation, target } => {
                if *generation != self.generation {
                    return None;
                }
                let wanted = target.file.as_ref().and_then(|file| {
                    let entry = file.data_entry.as_ref()?;
                    Some(self.trail.latest(&file.path, entry))
                });
                let is_known =
                    wanted.is_none_or(|wanted| OpenEntry::find(&self.content, &wanted).is_ok());
                // The sidebar can know of an entry before this does.
                let same_file = self.file_path.as_deref() == Some(target.path.as_str());
                if same_file && (is_known || self.reload_blocked()) {
                    // Another entry of the document already open.
                    self.pending_open = None;
                    self.open_target(target.clone(), self.content.clone());
                    return None;
                }
                if self.could_not_save() {
                    // They'd be gone with the file.
                    self.pending_open = None;
                    let open = self.file_path.as_deref().unwrap_or_default();
                    let name = open.rsplit('/').next().unwrap_or(open);
                    self.events.push(FileEvent::OpenFailed {
                        path: target.path.clone(),
                        error: format!(
                            "{name} has edits that couldn't be saved. \
                             Close it first if you don't need them."
                        ),
                        file: target.file.clone(),
                    });
                    return None;
                }
                Some(StepKind::Read {
                    path: target.path.clone(),
                })
            }
            Op::Reload { path, edits } => {
                let current = self.file_path.as_deref() == Some(path.as_str());
                (current && *edits == self.edits && !self.reload_blocked())
                    .then(|| StepKind::Read { path: path.clone() })
            }
            Op::Close { generation } => {
                self.finish_close(id, *generation);
                None
            }
            Op::Flush => {
                self.events.push(FileEvent::Flushed { request: id });
                None
            }
            Op::Delete { file, .. } => Some(StepKind::Delete { file: file.clone() }),
            Op::Exclusive => Some(StepKind::Exclusive),
            Op::Restore {
                path,
                written,
                content,
                ..
            } => Some(StepKind::Restore {
                path: path.clone(),
                written: written.clone(),
                content: content.clone(),
            }),
        }
    }

    fn finish_close(&mut self, request: RequestId, generation: u64) {
        let outcome = if generation != self.generation {
            CloseOutcome::Superseded
        } else if self.autosave.is_some() || self.saving_current() {
            // Typed while the save ran: save that too, then try again.
            self.flush_timer();
            self.queue.push_back((request, Op::Close { generation }));
            return;
        } else if self.content != self.saved_content {
            CloseOutcome::Unsaved
        } else {
            self.close_file();
            CloseOutcome::Closed
        };
        self.events
            .push(FileEvent::CloseFinished { request, outcome });
    }

    fn saved(
        &mut self,
        path: String,
        content: String,
        entry: Option<DataEntryRef>,
        result: StepResult,
    ) {
        let current = self.file_path.as_deref() == Some(path.as_str());
        if let (Some(entry), Some(base), Ok(output)) = (&entry, self.bases.get(&path), &result) {
            match output {
                StepOutput::Conflict(_) => {}
                StepOutput::Merged { text, .. } => {
                    let trail = &mut self.trail;
                    trail.saved(&path, &base.text, &content, Some(text), entry)
                }
                _ => {
                    let trail = &mut self.trail;
                    trail.saved(&path, &base.text, &content, None, entry)
                }
            }
        }
        match result {
            // That has been answered while this ran.
            Ok(StepOutput::Conflict(_)) if self.is_settled(&path) => {}
            Ok(StepOutput::Conflict(disk)) => {
                if current {
                    self.save_failed = true;
                }
                let conflict = Conflict {
                    ours: content,
                    disk,
                    entry,
                    base: self.bases.get(&path).cloned(),
                    asked_at: match self.conflicts.get(&path) {
                        Some(conflict) => conflict.asked_at.clone(),
                        None => path.clone(),
                    },
                };
                // Asked once, however often the save is tried meanwhile.
                self.unsaved.remove(&path);
                if self.conflicts.insert(path.clone(), conflict).is_none() {
                    self.events.push(FileEvent::SaveConflict { path });
                }
            }
            Ok(StepOutput::Merged {
                text: merged, ours, ..
            }) => {
                self.unsaved.remove(&path);
                self.conflicts.remove(&path);
                let edited = current && self.content != content;
                if edited || self.has_queued_save(&path) {
                    // Those edits don't include the outside change yet, so
                    // their save merges it again.
                    if current {
                        self.saved_content = content.clone();
                        self.save_failed = false;
                    }
                    let base = Base {
                        text: content,
                        disk: ours,
                    };
                    self.bases.insert(path.clone(), base);
                } else if current {
                    self.bases.insert(path.clone(), content.into());
                    self.set_content_from_disk(merged.clone());
                }
                self.events.push(FileEvent::Saved {
                    path,
                    content: merged,
                });
                self.forget_bases();
            }
            Ok(output) => {
                self.unsaved.remove(&path);
                self.conflicts.remove(&path);
                let written = match output {
                    StepOutput::Formatted(text) => text,
                    _ => content.clone(),
                };
                let base = Base {
                    text: content.clone(),
                    disk: written.clone(),
                };
                self.bases.insert(path.clone(), base);
                if current {
                    self.saved_content = content;
                    self.save_failed = false;
                }
                self.events.push(FileEvent::Saved {
                    path,
                    content: written,
                });
                self.forget_bases();
            }
            Err(error) => {
                // What's asked about is the last version of it.
                if let Some(conflict) = self.conflicts.get_mut(&path) {
                    conflict.ours = content.clone();
                    conflict.entry = entry.clone();
                }
                if current {
                    self.save_failed = true;
                } else if self.conflicts.contains_key(&path) {
                    // It's kept there.
                } else if !self.has_queued_save(&path) {
                    // The editor doesn't have them any more.
                    let edits = Conflict {
                        ours: content,
                        disk: String::new(),
                        entry,
                        base: self.bases.get(&path).cloned(),
                        asked_at: path.clone(),
                    };
                    self.unsaved.insert(path.clone(), edits);
                }
                self.events.push(FileEvent::SaveFailed { path, error });
            }
        }
    }

    /// The file has what it had before a save that was given up.
    fn restored(&mut self, path: String, chosen: String, result: StepResult) {
        let is_open = self.file_path.as_deref() == Some(path.as_str());
        if is_open && self.content == chosen && self.autosave.is_none() {
            match &result {
                Ok(StepOutput::Text(text)) => self.set_content_from_disk(text.clone()),
                Ok(_) => {}
                Err(_) => self.reload_from_disk(),
            }
        }
        match result {
            Ok(StepOutput::Text(content)) => {
                self.events.push(FileEvent::Saved { path, content });
            }
            Ok(_) => {}
            Err(error) => self.events.push(FileEvent::SaveFailed { path, error }),
        }
        self.forget_bases();
    }

    fn renamed(&mut self, request: RequestId, from: String, to: String, result: StepResult) {
        let result = result.map(|_| ());
        if result.is_ok() {
            let (from, to) = moves_with(&from, &to);
            self.moved(from.to_string(), to.to_string());
        }
        self.events.push(FileEvent::RenameFinished {
            request,
            from,
            to,
            result,
        });
    }

    /// Has everything that's about a file, or one in a folder, follow it.
    /// What's queued was meant for the file that moved; written to the old
    /// path it would bring that back.
    fn moved(&mut self, from: String, to: String) {
        let follow = |path: &mut String| {
            if let Some(next) = moved_path(path, &from, &to) {
                *path = next;
            }
        };
        for (_, op) in &mut self.queue {
            match op {
                Op::Save { path, .. } | Op::Reload { path, .. } | Op::Restore { path, .. } => {
                    follow(path);
                }
                Op::Rename { from, to } => {
                    follow(from);
                    follow(to);
                }
                Op::Open { target, .. } => {
                    follow(&mut target.path);
                    if let Some(file) = &mut target.file {
                        move_entry(file, &from, &to);
                    }
                }
                Op::Delete { file, .. } => {
                    move_entry(file, &from, &to);
                }
                Op::Close { .. } | Op::Flush | Op::Exclusive => {}
            }
        }
        // The file that's opening is among those that are queued.
        for (_, op) in &self.queue {
            if let (Op::Open { generation, target }, Some(pending)) = (op, &mut self.pending_open) {
                if *generation == pending.0 {
                    pending.1 = target.clone();
                }
            }
        }
        let renamed = |mut path: String| {
            follow(&mut path);
            path
        };
        self.trail.moved(renamed);
        let bases = std::mem::take(&mut self.bases).into_iter();
        self.bases = bases.map(|(path, base)| (renamed(path), base)).collect();
        let conflicts = std::mem::take(&mut self.conflicts).into_iter();
        self.conflicts = conflicts
            .map(|(path, conflict)| (renamed(path), conflict))
            .collect();
        let unsaved = std::mem::take(&mut self.unsaved).into_iter();
        self.unsaved = unsaved
            .map(|(path, edits)| (renamed(path), edits))
            .collect();
        if let Some(path) = self.file_path.take() {
            let next = renamed(path.clone());
            let key = self.active_key.take();
            self.active_key = key.map(|key| moved_key(&key, &path, &next).unwrap_or(key));
            self.file_path = Some(next);
        }
        self.events.push(FileEvent::Moved { from, to });
    }

    /// Forgets what's about a file or folder that's gone. Writing it would
    /// bring that back.
    fn removed(&mut self, gone: &str) {
        self.queue.retain(|(_, op)| {
            !matches!(op, Op::Save { path, .. } | Op::Restore { path, .. }
                if is_at_or_below(path, gone))
        });
        self.conflicts.retain(|path, _| !is_at_or_below(path, gone));
        self.unsaved.retain(|path, _| !is_at_or_below(path, gone));
        let open = self.file_path.as_deref();
        if open.is_some_and(|open| is_at_or_below(open, gone)) {
            self.close_file();
        }
    }

    fn opened(&mut self, generation: u64, target: OpenTarget, result: StepResult) {
        if generation != self.generation {
            return;
        }
        if self.file_path.as_ref() == Some(&target.path) && self.reload_blocked() {
            // Typed into the entry that's still open: save that first.
            self.flush_timer();
            self.enqueue(Op::Open { generation, target });
            return;
        }
        self.pending_open = None;
        let content = match result {
            Ok(StepOutput::Text(content)) => content,
            Ok(_) => String::new(),
            Err(error) => {
                self.events.push(FileEvent::OpenFailed {
                    path: target.path,
                    error,
                    file: target.file,
                });
                return;
            }
        };
        self.open_target(target, content);
    }

    /// Takes the place of what's open, unless it's an entry that isn't there.
    fn open_target(&mut self, mut target: OpenTarget, mut content: String) {
        let mut entry = None;
        // Edits that aren't written are what the editor has, not what's on disk: until
        // someone chooses, and when that was done while the file was read.
        let is_other = self.file_path.as_ref() != Some(&target.path);
        let asked = self.conflicts.get(&target.path).map(|conflict| {
            let base = conflict.base.clone();
            (conflict.ours.clone(), base, true)
        });
        let waiting = self.queued_save(&target.path).map(|ours| {
            let base = self.bases.get(&target.path).cloned();
            (ours, base, false)
        });
        let failed = self.unsaved.get(&target.path).map(|edits| {
            let base = edits.base.clone();
            (edits.ours.clone(), base, true)
        });
        let is_failed = is_other && failed.is_some();
        let edits = waiting.or(asked).or(failed).filter(|_| is_other);
        if let Some((ours, ..)) = &edits {
            content = ours.clone();
        }
        if let Some(file) = &mut target.file {
            if let Some(wanted) = &mut file.data_entry {
                *wanted = self.trail.latest(&file.path, wanted);
                match OpenEntry::find(&content, wanted) {
                    Ok(open) => {
                        *wanted = open.entry().clone();
                        file.key = Some(wanted.key(&file.path));
                        entry = Some(open);
                    }
                    Err(problem) => {
                        let name = file.title.as_ref().unwrap_or(&wanted.id);
                        return self.events.push(FileEvent::OpenFailed {
                            error: problem.message(name, &file.path),
                            path: target.path,
                            file: target.file,
                        });
                    }
                }
            }
        }
        if self.file_path.as_ref() != Some(&target.path) || self.content != content {
            // Typed into the previous file while this one was read.
            self.flush_timer();
            let base = match edits {
                Some((_, base, asks)) => {
                    self.save_failed = asks;
                    base.unwrap_or_default()
                }
                None => {
                    self.save_failed = false;
                    content.clone().into()
                }
            };
            self.saved_content = base.text.clone();
            self.bases.insert(target.path.clone(), base);
            self.edits += 1;
        }
        self.file_path = Some(target.path.clone());
        self.active_key = Some(target.key());
        self.entry = entry;
        self.forget_bases();
        self.content = content.clone();
        self.events.push(FileEvent::Opened {
            path: target.path.clone(),
            content: content.clone(),
            file: target.file,
        });
        if is_failed {
            // Perhaps it can be written now.
            self.unsaved.remove(&target.path);
            self.save(target.path, content);
        }
    }

    /// The key says where the entry is, so it changes when the entry moves.
    fn follow_key(&mut self) {
        if let (Some(open), Some(path)) = (&self.entry, &self.file_path) {
            self.active_key = open.found().ok().map(|entry| entry.key(path));
        }
    }

    fn reloaded(&mut self, path: String, edits: u64, result: StepResult) {
        let Ok(StepOutput::Text(content)) = result else {
            // Deleted outside the app; the refreshed sidebar shows it.
            return;
        };
        let current = self.file_path.as_deref() == Some(path.as_str());
        if !current || edits != self.edits || self.reload_blocked() {
            return;
        }
        // What the last save left there is no outside change.
        let is_known = self
            .bases
            .get(&path)
            .is_some_and(|base| base.disk == content);
        if self.content == content {
            self.bases.insert(path, content.into());
        } else if !is_known {
            self.set_content_from_disk(content);
        }
    }

    fn deleted(&mut self, request: RequestId, file: FileEntry, open: bool, result: StepResult) {
        let result = result.map(|_| ());
        let still_open = open && self.goes_with(&file);
        match &result {
            // Edits typed while the delete ran belong to what's deleted.
            Ok(()) if file.data_entry.is_none() => {
                self.removed(file.folder.as_deref().unwrap_or(&file.path));
            }
            Ok(()) if still_open => {
                let document = file.path.as_str();
                self.queue
                    .retain(|(_, op)| !matches!(op, Op::Save { path, .. } if path == document));
                self.close_file();
            }
            Ok(()) => {
                if self.file_path.as_deref() == Some(file.path.as_str()) {
                    // Another entry of the same data document is open.
                    self.reload_from_disk();
                }
            }
            Err(_) if still_open && self.content != self.saved_content => {
                // The delete dropped the pending edit; the file is still
                // here, so save it after all.
                if let Some(path) = self.file_path.clone() {
                    self.save(path, self.content.clone());
                }
            }
            Err(_) => {}
        }
        self.events.push(FileEvent::DeleteFinished {
            request,
            file,
            result,
        });
    }
}
