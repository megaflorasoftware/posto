//! The open file's state machine: the `useCurrentFile` tests, more
//! interleavings, and a randomized run against an in-memory disk.

use posto_backend::save::{merge, merge_over, OnConflict};
use posto_core::FileEntry;
use posto_engine::current_file::{
    CloseOutcome, CurrentFile, FileEvent, RequestId, SaveState, Step, StepKind, StepOutput,
    StepResult,
};
use posto_engine::file_groups::data_group;
use std::collections::BTreeMap;

/// Files in memory, with every step the machine ran.
#[derive(Default)]
struct Disk {
    files: BTreeMap<String, String>,
    log: Vec<StepKind>,
    /// Writes to a path that had no file, which would bring back a renamed
    /// or deleted one.
    resurrections: Vec<String>,
    /// The site formats what's saved.
    formats: bool,
}

impl Disk {
    fn with(files: &[(&str, &str)]) -> Self {
        Self {
            files: files
                .iter()
                .map(|(path, content)| (path.to_string(), content.to_string()))
                .collect(),
            ..Self::default()
        }
    }

    fn run(&mut self, step: &Step) -> StepResult {
        self.log.push(step.kind.clone());
        match &step.kind {
            StepKind::Write {
                path,
                content,
                base,
                on_conflict,
                ..
            } => {
                match (self.files.get(path), base) {
                    (None, _) => self.resurrections.push(path.clone()),
                    (Some(disk), Some(base)) if *disk != base.disk && disk != content => {
                        let merged = match on_conflict {
                            OnConflict::Ask => merge(&base.text, content, disk),
                            OnConflict::KeepOurs => Some(merge_over(&base.text, content, disk)),
                        };
                        let theirs = disk.clone();
                        return Ok(match merged {
                            Some(merged) => {
                                self.files.insert(path.clone(), merged.clone());
                                StepOutput::Merged {
                                    text: merged,
                                    ours: content.clone(),
                                    theirs,
                                }
                            }
                            None => StepOutput::Conflict(disk.clone()),
                        });
                    }
                    _ => {}
                }
                let written = match self.formats {
                    true => content.replace('*', "_"),
                    false => content.clone(),
                };
                self.files.insert(path.clone(), written.clone());
                Ok(match written == *content {
                    true => StepOutput::Done,
                    false => StepOutput::Formatted(written),
                })
            }
            StepKind::Read { path } => self
                .files
                .get(path)
                .cloned()
                .map(StepOutput::Text)
                .ok_or_else(|| format!("missing {path}")),
            StepKind::Rename { from, to } => {
                if self.files.contains_key(to) {
                    return Err("target exists".into());
                }
                let content = self.files.remove(from).ok_or("missing source")?;
                self.files.insert(to.clone(), content);
                Ok(StepOutput::Done)
            }
            StepKind::Delete { file } => self
                .files
                .remove(&file.path)
                .map(|_| StepOutput::Done)
                .ok_or_else(|| "missing".into()),
            StepKind::Restore { path, content, .. } => {
                self.files.insert(path.clone(), content.clone());
                Ok(StepOutput::Text(content.clone()))
            }
            StepKind::Exclusive => Ok(StepOutput::Done),
        }
    }

    fn writes(&self) -> Vec<(String, String)> {
        self.log
            .iter()
            .filter_map(|kind| match kind {
                StepKind::Write { path, content, .. } => Some((path.clone(), content.clone())),
                _ => None,
            })
            .collect()
    }

    fn count(&self, matches: impl Fn(&StepKind) -> bool) -> usize {
        self.log.iter().filter(|kind| matches(kind)).count()
    }
}

/// Runs steps until the machine is idle.
fn settle(file: &mut CurrentFile, disk: &mut Disk) -> Vec<FileEvent> {
    let mut events = Vec::new();
    loop {
        let (mut new, step) = file.poll();
        events.append(&mut new);
        let Some(step) = step else {
            return events;
        };
        let result = disk.run(&step);
        file.finish(step.id, result);
    }
}

/// Takes the next step without running it.
fn hold(file: &mut CurrentFile) -> Step {
    file.next_step().expect("a step to run")
}

fn open(file: &mut CurrentFile, disk: &mut Disk, path: &str) -> Vec<FileEvent> {
    file.open_file(path);
    settle(file, disk)
}

fn close_outcome(events: &[FileEvent], request: RequestId) -> Option<CloseOutcome> {
    events.iter().find_map(|event| match event {
        FileEvent::CloseFinished {
            request: id,
            outcome,
        } if *id == request => Some(*outcome),
        _ => None,
    })
}

fn site() -> Disk {
    Disk::with(&[
        ("/site/old.md", "disk:old"),
        ("/site/next.md", "disk:next"),
        ("/site/post.md", "disk:post"),
    ])
}

#[test]
fn retargets_an_autosave_queued_behind_a_rename() {
    let mut disk = site();
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/site/old.md");

    file.rename_open_file("/site/old.md", "/site/new.md");
    let rename = hold(&mut file);
    let token = file.on_edit("changed".into());
    file.autosave_elapsed(token);
    assert!(file.next_step().is_none(), "the write waits for the rename");

    let result = disk.run(&rename);
    file.finish(rename.id, result);
    let events = settle(&mut file, &mut disk);

    assert_eq!(disk.writes(), [("/site/new.md".into(), "changed".into())]);
    assert!(events.contains(&FileEvent::Saved {
        path: "/site/new.md".into(),
        content: "changed".into()
    }));
    assert!(disk.resurrections.is_empty());
}

