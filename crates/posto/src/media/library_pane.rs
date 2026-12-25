//! A library or folder of media in the editor's place: its files as a list,
//! and beside it the chosen one with its details, which save as they're typed.

use super::browser::{media_drag, MediaItem, Place};
use super::columns::{Columns, DropTarget, Entry, Listing, Row, Step, LIST_PADDING, ROW_HEIGHT};
use super::grid::file_icon;
use super::import::{import_into, Imported};
use super::index::MediaIndex;
use super::manage::{
    change_media, confirm_delete, delete_media, labeled, metadata_form, move_media, new_folder,
    preview_box, Moving,
};
use super::{media_changed, problem, with_changes, MediaContext, MediaDrag};
use crate::form::{FieldForm, FormEvent};
use crate::site::{SiteEvent, SiteSession};
use crate::ui::{icon_button, notify_error, Thumbnail};
use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Escape, Input, InputEvent, InputState, SelectAll};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _, WindowExt as _,
};
use gpui_kit::{prelude::*, *};
use posto_backend::devserver::DevServerSession;
use posto_core::project::media_library::serialize_image_library_metadata;
use posto_core::project::routes::{readable_route, routes_equal};
use posto_core::MediaLibrary;
use posto_engine::form::{Form, Unsaved};
use posto_engine::media::image_library_metadata::metadata_extension;
use posto_engine::media::image_library_references::{LeftBehind, MediaOutcome};
use posto_engine::media::media_browser::MediaTab;
use posto_engine::media::media_io::{BackendMediaIo, MediaIo as _};
use posto_engine::media::media_manage::{
    filename_error, library_filename_error, rename_file_media_item, save_library_edit, LibraryEdit,
};
use posto_engine::media::mentions::{decoded, document_routes, pages_to_search, MentionedImage};
use posto_richtext::markdown::media::{media_kind, MediaKind};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// Before an image's pages are looked for, which going through the list with
/// the arrow keys shouldn't do for each.
const PAGES_DELAY: Duration = Duration::from_millis(180);
/// Before a closed folder opens for files held over it.
const SPRING_DELAY: Duration = Duration::from_millis(700);
/// Between the steps a column scrolls in while something is held by its edge.
const EDGE_STEP: Duration = Duration::from_millis(16);
/// For what's under the pointer to be drawn after a folder opened there.
const SETTLE_DELAY: Duration = Duration::from_millis(50);
/// A third of the pane the library opens in, within reason. From then on the
/// columns keep their width, and the details take what's left.
const COLUMN_WIDTH: std::ops::RangeInclusive<Pixels> = px(180.)..=px(240.);
/// The least the details get beside the columns. Without room for that they go
/// below them.
const DETAILS_WIDTH: Pixels = px(400.);

/// The chosen file, as far as it can be changed.
struct Details {
    entry: Entry,
    /// The folder it's in, by its path from the top.
    folder: String,
    filename: Entity<InputState>,
    /// A library image's own fields.
    fields: Option<Entity<FieldForm>>,
    /// What its file was last seen to say. The fields only give way when this
    /// changes, so an older read can't undo what's being typed.
    read: Map<String, Value>,
    /// Its description when it was opened, which documents may repeat.
    alt: Option<String>,
    /// Its measurements.
    about: Option<SharedString>,
    renaming: bool,
    error: Option<String>,
    /// The routes of the pages it's on, as far as they're found.
    pages: Vec<SharedString>,
    finding_pages: bool,
}

/// A file for the pane to show once it knows of it.
#[derive(Clone, Debug)]
pub enum Wanted {
    Path(String),
    /// A library's entry, as documents refer to it.
    Entry(String),
    /// As in [`LibraryPane::file`].
    Id(String),
}

impl Wanted {
    fn is(&self, entry: &Entry) -> bool {
        match (self, &entry.item) {
            (Self::Path(path), _) => entry.path() == Some(path),
            (Self::Id(id), item) => item.id() == id,
            (Self::Entry(id), MediaItem::Asset(asset)) => asset.entry_id == *id,
            (Self::Entry(_), MediaItem::File(_)) => false,
        }
    }
}

#[derive(Clone)]
pub enum LibraryEvent {
    /// Another file is shown.
    Shown,
    /// A file that was shown is no more.
    Gone(String),
    /// Show one of the site's pages in the preview.
    OpenPage(SharedString),
}

/// Where what's being dragged would go, and what that would do.
#[derive(PartialEq, Eq)]
struct Dropping {
    /// By its path from the top.
    folder: String,
    verb: &'static str,
}

/// Pages by their routes, as the preview's server last rendered them.
type RenderedPages = Arc<Mutex<HashMap<String, Arc<str>>>>;

impl Details {
    /// What the fields say, as far as it can be saved.
    fn metadata(&self, cx: &App) -> Map<String, Value> {
        match &self.fields {
            Some(fields) => fields.read(cx).form().draft_values(),
            None => self.read.clone(),
        }
    }
}

impl EventEmitter<LibraryEvent> for LibraryPane {}

pub struct LibraryPane {
    context: MediaContext,
    place: Place,
    /// Which of the site's libraries it is, and what that's called.
    value: String,
    label: SharedString,
    /// Whether its files can be renamed and deleted.
    editable: bool,
    listing: Option<Listing>,
    columns: Columns,
    details: Option<Details>,
    /// The name a file is getting, to choose it again under that.
    renamed: Option<String>,
    /// A file to choose once it's here, as it was just imported.
    arriving: Option<Wanted>,
    /// A folder that was just created, to open once it's here.
    new_folder: Option<String>,
    deleting: bool,
    /// What was moved last, and to which folder.
    moved: Option<(Moving, String)>,
    /// Whether that's still going on.
    moving: bool,
    /// The media being dragged, from here or the sidebar. Without any while
    /// something is dragged, it's files from outside the app.
    dragged: Option<MediaDrag>,
    /// What dragging one of several chosen rows takes along.
    chosen_drag: Option<MediaDrag>,
    /// Where the drag is, and the folder there.
    pointer: Point<Pixels>,
    over: Option<DropTarget>,
    /// Set if it can be dropped there.
    drop_into: Option<Dropping>,
    /// Opens the folder there.
    spring: Option<Task<()>>,
    /// Scrolls the column there.
    edge: Option<Task<()>>,
    server: Arc<DevServerSession>,
    /// The route the preview is at, once it's running.
    page: Option<SharedString>,
    rendered: RenderedPages,
    finding: Option<Task<()>>,
    /// Where the pane and the row that leads up were last drawn.
    bounds: Bounds<Pixels>,
    up_bounds: Bounds<Pixels>,
    /// Known once it has been drawn.
    column_width: Option<Pixels>,
    focus: FocusHandle,
}

impl LibraryPane {
    pub fn new(
        context: MediaContext,
        place: Place,
        tab: MediaTab,
        wanted: Option<Wanted>,
        server: Arc<DevServerSession>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let index = context.index(cx);
        cx.observe_in(&index, window, |this, _, window, cx| {
            this.refresh(window, cx);
            cx.notify();
        })
        .detach();
        cx.on_release(|this, cx| drop(this.leave_details(cx)))
            .detach();
        let site = context.site.clone();
        cx.observe_in(&site, window, Self::site_changed).detach();
        cx.subscribe(&site, |this, _, event, cx| {
            if let SiteEvent::FilesChanged(paths) = event {
                let library = format!("{}/", this.root(cx));
                if paths.iter().any(|path| !path.starts_with(&library)) {
                    this.forget_pages();
                }
            }
        })
        .detach();
        let focus = cx.focus_handle().tab_stop(true);
        focus.focus(window, cx);
        let mut pane = Self {
            context,
            // Only shown there, as in the sidebar.
            editable: place.is_editable(),
            place,
            value: tab.value,
            label: tab.label.into(),
            listing: None,
            columns: Columns::new(),
            details: None,
            renamed: None,
            arriving: wanted,
            new_folder: None,
            deleting: false,
            moved: None,
            moving: false,
            dragged: None,
            chosen_drag: None,
            pointer: Point::default(),
            over: None,
            drop_into: None,
            spring: None,
            edge: None,
            server,
            page: None,
            rendered: RenderedPages::default(),
            finding: None,
            bounds: Bounds::default(),
            up_bounds: Bounds::default(),
            column_width: None,
            focus,
        };
        pane.refresh(window, cx);
        pane
    }

