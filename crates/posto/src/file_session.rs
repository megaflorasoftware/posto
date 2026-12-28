//! The open file and its saves, run one step at a time off the main thread.

use crate::backend::run;
use gpui_kit::{Context, EventEmitter, Task};
use posto_backend::format::{end_of_closing, end_of_quitting, Patience};
use posto_backend::fs::write_text_file;
use posto_backend::save::{tidy, Base};
use posto_backend::Backend;
use posto_engine::current_file::{
    save_over, AutosaveToken, CurrentFile, FileChanges, FileEvent, RequestId, Step, StepKind,
    StepOutput, StepResult, Unwritten, AUTOSAVE_DELAY,
};
use posto_engine::form::FormChange;
use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

type Work = Box<dyn FnOnce(Backend) -> FileChanges + Send>;

/// The session's hold on the disk, for one step at a time.
struct Disk {
    /// False once the session has written its last, so a step that starts late
    /// can't put back something older.
    open: bool,
    /// The last step and what came of it, which may not have been reported yet
    /// when the app quits.
    done: Option<(RequestId, StepResult)>,
}

pub struct FileSession {
    file: CurrentFile,
    autosave: Option<Task<()>>,
    /// Work that waits for its turn between saves.
    exclusive: Vec<(RequestId, Work)>,
    /// Told when everything queued before a request is done.
    flushes: Vec<(RequestId, async_channel::Sender<()>)>,
    /// Held while a step runs.
    disk: Arc<Mutex<Disk>>,
    /// How long its saves wait for the site's formatter.
    patience: Arc<Patience>,
}

impl EventEmitter<FileEvent> for FileSession {}

