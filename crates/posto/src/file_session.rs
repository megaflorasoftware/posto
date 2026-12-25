//! The open file and its saves, run one step at a time off the main thread.

use crate::backend::run;
use gpui_kit::{Context, EventEmitter, Task};
use posto_backend::fs::write_text_file;
use posto_backend::save::SaveOutcome;
use posto_backend::Backend;
use posto_engine::current_file::{
    save, AutosaveToken, CurrentFile, FileEvent, RequestId, Step, StepKind, StepOutput, Unwritten,
    AUTOSAVE_DELAY,
};
use posto_engine::form::FormChange;
use std::sync::{Arc, Mutex, PoisonError};

type Work = Box<dyn FnOnce(Backend) + Send>;

pub struct FileSession {
    file: CurrentFile,
    autosave: Option<Task<()>>,
    /// Work that waits for its turn between saves.
    exclusive: Vec<(RequestId, Work)>,
    /// Told when everything queued before a request is done.
    flushes: Vec<(RequestId, async_channel::Sender<()>)>,
    /// Held while a step runs. False once the session has written its last,
    /// so a step that starts late can't put back something older.
    disk: Arc<Mutex<bool>>,
}

impl EventEmitter<FileEvent> for FileSession {}

impl FileSession {
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.on_app_quit(|this, _| {
            this.save_now();
            async {}
        })
        .detach();
        cx.on_release(|this, _| this.save_now()).detach();
        Self {
            file: CurrentFile::new(),
            autosave: None,
            exclusive: Vec::new(),
            flushes: Vec::new(),
            disk: Arc::new(Mutex::new(true)),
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

    /// Takes an edit, to be saved once typing pauses.
    pub fn edit(&mut self, change: FormChange, cx: &mut Context<Self>) {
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
    /// It starts after earlier saves, and later ones wait for it.
    pub fn run_exclusive<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce(Backend) -> T + Send + 'static,
    ) -> Task<Option<T>> {
        let (sender, receiver) = async_channel::bounded(1);
        let id = self.file.run_exclusive();
        self.exclusive.push((
            id,
            Box::new(move |backend| {
                sender.try_send(work(backend)).ok();
            }),
        ));
        self.advance(cx);
        cx.background_executor()
            .spawn(async move { receiver.recv().await.ok() })
    }

    /// Runs work that may rewrite the open file. Edits are saved before it,
    /// and the editor shows what it left before the result arrives.
    pub fn change_files<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce(Backend) -> T + Send + 'static,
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
        let disk = self.disk.clone();
        let result = run(cx, move |backend| {
            let open = disk.lock().unwrap_or_else(PoisonError::into_inner);
            if !*open {
                return Err("The window closed.".to_string());
            }
            match work {
                Some(work) => {
                    work(backend);
                    Ok(StepOutput::Done)
                }
                None => step.run(),
            }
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
    fn save_now(&mut self) {
        self.autosave = None;
        let mut open = self.disk.lock().unwrap_or_else(PoisonError::into_inner);
        if !std::mem::replace(&mut *open, false) {
            return;
        }
        for write in self.file.unwritten() {
            let Unwritten {
                path,
                content,
                base,
                entry,
            } = write;
            let saved = match &base {
                Some(base) => save(&path, base, &content, entry.as_ref()),
                None => Ok(SaveOutcome::Conflict(String::new())),
            };
            let saved = match saved {
                // There is no one left to ask, and what was typed here exists
                // nowhere else.
                Ok(SaveOutcome::Conflict(_)) => write_text_file(path.clone(), content),
                Ok(_) => Ok(()),
                Err(error) => Err(error),
            };
            if let Err(error) = saved {
                log::error!("could not save {path}: {error}");
            }
        }
    }
}