    pub fn value(&self) -> &str {
        &self.value
    }

    /// What identifies the file shown.
    pub fn file(&self) -> Option<&str> {
        let details = self.details.as_ref()?;
        Some(details.entry.item.id())
    }

    /// The library shown, unless it's a folder.
    pub fn library(&self) -> Option<&MediaLibrary> {
        match &self.place {
            Place::Library { library, .. } => Some(library),
            Place::Folder(_) => None,
        }
    }

    /// What was typed about the file shown but couldn't be saved.
    pub fn unsaved(&self, cx: &App) -> Vec<(String, Vec<Unsaved>)> {
        let details = self.details.as_ref();
        let fields =
            details.and_then(|details| Some((&details.entry.name, details.fields.as_ref()?)));
        let found = fields.map(|(name, fields)| fields.read(cx).unsaved(name, cx));
        found.unwrap_or_default()
    }

    pub fn label(&self) -> SharedString {
        self.label.clone()
    }

    fn root(&self, cx: &App) -> String {
        self.place.root(&self.context.root(cx))
    }

    /// Returns whether what fits is something else now.
    fn measured(&mut self, bounds: Bounds<Pixels>) -> bool {
        let width = bounds.size.width;
        let first = self.column_width.is_none();
        let third = (width / 3.).clamp(*COLUMN_WIDTH.start(), *COLUMN_WIDTH.end());
        let column = *self.column_width.get_or_insert(third);
        let was_stacked = is_stacked(self.bounds.size.width);
        self.bounds = bounds;
        let room = self.columns.set_room(columns_in(width, column));
        first || room || was_stacked != is_stacked(width)
    }

    /// Says where the preview is, or that it isn't running.
    pub fn set_page(&mut self, page: Option<SharedString>, cx: &mut Context<Self>) {
        let started = self.page.is_none() && page.is_some();
        self.page = page;
        if started {
            self.forget_pages();
            self.find_pages(cx);
        }
    }

    fn forget_pages(&mut self) {
        // One that's still looking keeps its own.
        self.rendered = RenderedPages::default();
    }