#[test]
fn queues_a_rename_behind_an_in_flight_save() {
    let mut disk = site();
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/site/old.md");
    let token = file.on_edit("changed".into());
    file.autosave_elapsed(token);
    let write = hold(&mut file);
    assert_eq!(
        write.kind,
        StepKind::Write {
            path: "/site/old.md".into(),
            content: "changed".into(),
            base: Some("disk:old".into()),
            entry: None,
            on_conflict: OnConflict::Ask,
        }
    );

    file.rename_open_file("/site/old.md", "/site/new.md");
    assert!(file.next_step().is_none());
    let result = disk.run(&write);
    file.finish(write.id, result);
    settle(&mut file, &mut disk);

    assert_eq!(
        disk.count(|kind| matches!(kind, StepKind::Rename { .. })),
        1
    );
    assert_eq!(file.file_path(), Some("/site/new.md"));
    assert_eq!(file.active_key(), Some("/site/new.md"));
    assert_eq!(disk.files["/site/new.md"], "changed");
}

#[test]
fn flushes_pending_edits_to_the_old_file_before_opening_another() {
    let mut disk = site();
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/site/old.md");
    file.on_edit("changed".into());

    open(&mut file, &mut disk, "/site/next.md");

    let tail: Vec<_> = disk.log[disk.log.len() - 2..].to_vec();
    assert_eq!(
        tail,
        [
            StepKind::Write {
                path: "/site/old.md".into(),
                content: "changed".into(),
                base: Some("disk:old".into()),
                entry: None,
                on_conflict: OnConflict::Ask,
            },
            StepKind::Read {
                path: "/site/next.md".into()
            },
        ]
    );
    assert_eq!(file.file_path(), Some("/site/next.md"));
    assert_eq!(file.content(), "disk:next");
}

#[test]
fn an_immediate_flush_writes_the_latest_edit() {
    let mut disk = site();
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/site/post.md");

    file.on_edit("first".into());
    file.on_edit("latest form edit".into());
    let flush = file.flush_pending_save();
    let events = settle(&mut file, &mut disk);

    assert_eq!(
        disk.writes(),
        [("/site/post.md".into(), "latest form edit".into())]
    );
    assert!(events.contains(&FileEvent::Flushed { request: flush }));
    assert_eq!(file.save_state(), SaveState::Saved);
}

#[test]
fn clearing_a_pending_save_keeps_a_deleted_or_reverted_file_from_being_rewritten() {
    let mut disk = site();
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/site/post.md");
    let token = file.on_edit("changed".into());
    file.clear_pending_save();
    file.autosave_elapsed(token);
    settle(&mut file, &mut disk);
    assert!(disk.writes().is_empty());
    assert!(!file.has_pending_save());
}

#[test]
fn a_stale_autosave_timer_is_ignored() {
    let mut disk = site();
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/site/post.md");
    let first = file.on_edit("one".into());
    let second = file.on_edit("two".into());
    file.autosave_elapsed(first);
    assert!(file.next_step().is_none());
    file.autosave_elapsed(second);
    settle(&mut file, &mut disk);
    assert_eq!(disk.writes(), [("/site/post.md".into(), "two".into())]);
}

#[test]
fn reloading_does_not_clobber_a_pending_edit() {
    let mut disk = site();
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/site/post.md");
    file.on_edit("local edit".into());

    file.reload_from_disk();
    settle(&mut file, &mut disk);

    assert_eq!(disk.count(|kind| matches!(kind, StepKind::Read { .. })), 1);
    assert_eq!(file.content(), "local edit");
}

#[test]
fn reloading_does_not_clobber_a_failed_save() {
    let mut disk = site();
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/site/post.md");
    let token = file.on_edit("unsaved".into());
    file.autosave_elapsed(token);
    let write = hold(&mut file);
    file.finish(write.id, Err("disk full".into()));
    disk.files.insert("/site/post.md".into(), "pulled".into());
    file.reload_from_disk();
    settle(&mut file, &mut disk);
    assert_eq!(file.content(), "unsaved");
}

#[test]
fn reloading_replaces_clean_content_after_queued_saves() {
    let mut disk = site();
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/site/post.md");
    let token = file.on_edit("ours".into());
    file.autosave_elapsed(token);
    let write = hold(&mut file);
    let result = disk.run(&write);
    file.finish(write.id, result);

    disk.files.insert("/site/post.md".into(), "theirs".into());
    file.reload_from_disk();
    let events = settle(&mut file, &mut disk);
    assert_eq!(file.content(), "theirs");
    assert!(events.contains(&FileEvent::Reloaded {
        path: "/site/post.md".into(),
        content: "theirs".into()
    }));
    assert!(!file.has_unsaved_changes());
}

#[test]
fn the_editor_keeps_its_text_when_a_save_formats_it() {
    let mut disk = site();
    disk.formats = true;
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/site/post.md");
    for text in ["some *text*", "some *more* text"] {
        edit_after_pause(&mut file, text.into());
        let mut events = settle(&mut file, &mut disk);
        let written = text.replace('*', "_");
        assert_eq!(disk.files["/site/post.md"], written);
        assert!(events.contains(&FileEvent::Saved {
            path: "/site/post.md".into(),
            content: written
        }));
        // The watcher tells of the save.
        file.reload_from_disk();
        events.extend(settle(&mut file, &mut disk));
        let replaced = |event: &FileEvent| matches!(event, FileEvent::Reloaded { .. });
        assert!(!events.iter().any(replaced), "the caret would be lost");
        assert_eq!(file.content(), text);
        assert_eq!(file.save_state(), SaveState::Saved);
        assert!(!file.has_unsaved_changes());
    }
    // A change from elsewhere still arrives.
    disk.files.insert("/site/post.md".into(), "theirs".into());
    file.reload_from_disk();
    settle(&mut file, &mut disk);
    assert_eq!(file.content(), "theirs");
}

