//! Opening, saving, renaming, creating and deleting files.

use super::{Place, Workspace};
use crate::editor::EditorEvent;
use crate::file_session::FileSession;
use crate::media::LibraryEvent;
use crate::sidebar::FilesEvent;
use crate::ui::notify_error;
use gpui_kit::component::button::ButtonVariant;
use gpui_kit::component::dialog::DialogButtonProps;
use gpui_kit::component::WindowExt as _;
use gpui_kit::{prelude::*, *};
use posto_core::project::routes::FileRoute;
use posto_core::{FileEntry, FileGroup};
use posto_engine::current_file::{CloseOutcome, FileEvent};
use posto_engine::file_actions::{
    create_new_file, find_data_entry, refresh_filename_template, rename_failed_message,
    rename_for_template, rename_open_filename, CreatedFile, FilenameRename, TemplateRename,
};
use std::time::Instant;

impl Workspace {
    pub(super) fn on_files_event(
        &mut self,
        _: &Entity<crate::sidebar::FilesSidebar>,
        event: &FilesEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            FilesEvent::Open(file) => self.open_file((**file).clone(), true, window, cx),
            FilesEvent::Delete(file) => self.delete_file((**file).clone(), cx),
            FilesEvent::NewFile(group) => self.create_file(group.clone(), window, cx),
            FilesEvent::CollectionSettings(collection, files) => {
                self.collection_settings(collection, files, window, cx)
            }
            FilesEvent::CollectionOrder => self.collection_order(window, cx),
        }
    }

    /// `show_page` moves the preview to the file's page, unless it was the
    /// preview that led here.
    pub(super) fn open_file(
        &mut self,
        file: FileEntry,
        show_page: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_opened_page = show_page;
        // The preview's own way through the site leaves a library where it is.
        if show_page {
            let open = self.session.read(cx).file();
            self.file_over_library = true;
            // It's there already, if behind a library.
            if !open.is_opening() && open.active_key() == Some(file.key()) {
                self.leave_library(cx);
                self.show_open_page(window, cx);
                self.visit_file(cx);
            }
        }
        self.session.update(cx, |session, cx| {
            session.update_file(cx, |open| open.open_file(file))
        });
    }

    /// The file that's open.
    fn open_entry(&self, cx: &App) -> Option<FileEntry> {
        let file = self.session.read(cx).file();
        let (path, key) = (file.file_path()?, file.active_key());
        let site = self.site.as_ref()?.read(cx);
        let mut files = site.data.groups.iter().flat_map(|group| &group.files);
        let listed = files.find(|file| Some(file.key()) == key).cloned();
        Some(listed.unwrap_or_else(|| self.listed_file(path, cx)))
    }

    /// Notes the open file as what's shown, unless a library covers it.
    fn visit_file(&mut self, cx: &App) {
        if self.editor.read(cx).library_place(cx).is_some() {
            return;
        }
        if let Some(file) = self.open_entry(cx) {
            self.history.visit(Place::File(file), Instant::now());
            self.closing = false;
        }
    }

    /// Takes the preview to the open file's page.
    fn show_open_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.session.read(cx).file().active_key();
        if let Some(key) = key.map(str::to_string) {
            self.show_page_for(key, window, cx);
        }
    }

    /// Makes way for a file the user chose.
    fn leave_library(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.file_over_library) {
            self.editor
                .update(cx, |editor, cx| editor.close_library(cx));
        }
    }

    pub(super) fn on_session_event(
        &mut self,
        session: &Entity<FileSession>,
        event: &FileEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            FileEvent::Opened { .. } => {
                self.leave_library(cx);
                self.visit_file(cx);
                if self.show_opened_page {
                    self.show_open_page(window, cx);
                } else if let Some(key) = session.read(cx).file().active_key() {
                    self.followed = Some((key.to_string(), self.pages_of(key, cx)));
                }
            }
            FileEvent::OpenFailed { path, error } => {
                self.file_over_library = false;
                self.history
                    .remove(&Place::File(self.listed_file(path, cx)));
                let editor = self.editor.read(cx);
                let shown = editor.library_place(cx);
                let shown = shown.or_else(|| self.open_entry(cx).map(Place::File));
                self.history.stay(shown);
                notify_error(error.clone(), window, cx)
            }
            FileEvent::SaveFailed { error, .. } => notify_error(error.clone(), window, cx),
            FileEvent::SaveConflict { path } => self.settle_conflict(path, window, cx),
            FileEvent::Saved { path, content } => {
                if let Some(site) = &self.site {
                    site.update(cx, |site, cx| site.refresh([path.clone()], cx));
                }
                self.preview
                    .update(cx, |preview, cx| preview.file_saved(cx));
                self.rename_for_template(path, content, window, cx);
            }
            FileEvent::RenameFinished {
                from, to, result, ..
            } => match result {
                Ok(()) => {
                    self.history.file_renamed(from, to);
                    if let Some(site) = &self.site {
                        site.update(cx, |site, cx| site.refresh([to.clone()], cx));
                    }
                    self.show_page_for(to.clone(), window, cx);
                }
                Err(_) => {
                    let name = to.rsplit('/').next().unwrap_or(to);
                    notify_error(rename_failed_message(name), window, cx);
                }
            },
            FileEvent::CloseFinished {
                outcome: CloseOutcome::Unsaved,
                ..
            } => self.confirm_discard(window, cx),
            FileEvent::DeleteFinished { file, result, .. } => match result {
                Ok(()) => {
                    self.history.remove(&Place::File(file.clone()));
                    if let Some(site) = &self.site {
                        site.update(cx, |site, cx| site.refresh([file.path.clone()], cx));
                    }
                    // The open entry may be in the document this one left.
                    if session.read(cx).file().file_path() == Some(&file.path) {
                        self.reload_open_file(cx);
                    }
                }
                Err(error) => notify_error(error.clone(), window, cx),
            },
            FileEvent::CloseFinished { .. }
            | FileEvent::Flushed { .. }
            | FileEvent::Reloaded { .. } => {}
        }
        self.follow_open_file(cx);
    }

    /// Marks the open file in the sidebar.
    pub(super) fn follow_open_file(&mut self, cx: &mut Context<Self>) {
        let file = self.session.read(cx).file();
        let key = file.active_key().map(str::to_string);
        // Closed by the user, it starts over.
        if key.is_none() && std::mem::take(&mut self.closing) {
            self.history.clear();
        }
        self.files.update(cx, |files, cx| files.set_active(key, cx));
        cx.notify();
    }

    pub(super) fn reload_open_file(&self, cx: &mut Context<Self>) {
        self.session.update(cx, |session, cx| {
            session.update_file(cx, |file| file.reload_from_disk())
        });
    }

    fn pages_of(&self, file: &str, cx: &App) -> Vec<FileRoute> {
        let site = self.site.as_ref();
        site.map(|site| site.read(cx).data.routes.routes_of(file))
            .unwrap_or_default()
    }

    /// Takes the preview to the page of the file with this key, now or once
    /// it's known where that is.
    fn show_page_for(&mut self, file: String, window: &mut Window, cx: &mut Context<Self>) {
        let pages = self.pages_of(&file, cx);
        self.followed = Some((file, pages.clone()));
        self.preview
            .update(cx, |preview, cx| preview.show_file(pages, window, cx));
    }

    /// Follows the open file's page after a change to the site, such as to
    /// the file's own `slug`.
    pub(super) fn show_moved_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((file, pages)) = &self.followed else {
            return;
        };
        let is_open = self.session.read(cx).file().active_key() == Some(file);
        if is_open && self.pages_of(file, cx) != *pages {
            self.show_page_for(file.clone(), window, cx);
        }
    }

    /// Whether the editor still shows one file while another is sure to follow:
    /// it's being opened, or the preview is on its way to its page. A page
    /// nobody knows the file of brings none, so it's not one to wait for.
    pub(super) fn waits_for_file(&self, cx: &App) -> bool {
        let file = self.session.read(cx).file();
        if file.is_opening() {
            return true;
        }
        let preview = self.preview.read(cx);
        let next = preview
            .leaving_for()
            .and_then(|route| self.file_for_route(route, cx));
        next.is_some_and(|next| file.active_key() != Some(next.key()))
    }

    /// The file whose page is at `route`.
    pub(super) fn file_for_route(&self, route: &str, cx: &App) -> Option<FileEntry> {
        let data = &self.site.as_ref()?.read(cx).data;
        let file = data.routes.file_at(route)?;
        let mut files = data.groups.iter().flat_map(|group| &group.files);
        files.find(|listed| listed.key() == file).cloned()
    }

    pub(super) fn on_editor_event(
        &mut self,
        _: &Entity<crate::editor::EditorPane>,
        event: &EditorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            EditorEvent::Close => {
                self.closing = true;
                self.session.update(cx, |session, cx| {
                    session.update_file(cx, |file| file.close_file_after_save());
                });
            }
            EditorEvent::Rename(name) => self.rename_open_file(name, window, cx),
            EditorEvent::RegenerateFilename(template) => {
                self.regenerate_filename(template, window, cx)
            }
            EditorEvent::EditTemplate(field) => self.edit_template(field, window, cx),
            EditorEvent::EditRows(field) => self.edit_rows(field, window, cx),
            EditorEvent::HoverChooser(view, on) => self.hover_chooser(*view, *on, cx),
            EditorEvent::PressChooser(view) => self.press_chooser(*view, cx),
            EditorEvent::Library(event) => self.on_library_event(event, window, cx),
            EditorEvent::GoBack => self.travel(true, window, cx),
            EditorEvent::GoForward => self.travel(false, window, cx),
            EditorEvent::OpenMedia(image) => self.open_media(image, window, cx),
            // The images took the preview along, so it goes back as well.
            EditorEvent::LibraryClosed => {
                self.history.clear();
                self.visit_file(cx);
                self.show_open_page(window, cx);
            }
        }
    }

    fn on_library_event(
        &mut self,
        event: &LibraryEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            LibraryEvent::OpenPage(route) => {
                let route = route.clone();
                self.followed = None;
                self.preview
                    .update(cx, |preview, cx| preview.open_page(route, window, cx));
            }
            LibraryEvent::Shown => self.visit_library(cx),
            LibraryEvent::Renamed { from, to } => self.history.media_renamed(from, to),
            LibraryEvent::Gone(file) => {
                if let Some(Place::Library { library, .. }) = self.editor.read(cx).library_place(cx)
                {
                    let file = Some(file.clone());
                    self.history.remove(&Place::Library { library, file });
                }
            }
        }
        cx.notify();
    }

    /// After a save, keeps a name that a template derives from the
    /// frontmatter in step with it.
    fn rename_for_template(
        &mut self,
        path: &str,
        content: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(site) = &self.site else { return };
        let site = site.read(cx);
        let open = self.session.read(cx).file().file_path();
        let config = &site.data.schemas.config;
        match rename_for_template(&site.root(), open, path, content, config, &site.data.groups) {
            TemplateRename::None => {}
            TemplateRename::Conflict(message) => notify_error(message, window, cx),
            TemplateRename::Rename { from, to } => self.rename(&from, &to, cx),
        }
    }

    fn rename_open_file(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(site) = &self.site else { return };
        let open = self.session.read(cx).file().file_path();
        match rename_open_filename(open, name, &site.read(cx).data.groups) {
            FilenameRename::Rename { from, to } => return self.rename(&from, &to, cx),
            FilenameRename::Conflict(message) => notify_error(message, window, cx),
            FilenameRename::Unchanged | FilenameRename::Rejected => {}
        }
        self.editor
            .update(cx, |editor, cx| editor.reset_filename(cx));
    }

    fn rename(&self, from: &str, to: &str, cx: &mut Context<Self>) {
        self.session.update(cx, |session, cx| {
            session.update_file(cx, |file| file.rename_open_file(from, to));
        });
    }

    pub(super) fn regenerate_filename(
        &mut self,
        template: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let file = self.session.read(cx).file();
        let (Some(path), Some(entry)) = (file.file_path(), self.editor.read(cx).entry()) else {
            return;
        };
        match refresh_filename_template(path, file.content(), entry, template) {
            Ok(Some(name)) => self.rename_open_file(&name, window, cx),
            Ok(None) => {}
            Err(message) => notify_error(message, window, cx),
        }
    }

    fn create_file(&mut self, group: FileGroup, window: &mut Window, cx: &mut Context<Self>) {
        let Some(site) = self.site.clone() else {
            return;
        };
        let (root, config) = {
            let site = site.read(cx);
            (site.root(), site.data.schemas.config.clone())
        };
        // A new entry can go into the document that's open.
        let created = self.session.update(cx, |session, cx| {
            session.change_files(cx, move |_| create_new_file(&root, &group, &config))
        });
        cx.spawn_in(window, async move |this, cx| {
            let Some(created) = created.await else { return };
            let created = match created {
                Ok(Some(created)) => created,
                Ok(None) => return,
                Err(error) => {
                    cx.update(|window, cx| notify_error(error, window, cx)).ok();
                    return;
                }
            };
            site.update(cx, |site, cx| site.refresh_now(cx)).await;
            this.update_in(cx, |this, window, cx| match created {
                CreatedFile::File { path, .. } => {
                    let file = this.listed_file(&path, cx);
                    this.open_file(file, true, window, cx);
                }
                CreatedFile::DataEntry { collection, id } => {
                    let groups = site.read(cx).data.groups.clone();
                    if let Some(file) = find_data_entry(&groups, &collection, &id) {
                        this.open_file(file, true, window, cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    fn listed_file(&self, path: &str, cx: &App) -> FileEntry {
        let groups = self
            .site
            .as_ref()
            .map(|site| site.read(cx).data.groups.clone());
        groups
            .iter()
            .flat_map(|groups| groups.iter())
            .flat_map(|group| &group.files)
            .find(|file| file.path == path)
            .cloned()
            .unwrap_or_else(|| FileEntry {
                name: path.rsplit('/').next().unwrap_or(path).to_string(),
                path: path.to_string(),
                ..FileEntry::default()
            })
    }

    /// The row in the sidebar has already asked.
    fn delete_file(&mut self, file: FileEntry, cx: &mut Context<Self>) {
        self.session.update(cx, |session, cx| {
            session.update_file(cx, |open| open.delete_file(file));
        });
    }

    fn confirm_discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let session = self.session.clone();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let session = session.clone();
            dialog
                .title("Discard unsaved changes?")
                .description(
                    "Some edits to this file could not be saved because a field is invalid or \
                     the last save failed. Closing the editor will discard them.",
                )
                .button_props(
                    DialogButtonProps::default()
                        .show_cancel(true)
                        .cancel_text("Keep editing")
                        .ok_variant(ButtonVariant::Danger)
                        .ok_text("Discard and close"),
                )
                .on_ok(move |_, _, cx| {
                    session.update(cx, |session, cx| {
                        session.update_file(cx, |file| file.close_file());
                    });
                    true
                })
        });
    }

    /// The file changed on disk in the lines being edited, so only one version
    /// of them can stay.
    fn settle_conflict(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let name = path.rsplit('/').next().unwrap_or(path);
        let title = format!("{name} changed on disk");
        let path = path.to_string();
        let session = self.session.clone();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let settle = |keep_ours: bool| {
                let (session, path) = (session.clone(), path.clone());
                move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                    session.update(cx, |session, cx| {
                        session.update_file(cx, |file| file.resolve_conflict(&path, keep_ours));
                    });
                    true
                }
            };
            dialog
                .title(title.clone())
                .description(
                    "The lines you edited were also changed outside this window. Keep your \
                     version, or use the one on disk and lose your unsaved edits.",
                )
                .button_props(
                    DialogButtonProps::default()
                        .show_cancel(true)
                        .cancel_text("Use version on disk")
                        .ok_text("Keep my version"),
                )
                // Escape would have to choose one of them.
                .keyboard(false)
                .on_ok(settle(true))
                .on_cancel(settle(false))
        });
    }

    /// Saves what it can, then leaves no file open.
    pub(super) fn leave_file(&self, cx: &mut Context<Self>) {
        self.session.update(cx, |session, cx| {
            session.update_file(cx, |file| {
                file.flush_pending_save();
                file.close_file();
            });
        });
    }
}
