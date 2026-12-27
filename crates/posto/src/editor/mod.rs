//! The pane that edits the open file.

mod body;
mod components;
mod facts;
mod filename;
mod find;
mod host;
mod props;
mod slash;
mod toolbar;
mod usage;

use crate::file_session::FileSession;
use crate::form::{FieldForm, FormEvent, FormLayout, MediaReference};
use crate::media::{self, LibraryEvent, LibraryPane, MediaContext, MediaTarget};
use crate::preferences::{developer_mode, Preferences};
use crate::rich_text::DropLocation;
use crate::sidebar::SidebarView;
use crate::site::{SiteEvent, SiteSession};
use crate::theme::{ActiveColors as _, Token};
use crate::ui::{icon_button, icon_toggle, pane_frame, pane_toolbar, quiet_button, Slide, ICON};
use crate::workspace::Place;
use body::{BodyEditor, BodyEvent};
use filename::Filename;
use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Editor, EditorState, InputEvent, Textarea, TextareaState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _,
    WindowExt as _,
};
use gpui_kit::{prelude::*, *};
use posto_core::project::layout::SiteLayout;
use posto_core::schema::inherited::for_file;
use posto_core::schema::matching::match_entry;
use posto_core::{Collection, DataEntryRef, FileEntry, MediaLibrary, ValuePath};
use posto_engine::current_file::FileEvent;
use posto_engine::data_entries::data_entry_name;
use posto_engine::editor_pane::{
    body_loss_notice, config_error_notice, editor_header, left_unsaved_notice, unsaved_notice,
    EditorHeader, PaneContent,
};
use posto_engine::editor_tabs::{default_editor_tab_for_file, EditorTab};
use posto_engine::field_templates::FILENAME;
use posto_engine::file_paths::moved_path;
use posto_engine::form::{unsaved_in, Form, FormChange, FormNotice, LeftForms, Unsaved};
use props::DocumentContext;
use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, Instant};

pub enum EditorEvent {
    Close,
    /// The user typed another name for the file.
    Rename(String),
    /// Name the file after its collection's template.
    RegenerateFilename(String),
    /// Developer mode: edit the template behind a field, or `filename`.
    EditTemplate(Vec<String>),
    EditRows(Vec<String>),
    /// The pointer went onto the button that chooses what this pane shows, a
    /// file or a media library, or off it.
    HoverChooser(SidebarView, bool),
    PressChooser(SidebarView),
    /// From the media library shown.
    Library(LibraryEvent),
    /// Show what this pane showed before, or after that.
    GoBack,
    GoForward,
    /// Show an image where it is in its library.
    OpenMedia(MediaReference),
    /// The user is done with the media library.
    LibraryClosed,
}

/// Before the blur, so that what loads right away doesn't flicker.
const WAITING_DELAY: Duration = Duration::from_millis(90);
/// How far the text is blurred, and how much of the rest is left.
const BLUR: Pixels = px(2.2);
const DIMMED: f32 = 0.45;

/// See [`EditorPane::opening`].
const OPENING_FRAMES: u8 = 4;

pub struct EditorPane {
    session: Entity<FileSession>,
    site: Option<Entity<SiteSession>>,
    file: Option<OpenFile>,
    /// The forms of files left with values that couldn't be saved. They're shown
    /// again when the file is.
    left: LeftForms,
    tab: EditorTab,
    filename: Entity<Filename>,
    scroll: ScrollHandle,
    /// For how many more frames the page is put at the start of the body. Fields
    /// can take a few to get their height.
    opening: u8,
    /// Blurs what's here while another file is about to take its place.
    waiting: Slide,
    /// A media library in the file's place, which stays open behind it.
    library: Option<Entity<LibraryPane>>,
    /// Whether there is anything to go back and forward to.
    can_go: (bool, bool),
    /// The button whose menu is open.
    chooser: Option<SidebarView>,
    /// Where the buttons were last drawn, for their menus.
    files_chooser: Bounds<Pixels>,
    media_chooser: Bounds<Pixels>,
    _site: Option<Subscription>,
}

struct OpenFile {
    path: String,
    entry: Option<Collection>,
    data_entry: Option<DataEntryRef>,
    /// Why the file opened as text, until the user goes on to the visual editor.
    notice: Option<SharedString>,
    /// The visual editor might not keep all of it, so it can be edited as text.
    raw_for_all: bool,
    /// Holds the document that the fields and the body both edit.
    fields: Entity<FieldForm>,
    body: Option<Body>,
    /// The whole file as text, while that's what is shown.
    raw: Option<Entity<EditorState>>,
}

impl OpenFile {
    /// Whether everyone can edit it as text, not only developers.
    fn offers_raw(&self, cx: &App) -> bool {
        self.raw_for_all || self.fields.read(cx).needs_raw()
    }
}

enum Body {
    Formatted(Entity<BodyEditor>),
    Plain(Entity<TextareaState>),
}

impl EventEmitter<EditorEvent> for EditorPane {}