#[test]
fn a_formatted_file_opens_as_it_was_written() {
    let mut disk = site();
    disk.formats = true;
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/site/post.md");
    edit_after_pause(&mut file, "some *text*".into());
    file.close_file_after_save();
    settle(&mut file, &mut disk);
    open(&mut file, &mut disk, "/site/post.md");
    assert_eq!(file.content(), "some _text_");
}

#[test]
fn a_reload_read_before_a_save_finished_waits_for_it() {
    let mut disk = site();
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/site/post.md");
    let token = file.on_edit("ours".into());
    file.autosave_elapsed(token);
    let write = hold(&mut file);
    // The watcher reports a change while our write is still running. The
    // reload is refused: the content isn't saved yet.
    file.reload_from_disk();
    let result = disk.run(&write);
    file.finish(write.id, result);
    settle(&mut file, &mut disk);
    assert_eq!(file.content(), "ours");
    assert_eq!(disk.files["/site/post.md"], "ours");
}

#[test]
fn a_reload_is_dropped_when_typing_happens_while_it_reads() {
    let mut disk = site();
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/site/post.md");
    disk.files.insert("/site/post.md".into(), "theirs".into());
    file.reload_from_disk();
    let read = hold(&mut file);
    let token = file.on_edit("typed".into());
    let result = disk.run(&read);
    file.finish(read.id, result);
    file.autosave_elapsed(token);
    let events = settle(&mut file, &mut disk);
    assert_eq!(file.content(), "typed");
    // The same line changed on both sides, so the user is asked.
    assert_eq!(disk.files["/site/post.md"], "theirs");
    assert!(events.contains(&FileEvent::SaveConflict {
        path: "/site/post.md".into()
    }));
}

#[test]
fn a_failed_template_rename_leaves_later_autosaves_on_the_original_path() {
    let mut disk = site();
    disk.files.insert("/site/taken.md".into(), "other".into());
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/site/old.md");

    let rename = file.rename_open_file("/site/old.md", "/site/taken.md");
    let events = settle(&mut file, &mut disk);
    assert!(events.iter().any(|event| matches!(
        event,
        FileEvent::RenameFinished { request, result: Err(_), .. } if *request == rename
    )));
    assert_eq!(file.file_path(), Some("/site/old.md"));

    let token = file.on_edit("still here".into());
    file.autosave_elapsed(token);
    settle(&mut file, &mut disk);
    assert_eq!(
        disk.writes().last(),
        Some(&("/site/old.md".into(), "still here".into()))
    );
    assert_eq!(disk.files["/site/taken.md"], "other");
}

#[test]
fn closing_after_save_writes_pending_edits_before_closing() {
    let mut disk = site();
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/site/post.md");
    file.on_edit("changed".into());

    let close = file.close_file_after_save();
    let events = settle(&mut file, &mut disk);

    assert_eq!(close_outcome(&events, close), Some(CloseOutcome::Closed));
    assert_eq!(disk.writes(), [("/site/post.md".into(), "changed".into())]);
    assert_eq!(file.file_path(), None);
}

#[test]
fn closing_keeps_a_file_open_when_its_last_write_failed() {
    let mut disk = site();
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/site/post.md");
    file.on_edit("changed".into());

    let close = file.close_file_after_save();
    let write = hold(&mut file);
    file.finish(write.id, Err("disk full".into()));
    let events = settle(&mut file, &mut disk);

    assert_eq!(close_outcome(&events, close), Some(CloseOutcome::Unsaved));
    assert_eq!(file.file_path(), Some("/site/post.md"));
    assert_eq!(file.save_state(), SaveState::Error);
}

#[test]
fn closing_yields_to_a_file_opened_while_its_save_was_in_flight() {
    let mut disk = site();
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/site/old.md");
    file.on_edit("changed".into());

    let close = file.close_file_after_save();
    let write = hold(&mut file);
    file.open_file("/site/next.md");
    let result = disk.run(&write);
    file.finish(write.id, result);
    let events = settle(&mut file, &mut disk);

    assert_eq!(
        close_outcome(&events, close),
        Some(CloseOutcome::Superseded)
    );
    assert_eq!(file.file_path(), Some("/site/next.md"));
    assert_eq!(disk.files["/site/old.md"], "changed");
}

#[test]
fn closing_still_closes_a_file_renamed_while_it_waited() {
    let mut disk = site();
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/site/old.md");

    file.rename_open_file("/site/old.md", "/site/new.md");
    let rename = hold(&mut file);
    let close = file.close_file_after_save();
    let result = disk.run(&rename);
    file.finish(rename.id, result);
    let events = settle(&mut file, &mut disk);

    assert_eq!(close_outcome(&events, close), Some(CloseOutcome::Closed));
    assert_eq!(file.file_path(), None);
}

#[test]
fn closing_saves_what_was_typed_while_it_waited() {
    let mut disk = site();
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/site/post.md");
    file.on_edit("first".into());
    let close = file.close_file_after_save();
    let write = hold(&mut file);
    let token = file.on_edit("second".into());
    let result = disk.run(&write);
    file.finish(write.id, result);
    let events = settle(&mut file, &mut disk);
    // The timer for the second edit never ran out; closing saved it anyway.
    file.autosave_elapsed(token);
    settle(&mut file, &mut disk);

    assert_eq!(close_outcome(&events, close), Some(CloseOutcome::Closed));
    assert_eq!(
        disk.writes(),
        [
            ("/site/post.md".into(), "first".into()),
            ("/site/post.md".into(), "second".into())
        ]
    );
}