impl FileSession {
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.on_app_quit(|this, _| {
            this.save_now(end_of_quitting());
            async {}
        })
        .detach();
        cx.on_release(|this, _| this.save_now(end_of_closing()))
            .detach();
        Self {
            file: CurrentFile::new(),
            autosave: None,
            exclusive: Vec::new(),
            flushes: Vec::new(),
            patience: Arc::default(),
            disk: Arc::new(Mutex::new(Disk {
                open: true,
                done: None,
            })),
        }
    }

    pub fn file(&self) -> &CurrentFile {
        &self.file
    }

    /// Asks something of the file, then starts what it needs from the disk.
    pub fn update_file<T>(
        &mut self,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut CurrentFile) -> T,
    ) -> T {
        let result = update(&mut self.file);
        self.advance(cx);
        cx.notify();
        result
    }

    /// Takes an edit of the file's text, to be saved once typing pauses.
    pub fn edit(&mut self, content: String, cx: &mut Context<Self>) {
        let entry = None;
        self.edit_form(FormChange { content, entry }, cx);
    }

    /// The same for an edit by a form.
    pub fn edit_form(&mut self, change: FormChange, cx: &mut Context<Self>) {
        // What the form keeps to itself, as it can't be saved, isn't one.
        if change.content == self.file.content() {
            return;
        }
        let token = self.update_file(cx, |file| file.on_form_edit(change));
        self.autosave = Some(self.save_after_pause(token, cx));
    }

    fn save_after_pause(&self, token: AutosaveToken, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(AUTOSAVE_DELAY).await;
            this.update(cx, |this, cx| {
                this.update_file(cx, |file| file.autosave_elapsed(token))
            })
            .ok();
        })
    }

    /// Runs work on files the editor may be saving, such as reverting them.
    /// It starts after earlier saves, and later ones wait for it. The work
    /// says which files it moved or removed, for the open one to follow.
    pub fn run_exclusive<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce(Backend) -> (T, FileChanges) + Send + 'static,
    ) -> Task<Option<T>> {
        let (sender, receiver) = async_channel::bounded(1);
        let id = self.file.run_exclusive();
        self.exclusive.push((
            id,
            Box::new(move |backend| {
                let (result, changes) = work(backend);
                sender.try_send(result).ok();
                changes
            }),
        ));
        self.advance(cx);
        cx.background_executor()
            .spawn(async move { receiver.recv().await.ok() })
    }

    /// Saves what it can, and is done once that's tried.
    pub fn flush(&mut self, cx: &mut Context<Self>) -> Task<()> {
        self.update_file(cx, |file| file.retry_failed_save());
        let saved = self.change_files(cx, |_| ());
        cx.spawn(async move |_, _| {
            saved.await;
        })
    }

    /// Runs work that may rewrite the open file. Edits are saved before it,
    /// and the editor shows what it left before the result arrives.
    pub fn change_files<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce(Backend) -> T + Send + 'static,
    ) -> Task<Option<T>> {
        self.move_files(cx, |backend| (work(backend), FileChanges::default()))
    }

    /// The same for work that also moves or removes files.
    pub fn move_files<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce(Backend) -> (T, FileChanges) + Send + 'static,
    ) -> Task<Option<T>> {
        self.update_file(cx, |file| file.flush_pending_save());
        let work = self.run_exclusive(cx, work);
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let (sender, reloaded) = async_channel::bounded(1);
            this.update(cx, |this, cx| {
                this.file.reload_from_disk();
                let request = this.file.flush_pending_save();
                this.flushes.push((request, sender));
                this.advance(cx);
                cx.notify();
            })
            .ok();
            reloaded.recv().await.ok();
            result
        })
    }

    fn advance(&mut self, cx: &mut Context<Self>) {
        let (events, step) = self.file.poll();
        for event in events {
            if let FileEvent::Flushed { request } = event {
                if let Some(index) = self.flushes.iter().position(|(id, _)| *id == request) {
                    self.flushes.swap_remove(index).1.try_send(()).ok();
                }
            }
            cx.emit(event);
        }
        let Some(step) = step else { return };
        let Step { id, ref kind } = step;
        let work = matches!(kind, StepKind::Exclusive)
            .then(|| {
                self.exclusive
                    .iter()
                    .position(|(waiting, _)| *waiting == id)
            })
            .flatten()
            .map(|index| self.exclusive.swap_remove(index).1);
        let (disk, patience) = (self.disk.clone(), self.patience.clone());
        let result = run(cx, move |backend| {
            let mut disk = disk.lock().unwrap_or_else(PoisonError::into_inner);
            if !disk.open {
                return Err("The window closed.".to_string());
            }
            let result = match work {
                Some(work) => Ok(StepOutput::Changed(work(backend))),
                None => patience.during(|| step.run()),
            };
            disk.done = Some((id, result.clone()));
            result
        });
        cx.spawn(async move |this, cx| {
            let result = result.await;
            this.update(cx, |this, cx| {
                this.update_file(cx, |file| file.finish(id, result))
            })
            .ok();
        })
        .detach();
    }

    /// Saves what's left when the window or the app closes, when there is no
    /// later to save it in.
    fn save_now(&mut self, end: Instant) {
        self.autosave = None;
        // A save that's running has to be done before anything else can be written.
        self.patience.ends_at(end);
        let mut disk = self.disk.lock().unwrap_or_else(PoisonError::into_inner);
        if !std::mem::replace(&mut disk.open, false) {
            return;
        }
        // Such as a rename, after which there's another path to save to.
        if let Some((id, result)) = disk.done.take() {
            self.file.finish(id, result);
        }
        // What the next write to the same file is made from.
        let mut written: BTreeMap<String, Base> = BTreeMap::new();
        for write in self.file.unwritten() {
            let Unwritten {
                path,
                content,
                base,
                entry,
            } = write;
            // There is no one left to ask, and what was typed here exists
            // nowhere else.
            let base = written.remove(&path).or(base);
            let save = || match &base {
                Some(base) => save_over(&path, base, &content, entry.as_ref()),
                None => {
                    write_text_file(path.clone(), content.clone()).map(|()| content.clone().into())
                }
            };
            // Whatever goes wrong with one file, the others still have to be written.
            let save = AssertUnwindSafe(|| self.patience.during(save));
            let saved = catch_unwind(save).unwrap_or_else(|_| {
                let written = write_text_file(path.clone(), content.clone());
                written.map(|()| content.clone().into())
            });
            match saved {
                Ok(base) => drop(written.insert(path, base)),
                Err(error) => log::error!("could not save {path}: {error}"),
            }
        }
        // Now that nothing can be lost any more.
        self.patience
            .during(|| written.keys().for_each(|path| drop(tidy(path))));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{prelude::*, Entity, TestAppContext};
    use std::path::Path;

    /// A session with `posts/trip/index.md` open, in a folder of its own.
    fn session(cx: &mut TestAppContext) -> (tempfile::TempDir, Entity<FileSession>) {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::create_dir_all(dir.path().join("trip")).expect("folder");
        std::fs::write(dir.path().join("trip/index.md"), "One.\n").expect("file");
        cx.update(|cx| crate::backend::init_in(dir.path(), cx));
        let session = cx.new(FileSession::new);
        let path = path(dir.path(), "trip/index.md");
        session.update(cx, |session, cx| {
            session.update_file(cx, |file| file.open_file(path));
        });
        cx.run_until_parked();
        (dir, session)
    }

    fn path(root: &Path, file: &str) -> String {
        format!("{}/{file}", root.to_string_lossy())
    }

    #[gpui_kit::test]
    fn quitting_while_a_folder_is_renamed_leaves_one(cx: &mut TestAppContext) {
        // Before the rename has run, and when only its result is still to come.
        for renamed in [false, true] {
            let (dir, session) = session(cx);
            let root = dir.path();
            let (from, to) = (path(root, "trip/index.md"), path(root, "tour/index.md"));
            session.update(cx, |session, cx| {
                session.update_file(cx, |file| file.rename_open_file(&from, &to));
                session.edit("Two.\n".into(), cx);
            });
            while renamed && !root.join("tour").exists() {
                assert!(cx.executor().tick(), "the rename runs");
            }
            session.update(cx, |session, _| {
                assert_eq!(session.file().file_path(), Some(&*from), "not known yet");
                session.save_now(end_of_closing());
            });
            cx.run_until_parked();
            let (kept, other) = if renamed { (&to, &from) } else { (&from, &to) };
            assert_eq!(std::fs::read_to_string(kept).expect("kept"), "Two.\n");
            assert!(!Path::new(other).exists(), "there's only one");
        }
    }

    /// As before another site is opened, which would drop them.
    #[gpui_kit::test]
    fn edits_that_failed_are_tried_again_before_leaving(cx: &mut TestAppContext) {
        let (dir, session) = session(cx);
        let file = dir.path().join("trip/index.md");
        std::fs::write(&file, b"Caf\xe9\n").expect("another editor");
        session.update(cx, |session, cx| session.edit("Two.\n".into(), cx));
        let flush = |cx: &mut TestAppContext| {
            let flushed = session.update(cx, |session, cx| session.flush(cx));
            cx.run_until_parked();
            drop(flushed);
            session.read_with(cx, |session, _| session.file().could_not_save())
        };
        assert!(flush(cx), "there's something to ask about");
        std::fs::write(&file, "One.\n").expect("fixed");
        assert!(!flush(cx));
        assert_eq!(std::fs::read_to_string(&file).expect("file"), "Two.\n");
    }
}