    /// Looks for the pages the image shown is on, and opens the first.
    fn find_pages(&mut self, cx: &mut Context<Self>) {
        self.finding = None;
        let running = self.page.is_some();
        let Some(details) = &mut self.details else {
            return;
        };
        details.pages.clear();
        details.finding_pages = running;
        if !running {
            return;
        }
        let site = self.context.site.read(cx);
        let (root, routes) = (site.root(), site.data.routes.clone());
        let groups = self.context.groups(cx);
        let (entry_id, url) = match &details.entry.item {
            MediaItem::Asset(asset) => (Some(asset.entry_id.clone()), asset.image_url.clone()),
            MediaItem::File(_) => (None, None),
        };
        let image = MentionedImage {
            root,
            layout: self.context.config(cx).layout.clone(),
            path: details.entry.path().map(str::to_string),
            entry_id,
            url,
        };
        let (server, rendered) = (self.server.clone(), self.rendered.clone());
        self.finding = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAGES_DELAY).await;
            let (found, pages) = async_channel::unbounded();
            let looking = cx.background_executor().spawn(async move {
                for route in document_routes(&image, &groups, &routes) {
                    if found.is_closed() {
                        return;
                    }
                    if route.certain || server.fetch_page(route.route.clone()).is_ok() {
                        found.try_send(route.route).ok();
                    }
                }
                for route in pages_to_search(&routes) {
                    if found.is_closed() {
                        return;
                    }
                    if rendered_page(&server, &rendered, &route)
                        .is_some_and(|page| image.in_page(&page))
                    {
                        found.try_send(route).ok();
                    }
                }
            });
            while let Ok(route) = pages.recv().await {
                this.update(cx, |this, cx| this.page_found(route.into(), cx))
                    .ok();
            }
            looking.await;
            this.update(cx, |this, cx| {
                if let Some(details) = &mut this.details {
                    details.finding_pages = false;
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn page_found(&mut self, route: SharedString, cx: &mut Context<Self>) {
        let Some(details) = &mut self.details else {
            return;
        };
        let pages = &mut details.pages;
        if pages.iter().any(|known| routes_equal(known, &route)) {
            return;
        }
        if pages.is_empty() {
            cx.emit(LibraryEvent::OpenPage(route.clone()));
        }
        pages.push(route);
        cx.notify();
    }

    /// The library's fields may be others now.
    fn site_changed(
        &mut self,
        _: Entity<SiteSession>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Place::Library { library, .. } = &self.place else {
            return;
        };
        let config = self.context.config(cx);
        let mut libraries = config.media_libraries.iter().flatten();
        let now = libraries.find(|known| known.collection == library.collection);
        let Some(now) = now.filter(|now| *now != library) else {
            return;
        };
        self.place = Place::library(now.clone());
        // The same file is shown again right after.
        self.leave_details(cx);
        self.listing = None;
        self.refresh(window, cx);
    }

    /// Takes what was read since.
    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.context.index(cx);
        let listing = match &self.place {
            Place::Library { library, .. } => {
                Listing::Library(MediaIndex::library(&index, library, cx))
            }
            Place::Folder(folder) => Listing::Folder(MediaIndex::folder(&index, folder, cx)),
        };
        if self.listing.as_ref().is_some_and(|old| old.same(&listing)) {
            return;
        }
        self.listing = Some(listing.clone());
        if listing.loading() {
            return;
        }
        let root = self.root(cx);
        let find = |id: &str| listing.find(&root, &|entry| entry.item.id() == id);
        if self.arrive(window, cx) {
            return;
        }
        if let Some((directory, entry)) = self.renamed.as_deref().and_then(find) {
            self.renamed = None;
            self.follow(entry, cx);
            return self.go(&directory, cx);
        }
        // Whatever else there is now, the folder open stays so if it can.
        let open = self.columns.open().to_string();
        let shown = self.details.as_ref().map(|details| details.entry.item.id());
        let same = shown.and_then(find);
        if same.is_none() && self.renamed.is_some() {
            // Read before the renaming was done.
            return self.go(&open, cx);
        }
        let to = shown.filter(|_| same.is_none());
        if let Some(to) = to.and_then(|id| self.moved_path(id)) {
            let there = find(&to);
            if there.is_some() || self.moving {
                if let Some((directory, entry)) = there {
                    self.follow(entry, cx);
                    if let Some(details) = &mut self.details {
                        details.folder = directory;
                    }
                }
                // Its details stay, and so does the folder it was moved out of.
                self.go(&open, cx);
                self.columns.forget_gone(None);
                return;
            }
        }
        let gone = same.is_none() && shown.is_some();
        if self.columns.selected().len() > 1 {
            for key in self.columns.selected() {
                let gone = Some(key.as_str()) != shown && find(key).is_none();
                if gone && self.moved_path(key).is_none() {
                    cx.emit(LibraryEvent::Gone(key.clone()));
                }
            }
        }
        // The one after it takes its place, or else the one before.
        let beside = || {
            let (column, row) = self.columns.find(shown?)?;
            let (before, after) = self.columns.get(column).rows.split_at(row);
            let mut rows = after.iter().chain(before.iter().rev());
            rows.find_map(|row| find(row.key()))
        };
        let first = || listing.find(&root, &|_| true);
        let chosen = same.or_else(beside).or_else(first);
        if gone {
            // Saving it would bring it back.
            if let Some(details) = self.details.take() {
                let id = details.entry.item.id();
                index.update(cx, |index, _| index.drop_entry_edit(id));
                cx.emit(LibraryEvent::Gone(id.to_string()));
            }
        }
        let Some((directory, entry)) = chosen else {
            self.go(&open, cx);
            self.columns.forget_gone(None);
            return self.open_new_folder(cx);
        };
        let another = self.details.is_none();
        self.show(entry, &directory, window, cx);
        self.go(if another { &directory } else { &open }, cx);
        let shown = self.details.as_ref().map(|details| details.entry.item.id());
        self.columns.forget_gone(shown);
        self.open_new_folder(cx);
    }

    /// Shows this file, now or when it's here.
    pub fn choose(&mut self, wanted: Wanted, window: &mut Window, cx: &mut Context<Self>) {
        self.arriving = Some(wanted);
        self.arrive(window, cx);
    }

    /// Shows the file that was waited for. Returns whether it's here.
    fn arrive(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let root = self.root(cx);
        let wanted = self.arriving.as_ref().zip(self.listing.as_ref());
        let found =
            wanted.and_then(|(wanted, listing)| listing.find(&root, &|entry| wanted.is(entry)));
        let Some((directory, entry)) = found else {
            return false;
        };
        self.arriving = None;
        self.show(entry, &directory, window, cx);
        self.go(&directory, cx);
        self.columns.scroll_to(self.columns.at());
        true
    }

    fn create_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let directory = self.columns.open().to_string();
        let pane = cx.weak_entity();
        let created = move |path: String, window: &mut Window, cx: &mut App| {
            pane.update(cx, |pane, cx| {
                pane.new_folder = Some(path);
                pane.focus.focus(window, cx);
            })
            .ok();
        };
        let place = self.place.clone();
        new_folder(&self.context, place, directory, created, window, cx);
    }

    fn open_new_folder(&mut self, cx: &mut Context<Self>) {
        let root = self.root(cx);
        let (Some(folder), Some(listing)) = (&self.new_folder, &self.listing) else {
            return;
        };
        if self.columns.go_to_folder(listing, &root, folder) {
            self.columns.scroll_to(folder);
            self.new_folder = None;
            cx.notify();
        }
    }

    /// Opens a folder, with what's in it as last read.
    fn go(&mut self, directory: &str, cx: &mut Context<Self>) {
        let root = self.root(cx);
        if let Some(listing) = &self.listing {
            self.columns.go(listing, &root, directory);
        }
        cx.notify();
    }

    /// Keeps to the file shown under its new name, with anything typed since.
    fn follow(&mut self, entry: Entry, cx: &mut Context<Self>) {
        let Some(details) = &mut self.details else {
            return;
        };
        // They have it by its new name now.
        self.rendered = RenderedPages::default();
        details.renaming = false;
        self.columns.set_at(entry.item.id().to_string());
        let MediaItem::Asset(asset) = &entry.item else {
            details.entry = entry;
            return;
        };
        let saved = asset.metadata.clone();
        let path = asset.metadata_path.clone();
        details.alt = alt(&saved);
        details.read = saved.clone();
        details.entry = entry;
        let (Some(fields), Place::Library { library, .. }) = (&details.fields, &self.place) else {
            return;
        };
        let mut typed = fields.read(cx).form().draft_values();
        // Where the image is changed with its name.
        if let Some(key) = library.image_field_path.first() {
            match saved.get(key) {
                Some(image) => typed.insert(key.clone(), image.clone()),
                None => typed.remove(key),
            };
        }
        let more = typed != saved;
        fields.update(cx, |fields, cx| {
            fields.update_form(cx, |form| {
                form.set_path(&path);
                form.set_values(typed);
            })
        });
        if more {
            self.edited(cx);
        }
    }

    /// Shows a file's details, or brings those already shown up to date.
    fn show(&mut self, entry: Entry, folder: &str, window: &mut Window, cx: &mut Context<Self>) {
        let metadata = match &entry.item {
            MediaItem::Asset(asset) => asset.metadata.clone(),
            MediaItem::File(_) => Map::new(),
        };
        if let Some(details) = &mut self.details {
            if details.entry.item.id() == entry.item.id() {
                let editing = self.context.index(cx).read(cx).is_editing(entry.item.id());
                if details.read != metadata && !editing {
                    details.read = metadata.clone();
                    let fields = details.fields.as_ref();
                    let differs = |fields: &&Entity<FieldForm>| {
                        fields.read(cx).form().draft_values() != metadata
                    };
                    if let Some(fields) = fields.filter(differs) {
                        fields.update(cx, |fields, cx| {
                            fields.update_form(cx, |form| form.set_values(metadata))
                        });
                    }
                }
                details.entry = entry;
                return;
            }
        }
        if let Some(notice) = self.leave_details(cx) {
            window.push_notification(Notification::warning(notice), cx);
        }
        let filename = cx.new(|cx| InputState::new(window, cx).default_value(entry.name.clone()));
        cx.subscribe_in(
            &filename,
            window,
            |this, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } | InputEvent::Blur => this.rename(window, cx),
                _ => cx.notify(),
            },
        )
        .detach();
        let fields = match (&entry.item, &self.place, &entry.problems) {
            (MediaItem::Asset(asset), Place::Library { library, .. }, None) => {
                let index = self.context.index(cx);
                let form = index.update(cx, |index, _| {
                    index.entry_form(&asset.metadata_path, library, &metadata)
                });
                let fields = metadata_form(&self.context, form, window, cx);
                cx.subscribe(&fields, |this, _, event, cx| {
                    if let FormEvent::Changed(_) = event {
                        this.edited(cx);
                    }
                })
                .detach();
                Some(fields)
            }
            _ => None,
        };
        self.measure(&entry, cx);
        cx.emit(LibraryEvent::Shown);
        self.columns.set_at(entry.item.id().to_string());
        self.details = Some(Details {
            entry,
            folder: folder.to_string(),
            filename,
            fields,
            alt: alt(&metadata),
            read: metadata,
            about: None,
            renaming: false,
            error: None,
            pages: Vec::new(),
            finding_pages: false,
        });
        self.find_pages(cx);
        self.retry_unsaved(cx);
        cx.notify();
    }

    /// Saves what couldn't be before, if the library takes it now.
    fn retry_unsaved(&mut self, cx: &mut Context<Self>) {
        let details = self.details.as_ref();
        let Some(fields) = details.and_then(|details| details.fields.clone()) else {
            return;
        };
        let change = fields.update(cx, |fields, cx| {
            fields.update_form(cx, |form| form.retry_unsaved())
        });
        if change.is_some() {
            self.edited(cx);
        }
    }

    /// Finds out how large the file is.
    fn measure(&self, entry: &Entry, cx: &mut Context<Self>) {
        let Some(path) = entry
            .preview
            .clone()
            .filter(|path| !path.starts_with("http"))
        else {
            return;
        };
        let id = entry.item.id().to_string();
        let measured = cx.background_executor().spawn(async move {
            let bytes = std::fs::metadata(&path).ok()?.len();
            let dimensions = (media_kind(&path) == MediaKind::Image)
                .then(|| BackendMediaIo.image_details(&path).ok()?.dimensions)
                .flatten()
                .map(|size| (size.width, size.height));
            Some(describe(dimensions, bytes))
        });
        cx.spawn(async move |this, cx| {
            let about = measured.await;
            this.update(cx, |this, cx| {
                let details = this.details.as_mut();
                if let Some(details) = details.filter(|details| details.entry.item.id() == id) {
                    details.about = about.map(Into::into);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Saves what was typed, once typing pauses.
    fn edited(&mut self, cx: &mut Context<Self>) {
        // Its file is about to be another; see `follow`.
        let details = self.details.as_ref().filter(|details| !details.renaming);
        let Some(details) = details else { return };
        let (Some(fields), path) = (&details.fields, details.entry.item.id()) else {
            return;
        };
        if let Some(content) = serialized(path, fields.read(cx).form()) {
            let index = self.context.index(cx);
            index.update(cx, |index, cx| index.edit_entry(path, content, cx));
        }
        cx.notify();
    }

    /// Finishes with the file shown: saves it now, with a name that's still
    /// being typed, and has the documents that use it take over a new
    /// description. Values that couldn't be saved are kept for when it's shown
    /// again; what's returned tells the user.
    fn leave_details(&mut self, cx: &mut App) -> Option<String> {
        let name = self.new_name(cx);
        self.renamed = None;
        let details = self.details.take()?;
        let index = self.context.index(cx);
        let form = details.fields.as_ref();
        let form = form.map(|fields| fields.read(cx).form().clone());
        let notice = index.update(cx, |index, cx| {
            index.save_entries(cx);
            index.leave(&form?)
        });
        let metadata = details.metadata(cx);
        if name.is_none() && (details.renaming || alt(&metadata) == details.alt) {
            return notice;
        }
        let before = details.entry.name.clone();
        let name = name.unwrap_or_else(|| before.clone());
        if let Some(save) = self.save(&details.entry, metadata, cx) {
            let saved = self.context.change(
                move |_| {
                    with_changes(match save(&name, LeftBehind::Ask) {
                        // There's nobody to ask any more, so it keeps its name.
                        Ok(MediaOutcome::Asks(_)) => save(&before, LeftBehind::Leave),
                        done => done,
                    })
                },
                cx,
            );
            cx.spawn(async move |_| {
                if let Some(Err(error)) = saved.await {
                    log::error!("could not save an image's details: {error}");
                }
            })
            .detach();
        }
        notice
    }

    /// What saves a file with its details, under this name. Whatever mentions
    /// it is rewritten to match.
    fn save(
        &self,
        entry: &Entry,
        metadata: Map<String, Value>,
        cx: &App,
    ) -> Option<impl Fn(&str, LeftBehind) -> Result<MediaOutcome, String> + Send + Sync + 'static>
    {
        let (root, config) = (self.context.root(cx), self.context.config(cx));
        let (groups, entry_ids) = (self.context.groups(cx), self.context.entry_ids(cx));
        let (mut item, place) = (entry.item.clone(), self.place.clone());
        if let MediaItem::Asset(asset) = &mut item {
            // What to go back to should this fail: what's saved by now.
            if let Ok(extension) = metadata_extension(&asset.metadata_path) {
                asset.metadata_source = serialize_image_library_metadata(&metadata, extension);
            }
            if !matches!(place, Place::Library { .. }) {
                return None;
            }
        }
        Some(move |filename: &str, left_behind| match (&item, &place) {
            (MediaItem::Asset(asset), Place::Library { library, .. }) => {
                save_library_edit(LibraryEdit {
                    root: &root,
                    config: &config,
                    groups: &groups,
                    library,
                    entry_ids,
                    asset,
                    metadata: &metadata,
                    filename,
                    left_behind,
                })
            }
            _ => rename_file_media_item(
                &root,
                &place.root(&root),
                &config,
                &groups,
                item.id(),
                filename,
                left_behind,
            ),
        })
    }

    fn name_error(&self, cx: &App) -> Option<String> {
        let details = self.details.as_ref()?;
        let name = details.filename.read(cx).value();
        match &details.entry.item {
            MediaItem::File(file) => filename_error(&file.name, &name),
            MediaItem::Asset(asset) => library_filename_error(asset, &name),
        }
    }

    /// The name in the file's field, if it's to get that one.
    fn new_name(&self, cx: &App) -> Option<String> {
        let details = self.details.as_ref()?;
        let name = details.filename.read(cx).value();
        let new = self.editable && !details.renaming && *name != details.entry.name;
        (new && self.name_error(cx).is_none()).then(|| name.to_string())
    }

    fn rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        let (Some(name), Some(details)) = (self.new_name(cx), &self.details) else {
            return;
        };
        let (entry, metadata) = (details.entry.clone(), details.metadata(cx));
        let Some(save) = self.save(&entry, metadata, cx) else {
            return;
        };
        let work = {
            let name = name.clone();
            move |left_behind| save(&name, left_behind)
        };
        let saved = change_media(&self.context, work, window, cx);
        if let Some(details) = &mut self.details {
            details.renaming = true;
            details.error = None;
        }
        self.renamed = Some(renamed_id(entry.item.id(), &entry.item, &name));
        cx.spawn_in(window, async move |this, cx| {
            let error = match saved.await {
                Ok(true) => return,
                Ok(false) => None,
                Err(error) => Some(error),
            };
            this.update_in(cx, |this, window, cx| {
                let details = this.details.as_mut();
                let shown = details.filter(|details| details.entry.item.id() == entry.item.id());
                let Some(details) = shown else {
                    if let Some(error) = error {
                        notify_error(error, window, cx);
                    }
                    return;
                };
                details.renaming = false;
                if error.is_none() {
                    // Called off, so it's no longer the name to give it.
                    let before = details.entry.name.clone();
                    details.filename.update(cx, |input, cx| {
                        if *input.value() == name {
                            input.set_value(before, window, cx);
                        }
                    });
                }
                details.error = error;
                this.renamed = None;
                // What was typed in the meantime.
                this.edited(cx);
            })
            .ok();
        })
        .detach();
    }

    fn reset_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(details) = &mut self.details {
            details.error = None;
            let name = details.entry.name.clone();
            details
                .filename
                .update(cx, |input, cx| input.set_value(name, window, cx));
        }
        self.focus.focus(window, cx);
    }

    /// Deletes the file shown, once that's confirmed.
    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(details) = &self.details else { return };
        let deleting = Moving {
            items: vec![details.entry.item.id().to_string()],
            folders: Vec::new(),
        };
        self.confirm(deleting, window, cx);
    }

    fn confirm(&mut self, deleting: Moving, window: &mut Window, cx: &mut Context<Self>) {
        let place = self.place.clone();
        let focus = self.focus.clone();
        let deleted = move |window: &mut Window, cx: &mut App| {
            // It stays open to say what went wrong.
            if !window.has_active_dialog(cx) {
                focus.focus(window, cx);
            }
        };
        confirm_delete(&self.context, place, deleting, deleted, window, cx);
    }

    /// Deletes the files and folders chosen, `now` or once that's confirmed.
    fn delete_chosen(&mut self, now: bool, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.root(cx);
        let (items, folders) = self.columns.chosen();
        let folders = folders.into_iter().map(|folder| format!("{root}/{folder}"));
        let deleting = Moving {
            items,
            folders: folders.collect(),
        };
        let count = deleting.len();
        if !self.editable || self.deleting || count == 0 || window.has_active_dialog(cx) {
            return;
        }
        if !now {
            return self.confirm(deleting, window, cx);
        }
        self.deleting = true;
        let asking = deleting.clone();
        let deleted = delete_media(&self.context, &self.place, deleting, Vec::new(), cx);
        cx.spawn_in(window, async move |this, cx| {
            let outcome = deleted.await;
            this.update_in(cx, |this, window, cx| {
                this.deleting = false;
                // There's more in those folders than the user can see here.
                if !outcome.asks.is_empty() {
                    return this.confirm(asking, window, cx);
                }
                match outcome.error {
                    Some(error) => notify_error(error, window, cx),
                    None => {
                        let what = if count == 1 { "item" } else { "items" };
                        let message = format!("Deleted {count} {what}.");
                        window.push_notification(Notification::success(message), cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// As in the Finder: up and down go through a column, right and left into a
    /// folder and back out.
    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let modifiers = event.keystroke.modifiers;
        let only = |other: Modifiers| modifiers == other;
        let (plain, shift) = (!modifiers.modified(), only(Modifiers::shift()));
        let command = only(Modifiers::secondary_key(cx));
        let step = match event.keystroke.key.as_str() {
            "backspace" | "delete" if plain || command => {
                cx.stop_propagation();
                return self.delete_chosen(command, window, cx);
            }
            "a" if command => {
                cx.stop_propagation();
                return self.select_all(cx);
            }
            "escape" if plain => {
                if self.columns.select_one() {
                    cx.stop_propagation();
                    self.show_chosen(window, cx);
                }
                return;
            }
            _ if !plain && !shift => return,
            "up" => Step::Up,
            "down" => Step::Down,
            "right" | "enter" => Step::In,
            "left" => Step::Out,
            "home" => Step::First,
            "end" => Step::Last,
            _ => return,
        };
        cx.stop_propagation();
        let root = self.root(cx);
        if let Some(listing) = &self.listing {
            match shift {
                true => self.columns.extend(listing, &root, step),
                false => self.columns.step(listing, &root, step),
            }
        }
        self.show_chosen(window, cx);
        self.columns.scroll_to(self.columns.at());
    }

    fn press(
        &mut self,
        column: usize,
        row: usize,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus.focus(window, cx);
        let root = self.root(cx);
        if let Some(listing) = &self.listing {
            let columns = &mut self.columns;
            if modifiers.shift {
                columns.extend_to(listing, &root, column, row);
            } else if modifiers.secondary(cx) {
                columns.toggle(listing, &root, column, row);
            } else {
                columns.press(listing, &root, column, row);
            }
        }
        self.show_chosen(window, cx);
    }

    fn select_all(&mut self, cx: &mut Context<Self>) {
        let root = self.root(cx);
        if let Some(listing) = &self.listing {
            self.columns.select_all(listing, &root);
        }
        cx.notify();
    }

    fn go_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        let root = self.root(cx);
        if let Some(listing) = &self.listing {
            self.columns.go_up(listing, &root);
        }
        self.columns.scroll_to(self.columns.at());
        cx.notify();
    }

    /// Shows the details of the row the keyboard is at, if it's a file. With a
    /// folder those shown stay.
    fn show_chosen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if self.columns.selected().len() > 1 {
            return;
        }
        let Some((column, row)) = self.columns.find(self.columns.at()) else {
            return;
        };
        let folder = self.columns.get(column).directory.clone();
        if let Some(Row::Entry(entry)) = self.columns.row(column, row) {
            let entry = (**entry).clone();
            self.arriving = None;
            self.show(entry, &folder, window, cx);
        }
    }

    /// The folder at `position`, in the columns or above them.
    fn folder_at(&self, position: Point<Pixels>) -> Option<DropTarget> {
        if !self.editable || !self.bounds.contains(&position) {
            return None;
        }
        let above = self.columns.drop_above();
        let above = above.filter(|_| self.up_bounds.contains(&position));
        above.or_else(|| self.columns.drop_target(position))
    }

    /// Where files dropped at `position` go. Beside the columns that's with the
    /// file shown.
    fn drop_target(&self, position: Point<Pixels>) -> Option<DropTarget> {
        if !self.editable || !self.bounds.contains(&position) {
            return None;
        }
        Some(self.folder_at(position).unwrap_or_else(|| {
            let shown = self.details.as_ref();
            DropTarget {
                folder: shown.map_or_else(String::new, |details| details.folder.clone()),
                opens: None,
            }
        }))
    }

    /// The path of one of its folders.
    fn folder_path(&self, folder: &str, cx: &App) -> String {
        let root = self.root(cx);
        match folder {
            "" => root,
            folder => format!("{root}/{folder}"),
        }
    }

    /// What dropping media on a folder moves, and to where.
    fn moving_into(&self, drag: &MediaDrag, folder: &str, cx: &App) -> Option<(Moving, String)> {
        // A name that's still being changed is about to be another path.
        let busy = self.moving || self.deleting || self.renamed.is_some();
        if busy || drag.scope != self.place.scope() {
            return None;
        }
        let folder = self.folder_path(folder, cx);
        let moving = Moving::dragged(drag).into_folder(&folder)?;
        Some((moving, folder))
    }

    fn drag_files(
        &mut self,
        event: &DragMoveEvent<ExternalPaths>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dragged = None;
        self.drag_over(event.event.position, window, cx);
    }

    fn drag_media(
        &mut self,
        event: &DragMoveEvent<MediaDrag>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dragged.is_none() {
            cx.notify();
        }
        self.dragged = Some(event.drag(cx).clone());
        self.drag_over(event.event.position, window, cx);
    }

    fn drag_over(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            return self.drag_ended();
        }
        self.pointer = position;
        self.aim(cx);
        if self.over.is_none() || self.columns.edge_speed(position) == 0. {
            self.edge = None;
        } else if self.edge.is_none() {
            // The pointer may rest there, so this goes on by itself.
            self.edge = Some(cx.spawn(async move |this, cx| loop {
                cx.background_executor().timer(EDGE_STEP).await;
                let scrolled = this.update(cx, |this, cx| {
                    let more = cx.has_active_drag() && this.columns.edge_speed(this.pointer) != 0.;
                    if more {
                        this.columns.scroll_at_edge(this.pointer);
                        this.aim(cx);
                        cx.notify();
                    }
                    more
                });
                if !scrolled.unwrap_or(false) {
                    break;
                }
            }));
        }
    }

    /// Finds out what's under the pointer, and whether the drag can go there.
    fn aim(&mut self, cx: &mut Context<Self>) {
        let (over, into) = match &self.dragged {
            None => {
                let over = self.drop_target(self.pointer);
                let into = over.as_ref().map(|over| Dropping {
                    folder: over.folder.clone(),
                    verb: "Import",
                });
                (over, into)
            }
            Some(drag) if drag.scope == self.place.scope() => {
                let mut over = self.folder_at(self.pointer);
                let into = over.as_ref().and_then(|over| {
                    self.moving_into(drag, &over.folder, cx)?;
                    Some(Dropping {
                        folder: over.folder.clone(),
                        verb: "Move",
                    })
                });
                if let Some(over) = &mut over {
                    // Not one that's being dragged itself.
                    let dragged = Moving::dragged(drag);
                    over.opens.take_if(|folder| {
                        dragged
                            .moved_path(&self.folder_path(folder, cx), "")
                            .is_some()
                    });
                }
                (over, into)
            }
            Some(_) => (None, None),
        };
        if self.drop_into != into {
            self.drop_into = into;
            cx.notify();
        }
        if self.over == over {
            return;
        }
        let opens = over.as_ref().and_then(|over| over.opens.clone());
        self.over = over;
        self.spring = opens.map(|folder| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SPRING_DELAY).await;
                let opened = this.update(cx, |this, cx| {
                    let held = cx.has_active_drag();
                    if held {
                        this.go(&folder, cx);
                    }
                    held
                });
                if !opened.unwrap_or(false) {
                    return;
                }
                // Something else may be under the pointer now.
                cx.background_executor().timer(SETTLE_DELAY).await;
                this.update(cx, |this, cx| {
                    if cx.has_active_drag() {
                        this.aim(cx);
                    }
                })
                .ok();
            })
        });
    }

    fn drag_ended(&mut self) {
        self.dragged = None;
        self.over = None;
        self.drop_into = None;
        self.spring = None;
        self.edge = None;
    }

    /// Moves what was dropped, with whatever mentions it following.
    fn drop_media(&mut self, drag: &MediaDrag, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        cx.notify();
        let into = self.folder_at(window.mouse_position());
        let into = into.and_then(|into| self.moving_into(drag, &into.folder, cx));
        let Some((moving, folder)) = into.filter(|_| !window.has_active_dialog(cx)) else {
            return;
        };
        let work = move_media(
            &self.context,
            &self.place,
            moving.clone(),
            folder.clone(),
            window,
            cx,
        );
        self.moved = Some((moving.clone(), folder.clone()));
        self.moving = true;
        let shown = self.file().map(str::to_string);
        let shown = shown.filter(|id| self.moved_path(id).is_some());
        if let Some(details) = self.details.as_mut().filter(|_| shown.is_some()) {
            // Saved to its new place once that's known; see `follow`.
            details.renaming = true;
        }
        self.focus.focus(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            this.update_in(cx, |this, window, cx| {
                this.moving = false;
                let error = match result {
                    Ok(true) => None,
                    Ok(false) => Some(None),
                    Err(error) => Some(Some(error)),
                };
                match error {
                    None => {
                        media_changed(window, cx);
                    }
                    Some(error) => {
                        this.moved = None;
                        let details = this.details.as_mut();
                        let still = details
                            .filter(|details| shown.as_deref() == Some(details.entry.item.id()));
                        if let Some(details) = still {
                            details.renaming = false;
                            // What was typed in the meantime.
                            this.edited(cx);
                        }
                        if let Some(error) = error {
                            notify_error(error, window, cx);
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Where something was moved to, if it's among what was moved last.
    fn moved_path(&self, path: &str) -> Option<String> {
        let (moving, folder) = self.moved.as_ref()?;
        moving.moved_path(path, folder)
    }

    /// What dragging these rows takes along.
    fn drag_of<'a>(&self, rows: impl Iterator<Item = &'a Row>, cx: &App) -> Option<MediaDrag> {
        let mut items = Vec::new();
        let mut folders = Vec::new();
        for row in rows {
            match row {
                Row::Entry(entry) => items.push(&entry.item),
                Row::Folder { directory, .. } => folders.push(self.folder_path(directory, cx)),
            }
        }
        media_drag(&self.context.root(cx), &self.place, &items, folders)
    }

    /// A row takes the others along if it's one of those chosen.
    fn row_drag(&self, row: &Row, cx: &App) -> Option<MediaDrag> {
        if !self.editable {
            return None;
        }
        let several = self.chosen_drag.clone();
        several
            .filter(|_| self.columns.is_selected(row.key()))
            .or_else(|| self.drag_of(std::iter::once(row), cx))
    }

    fn is_dragged(&self, row: &Row, cx: &App) -> bool {
        let Some(drag) = &self.dragged else {
            return false;
        };
        let items = &drag.selection.items;
        match row {
            Row::Entry(entry) => items.iter().any(|item| item.id == entry.item.id()),
            Row::Folder { directory, .. } => {
                let path = self.folder_path(directory, cx);
                items.iter().any(|item| item.id == path)
            }
        }
    }

    fn drop_files(&mut self, files: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.drop_target(window.mouse_position()) else {
            return;
        };
        cx.stop_propagation();
        let pane = cx.weak_entity();
        let imported = move |landed: Vec<Imported>, _: &mut Window, cx: &mut App| {
            let first = landed.into_iter().next().map(|imported| match imported {
                Imported::Library { image_path, .. } => image_path,
                Imported::File(path) => path,
            });
            pane.update(cx, |pane, _| pane.arriving = first.map(Wanted::Path))
                .ok();
        };
        import_into(
            &self.context,
            &self.place,
            target.folder,
            files.paths(),
            Rc::new(imported),
            window,
            cx,
        );
        cx.notify();
    }

    fn drops_into(&self, folder: &str) -> bool {
        let into = self.drop_into.as_ref();
        into.is_some_and(|into| into.folder == folder)
    }

    fn render_row(&self, column: usize, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.columns.row(column, index) else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let (hover, selected) = (theme.list_hover, theme.sidebar_accent);
        // Only one row stands out while files are dragged over them.
        let at = self.columns.is_selected(row.key()) && self.drop_into.is_none();
        let (drag, dragged) = (self.row_drag(row, cx), self.is_dragged(row, cx));
        let line = |name: &str| {
            list_row(("media-row", index), name, cx)
                .when(dragged, |line| line.opacity(0.4))
                .when_some(drag, |line, drag| {
                    line.on_drag(drag, |drag, _, _, cx| {
                        cx.stop_propagation();
                        let drag = drag.clone();
                        cx.new(|_| drag)
                    })
                })
                .map(|line| match at {
                    true => line.bg(selected),
                    false => line.hover(move |line| line.bg(hover)),
                })
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    this.press(column, index, event.modifiers(), window, cx)
                }))
        };
        match row {
            Row::Folder { name, directory } => {
                let open = self.columns.leads_to(directory);
                let icon = if open {
                    IconName::FolderOpen
                } else {
                    IconName::Folder
                };
                line(name)
                    .aria_expanded(open)
                    .aria_selected(at)
                    .when(open && !at, |line| line.bg(hover))
                    .when(self.drops_into(directory), |line| {
                        line.bg(cx.theme().primary.opacity(0.2))
                    })
                    .child(row_face(Icon::new(icon).with_size(px(15.)), cx))
                    .child(row_label(name))
                    .child(
                        Icon::new(IconName::ChevronRight)
                            .with_size(px(12.))
                            .text_color(muted),
                    )
                    .into_any_element()
            }
            Row::Entry(entry) => {
                let shown = self.details.as_ref();
                let shown = shown.is_some_and(|details| details.entry.item.id() == entry.item.id());
                let picture = entry.preview.clone().filter(|path| {
                    path.starts_with("http") || media_kind(path) == MediaKind::Image
                });
                let face = match (picture, &entry.preview) {
                    (Some(path), _) => Thumbnail::new(Some(path), 64).into_any_element(),
                    (None, path) => {
                        let icon = path.as_deref().map_or(IconName::ImageOff, file_icon);
                        Icon::new(icon).with_size(px(14.)).into_any_element()
                    }
                };
                line(&entry.name)
                    .aria_selected(at)
                    // Still what the details are of, with the keyboard at a folder.
                    .when(shown && !at, |row| row.bg(hover))
                    .child(row_face(face, cx))
                    .child(row_label(&entry.name))
                    .when(entry.problems.is_some(), |row| {
                        row.child(
                            Icon::new(IconName::TriangleAlert)
                                .with_size(px(13.))
                                .text_color(cx.theme().warning),
                        )
                    })
                    .into_any_element()
            }
        }
    }

    /// The way out of the first column, when the one before has no room.
    fn render_up(&self, above: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let pane = cx.entity();
        let measure = canvas(
            move |bounds, _, cx| pane.update(cx, |pane, _| pane.up_bounds = bounds),
            |_, _, _, _| {},
        );
        let name = match above.rsplit('/').next() {
            Some(name) if !name.is_empty() => name.to_string(),
            _ => self.label.to_string(),
        };
        let theme = cx.theme();
        let (hover, target) = (theme.list_hover, theme.primary.opacity(0.2));
        div()
            .flex_none()
            .relative()
            .w_full()
            .p(LIST_PADDING)
            .border_b_1()
            .border_color(theme.border)
            .child(measure.absolute().inset_0())
            .child(
                list_row("media-up", &format!("Up to {name}"), cx)
                    .text_color(theme.muted_foreground)
                    .map(|line| match self.drops_into(above) {
                        true => line.bg(target),
                        false => line.hover(move |line| line.bg(hover)),
                    })
                    .child(row_face(
                        Icon::new(IconName::FolderUp).with_size(px(15.)),
                        cx,
                    ))
                    .child(row_label(&name))
                    .on_click(cx.listener(|this, _, window, cx| this.go_up(window, cx))),
            )
    }

    fn render_column(&self, index: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let column = self.columns.get(index);
        let first = index == self.columns.shown().start;
        let above = self.columns.above().filter(|_| first);
        let listing = self.listing.as_ref();
        let loading = listing.is_none_or(Listing::loading);
        let error = listing.and_then(Listing::error).filter(|_| first).cloned();
        let empty = column.rows.is_empty() && error.is_none();
        let directory = column.directory.clone();
        let id = SharedString::from(format!("media-column:{directory}"));
        let into = self.drops_into(&directory);
        let target = cx.theme().primary.opacity(0.08);
        let pane = cx.entity();
        let measure = canvas(
            move |bounds, _, cx| {
                pane.update(cx, |pane, _| pane.columns.set_bounds(&directory, bounds))
            },
            |_, _, _, _| {},
        );
        v_flex()
            .size_full()
            .when(into, |list| list.bg(target))
            .children(above.map(|above| self.render_up(above, cx)))
            .children(error.map(|error| div().p_2().child(problem("library-error", error))))
            .child(
                v_flex()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(measure.absolute().inset_0())
                    .when(empty, |list| {
                        let message = match loading {
                            true => "Loading…",
                            false => "There's nothing here yet.",
                        };
                        list.child(
                            div()
                                .p_3()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(message),
                        )
                    })
                    .child(
                        uniform_list(
                            id,
                            column.rows.len(),
                            cx.processor(move |this, range: Range<usize>, _, cx| {
                                range.map(|row| this.render_row(index, row, cx)).collect()
                            }),
                        )
                        .track_scroll(&column.scroll)
                        .flex_1()
                        .p(LIST_PADDING),
                    ),
            )
    }

    /// In place of the details while several files or folders are chosen.
    fn render_selection(&self, count: usize, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .p_3()
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("{count} items selected")),
            )
            .when(self.editable, |selection| {
                selection.child(
                    Button::new("delete-selected")
                        .outline()
                        .small()
                        .icon(IconName::Trash)
                        .label("Delete…")
                        .disabled(self.deleting)
                        .on_click(
                            cx.listener(|this, _, window, cx| {
                                this.delete_chosen(false, window, cx)
                            }),
                        ),
                )
            })
    }

    /// Below the columns: what to do in the folder that's open.
    fn render_footer(&self, stacked: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (hover, focused) = (theme.list_hover, theme.primary.opacity(0.12));
        h_flex()
            .flex_none()
            .w_full()
            .p(LIST_PADDING)
            .border_t_1()
            .when(!stacked, |footer| footer.border_r_1())
            .border_color(theme.border)
            .child(
                list_row("new-media-folder", "New folder", cx)
                    .role(Role::Button)
                    .focusable()
                    .tab_index(0)
                    .text_color(theme.muted_foreground)
                    .hover(move |line| line.bg(hover))
                    .focus_visible(move |line| line.bg(focused))
                    // A press leaves the keyboard with the columns.
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .child(row_face(
                        Icon::new(IconName::FolderPlus).with_size(px(15.)),
                        cx,
                    ))
                    .child(row_label("New folder"))
                    .on_click(cx.listener(|this, _, window, cx| this.create_folder(window, cx))),
            )
    }

    /// Says where what's being dragged would go.
    fn render_drop_note(&self, cx: &App) -> Option<impl IntoElement> {
        let into = self.drop_into.as_ref()?;
        let place = match into.folder.as_str() {
            "" => self.label.to_string(),
            folder => format!("{}/{folder}", self.label),
        };
        let theme = cx.theme();
        Some(
            h_flex()
                .absolute()
                .bottom_3()
                .left_0()
                .right_0()
                .px_3()
                .justify_center()
                .child(
                    div()
                        .max_w_full()
                        .truncate()
                        .px_3()
                        .py_1()
                        .rounded_full()
                        .bg(theme.primary)
                        .text_color(theme.primary_foreground)
                        .text_sm()
                        .child(format!("{} into {place}", into.verb)),
                ),
        )
    }

    /// The file's name, which can be changed there, and what else to do with it.
    fn render_details_toolbar(
        &self,
        details: &Details,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let published = matches!(
            &details.entry.item,
            MediaItem::Asset(asset) if asset.image_url.is_some()
        );
        let name = match self.editable && !published {
            true => div()
                .on_action(cx.listener(|this, _: &Escape, window, cx| this.reset_name(window, cx)))
                .child(
                    Input::new(&details.filename)
                        .small()
                        .appearance(false)
                        .font_weight(FontWeight::BOLD)
                        .disabled(details.renaming)
                        .aria_label("Image filename"),
                ),
            // Where the field has its text.
            false => div()
                .px_2()
                .truncate()
                .text_sm()
                .font_weight(FontWeight::BOLD)
                .child(details.entry.name.clone()),
        };
        h_flex()
            .flex_none()
            .h(px(40.))
            .w_full()
            .px_1()
            .gap_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(name.flex_1().min_w_0())
            .when(self.editable, |toolbar| {
                toolbar.child(
                    icon_button("delete-media", IconName::Trash, "Delete")
                        .text_color(muted)
                        .disabled(details.renaming)
                        .on_click(cx.listener(|this, _, window, cx| this.delete(window, cx))),
                )
            })
    }

    /// The pages the image is on, to open in the preview.
    fn render_pages(&self, details: &Details, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (plain, here) = (theme.foreground.opacity(0.07), theme.primary.opacity(0.14));
        let (muted, link) = (theme.muted_foreground, theme.link);
        let badges = details.pages.iter().enumerate().map(|(index, route)| {
            let page = self.page.as_ref();
            let shown = page.is_some_and(|page| routes_equal(page, route));
            let open = route.clone();
            let label = SharedString::from(readable_route(route));
            div()
                .id(("media-page", index))
                .role(Role::Link)
                .aria_label(label.clone())
                .max_w_full()
                .truncate()
                .px_2()
                .py(px(2.))
                .rounded_full()
                .text_xs()
                .cursor_pointer()
                .map(|badge| match shown {
                    true => badge.bg(here).text_color(link),
                    false => badge.bg(plain).hover(move |badge| badge.bg(here)),
                })
                .child(label)
                .on_click(
                    cx.listener(move |_, _, _, cx| cx.emit(LibraryEvent::OpenPage(open.clone()))),
                )
        });
        let note = match (details.pages.is_empty(), details.finding_pages) {
            (false, _) => None,
            (true, true) => Some("Finding its pages…"),
            (true, false) if self.page.is_none() => Some("Its pages show once the preview runs."),
            (true, false) => Some("Not found on any page."),
        };
        h_flex()
            .flex_wrap()
            .flex_none()
            .w_full()
            .min_h(px(22.))
            .gap_1()
            .children(badges.collect::<Vec<_>>())
            .children(note.map(|note| div().w_full().text_xs().text_color(muted).child(note)))
    }

    fn render_details(&self, details: &Details, cx: &mut Context<Self>) -> impl IntoElement {
        let (muted, danger) = (cx.theme().muted_foreground, cx.theme().danger);
        let url = match &details.entry.item {
            MediaItem::Asset(asset) => asset.image_url.clone(),
            MediaItem::File(_) => None,
        };
        let url = url.map(|url| {
            let url = div().text_xs().text_color(muted).child(url);
            labeled("CDN URL", url, None, cx)
        });
        let failure = self
            .context
            .index(cx)
            .read(cx)
            .entry_failure(details.entry.item.id())
            .map(|error| format!("Could not save image metadata: {error}"));
        let name_error = self.name_error(cx).filter(|_| self.editable);
        let page =
            v_flex()
                // Another file starts at the top.
                .id(SharedString::from(format!(
                    "media-details:{}",
                    details.entry.item.id()
                )))
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scroll()
                .child(
                    v_flex()
                        .w_full()
                        .max_w(px(760.))
                        .mx_auto()
                        .p_3()
                        .pt_2()
                        .gap_3()
                        .children(
                            name_error.map(|error| div().text_xs().text_color(danger).child(error)),
                        )
                        .children(
                            details
                                .error
                                .clone()
                                .or(failure)
                                .map(|error| problem("media-error", error)),
                        )
                        .child(self.render_pages(details, cx))
                        .child(
                            preview_box(details.entry.preview.clone(), cx)
                                .h(px(if is_stacked(self.bounds.size.width) {
                                    160.
                                } else {
                                    260.
                                }))
                                .bg(cx.theme().background),
                        )
                        .children(details.about.clone().map(|about| {
                            div().text_xs().text_center().text_color(muted).child(about)
                        }))
                        .children(details.entry.problems.clone().map(|problems| {
                            let message = format!("This entry can't be used: {problems}.");
                            Alert::warning("media-problems", message).small()
                        }))
                        .children(url)
                        .children(details.fields.clone()),
                );
        v_flex()
            .size_full()
            .child(self.render_details_toolbar(details, cx))
            .child(page)
    }
}

impl Render for LibraryPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !cx.has_active_drag() {
            self.drag_ended();
        }
        let several = self.editable && self.columns.selected().len() > 1;
        self.chosen_drag = several
            .then(|| self.drag_of(self.columns.chosen_rows(), cx))
            .flatten();
        let border = cx.theme().border;
        let details = self.details.as_ref();
        let details = match self.columns.selected().len() {
            0 | 1 => details.map(|details| self.render_details(details, cx).into_any_element()),
            count => Some(self.render_selection(count, cx).into_any_element()),
        };
        let pane = cx.entity();
        let measure = canvas(
            move |bounds, _, cx| {
                if pane.update(cx, |pane, _| pane.measured(bounds)) {
                    // Not while the window is being drawn.
                    cx.defer(move |cx| pane.update(cx, |_, cx| cx.notify()));
                }
            },
            |_, _, _, _| {},
        );
        let pane = h_flex()
            .id("library-pane")
            .relative()
            .size_full()
            .items_start()
            .when(self.editable, |pane| {
                pane.on_drag_move(cx.listener(Self::drag_files))
                    .on_drag_move(cx.listener(Self::drag_media))
                    .on_drop(cx.listener(Self::drop_files))
                    .on_drop(cx.listener(Self::drop_media))
            })
            .child(measure.absolute().inset_0());
        // Nothing until it's known what fits, which is right after.
        let Some(column_width) = self.column_width else {
            return pane;
        };
        let stacked = is_stacked(self.bounds.size.width);
        let width = column_width.min(self.bounds.size.width - DETAILS_WIDTH);
        let shown = self.columns.shown();
        let last = shown.end - 1;
        let columns = shown.map(|index| {
            div()
                .h_full()
                .border_color(border)
                .map(|column| match stacked {
                    true => column.flex_1().min_w_0(),
                    false => column.flex_none().w(width),
                })
                .when(!stacked || index < last, |column| column.border_r_1())
                .child(self.render_column(index, cx))
        });
        let columns = columns.collect::<Vec<_>>();
        let columns = h_flex()
            .id("media-columns")
            .role(Role::Tree)
            .aria_label(self.label.clone())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            // From the Edit menu.
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| this.select_all(cx)))
            .flex_1()
            .min_h_0()
            .w_full()
            .items_start()
            .children(columns);
        let columns = v_flex()
            .flex_none()
            .child(columns)
            .when(self.editable, |columns| {
                columns.child(self.render_footer(stacked, cx))
            })
            .map(|columns| match stacked {
                true => columns
                    .w_full()
                    .h(relative(0.5))
                    .border_b_1()
                    .border_color(border),
                false => columns.h_full(),
            });
        let details = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .bg(cx.theme().muted)
            .map(|side| match stacked {
                true => side.w_full(),
                false => side.h_full(),
            })
            .children(details);
        pane.when(stacked, |pane| pane.flex_col())
            .child(columns)
            .child(details)
            .children(self.render_drop_note(cx))
    }
}