impl EditorPane {
    pub fn new(session: Entity<FileSession>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.subscribe_in(
            &session,
            window,
            |this, session, event, window, cx| match event {
                FileEvent::Opened {
                    path,
                    content,
                    file,
                } => this.show(path, content, file.as_ref(), window, cx),
                FileEvent::Reloaded { .. } => this.show_content(window, cx),
                FileEvent::Moved { from, to } => this.moved(from, to, cx),
                FileEvent::RenameFinished { result: Ok(()), .. } => {}
                FileEvent::RenameFinished { .. } => this.filename.update(cx, Filename::reset),
                FileEvent::DeleteFinished {
                    file,
                    result: Ok(()),
                    ..
                } => {
                    this.left.forget(file);
                    if session.read(cx).file().file_path().is_none() {
                        this.file = None;
                        cx.notify();
                    }
                }
                _ => this.follow_close(session, window, cx),
            },
        )
        .detach();
        // Closing without saving has no event.
        cx.observe_in(&session, window, |this, session, window, cx| {
            this.follow_close(&session, window, cx);
        })
        .detach();
        cx.observe_global_in::<Preferences>(window, Self::developer_mode_changed)
            .detach();
        let filename = cx.new(|cx| Filename::new(window, cx));
        cx.subscribe(&filename, |_, _, event: &filename::Renamed, cx| {
            cx.emit(EditorEvent::Rename(event.0.clone()));
        })
        .detach();
        Self {
            session,
            site: None,
            file: None,
            left: LeftForms::default(),
            tab: EditorTab::Content,
            filename,
            scroll: ScrollHandle::new(),
            opening: 0,
            waiting: Slide::default(),
            library: None,
            can_go: (false, false),
            chooser: None,
            files_chooser: Bounds::default(),
            media_chooser: Bounds::default(),
            _site: None,
        }
    }

    pub fn set_site(&mut self, site: Entity<SiteSession>, cx: &mut Context<Self>) {
        self._site = Some(cx.subscribe(&site, |this, _, event, cx| {
            if let SiteEvent::Refreshed = event {
                this.refresh_schema(cx);
                this.forget_deleted(cx);
            }
        }));
        self.site = Some(site);
        // By absolute path, so they're still there if the site is opened again.
        self.stash(cx);
        self.library = None;
        cx.notify();
    }

    /// Shows a media library in the file's place.
    pub fn show_library(&mut self, library: Entity<LibraryPane>, cx: &mut Context<Self>) {
        cx.subscribe(&library, |_, _, event, cx| {
            cx.emit(EditorEvent::Library(event.clone()));
        })
        .detach();
        self.library = Some(library);
        cx.notify();
    }

    /// Back to the file, if one is open.
    pub fn close_library(&mut self, cx: &mut Context<Self>) {
        if self.library.take().is_some() {
            cx.notify();
        }
    }