#[test]
fn a_stale_open_never_wins() {
    let mut disk = site();
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/site/post.md");

    file.open_file("/site/old.md");
    let slow = hold(&mut file);
    file.open_file("/site/next.md");
    let result = disk.run(&slow);
    file.finish(slow.id, result);
    let events = settle(&mut file, &mut disk);

    assert_eq!(file.file_path(), Some("/site/next.md"));
    let opened: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            FileEvent::Opened { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(opened, ["/site/next.md"]);
}

#[test]
fn an_open_replaced_by_a_close_or_a_return_to_the_open_file_never_shows() {
    let mut disk = site();
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/site/post.md");

    file.open_file("/site/old.md");
    let slow = hold(&mut file);
    file.open_file("/site/post.md");
    let result = disk.run(&slow);
    file.finish(slow.id, result);
    let events = settle(&mut file, &mut disk);
    assert_eq!(file.file_path(), Some("/site/post.md"));
    assert!(events.is_empty());

    file.open_file("/site/old.md");
    let slow = hold(&mut file);
    file.close_file();
    let result = disk.run(&slow);
    file.finish(slow.id, result);
    settle(&mut file, &mut disk);
    assert_eq!(file.file_path(), None);
}

#[test]
fn opening_the_open_file_again_does_nothing() {
    let mut disk = site();
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/site/post.md");
    file.on_edit("typing".into());
    let events = open(&mut file, &mut disk, "/site/post.md");
    assert!(events.is_empty());
    assert!(file.has_pending_save());
}

#[test]
fn typing_while_another_file_opens_is_saved_to_the_file_typed_in() {
    let mut disk = site();
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/site/old.md");

    file.open_file("/site/next.md");
    let read = hold(&mut file);
    let token = file.on_edit("typed into old".into());
    let result = disk.run(&read);
    file.finish(read.id, result);
    // The old timer runs out after the switch; it must not write anything.
    file.autosave_elapsed(token);
    settle(&mut file, &mut disk);

    assert_eq!(disk.files["/site/old.md"], "typed into old");
    assert_eq!(disk.files["/site/next.md"], "disk:next");
    assert_eq!(file.content(), "disk:next");
}

#[test]
fn a_failed_open_keeps_the_previous_file() {
    let mut disk = site();
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/site/post.md");
    let events = open(&mut file, &mut disk, "/site/missing.md");
    assert!(
        matches!(&events[..], [FileEvent::OpenFailed { path, .. }] if path == "/site/missing.md")
    );
    assert_eq!(file.file_path(), Some("/site/post.md"));
    assert!(!file.is_opening());
}

const AUTHORS: &str = r#"[{"id": "ada"}, {"id": "bob"}]"#;

fn data_entry(content: &str, id: &str) -> FileEntry {
    let collection = serde_json::from_value(serde_json::json!({
        "name": "authors", "type": "collection", "path": "data",
        "dataFile": {"format": "json", "path": "data/authors.json"}, "fields": []
    }))
    .expect("collection");
    let group = data_group("/site", &collection, content).expect("group");
    let mut files = group.files.into_iter();
    files.find(|file| file.name == id).expect("an entry")
}

#[test]
fn switching_between_entries_of_one_document_saves_without_rereading() {
    let mut disk = Disk::with(&[("/site/data/authors.json", AUTHORS)]);
    let mut file = CurrentFile::new();
    file.open_file(data_entry(AUTHORS, "ada"));
    settle(&mut file, &mut disk);
    let edited = AUTHORS.replace("\"ada\"", "\"ada\", \"n\": 1");
    file.on_edit(edited.clone());

    file.open_file(data_entry(AUTHORS, "bob"));
    let events = settle(&mut file, &mut disk);

    assert_eq!(disk.count(|kind| matches!(kind, StepKind::Read { .. })), 1);
    assert_eq!(disk.files["/site/data/authors.json"], edited);
    assert_eq!(
        file.data_entry().map(|entry| entry.id.as_str()),
        Some("bob")
    );
    assert!(matches!(&events[..], [.., FileEvent::Opened { content, .. }] if *content == edited));
}

#[test]
fn deleting_the_open_file_drops_its_edits_and_closes_it() {
    let mut disk = site();
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/site/post.md");
    file.on_edit("doomed".into());
    let post = FileEntry {
        name: "post.md".into(),
        path: "/site/post.md".into(),
        ..FileEntry::default()
    };
    file.delete_file(post);
    let delete = hold(&mut file);
    // Typed while the delete ran, and the timer ran out.
    let token = file.on_edit("still doomed".into());
    file.autosave_elapsed(token);
    let result = disk.run(&delete);
    file.finish(delete.id, result);
    settle(&mut file, &mut disk);

    assert!(disk.writes().is_empty());
    assert!(!disk.files.contains_key("/site/post.md"));
    assert_eq!(file.file_path(), None);
}

#[test]
fn a_failed_delete_saves_the_edit_it_dropped() {
    let mut disk = site();
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/site/post.md");
    file.on_edit("keep me".into());
    let post = FileEntry {
        name: "post.md".into(),
        path: "/site/post.md".into(),
        ..FileEntry::default()
    };
    file.delete_file(post);
    let delete = hold(&mut file);
    file.finish(delete.id, Err("permission denied".into()));
    settle(&mut file, &mut disk);
    assert_eq!(disk.files["/site/post.md"], "keep me");
    assert_eq!(file.file_path(), Some("/site/post.md"));
}

#[test]
fn deleting_another_entry_of_the_open_document_reloads_it() {
    let mut disk = Disk::with(&[("/site/data/authors.json", AUTHORS)]);
    let mut file = CurrentFile::new();
    file.open_file(data_entry(AUTHORS, "bob"));
    settle(&mut file, &mut disk);
    assert_eq!(file.active_key(), Some("/site/data/authors.json#authors:1"));
    file.delete_file(data_entry(AUTHORS, "ada"));
    let delete = hold(&mut file);
    let left = r#"[{"id": "bob"}]"#;
    disk.files
        .insert("/site/data/authors.json".into(), left.into());
    file.finish(delete.id, Ok(StepOutput::Done));
    settle(&mut file, &mut disk);
    assert_eq!(file.content(), left);
    assert_eq!(file.active_key(), Some("/site/data/authors.json#authors:0"));
}

#[test]
fn exclusive_work_waits_for_queued_saves_and_holds_later_ones() {
    let mut disk = site();
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/site/post.md");
    file.on_edit("before".into());
    file.flush_pending_save();
    let exclusive = file.run_exclusive();
    let write = hold(&mut file);
    assert!(matches!(write.kind, StepKind::Write { .. }));
    let result = disk.run(&write);
    file.finish(write.id, result);
    let step = hold(&mut file);
    assert_eq!(step.id, exclusive);
    assert_eq!(step.kind, StepKind::Exclusive);
    let token = file.on_edit("after".into());
    file.autosave_elapsed(token);
    assert!(file.next_step().is_none());
    file.finish(step.id, Ok(StepOutput::Done));
    settle(&mut file, &mut disk);
    assert_eq!(disk.files["/site/post.md"], "after");
}

#[test]
fn save_state_follows_the_edits() {
    let mut disk = site();
    let mut file = CurrentFile::new();
    assert_eq!(file.save_state(), SaveState::Saved);
    open(&mut file, &mut disk, "/site/post.md");
    let token = file.on_edit("a".into());
    assert_eq!(file.save_state(), SaveState::Saving);
    file.autosave_elapsed(token);
    let write = hold(&mut file);
    assert_eq!(file.save_state(), SaveState::Saving);
    file.finish(write.id, Err("disk full".into()));
    assert_eq!(file.save_state(), SaveState::Error);
    let token = file.on_edit("b".into());
    file.autosave_elapsed(token);
    settle(&mut file, &mut disk);
    assert_eq!(file.save_state(), SaveState::Saved);
}

#[test]
fn results_for_other_steps_are_ignored() {
    let mut disk = site();
    let mut file = CurrentFile::new();
    file.open_file("/site/post.md");
    let read = hold(&mut file);
    file.finish(read.id, disk.run(&read));
    file.finish(read.id, Ok(StepOutput::Text("again".into())));
    assert_eq!(file.content(), "disk:post");
}

#[test]
fn runs_steps_on_real_files() {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path().to_string_lossy().into_owned();
    let old = format!("{root}/old.md");
    let new = format!("{root}/new.md");
    std::fs::write(&old, "---\ntitle: Old\n---\n").expect("seed file");

    let mut file = CurrentFile::new();
    file.open_file(old.as_str());
    let events = file.run_until_idle();
    assert!(matches!(&events[..], [FileEvent::Opened { content, .. }] if content.contains("Old")));

    file.rename_open_file(&old, &new);
    let token = file.on_edit("---\ntitle: New\n---\n".into());
    file.autosave_elapsed(token);
    file.run_until_idle();
    assert!(!std::path::Path::new(&old).exists());
    assert_eq!(
        std::fs::read_to_string(&new).expect("renamed file"),
        "---\ntitle: New\n---\n"
    );

    let close = file.close_file_after_save();
    let events = file.run_until_idle();
    assert_eq!(close_outcome(&events, close), Some(CloseOutcome::Closed));
}

const POST: &str = "title: One\ndate: today\n\nFirst.\n\nSecond.\n\nThird.\n";

fn edit_after_pause(file: &mut CurrentFile, content: String) {
    let token = file.on_edit(content);
    file.autosave_elapsed(token);
}

#[test]
fn a_pull_during_typing_is_kept_and_shown() {
    let mut disk = Disk::with(&[("/s/post.md", POST)]);
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/s/post.md");
    let token = file.on_edit(POST.replace("One", "Two"));
    let pulled = POST.replace("Third.", "Pulled.");
    disk.files.insert("/s/post.md".into(), pulled.clone());
    // Refused, because of the edit.
    file.reload_from_disk();
    file.autosave_elapsed(token);
    let events = settle(&mut file, &mut disk);

    let both = pulled.replace("One", "Two");
    assert_eq!(disk.files["/s/post.md"], both);
    assert_eq!(file.content(), both);
    assert_eq!(file.save_state(), SaveState::Saved);
    assert!(events.contains(&FileEvent::Reloaded {
        path: "/s/post.md".into(),
        content: both
    }));
}

#[test]
fn typing_on_while_a_save_merges_loses_neither_side() {
    let mut disk = Disk::with(&[("/s/post.md", POST)]);
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/s/post.md");
    disk.files
        .insert("/s/post.md".into(), POST.replace("Third.", "Pulled."));
    edit_after_pause(&mut file, POST.replace("One", "Two"));
    let write = hold(&mut file);
    let result = disk.run(&write);
    let token = file.on_edit(POST.replace("One", "Two and more"));
    file.finish(write.id, result);
    assert_eq!(file.content(), POST.replace("One", "Two and more"));
    file.autosave_elapsed(token);
    settle(&mut file, &mut disk);

    let both = POST
        .replace("One", "Two and more")
        .replace("Third.", "Pulled.");
    assert_eq!(disk.files["/s/post.md"], both);
    assert_eq!(file.content(), both);
    assert_eq!(file.save_state(), SaveState::Saved);
}

#[test]
fn changes_to_the_same_line_wait_for_an_answer() {
    for keep_ours in [true, false] {
        let mut disk = Disk::with(&[("/s/post.md", POST)]);
        let mut file = CurrentFile::new();
        open(&mut file, &mut disk, "/s/post.md");
        let theirs = POST.replace("One", "Theirs");
        disk.files.insert("/s/post.md".into(), theirs.clone());
        edit_after_pause(&mut file, POST.replace("One", "Ours"));
        let asked = FileEvent::SaveConflict {
            path: "/s/post.md".into(),
        };
        assert!(settle(&mut file, &mut disk).contains(&asked));
        assert_eq!(disk.files["/s/post.md"], theirs);
        assert_eq!(file.save_state(), SaveState::Error);

        // Typing on tries again without asking again.
        let ours = POST.replace("One", "Ours, longer");
        edit_after_pause(&mut file, ours.clone());
        assert!(!settle(&mut file, &mut disk).contains(&asked));
        assert_eq!(disk.files["/s/post.md"], theirs);

        file.resolve_conflict("/s/post.md", keep_ours);
        settle(&mut file, &mut disk);
        let chosen = if keep_ours { ours } else { theirs };
        assert_eq!(disk.files["/s/post.md"], chosen);
        assert_eq!(file.content(), chosen);
        assert_eq!(file.save_state(), SaveState::Saved);
    }
}

#[test]
fn a_conflict_in_a_file_already_left_can_still_be_settled() {
    let mut disk = Disk::with(&[("/s/post.md", POST), ("/s/other.md", "other")]);
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/s/post.md");
    disk.files
        .insert("/s/post.md".into(), POST.replace("One", "Theirs"));
    let ours = POST.replace("One", "Ours");
    file.on_edit(ours.clone());
    open(&mut file, &mut disk, "/s/other.md");
    assert_eq!(file.file_path(), Some("/s/other.md"));
    file.resolve_conflict("/s/post.md", true);
    settle(&mut file, &mut disk);
    assert_eq!(disk.files["/s/post.md"], ours);
    assert_eq!(file.content(), "other");
}

/// A file whose save is running, and that's changed in the same line elsewhere.
fn disputed() -> (Disk, CurrentFile) {
    let mut disk = Disk::with(&[("/s/post.md", POST), ("/s/other.md", "other")]);
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/s/post.md");
    let theirs = POST.replace("One", "Theirs");
    disk.files.insert("/s/post.md".into(), theirs);
    edit_after_pause(&mut file, POST.replace("One", "Ours"));
    (disk, file)
}

#[test]
fn a_question_can_be_answered_after_a_rename() {
    for keep_ours in [true, false] {
        let (mut disk, mut file) = disputed();
        file.rename_open_file("/s/post.md", "/s/new.md");
        let asked = FileEvent::SaveConflict {
            path: "/s/post.md".into(),
        };
        assert!(settle(&mut file, &mut disk).contains(&asked));
        assert_eq!(file.file_path(), Some("/s/new.md"));
        let theirs = disk.files["/s/new.md"].clone();
        file.resolve_conflict("/s/post.md", keep_ours);
        settle(&mut file, &mut disk);
        let chosen = match keep_ours {
            true => POST.replace("One", "Ours"),
            false => theirs,
        };
        assert_eq!(disk.files["/s/new.md"], chosen);
        assert_eq!(file.save_state(), SaveState::Saved);
    }
}

#[test]
fn an_answer_while_a_newer_save_runs_is_for_that() {
    let (mut disk, mut file) = disputed();
    let first = hold(&mut file);
    file.open_file("/s/other.md");
    let latest = POST.replace("One", "Ours, longer");
    file.on_edit(latest.clone());
    file.open_file("/s/other.md");
    file.flush_pending_save();
    let result = disk.run(&first);
    file.finish(first.id, result);
    let second = loop {
        let step = file.next_step().unwrap();
        if matches!(&step.kind, StepKind::Write { content, .. } if *content == latest) {
            break step;
        }
        let result = disk.run(&step);
        file.finish(step.id, result);
    };
    file.take_events();
    file.resolve_conflict("/s/post.md", true);
    let result = disk.run(&second);
    file.finish(second.id, result);
    let events = settle(&mut file, &mut disk);
    let asks = |event: &FileEvent| matches!(event, FileEvent::SaveConflict { .. });
    assert!(!events.iter().any(asks), "it has been answered");
    assert_eq!(disk.files["/s/post.md"], latest);
}

#[test]
fn going_back_to_a_file_with_a_question_shows_the_edits() {
    for keep_ours in [true, false] {
        let (mut disk, mut file) = disputed();
        open(&mut file, &mut disk, "/s/other.md");
        open(&mut file, &mut disk, "/s/post.md");
        let ours = POST.replace("One", "Ours");
        assert_eq!(file.content(), ours);
        assert_eq!(file.unwritten()[0].content, ours);
        file.resolve_conflict("/s/post.md", keep_ours);
        settle(&mut file, &mut disk);
        let chosen = match keep_ours {
            true => ours,
            false => POST.replace("One", "Theirs"),
        };
        assert_eq!(disk.files["/s/post.md"], chosen);
        assert_eq!(file.content(), chosen);
    }
}

/// With one that runs, and more that wait for it.
#[test]
fn the_version_on_disk_stays_whatever_was_to_be_saved() {
    for writes_anyway in [false, true] {
        let (mut disk, mut file) = disputed();
        let first = hold(&mut file);
        for more in ["Ours 1", "Ours 2", "Ours 3"] {
            edit_after_pause(&mut file, POST.replace("One", more));
        }
        let result = disk.run(&first);
        file.finish(first.id, result);
        let second = hold(&mut file);
        file.take_events();
        file.resolve_conflict("/s/post.md", false);
        if writes_anyway {
            disk.files.insert("/s/post.md".into(), POST.into());
        }
        let result = disk.run(&second);
        file.finish(second.id, result);
        let events = settle(&mut file, &mut disk);
        let asks = |event: &FileEvent| matches!(event, FileEvent::SaveConflict { .. });
        assert!(!events.iter().any(asks), "it has been answered");
        // What the save that ran found there.
        let theirs = match writes_anyway {
            true => POST.to_string(),
            false => POST.replace("One", "Theirs"),
        };
        assert_eq!(disk.files["/s/post.md"], theirs);
        assert_eq!(file.content(), theirs);
        assert_eq!(file.save_state(), SaveState::Saved);
    }
}

#[test]
fn an_answer_while_the_file_is_read_again_keeps_both() {
    let (mut disk, mut file) = disputed();
    open(&mut file, &mut disk, "/s/other.md");
    let theirs = POST.replace("One", "Theirs").replace("Third.", "Pulled.");
    disk.files.insert("/s/post.md".into(), theirs);
    file.open_file("/s/post.md");
    let read = hold(&mut file);
    file.resolve_conflict("/s/post.md", true);
    let result = disk.run(&read);
    file.finish(read.id, result);
    settle(&mut file, &mut disk);
    let both = POST.replace("One", "Ours").replace("Third.", "Pulled.");
    assert_eq!(disk.files["/s/post.md"], both);
    assert_eq!(file.content(), both);
    assert_eq!(file.save_state(), SaveState::Saved);
}

/// It changed again, so that the save that's given up kept that too.
#[test]
fn a_newer_version_on_disk_is_what_comes_back() {
    let (mut disk, mut file) = disputed();
    settle(&mut file, &mut disk);
    edit_after_pause(&mut file, POST.replace("One", "Ours, longer"));
    let save = hold(&mut file);
    let newer = POST.replace("Third.", "Pulled.");
    disk.files.insert("/s/post.md".into(), newer.clone());
    let result = disk.run(&save);
    file.resolve_conflict("/s/post.md", false);
    file.finish(save.id, result);
    settle(&mut file, &mut disk);
    assert_eq!(disk.files["/s/post.md"], newer);
    assert_eq!(file.content(), newer);
}

#[test]
fn edits_that_cannot_be_written_are_kept_for_a_file_that_is_not_open() {
    let (mut disk, mut file) = disputed();
    open(&mut file, &mut disk, "/s/other.md");
    file.resolve_conflict("/s/post.md", true);
    let save = hold(&mut file);
    file.finish(save.id, Err("read-only".into()));
    settle(&mut file, &mut disk);
    let ours = POST.replace("One", "Ours");
    let left = file.unwritten();
    assert_eq!((left.len(), &left[0].content), (1, &ours));
    // It's tried again, and still can't be.
    file.flush_pending_save();
    let save = hold(&mut file);
    file.finish(save.id, Err("read-only".into()));
    settle(&mut file, &mut disk);
    assert_eq!(file.unwritten().len(), 1);
    // Back in the editor, and written now that it's possible.
    disk.files.insert("/s/post.md".into(), POST.into());
    open(&mut file, &mut disk, "/s/post.md");
    assert_eq!(file.content(), ours);
    assert_eq!(disk.files["/s/post.md"], ours);
    assert_eq!(file.unwritten(), []);
}

/// The question is about the first of two saves, and the second one fails.
#[test]
fn a_question_is_about_the_last_version() {
    let (mut disk, mut file) = disputed();
    let first = hold(&mut file);
    let latest = POST
        .replace("One", "Ours")
        .replace("Third.", "Third, typed.");
    edit_after_pause(&mut file, latest.clone());
    file.open_file("/s/other.md");
    let result = disk.run(&first);
    file.finish(first.id, result);
    let second = hold(&mut file);
    file.finish(second.id, Err("not UTF-8".into()));
    settle(&mut file, &mut disk);
    assert_eq!(file.file_path(), Some("/s/other.md"));
    assert_eq!(file.unwritten()[0].content, latest);
    file.resolve_conflict("/s/post.md", true);
    settle(&mut file, &mut disk);
    assert_eq!(disk.files["/s/post.md"], latest);
}

/// "Use version on disk" while a save runs, and then the file is deleted.
#[test]
fn a_deleted_file_is_not_put_back() {
    let (mut disk, mut file) = disputed();
    settle(&mut file, &mut disk);
    edit_after_pause(&mut file, POST.replace("One", "Ours, longer"));
    let save = hold(&mut file);
    disk.files.insert("/s/post.md".into(), POST.into());
    let result = disk.run(&save);
    file.resolve_conflict("/s/post.md", false);
    file.delete_file(FileEntry {
        path: "/s/post.md".into(),
        ..Default::default()
    });
    file.finish(save.id, result);
    settle(&mut file, &mut disk);
    assert!(!disk.files.contains_key("/s/post.md"));
}

#[test]
fn discarded_edits_stay_away() {
    let (mut disk, mut file) = disputed();
    settle(&mut file, &mut disk);
    file.close_file();
    assert_eq!(file.unwritten(), []);
    file.resolve_conflict("/s/post.md", true);
    settle(&mut file, &mut disk);
    assert_eq!(disk.files["/s/post.md"], POST.replace("One", "Theirs"));
}

#[test]
fn taking_a_revert_shows_it() {
    let mut disk = Disk::with(&[("/s/post.md", POST)]);
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/s/post.md");
    edit_after_pause(&mut file, POST.replace("One", "Two"));
    settle(&mut file, &mut disk);
    disk.files.insert("/s/post.md".into(), POST.into());
    file.set_content_from_disk(POST.into());
    assert!(settle(&mut file, &mut disk).contains(&FileEvent::Reloaded {
        path: "/s/post.md".into(),
        content: POST.into()
    }));
}

#[test]
fn quitting_saves_over_the_text_each_edit_was_made_from() {
    let mut disk = Disk::with(&[("/s/post.md", "0")]);
    let mut file = CurrentFile::new();
    open(&mut file, &mut disk, "/s/post.md");
    edit_after_pause(&mut file, "1".into());
    hold(&mut file);
    file.on_edit("2".into());
    let writes = file.unwritten();
    let bases: Vec<_> = writes
        .iter()
        .map(|write| {
            let base = write.base.as_ref().map(|base| base.text.as_str());
            (base, write.content.as_str())
        })
        .collect();
    assert_eq!(bases, [(Some("0"), "1"), (Some("1"), "2")]);
}

/// A small deterministic generator, so failures reproduce.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self, bound: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) % bound as u64) as usize
    }
}