/// A page as the server renders it, or as it did before.
fn rendered_page(
    server: &DevServerSession,
    rendered: &RenderedPages,
    route: &str,
) -> Option<Arc<str>> {
    let pages = || rendered.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(page) = pages().get(route) {
        return Some(page.clone());
    }
    let page: Arc<str> = decoded(&server.fetch_page(route.to_string()).ok()?.html).into();
    pages().insert(route.to_string(), page.clone());
    Some(page)
}

/// A row of a column, for its icon and name.
fn list_row(id: impl Into<ElementId>, name: &str, cx: &App) -> Stateful<Div> {
    h_flex()
        .id(id)
        .role(Role::TreeItem)
        .aria_label(name.to_string())
        .w_full()
        .h(ROW_HEIGHT)
        .px_1p5()
        .gap_1p5()
        .rounded(cx.theme().radius)
        .text_size(px(13.))
        .cursor_pointer()
}

fn row_face(face: impl IntoElement, cx: &App) -> impl IntoElement {
    div()
        .flex_none()
        .size(px(20.))
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .rounded(px(3.))
        .text_color(cx.theme().muted_foreground)
        .child(face)
}

fn row_label(name: &str) -> impl IntoElement {
    div().flex_1().min_w_0().truncate().child(name.to_string())
}