    /// Which of the site's libraries is shown.
    pub fn library<'a>(&self, cx: &'a App) -> Option<&'a str> {
        Some(self.library.as_ref()?.read(cx).value())
    }

    /// What's shown of a media library, if one is.
    pub fn library_place(&self, cx: &App) -> Option<Place> {
        let library = self.library.as_ref()?.read(cx);
        Some(Place::Library {
            library: library.value().to_string(),
            file: library.file().map(str::to_string),
        })
    }

    /// The library shown, if it's this one.
    pub fn library_pane(&self, value: &str, cx: &App) -> Option<Entity<LibraryPane>> {
        let shown = self.library.as_ref();
        shown
            .filter(|library| library.read(cx).value() == value)
            .cloned()
    }

    /// The same with its schema, unless it's a folder.
    pub fn media_library(&self, cx: &App) -> Option<MediaLibrary> {
        self.library.as_ref()?.read(cx).library().cloned()
    }

    /// Says where the preview is, or that it isn't running.
    pub fn set_page(&mut self, page: Option<SharedString>, cx: &mut App) {
        if let Some(library) = &self.library {
            library.update(cx, |library, cx| library.set_page(page, cx));
        }
    }

    pub fn set_can_go(&mut self, back: bool, forward: bool) {
        self.can_go = (back, forward);
    }

    pub fn set_chooser(&mut self, open: Option<SidebarView>) {
        self.chooser = open;
    }

    pub fn chooser_bounds(&self, view: SidebarView) -> Bounds<Pixels> {
        match view {
            SidebarView::Files => self.files_chooser,
            SidebarView::Media => self.media_chooser,
        }
    }

    pub fn path(&self) -> Option<&str> {
        self.file.as_ref().map(|file| file.path.as_str())
    }

    /// The collection the open file belongs to.
    pub fn entry(&self) -> Option<&Collection> {
        self.file.as_ref()?.entry.as_ref()
    }

    /// Whether another file is about to take the place of this one.
    pub fn set_waiting(&mut self, waiting: bool) {
        let waiting = waiting && self.library.is_none();
        let delay = match waiting {
            true => WAITING_DELAY,
            false => Duration::ZERO,
        };
        self.waiting.set_open_after(delay, waiting, Instant::now());
    }

    /// The name on disk didn't change after all.
    pub fn reset_filename(&mut self, cx: &mut Context<Self>) {
        self.filename.update(cx, Filename::reset);
    }

    fn matching_entry(
        &self,
        path: &str,
        data_entry: Option<&DataEntryRef>,
        cx: &App,
    ) -> Option<Collection> {
        let site = self.site.as_ref()?.read(cx);
        let config = &site.data.schemas.config;
        match data_entry {
            Some(data) => config
                .content
                .iter()
                .find(|entry| entry.name == data.collection)
                .cloned(),
            None => {
                let root = site.root();
                match_entry(config, &root, path).map(|entry| for_file(entry, &root, path))
            }
        }
    }

    fn follow_close(
        &mut self,
        session: &Entity<FileSession>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if session.read(cx).file().file_path().is_none() && self.file.is_some() {
            self.leave(window, cx);
            cx.notify();
        }
    }

    /// Puts the open file away. Values that couldn't be saved are kept for
    /// when it's opened again, and the user is told.
    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(notice) = self.stash(cx) {
            window.push_notification(Notification::warning(notice), cx);
        }
    }

    fn stash(&mut self, cx: &App) -> Option<String> {
        let file = self.file.take()?;
        let form = file.fields.read(cx).form();
        let notice = left_unsaved_notice(&self.layout(cx), &file.path, &form.unsaved())?;
        self.left.put(form.clone());
        Some(notice)
    }

    /// Forgets the values of files that are gone, which can't be opened again.
    fn forget_deleted(&mut self, cx: &mut Context<Self>) {
        if self.left.is_empty() {
            return;
        }
        let paths: HashSet<_> = self.left.paths().map(str::to_string).collect();
        let gone = cx.background_executor().spawn(async move {
            let gone = paths.into_iter().filter(|path| !Path::new(path).exists());
            gone.collect::<HashSet<_>>()
        });
        cx.spawn(async move |this, cx| {
            let gone = gone.await;
            this.update(cx, |this, _| {
                this.left.forget_files(|path| gone.contains(path));
            })
            .ok();
        })
        .detach();
    }

    /// The values typed in this window that couldn't be saved, by file. An
    /// entry in a data file is as if in a folder of that name.
    pub fn unsaved(&self, cx: &App) -> Vec<(String, Vec<Unsaved>)> {
        let mut files = self.left.unsaved();
        if let Some(file) = &self.file {
            files.push(unsaved_in(file.fields.read(cx).form()));
        }
        files.retain(|(_, unsaved)| !unsaved.is_empty());
        files.extend(self.unsaved_in_site(cx));
        files
    }

    /// Those that would be lost with the site: about its library images. What's
    /// typed in a file is kept until the site is opened again.
    pub fn unsaved_in_site(&self, cx: &App) -> Vec<(String, Vec<Unsaved>)> {
        let mut files = Vec::new();
        if let Some(file) = &self.file {
            files.extend(file.fields.read(cx).unsaved_details(cx));
        }
        if let Some(library) = &self.library {
            files.extend(library.read(cx).unsaved(cx));
        }
        if let Some(site) = &self.site {
            files.extend(site.read(cx).media.read(cx).unsaved());
        }
        files.retain(|(_, unsaved)| !unsaved.is_empty());
        files
    }

    fn show(
        &mut self,
        path: &str,
        content: &str,
        file: Option<&FileEntry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(site) = self.site.clone() else {
            return;
        };
        let data_entry = file.and_then(|file| file.data_entry.clone());
        let entry = self.matching_entry(path, data_entry.as_ref(), cx);
        self.scroll.set_offset(Point::default());
        self.opening = OPENING_FRAMES;
        self.tab = default_editor_tab_for_file(path, data_entry.as_ref());

        self.leave(window, cx);
        let form = match (
            self.left.take(path, content, data_entry.as_ref()),
            &data_entry,
            &entry,
        ) {
            (Some(mut form), ..) => {
                form.set_entry(entry.clone());
                form
            }
            (None, Some(data), Some(entry)) => {
                Form::data(path, content, entry.clone(), data.clone())
            }
            _ => Form::frontmatter(path, content, entry.clone()),
        };
        let body = form.body().map(str::to_string);
        let frontmatter = form.values().clone();
        let fields =
            cx.new(|cx| FieldForm::new(site.clone(), form, FormLayout::Page, cx).opens_media());
        cx.subscribe_in(&fields, window, Self::on_form_event)
            .detach();

        let body = body.map(|body| {
            if is_markdown(path) {
                let document = DocumentContext {
                    site,
                    path: path.to_string(),
                    entry: entry.clone(),
                    frontmatter,
                };
                let scroll = self.scroll.clone();
                let editor = cx.new(|cx| BodyEditor::new(document, &body, scroll, window, cx));
                cx.subscribe_in(&editor, window, Self::on_body_event)
                    .detach();
                Body::Formatted(editor)
            } else {
                let area = cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .auto_grow(12, usize::MAX)
                        .placeholder("Start writing...")
                        .default_value(body)
                });
                cx.subscribe(&area, |this, area, event, cx| {
                    if let InputEvent::Change = event {
                        let text = area.read(cx).value();
                        this.edit_body(&text, cx);
                    }
                })
                .detach();
                Body::Plain(area)
            }
        });
        let notice = body.as_ref().and_then(|editor| match editor {
            Body::Formatted(editor) => {
                let loss = editor.read(cx).loss.as_ref()?;
                let body = fields.read(cx).form().body().unwrap_or_default();
                Some(body_loss_notice(content, body, loss.line, &loss.source).into())
            }
            Body::Plain(_) => None,
        });
        if notice.is_some() {
            self.tab = EditorTab::Raw;
        }
        self.file = Some(OpenFile {
            path: path.to_string(),
            entry,
            data_entry,
            raw_for_all: notice.is_some(),
            notice,
            fields,
            body,
            raw: None,
        });
        if self.header(cx).content == PaneContent::Raw {
            self.show_raw(window, cx);
        }
        self.retry_unsaved(cx);
        cx.notify();
    }

    /// Saves what couldn't be before, if the schema takes it now.
    fn retry_unsaved(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.file.as_ref().filter(|file| file.raw.is_none()) else {
            return;
        };
        let change = file.fields.update(cx, |fields, cx| {
            fields.update_form(cx, |form| form.retry_unsaved())
        });
        if let Some(change) = change {
            self.save(change, cx);
        }
    }

    /// Shows the session's content, after something other than this pane's
    /// visual editor changed it.
    fn show_content(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = &self.file else { return };
        let session = self.session.read(cx).file();
        let (content, found) = (session.content().to_string(), session.found_entry());
        self.left.sync(&file.path, &content);
        if let Some(raw) = &file.raw {
            if raw.read(cx).value() != content {
                raw.update(cx, |raw, cx| raw.set_value(content, window, cx));
            }
            return;
        }
        let body = file.fields.update(cx, |fields, cx| {
            fields.update_form(cx, |form| {
                match found {
                    Some(found) => form.sync_entry(&content, found),
                    None => form.sync(&content),
                }
                form.body().unwrap_or_default().to_string()
            })
        });
        match &file.body {
            Some(Body::Formatted(editor)) => {
                editor.update(cx, |editor, cx| editor.set_body(&body, cx))
            }
            Some(Body::Plain(area)) if area.read(cx).value() != body => {
                area.update(cx, |area, cx| area.set_value(body, window, cx))
            }
            _ => {}
        }
        self.update_document(cx);
    }

    fn show_raw(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = &mut self.file else { return };
        let content = self.session.read(cx).file().content().to_string();
        let language = language(&file.path);
        let raw = cx.new(|cx| {
            EditorState::new(window, cx)
                .language(language)
                .line_number(true)
                .searchable(true)
                .soft_wrap(true)
                .default_value(content)
        });
        cx.subscribe(&raw, |this, raw, event, cx| {
            if let InputEvent::Change = event {
                let content = raw.read(cx).value().to_string();
                this.session
                    .update(cx, |session, cx| session.edit(content, cx));
            }
        })
        .detach();
        raw.update(cx, |raw, cx| raw.focus(window, cx));
        file.raw = Some(raw);
    }

    /// Searches what is shown: the raw file or the body.
    pub fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let file = self.file.as_ref().filter(|_| self.library.is_none());
        let Some(file) = file else { return };
        if let Some(raw) = &file.raw {
            raw.update(cx, |raw, cx| raw.open_search(false, cx));
        } else if let Some(Body::Formatted(editor)) = &file.body {
            editor.update(cx, |editor, cx| editor.find(window, cx));
        }
    }

    /// Goes to the next match, or the one before.
    pub fn find_again(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let file = self.file.as_ref().filter(|_| self.library.is_none());
        let Some(file) = file else { return };
        if let Some(raw) = &file.raw {
            raw.update(cx, |raw, cx| {
                match (raw.search_session().is_active(), forward) {
                    (false, _) => raw.open_search(false, cx),
                    (true, true) => drop(raw.next_search_match(cx)),
                    (true, false) => drop(raw.previous_search_match(cx)),
                }
            });
        } else if let Some(Body::Formatted(editor)) = &file.body {
            editor.update(cx, |editor, cx| editor.find_again(forward, window, cx));
        }
    }

    fn set_tab(&mut self, tab: EditorTab, window: &mut Window, cx: &mut Context<Self>) {
        self.tab = tab;
        let raw = self.header(cx).content == PaneContent::Raw;
        match &mut self.file {
            Some(file) if !raw => {
                file.raw = None;
                file.notice = None;
                self.show_content(window, cx);
            }
            Some(_) => self.show_raw(window, cx),
            None => {}
        }
        cx.notify();
    }

    /// Leaving developer mode leaves the raw view, as the Tauri app did.
    fn developer_mode_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw_for_all = self.file.as_ref().is_some_and(|file| file.offers_raw(cx));
        if !developer_mode(cx) && !raw_for_all && self.tab != EditorTab::Content {
            self.tab = EditorTab::Content;
            let raw = self.header(cx).content == PaneContent::Raw;
            if let Some(file) = self.file.as_mut().filter(|file| !raw && file.raw.is_some()) {
                file.raw = None;
                self.show_content(window, cx);
            }
        }
        cx.notify();
    }

    /// Follows a file or folder that has another path now.
    fn moved(&mut self, from: &str, to: &str, cx: &mut Context<Self>) {
        self.left.moved(from, to);
        let Some(file) = &self.file else { return };
        let Some(path) = moved_path(&file.path, from, to) else {
            return;
        };
        let entry = self.matching_entry(&path, file.data_entry.as_ref(), cx);
        let Some(file) = &mut self.file else { return };
        file.path = path;
        file.entry = entry;
        self.update_form(cx);
    }

    fn refresh_schema(&mut self, cx: &mut Context<Self>) {
        let Some(file) = &self.file else { return };
        let entry = self.matching_entry(&file.path, file.data_entry.as_ref(), cx);
        if let Some(file) = self.file.as_mut().filter(|file| file.entry != entry) {
            file.entry = entry;
            self.update_form(cx);
        }
        cx.notify();
    }

    fn update_form(&mut self, cx: &mut Context<Self>) {
        let Some(file) = &self.file else { return };
        file.fields.update(cx, |fields, cx| {
            fields.update_form(cx, |form| {
                form.set_path(&file.path);
                form.set_entry(file.entry.clone());
            })
        });
        self.retry_unsaved(cx);
        self.update_document(cx);
        cx.notify();
    }

    /// Tells the body about its frontmatter, which media folders can depend
    /// on.
    fn update_document(&self, cx: &mut Context<Self>) {
        let (Some(site), Some(file)) = (&self.site, &self.file) else {
            return;
        };
        if let Some(Body::Formatted(editor)) = &file.body {
            let document = DocumentContext {
                site: site.clone(),
                path: file.path.clone(),
                entry: file.entry.clone(),
                frontmatter: file.fields.read(cx).form().values().clone(),
            };
            editor.update(cx, |editor, cx| editor.set_document(document, cx));
        }
    }

    fn media(&self) -> Option<MediaContext> {
        Some(MediaContext {
            site: self.site.clone()?,
            session: self.session.clone(),
        })
    }

    fn on_form_event(
        &mut self,
        _: &Entity<FieldForm>,
        event: &FormEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            FormEvent::Changed(change) => {
                self.save(change.clone(), cx);
                self.update_document(cx);
            }
            FormEvent::PickImage(request) => {
                if let Some(context) = self.media() {
                    media::pick_field_image(&context, request, window, cx);
                }
            }
            FormEvent::OpenMedia(image) => cx.emit(EditorEvent::OpenMedia(image.clone())),
            FormEvent::EditTemplate(field) => cx.emit(EditorEvent::EditTemplate(field.clone())),
            FormEvent::EditRows(field) => cx.emit(EditorEvent::EditRows(field.clone())),
        }
    }

    /// Fills a field from a template, as the field's regenerate button
    /// does.
    pub fn regenerate_field(&mut self, path: &ValuePath, template: &str, cx: &mut Context<Self>) {
        let Some(file) = &self.file else { return };
        let change = file.fields.update(cx, |fields, cx| {
            fields.update_form(cx, |form| form.regenerate(path, template))
        });
        if let Some(change) = change {
            self.save(change, cx);
            self.update_document(cx);
        }
    }

    fn on_body_event(
        &mut self,
        editor: &Entity<BodyEditor>,
        event: &BodyEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let BodyEvent::Changed(body) = event {
            self.edit_body(body, cx);
        }
        let Some(context) = self.media() else { return };
        match event {
            BodyEvent::Changed(_) => {}
            BodyEvent::PickMedia => {
                self.pick_media(editor, &context, Vec::new(), None, window, cx);
            }
            BodyEvent::ImportImages(images, location) => {
                let (images, location) = (images.clone(), Some(*location));
                self.pick_media(editor, &context, images, location, window, cx);
            }
            BodyEvent::PickFieldImage(request) => {
                media::pick_field_image(&context, request, window, cx)
            }
            BodyEvent::OpenMedia(image) => cx.emit(EditorEvent::OpenMedia(image.clone())),
            BodyEvent::EditImage(node) => {
                let path = editor.read(cx).image_path(node, cx);
                media::edit_image(&context, node.clone(), path, window, cx);
            }
        }
    }

    /// Picks media, or imports `sources`, for the body: at `location`, or at
    /// the caret.
    fn pick_media(
        &self,
        editor: &Entity<BodyEditor>,
        context: &MediaContext,
        sources: Vec<String>,
        location: Option<DropLocation>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(file) = &self.file else { return };
        let target = MediaTarget {
            document_path: file.path.clone(),
        };
        let editor = editor.downgrade();
        let insert = move |picks: Vec<_>, window: &mut Window, cx: &mut App| {
            editor
                .update(cx, |editor, cx| match location {
                    Some(location) => editor.insert_media_at(&picks, location, window, cx),
                    None => editor.insert_media(&picks, window, cx),
                })
                .ok();
        };
        media::pick_media(context, target, sources, insert, window, cx);
    }

    fn edit_body(&mut self, body: &str, cx: &mut Context<Self>) {
        let Some(file) = &self.file else { return };
        let change = file.fields.update(cx, |fields, cx| {
            fields.update_form(cx, |form| form.edit_body(body))
        });
        if let Some(change) = change {
            self.save(change, cx);
        }
    }

    fn save(&mut self, change: FormChange, cx: &mut Context<Self>) {
        self.session
            .update(cx, |session, cx| session.edit_form(change, cx));
    }

    fn layout(&self, cx: &App) -> SiteLayout {
        let site = self.site.as_ref().map(|site| site.read(cx));
        site.map(|site| site.data.schemas.config.layout.clone())
            .unwrap_or_default()
    }

    fn header(&self, cx: &App) -> EditorHeader {
        let file = self.file.as_ref();
        let site = self.site.as_ref().map(|site| site.read(cx));
        let data_entry = self.session.read(cx).file().data_entry();
        let mut header = editor_header(
            &site.map(|site| site.root()).unwrap_or_default(),
            &self.layout(cx),
            self.path(),
            self.session.read(cx).file().content(),
            file.and_then(|file| file.entry.as_ref()),
            data_entry,
            self.tab,
            developer_mode(cx),
            // Or there would be no way back from it.
            file.is_some_and(|file| file.raw.is_some() || file.offers_raw(cx)),
        );
        if let (Some(entry), Some(file)) = (data_entry, file) {
            header.file_name = data_entry_name(entry, file.fields.read(cx).form().values());
        }
        header
    }

    /// The buttons that choose what this pane shows. Their menus are the
    /// window's, as they can reach past this pane.
    fn render_choosers(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let pane = cx.entity();
        let chooser =
            |id: &'static str, icon, label: &'static str, view, cx: &mut Context<Self>| {
                let pane = pane.clone();
                let measure = canvas(
                    move |bounds, _, cx| {
                        pane.update(cx, |pane, _| match view {
                            SidebarView::Files => pane.files_chooser = bounds,
                            SidebarView::Media => pane.media_chooser = bounds,
                        })
                    },
                    |_, _, _, _| {},
                );
                let button = quiet_button(id, label)
                    .child(Icon::new(icon).with_size(ICON))
                    .selected(self.chooser == Some(view))
                    .on_click(
                        cx.listener(move |_, _, _, cx| cx.emit(EditorEvent::PressChooser(view))),
                    );
                div()
                    .id(SharedString::from(format!("{id}-hover")))
                    .relative()
                    .on_hover(cx.listener(move |_, on: &bool, _, cx| {
                        cx.emit(EditorEvent::HoverChooser(view, *on))
                    }))
                    .child(button)
                    .child(measure.absolute().inset_0())
            };
        h_flex()
            .flex_none()
            .gap_0p5()
            .child(chooser(
                "choose-file",
                IconName::Files,
                "Choose a file",
                SidebarView::Files,
                cx,
            ))
            .child(chooser(
                "choose-library",
                IconName::Image,
                "Choose a media library",
                SidebarView::Media,
                cx,
            ))
    }

    /// The buttons that go through what this pane has shown.
    fn render_history(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (back, forward) = self.can_go;
        h_flex()
            .flex_none()
            .gap_0p5()
            .child(
                icon_button("go-back", IconName::ChevronLeft, "Back")
                    .disabled(!back)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(EditorEvent::GoBack))),
            )
            .child(
                icon_button("go-forward", IconName::ChevronRight, "Forward")
                    .disabled(!forward)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(EditorEvent::GoForward))),
            )
    }

    fn render_library_toolbar(
        &self,
        library: &Entity<LibraryPane>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let title = div()
            .flex_shrink(1.)
            .min_w_0()
            .truncate()
            .text_sm()
            .font_weight(FontWeight::BOLD)
            .child(library.read(cx).label());
        let close = icon_button("close-library", IconName::X, "Close media library").on_click(
            cx.listener(|this, _, _, cx| {
                this.close_library(cx);
                cx.emit(EditorEvent::LibraryClosed);
            }),
        );
        let end = h_flex()
            .flex_none()
            .gap_0p5()
            .child(self.render_history(cx))
            .child(close);
        pane_toolbar(self.render_choosers(cx), title, end, cx)
    }

    fn render_toolbar(
        &mut self,
        state: &EditorHeader,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.filename.update(cx, |filename, cx| {
            filename.show(&state.file_name, window, cx)
        });
        let open = self.file.is_some();
        let title = open.then(|| match state.filename_read_only {
            true => div()
                .truncate()
                .text_center()
                .child(state.file_name.clone())
                .into_any_element(),
            false => self.filename.clone().into_any_element(),
        });
        let title = div()
            .flex_shrink(1.)
            .min_w_0()
            .w(px(420.))
            .text_sm()
            .font_weight(FontWeight::BOLD)
            .opacity(1. - (1. - DIMMED) * self.waiting.shown())
            .children(title);
        let tab = if state.show_raw_action {
            Some((IconName::CodeXml, "Show raw file", EditorTab::Raw))
        } else if state.show_visual_action {
            Some((IconName::FileText, "Show visual editor", EditorTab::Content))
        } else {
            None
        };
        let start = h_flex()
            .flex_none()
            .gap_0p5()
            .child(self.render_choosers(cx))
            .children(tab.map(|(icon, label, tab)| {
                icon_button("switch-tab", icon, label)
                    .on_click(cx.listener(move |this, _, window, cx| this.set_tab(tab, window, cx)))
            }))
            .when(state.filename_template_action, |start| {
                // Tinted while the collection names its files from a template.
                let has_template = state
                    .filename_schema
                    .as_ref()
                    .and_then(|schema| schema.template.as_deref())
                    .is_some_and(|template| !template.is_empty());
                let verb = if has_template { "Edit" } else { "Add" };
                let label = format!("{verb} Filename template");
                start.child(
                    icon_toggle(
                        "filename-template",
                        IconName::Braces,
                        label,
                        has_template,
                        cx,
                    )
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.emit(EditorEvent::EditTemplate(vec![FILENAME.to_string()]));
                    })),
                )
            });
        let end = h_flex()
            .flex_none()
            .gap_0p5()
            .children(state.regenerate_filename.clone().map(|template| {
                icon_button(
                    "regenerate-filename",
                    IconName::RefreshCw,
                    "Regenerate Filename from its template",
                )
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(EditorEvent::RegenerateFilename(template.clone()));
                }))
            }))
            .children(self.render_unsaved(cx))
            .child(self.render_history(cx))
            .when(open, |end| {
                end.child(
                    icon_button("close-editor", IconName::X, "Close editor")
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(EditorEvent::Close))),
                )
            });
        pane_toolbar(start, title, end, cx)
    }

    /// Why the file is shown as text, and the way to the visual editor.
    fn render_body_notice(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let file = self.file.as_ref().filter(|file| file.raw.is_some())?;
        let notice = file.notice.clone()?;
        let go_on = Button::new("edit-visually")
            .label("Edit visually anyway")
            .small()
            .on_click(cx.listener(|this, _, window, cx| {
                this.set_tab(EditorTab::Content, window, cx);
            }));
        Some(
            h_flex()
                .flex_none()
                .p_2()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Alert::warning("body-notice", notice).small()),
                )
                .child(go_on),
        )
    }

    /// Says that some of what the fields show isn't in the file, wherever the
    /// page is scrolled to. Pressed, it shows them.
    fn render_unsaved(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let file = self.file.as_ref()?;
        let notice = unsaved_notice(&file.fields.read(cx).form().unsaved())?;
        let warning = cx.color(Token::TextWarning);
        let button = icon_button("unsaved-fields", IconName::TriangleAlert, notice)
            .text_color(warning)
            .on_click(cx.listener(|this, _, window, cx| {
                this.set_tab(EditorTab::Content, window, cx);
                let Some(file) = &this.file else { return };
                file.fields
                    .update(cx, |fields, cx| fields.show_unsaved(&this.scroll, cx));
            }));
        Some(button)
    }

    /// Opens a file at its body, with the fields above it, out of view. Without
    /// a body it opens at the fields.
    fn start_at_body(&mut self, window: &Window, cx: &App) {
        if self.opening == 0 {
            return;
        }
        self.opening -= 1;
        window.request_animation_frame();
        let Some(file) = &self.file else { return };
        if file.body.is_some() && !file.fields.read(cx).is_empty() {
            self.scroll.scroll_to_top_of_item(1);
        }
    }

    /// Why there's no form, and what's left of an entry that's gone from its
    /// file.
    fn render_notice(
        notice: &FormNotice,
        left_over: Option<String>,
        can_add: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let copy = left_over.clone().map(|text| {
            Button::new("copy-left-over")
                .label("Copy")
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()))
                })
        });
        let left_over = left_over.map(|text| {
            div()
                .p_3()
                .rounded(cx.radius())
                .bg(cx.color(Token::BackgroundPrimaryAlt))
                .font_family(cx.theme().mono_font_family.clone())
                .text_sm()
                .child(text)
        });
        let add = can_add.then(|| {
            Button::new("add-again")
                .label("Add it again")
                .on_click(cx.listener(|this, _, _, cx| this.add_again(cx)))
        });
        column()
            .id("form-notice")
            .size_full()
            .overflow_y_scroll()
            .p_3()
            .gap_3()
            .child(Alert::warning("form-notice", notice.message()))
            .children(left_over)
            .child(h_flex().gap_2().children(add).children(copy))
            .into_any_element()
    }

    fn add_again(&mut self, cx: &mut Context<Self>) {
        let Some(file) = &self.file else { return };
        let change = file.fields.update(cx, |fields, cx| {
            fields.update_form(cx, |form| form.add_again())
        });
        if let Some(change) = change {
            self.save(change, cx);
            self.retry_unsaved(cx);
            cx.notify();
        }
    }

    fn render_content(&self, content: PaneContent, cx: &mut Context<Self>) -> AnyElement {
        let Some(file) = self
            .file
            .as_ref()
            .filter(|_| content != PaneContent::Placeholder)
        else {
            return div().into_any_element();
        };
        if let Some(raw) = &file.raw {
            return Editor::new(raw)
                .appearance(false)
                .bordered(false)
                .h_full()
                .aria_label("File content")
                .into_any_element();
        }
        let fields = file.fields.read(cx);
        if let Some(notice) = fields.form().notice() {
            let (left_over, can_add) = (fields.form().left_over(), fields.form().can_add_again());
            return Self::render_notice(&notice, left_over, can_add, cx);
        }
        let has_fields = !fields.is_empty();
        div()
            .id(SharedString::from(format!("page:{}", file.path)))
            .size_full()
            .overflow_y_scroll()
            // Sideways is for what's in it, as the toolbar.
            .restrict_scroll_to_axis()
            .track_scroll(&self.scroll)
            .map(|page| {
                // Without a body the fields are all there is.
                let fields = has_fields.then(|| {
                    div()
                        .w_full()
                        .map(|fields| match file.body {
                            Some(_) => fields
                                .border_b_1()
                                .border_color(cx.color(Token::BackgroundModifierBorder)),
                            None => fields.min_h_full(),
                        })
                        .bg(cx.color(Token::BackgroundPrimaryAlt))
                        .child(column().p_3().child(file.fields.clone()))
                });
                let body = file.body.as_ref().map(|body| match body {
                    Body::Formatted(editor) => div()
                        .w_full()
                        .min_h_full()
                        .child(editor.clone())
                        .into_any_element(),
                    // As tall as the page, or it couldn't be scrolled to its top.
                    Body::Plain(area) => column()
                        .min_h_full()
                        .p_3()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(cx.color(Token::TextMuted))
                                .child("Body"),
                        )
                        .child(
                            Textarea::new(area)
                                .aria_label("Body")
                                .font_family(cx.theme().mono_font_family.clone()),
                        )
                        .into_any_element(),
                });
                page.children(fields).children(body)
            })
            .into_any_element()
    }
}