/// Checks events from the randomized run as they come.
fn track(events: &[FileEvent], disk: &Disk, last_edit: &mut BTreeMap<char, String>, seed: u64) {
    for event in events {
        match event {
            FileEvent::Saved { path, content } => {
                // A later step may have moved the file on already.
                if let Some(on_disk) = disk.files.get(path) {
                    assert_eq!(
                        on_disk.chars().next(),
                        content.chars().next(),
                        "seed {seed}: saved to the right file"
                    );
                }
            }
            FileEvent::Opened { content, .. } => {
                // Reopening reads every edit back.
                let Some(identity) = content.chars().next() else {
                    continue;
                };
                if let Some(last) = last_edit.get(&identity) {
                    assert_eq!(last, content, "seed {seed}: reopened {identity}");
                }
                last_edit.insert(identity, content.clone());
            }
            _ => {}
        }
    }
}

/// Random edits, timers, opens, renames, reloads, closes and step results.
/// Every file's content starts with its identity; whatever happens, a write
/// must go to the file it was typed into, never recreate a moved file, and
/// the last edit to each file must end up on disk.
#[test]
fn random_interleavings_never_lose_or_misdirect_typing() {
    for seed in 0..500 {
        let mut rng = Lcg(seed);
        let mut disk = Disk::with(&[("/s/a.md", "a:0"), ("/s/b.md", "b:0"), ("/s/c.md", "c:0")]);
        let mut file = CurrentFile::new();
        let mut tokens = Vec::new();
        let mut held: Option<Step> = None;
        // The last edit, per identity.
        let mut last_edit: BTreeMap<char, String> = BTreeMap::new();
        let mut counter = 0;
        let mut renames = 0;

        for _ in 0..80 {
            match rng.next(10) {
                0 | 1 => {
                    let open = file
                        .content()
                        .chars()
                        .next()
                        .filter(|_| file.file_path().is_some());
                    if let Some(identity) = open {
                        counter += 1;
                        let content = format!("{identity}:{counter}");
                        tokens.push(file.on_edit(content.clone()));
                        last_edit.insert(identity, content);
                    }
                }
                2 => {
                    if !tokens.is_empty() {
                        let index = rng.next(tokens.len());
                        let token = tokens.remove(index);
                        file.autosave_elapsed(token);
                    }
                }
                3 => {
                    let paths: Vec<String> = disk.files.keys().cloned().collect();
                    let path = &paths[rng.next(paths.len())];
                    file.open_file(path.as_str());
                }
                4 => {
                    if let Some(path) = file.file_path().map(str::to_string) {
                        renames += 1;
                        file.rename_open_file(&path, &format!("/s/r{renames}.md"));
                    }
                }
                5 => file.reload_from_disk(),
                6 => {
                    file.close_file_after_save();
                }
                7 => {
                    file.flush_pending_save();
                }
                _ => {
                    if held.is_none() {
                        held = file.next_step();
                    } else if let Some(step) = held.take() {
                        let result = disk.run(&step);
                        file.finish(step.id, result);
                    }
                }
            }
            let events = file.take_events();
            track(&events, &disk, &mut last_edit, seed);
            for (path, content) in &disk.files {
                let name = path.trim_start_matches("/s/");
                let identity = content.chars().next();
                if let Some(original) = name.chars().next().filter(|c| "abc".contains(*c)) {
                    assert_eq!(
                        identity,
                        Some(original),
                        "seed {seed}: {path} holds {content}"
                    );
                }
            }
        }
        if let Some(step) = held.take() {
            let result = disk.run(&step);
            file.finish(step.id, result);
        }
        file.flush_pending_save();
        let events = settle(&mut file, &mut disk);
        track(&events, &disk, &mut last_edit, seed);

        assert!(
            disk.resurrections.is_empty(),
            "seed {seed}: wrote to a moved file: {:?}",
            disk.resurrections
        );
        assert_eq!(disk.files.len(), 3, "seed {seed}: no files appeared");
        for (identity, content) in &last_edit {
            let on_disk = disk
                .files
                .values()
                .find(|text| text.starts_with(*identity))
                .expect("every file still exists");
            assert_eq!(on_disk, content, "seed {seed}: last edit to {identity}");
        }
    }
}
