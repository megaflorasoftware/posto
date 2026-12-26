//! Opening, saving, renaming, creating and deleting files.

use super::unsaved::confirm_loss;
use super::{Place, Workspace};
use crate::editor::EditorEvent;
use crate::file_session::FileSession;
use crate::media::{ask_to_leave, EntryEvent, LibraryEvent, MediaIndex};
use crate::sidebar::FilesEvent;
use crate::ui::{notify_error, notify_warning};
use gpui_kit::component::button::ButtonVariant;
use gpui_kit::component::dialog::DialogButtonProps;
use gpui_kit::component::WindowExt as _;
use gpui_kit::{prelude::*, *};
use posto_backend::NativeIo;
use posto_core::project::routes::FileRoute;
use posto_core::{FileEntry, FileGroup};
use posto_engine::current_file::{CloseOutcome, FileEvent};
use posto_engine::entry_files::{deletion, rename_entries, translation_renames, Deletion};
use posto_engine::file_actions::{
    create_new_file, find_data_entry, refresh_filename_template, rename_failed_message,
    rename_for_template, rename_open_filename, CreatedFile, FilenameRename, TemplateRename,
};
use posto_engine::file_paths::moved_path;
use posto_engine::page_links::{
    broken_links_text, linked_from, plan_link_updates, LinkPlan, LinkedSite,
};
use std::rc::Rc;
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
            FilesEvent::Delete(file) => self.delete_file(file, window, cx),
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
            if !open.is_opening() && open.is_open(&file) {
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
        // The sidebar can be behind, and an entry isn't any other of its file.
        if let Some(entry) = file.data_entry() {
            return Some(FileEntry {
                name: entry.id.clone(),
                path: path.to_string(),
                key: key.map(str::to_string),
                data_entry: Some(entry.clone()),
                ..FileEntry::default()
            });
        }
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
            FileEvent::OpenFailed { path, error, file } => {
                self.file_over_library = false;
                // An entry that isn't there any more is only listed until then.
                if file.as_ref().is_some_and(|file| file.data_entry.is_some()) {
                    if let Some(site) = &self.site {
                        site.update(cx, |site, cx| site.refresh([path.clone()], cx));
                    }
                    self.reload_open_file(cx);
                }
                // It's there, unless it's the open file that wouldn't close.
                if !session.read(cx).file().could_not_save() {
                    let file = file.clone();
                    let file = file.unwrap_or_else(|| self.listed_file(path, cx));
                    self.history.remove(&Place::File(file));
                }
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
            FileEvent::Moved { from, to } => {
                self.history.moved(from, to);
                if let Some((file, _)) = &mut self.followed {
                    if let Some(moved) = moved_path(file, from, to) {
                        *file = moved;
                    }
                }
                if let Some(site) = &self.site {
                    let media = site.read(cx).media.clone();
                    media.update(cx, |media, _| media.moved(from, to));
                }
            }
            FileEvent::RenameFinished {
                from, to, result, ..
            } => match result {
                Ok(()) => {
                    self.follow_rename(from, to, window, cx);
                    if let Some(site) = &self.site {
                        site.update(cx, |site, cx| site.refresh([to.clone()], cx));
                    }
                    // Another may have been opened while it was renamed.
                    if session.read(cx).file().file_path() == Some(to) {
                        self.show_page_for(to.clone(), window, cx);
                        // The title may have gone on.
                        let content = session.read(cx).file().content().to_string();
                        self.rename_for_template(to, &content, window, cx);
                    }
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
                Err(error) => {
                    notify_error(error.clone(), window, cx);
                    // It may have been changed or removed by someone else.
                    if file.data_entry.is_some() {
                        if let Some(site) = &self.site {
                            site.update(cx, |site, cx| site.refresh([file.path.clone()], cx));
                        }
                        self.reload_open_file(cx);
                    }
                }
            },
            FileEvent::CloseFinished { .. }
            | FileEvent::Flushed { .. }
            | FileEvent::Reloaded { .. } => {}
        }
        if let FileEvent::Saved { path, .. } | FileEvent::Reloaded { path, .. } = event {
            let file = session.read(cx).file();
            if file.file_path() == Some(path) && file.data_entry().is_some() {
                if let Some(entry) = self.open_entry(cx) {
                    self.history.entry_changed(&entry);
                }
            }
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
            EditorEvent::EditTemplate(names) => self.edit_template(names, window, cx),
            EditorEvent::EditRows(names) => self.edit_rows(names, window, cx),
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
        let (root, data) = (site.root(), &site.data);
        let (config, groups) = (&data.schemas.config, &data.groups);
        match rename_for_template(&root, open, path, content, config, groups, data.adapter()) {
            TemplateRename::None => {}
            TemplateRename::Conflict(message) => notify_error(message, window, cx),
            // Typing a title renames its page again and again, so it isn't the
            // time to ask.
            TemplateRename::Rename { from, to } => self.rename(from, to, false, window, cx),
        }
    }

    fn rename_open_file(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(site) = &self.site else { return };
        let open = self.session.read(cx).file().file_path();
        let site = site.read(cx);
        let (root, data) = (site.root(), &site.data);
        let config = &data.schemas.config;
        match rename_open_filename(&root, open, name, config, &data.groups, data.adapter()) {
            FilenameRename::Rename { from, to } => return self.rename(from, to, true, window, cx),
            FilenameRename::Conflict(message) => notify_error(message, window, cx),
            FilenameRename::Unchanged | FilenameRename::Rejected => {}
        }
        self.editor
            .update(cx, |editor, cx| editor.reset_filename(cx));
    }

    /// Renames the open entry, after working out which links to it have to
    /// follow. `asks` says whether to ask first about those that can't.
    fn rename(
        &mut self,
        from: String,
        to: String,
        asks: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(site) = self.site.clone() else {
            return;
        };
        let (root, data) = (site.read(cx).root(), site.read(cx).data.clone());
        let config = data.schemas.config.clone();
        let mut renames = vec![(from.clone(), to.clone())];
        renames.extend(translation_renames(
            &root,
            &config,
            data.adapter(),
            &from,
            &to,
            &data.groups,
        ));
        let planned = self.session.update(cx, |session, cx| {
            session.change_files(cx, move |_| {
                plan_link_updates(
                    &LinkedSite {
                        root: &root,
                        config: &config,
                        adapter: data.adapter(),
                        groups: &data.groups,
                        routes: &data.routes,
                        io: &NativeIo,
                    },
                    &renames,
                )
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            let Some(links) = planned.await else { return };
            if asks && !links.left_behind().is_empty() {
                let files = links.left_behind().to_vec();
                let question = cx.update(|window, cx| ask_to_leave(files, window, cx));
                let Ok(agreed) = question else { return };
                // Closing the question is a no.
                if agreed.recv().await.is_err() {
                    this.update(cx, |this, cx| {
                        this.editor
                            .update(cx, |editor, cx| editor.reset_filename(cx));
                    })
                    .ok();
                    return;
                }
            }
            this.update(cx, |this, cx| {
                // Another rename was quicker, and looks at the name again.
                let open = this.session.read(cx).file().file_path();
                if !asks && open != Some(from.as_str()) {
                    return;
                }
                this.links = Some((from.clone(), links, asks));
                this.session.update(cx, |session, cx| {
                    session.update_file(cx, |file| file.rename_open_file(&from, &to));
                });
            })
            .ok();
        })
        .detach();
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
        let Some(site) = &self.site else { return };
        let root = site.read(cx).root();
        match refresh_filename_template(&root, path, file.content(), entry, template) {
            Ok(Some(name)) => self.rename_open_file(&name, window, cx),
            Ok(None) => {}
            Err(message) => notify_error(message, window, cx),
        }
    }

    fn create_file(&mut self, group: FileGroup, window: &mut Window, cx: &mut Context<Self>) {
        let Some(site) = self.site.clone() else {
            return;
        };
        let (root, config, adapter) = {
            let site = site.read(cx);
            let config = site.data.schemas.config.clone();
            (site.root(), config, site.data.adapter())
        };
        // A new entry can go into the document that's open.
        let created = self.session.update(cx, |session, cx| {
            session.change_files(cx, move |_| {
                create_new_file(&root, &group, &config, adapter)
            })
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
                CreatedFile::File { path, notices, .. } => {
                    for notice in notices {
                        notify_warning(notice, window, cx);
                    }
                    let file = this.listed_file(&path, cx);
                    this.open_file(file, true, window, cx);
                }
                CreatedFile::DataEntry(entry) => {
                    let groups = site.read(cx).data.groups.clone();
                    if let Some(file) = find_data_entry(&groups, &entry) {
                        this.open_file(file, true, window, cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn listed_file(&self, path: &str, cx: &App) -> FileEntry {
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

    /// What follows an entry that was renamed: its translations, which go by its
    /// name too, and the links to all of them.
    fn follow_rename(&mut self, from: &str, to: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(site) = self.site.clone() else {
            return;
        };
        let (root, renames) = {
            let site = site.read(cx);
            let (root, data) = (site.root(), &site.data);
            let config = &data.schemas.config;
            let renames =
                translation_renames(&root, config, data.adapter(), from, to, &data.groups);
            (root, renames)
        };
        let links = self.links.take_if(|(renamed, ..)| renamed == from);
        let (links, asked) = links.map_or((None, true), |(_, links, asked)| (Some(links), asked));
        let mut changed: Vec<_> = renames.iter().map(|(_, to)| to.clone()).collect();
        changed.extend(links.iter().flat_map(LinkPlan::changed).map(String::from));
        let left_behind = links.as_ref().map_or(&[][..], LinkPlan::left_behind);
        let mut broken = match asked {
            true => Vec::new(),
            false => left_behind.to_vec(),
        };
        if changed.is_empty() && broken.is_empty() {
            return;
        }
        let followed = self.session.update(cx, |session, cx| {
            session.move_files(cx, move |_| {
                let (renamed, changes) = rename_entries(&renames);
                let updated = links.map_or(Ok(Vec::new()), |links| links.apply(&root));
                ((renamed, updated), changes)
            })
        });
        cx.spawn_in(window, async move |_, cx| {
            let Some((renamed, updated)) = followed.await else {
                return;
            };
            cx.update(|window, cx| {
                if let Err(error) = renamed {
                    notify_error(error, window, cx);
                }
                match updated {
                    Ok(outdated) => broken.extend(outdated),
                    Err(error) => notify_error(
                        format!("Could not update the links to the renamed page: {error}"),
                        window,
                        cx,
                    ),
                }
                if !broken.is_empty() {
                    notify_warning(broken_links_text(&broken), window, cx);
                }
                site.update(cx, |site, cx| site.refresh(changed, cx));
            })
            .ok();
        })
        .detach();
    }

    /// The row in the sidebar has already asked, but not about a folder that
    /// goes with the file, or about what refers to it.
    fn delete_file(&mut self, file: &FileEntry, window: &mut Window, cx: &mut Context<Self>) {
        let Some(site) = &self.site else { return };
        let site = site.read(cx);
        let (root, data, file) = (site.root(), site.data.clone(), file.clone());
        let found = cx.background_executor().spawn(async move {
            let config = &data.schemas.config;
            let mut found = deletion(&root, config, &file);
            let site = LinkedSite {
                root: &root,
                config,
                adapter: data.adapter(),
                groups: &data.groups,
                routes: &data.routes,
                io: &NativeIo,
            };
            found.linked_from = linked_from(&site, &found.file);
            found
        });
        cx.spawn_in(window, async move |this, cx| {
            let deletion = found.await;
            this.update_in(cx, |this, window, cx| {
                this.confirm_deletion(deletion, window, cx)
            })
            .ok();
        })
        .detach();
    }

    fn confirm_deletion(
        &mut self,
        deletion: Deletion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let session = self.session.clone();
        let file = deletion.file.clone();
        let delete = move |cx: &mut App| {
            session.update(cx, |session, cx| {
                session.update_file(cx, |open| open.delete_file(file.clone()));
            });
        };
        let Some((title, description)) = deletion.question() else {
            return delete(cx);
        };
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let delete = delete.clone();
            dialog
                .title(title.clone())
                .description(description.clone())
                .button_props(
                    DialogButtonProps::default()
                        .show_cancel(true)
                        .ok_variant(ButtonVariant::Danger)
                        .ok_text("Delete"),
                )
                .on_ok(move |_, _, cx| {
                    delete(cx);
                    true
                })
        });
    }

    fn confirm_discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let session = self.session.clone();
        let close = move |_: &mut Window, cx: &mut App| {
            session.update(cx, |session, cx| {
                session.update_file(cx, |file| file.close_file());
            });
        };
        let notice = "Some edits to this file could not be saved because the last save failed. \
                      Closing the editor will discard them.";
        confirm_loss(notice, "Discard and close", close, |_| {}, window, cx);
    }

    /// The file changed on disk in the lines being edited, so only one version
    /// of them can stay.
    fn settle_conflict(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let session = self.session.clone();
        let settle = move |path: &str, keep_ours: bool, cx: &mut App| {
            session.update(cx, |session, cx| {
                session.update_file(cx, |file| file.resolve_conflict(path, keep_ours));
            });
        };
        Self::ask_which_version(path, "lines", settle, window, cx);
    }

    /// The same for the details of a library image.
    pub(super) fn on_entry_event(
        &mut self,
        index: &Entity<MediaIndex>,
        event: &EntryEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            EntryEvent::Failed(error) => notify_error(error.clone(), window, cx),
            EntryEvent::Conflict(path) => {
                let index = index.clone();
                let settle = move |path: &str, keep_ours: bool, cx: &mut App| {
                    index.update(cx, |index, cx| index.resolve_conflict(path, keep_ours, cx));
                };
                Self::ask_which_version(path, "values", settle, window, cx);
            }
        }
    }

    /// `parts` is what the versions are compared by.
    fn ask_which_version(
        path: &str,
        parts: &'static str,
        settle: impl Fn(&str, bool, &mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) {
        let name = path.rsplit('/').next().unwrap_or(path);
        let title = format!("{name} changed on disk");
        let description = format!(
            "Some {parts} you edited were also changed outside this window. Keep your \
             version of those {parts}, along with other changes on disk, or use the \
             version on disk and lose all your unsaved edits."
        );
        let path = path.to_string();
        let settle = Rc::new(settle);
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let settle = |keep_ours: bool| {
                let (settle, path) = (settle.clone(), path.clone());
                move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                    settle(&path, keep_ours, cx);
                    true
                }
            };
            dialog
                .title(title.clone())
                .description(description.clone())
                .button_props(
                    DialogButtonProps::default()
                        .show_cancel(true)
                        // The first gets the keyboard, maybe while the user types.
                        .cancel_text("Keep my version")
                        .cancel_variant(ButtonVariant::Primary)
                        .ok_text("Use version on disk")
                        .ok_variant(ButtonVariant::Default),
                )
                // Escape would have to choose one of them.
                .keyboard(false)
                .on_ok(settle(false))
                .on_cancel(settle(true))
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