/// What's in a wide pane is a column down its middle.
fn column() -> Div {
    v_flex().w_full().max_w(px(760.)).mx_auto()
}

fn is_markdown(path: &str) -> bool {
    let extension = path
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    matches!(extension.as_str(), "md" | "mdx" | "markdown")
}

/// What to highlight a file as.
fn language(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or_default() {
        "md" | "mdx" | "markdown" => "markdown",
        "json" => "json",
        "yml" | "yaml" => "yaml",
        "toml" => "toml",
        // Tags of a template language are plain text in it.
        "html" | "htm" | "njk" | "liquid" | "webc" => "html",
        "css" => "css",
        "js" | "mjs" => "javascript",
        "ts" => "typescript",
        "astro" => "astro",
        _ => "text",
    }
}

impl Render for EditorPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(library) = self.library.clone() {
            let toolbar = self.render_library_toolbar(&library, cx).into_any_element();
            let backdrop = cx.color(Token::BackgroundSecondary);
            return pane_frame(toolbar, library.into_any_element(), backdrop, true, cx);
        }
        let state = self.header(cx);
        let schemas = self
            .site
            .as_ref()
            .map(|site| site.read(cx).data.schemas.clone());
        let notice = schemas.filter(|_| self.file.is_some()).and_then(|schemas| {
            config_error_notice(schemas.error.as_deref(), schemas.has_derived())
        });
        self.start_at_body(window, cx);
        if self.waiting.advance(Instant::now()) {
            window.request_animation_frame();
        }
        let blur = self.waiting.shown();
        if let Some(Body::Formatted(editor)) =
            self.file.as_ref().and_then(|file| file.body.as_ref())
        {
            editor.update(cx, |editor, cx| editor.set_blur(BLUR * blur, cx));
        }
        let left = 1. - (1. - DIMMED) * blur;
        let toolbar = self.render_toolbar(&state, window, cx).into_any_element();
        let content = v_flex()
            .size_full()
            .children(notice.map(|notice| {
                div()
                    .flex_none()
                    .p_2()
                    .child(Alert::warning("schema-notice", notice).small())
            }))
            .children(state.raw_notice.clone().map(|notice| {
                div()
                    .flex_none()
                    .p_2()
                    .child(Alert::warning("raw-notice", notice).small())
            }))
            .children(match state.raw_notice {
                Some(_) => None,
                None => self.render_body_notice(cx),
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .child(
                        div()
                            .size_full()
                            .opacity(left)
                            .child(self.render_content(state.content, cx)),
                    )
                    // What's pressed here now would be meant for the other file.
                    .when(self.waiting.is_open() && blur > 0., |content| {
                        content.child(div().absolute().inset_0().block_mouse_except_scroll())
                    }),
            );
        pane_frame(
            toolbar,
            content.into_any_element(),
            cx.color(Token::BackgroundSecondary),
            true,
            cx,
        )
    }
}