/// Whether a pane this wide has its details below the columns.
fn is_stacked(pane: Pixels) -> bool {
    pane < *COLUMN_WIDTH.start() + DETAILS_WIDTH
}

/// How many columns a pane has room for.
fn columns_in(pane: Pixels, column: Pixels) -> usize {
    let count = match is_stacked(pane) {
        // They share all of it.
        true => pane / *COLUMN_WIDTH.start(),
        false => (pane - DETAILS_WIDTH) / column,
    };
    (count.floor() as usize).max(1)
}

fn alt(metadata: &Map<String, Value>) -> Option<String> {
    metadata.get("alt")?.as_str().map(str::to_string)
}

/// A library entry's file as its form has it.
fn serialized(path: &str, form: &Form) -> Option<String> {
    let extension = metadata_extension(path).ok()?;
    let values = form.draft_values();
    Some(serialize_image_library_metadata(&values, extension))
}

/// What identifies a file once it has this name. A library's entry is known by
/// its own file, which is named after the image.
fn renamed_id(id: &str, item: &MediaItem, name: &str) -> String {
    let directory = &id[..id.rfind('/').map_or(0, |end| end + 1)];
    match item {
        MediaItem::File(_) => format!("{directory}{name}"),
        MediaItem::Asset(_) => {
            let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
            let extension = id.rsplit('.').next().unwrap_or_default().to_lowercase();
            format!("{directory}{stem}.{extension}")
        }
    }
}

/// "4032 × 3024 · 2.1 MB"
fn describe(dimensions: Option<(u32, u32)>, bytes: u64) -> String {
    let size = match bytes {
        0..1_000 => format!("{bytes} bytes"),
        1_000..1_000_000 => format!("{:.0} KB", bytes as f64 / 1e3),
        _ => format!("{:.1} MB", bytes as f64 / 1e6),
    };
    match dimensions {
        Some((width, height)) => format!("{width} × {height} · {size}"),
        None => size,
    }
}

#[cfg(test)]
mod tests {
    // Not everything, as that would have GPUI's `test` with it.
    use super::{columns_in, describe, is_stacked, renamed_id, MediaItem};
    use gpui_kit::px;
    use posto_core::FileEntry;

    #[test]
    fn columns_leave_room_for_the_details() {
        // Beside each other these would leave too little.
        assert!(is_stacked(px(500.)) && !is_stacked(px(600.)));
        assert_eq!(columns_in(px(300.), px(180.)), 1);
        assert_eq!(columns_in(px(500.), px(180.)), 2);
        assert_eq!(columns_in(px(690.), px(230.)), 1);
        assert_eq!(columns_in(px(900.), px(240.)), 2);
        assert_eq!(columns_in(px(1430.), px(230.)), 4);
    }

    #[test]
    fn follows_a_file_to_its_new_name() {
        let file = MediaItem::File(FileEntry::default());
        assert_eq!(renamed_id("/s/a/one.png", &file, "two.png"), "/s/a/two.png");
    }

    #[test]
    fn describes_a_file() {
        assert_eq!(describe(Some((40, 30)), 2_140_000), "40 × 30 · 2.1 MB");
        assert_eq!(describe(None, 1_500), "2 KB");
        assert_eq!(describe(None, 12), "12 bytes");
    }
}
