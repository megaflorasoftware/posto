//! A library or folder of media in the editor's place: its files as a list,
//! and beside it the chosen one with its details, which save as they're typed.

use super::browser::{MediaItem, Place};
use super::grid::file_icon;
use super::import::{import_into, Imported};
use super::index::{FolderListing, MediaIndex};
use super::manage::{confirm_delete, labeled, metadata_form, preview_box, Moving};
use super::{problem, MediaContext};
use crate::form::{FieldForm, FormEvent};
use crate::site::SiteSession;
use crate::ui::{notify_error, Thumbnail};
use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Escape, Input, InputEvent, InputState};
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _, WindowExt as _,
};
use gpui_kit::{prelude::*, *};
use posto_core::project::media_library::serialize_image_library_metadata;
use posto_core::MediaLibrary;
use posto_engine::form::Form;
use posto_engine::media::image_library_assets::LibrarySnapshot;
use posto_engine::media::image_library_metadata::{
    image_library_metadata_fields, metadata_extension,
};
use posto_engine::media::media_browser::{file_media_view, library_view};
use posto_engine::media::media_io::{BackendMediaIo, MediaIo as _};
use posto_engine::media::media_manage::{
    filename_error, library_filename_error, original_library_filename, rename_file_media_item,
    save_library_edit, LibraryEdit,
};
use posto_richtext::markdown::media::{media_kind, MediaKind};
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

const ROW_HEIGHT: Pixels = px(28.);
const LIST_PADDING: Pixels = px(6.);
const INDENT: f32 = 16.;
/// Before a closed folder opens for files held over it.
const SPRING_DELAY: Duration = Duration::from_millis(700);
/// A third of the pane the library opens in, within reason. From then on the
/// list keeps its width, and the details take what's left.
const LIST_WIDTH: std::ops::RangeInclusive<Pixels> = px(180.)..=px(360.);

/// What was last read of the library or folder.
#[derive(Clone)]
enum Listing {
    Library(Arc<LibrarySnapshot>),
    Folder(Arc<FolderListing>),
}

impl Listing {
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Library(one), Self::Library(two)) => Arc::ptr_eq(one, two),
            (Self::Folder(one), Self::Folder(two)) => Arc::ptr_eq(one, two),
            _ => false,
        }
    }

    fn loading(&self) -> bool {
        match self {
            Self::Library(library) => library.loading,
            Self::Folder(folder) => !folder.loaded,
        }
    }

    fn error(&self) -> Option<&String> {
        match self {
            Self::Library(library) => library.error.as_ref(),
            Self::Folder(folder) => folder.error.as_ref(),
        }
    }

    /// A folder's folders, by name and path from the top, and its files.
    fn inside(&self, root: &str, directory: &str) -> (Vec<(String, String)>, Vec<Entry>) {
        let (folders, entries) = match self {
            Self::Library(library) => {
                let view = library_view(root, directory, &library.directories, &library.assets);
                let entries = view.assets.into_iter().map(|card| Entry {
                    name: match card.asset.image_path {
                        Some(_) => original_library_filename(&card.asset),
                        None => card.name,
                    },
                    preview: card.preview,
                    problems: card.problems,
                    item: MediaItem::Asset(card.asset),
                });
                (view.folders, entries.collect())
            }
            Self::Folder(folder) => {
                let view = file_media_view(root, directory, &folder.directories, &folder.files);
                let entries = view.files.into_iter().map(|file| Entry {
                    name: file.name.clone(),
                    preview: Some(file.path.clone()),
                    problems: None,
                    item: MediaItem::File(file),
                });
                (view.folders, entries.collect())
            }
        };
        let folders = folders
            .into_iter()
            .map(|folder| (folder.name, folder.directory));
        (folders.collect(), entries)
    }
}

impl Entry {
    /// The file itself, if it's one of the site's.
    fn path(&self) -> Option<&str> {
        match &self.item {
            MediaItem::File(file) => Some(&file.path),
            MediaItem::Asset(asset) => asset.image_path.as_deref(),
        }
    }
}

/// A file of the list.
#[derive(Clone)]
struct Entry {
    item: MediaItem,
    name: String,
    preview: Option<String>,
    /// What's wrong with a library entry that can't be used.
    problems: Option<String>,
}

enum RowKind {
    Folder {
        name: String,
        /// Its path from the top.
        directory: String,
        open: bool,
    },
    Entry(Box<Entry>),
}

struct Row {
    depth: usize,
    /// The folder it's in, by its path from the top.
    parent: String,
    kind: RowKind,
}

impl Row {
    /// What tells it from the other rows.
    fn key(&self) -> &str {
        match &self.kind {
            RowKind::Folder { directory, .. } => directory,
            RowKind::Entry(entry) => entry.item.id(),
        }
    }

    /// Where files dropped on it go.
    fn folder(&self) -> &str {
        match &self.kind {
            RowKind::Folder { directory, .. } => directory,
            RowKind::Entry(_) => &self.parent,
        }
    }
}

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
}

impl Details {
    /// What the fields say, or while that isn't valid, what's saved.
    fn metadata(&self, cx: &App) -> Map<String, Value> {
        let form = self.fields.as_ref().map(|fields| fields.read(cx).form());
        match form.filter(|form| form.is_valid()) {
            Some(form) => form.values().clone(),
            None => self.read.clone(),
        }
    }
}

pub struct LibraryPane {
    context: MediaContext,
    place: Place,
    /// Which of the site's libraries it is, and what that's called.
    value: String,
    label: SharedString,
    /// Whether its files can be renamed and deleted.
    editable: bool,
    listing: Option<Listing>,
    open: HashSet<String>,
    rows: Rc<Vec<Row>>,
    details: Option<Details>,
    /// The row the keyboard is at: the file shown, or a folder.
    at: String,
    /// The name a file is getting, to choose it again under that.
    renamed: Option<String>,
    /// The path of a file that was just imported, to choose it once it's here.
    arriving: Option<String>,
    /// The folder that files being dragged would go into.
    drop_into: Option<String>,
    /// Opens it.
    spring: Option<Task<()>>,
    /// Where the pane and its list were last drawn.
    bounds: Bounds<Pixels>,
    list_bounds: Bounds<Pixels>,
    /// Known once it has been drawn.
    list_width: Option<Pixels>,
    scroll: UniformListScrollHandle,
    focus: FocusHandle,
}

impl LibraryPane {
    pub fn new(
        context: MediaContext,
        place: Place,
        value: String,
        label: String,
        editable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let index = context.index(cx);
        cx.observe_in(&index, window, |this, _, window, cx| {
            this.refresh(window, cx);
            cx.notify();
        })
        .detach();
        cx.on_release(|this, cx| this.leave_details(cx)).detach();
        let site = context.site.clone();
        cx.observe_in(&site, window, Self::site_changed).detach();
        let focus = cx.focus_handle().tab_stop(true);
        focus.focus(window, cx);
        let mut pane = Self {
            context,
            place,
            value,
            label: label.into(),
            editable,
            listing: None,
            open: HashSet::new(),
            rows: Rc::default(),
            details: None,
            at: String::new(),
            renamed: None,
            arriving: None,
            drop_into: None,
            spring: None,
            bounds: Bounds::default(),
            list_bounds: Bounds::default(),
            list_width: None,
            scroll: UniformListScrollHandle::new(),
            focus,
        };
        pane.refresh(window, cx);
        pane
    }

    pub fn value(&self) -> &str {
        &self.value
    }

    /// The library shown, unless it's a folder.
    pub fn library(&self) -> Option<&MediaLibrary> {
        match &self.place {
            Place::Library { library, .. } => Some(library),
            Place::Folder(_) => None,
        }
    }

    pub fn label(&self) -> SharedString {
        self.label.clone()
    }

    fn root(&self, cx: &App) -> String {
        self.place.root(&self.context.root(cx))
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
            Place::Folder(folder) => Listing::Folder(MediaIndex::folder(&index, *folder, cx)),
        };
        if self.listing.as_ref().is_some_and(|old| old.same(&listing)) {
            return;
        }
        self.listing = Some(listing.clone());
        if listing.loading() {
            return;
        }
        let root = self.root(cx);
        let find = |id: &str| find_entry(&listing, &root, "", &|entry| entry.item.id() == id);
        let arrived = self
            .arriving
            .as_deref()
            .and_then(|path| find_entry(&listing, &root, "", &|entry| entry.path() == Some(path)));
        if let Some((directory, entry)) = arrived {
            self.arriving = None;
            self.reveal(&directory);
            self.show(entry, &directory, window, cx);
            self.rebuild(cx);
            return self.scroll_to_row();
        }
        if let Some((directory, entry)) = self.renamed.as_deref().and_then(find) {
            self.reveal(&directory);
            self.renamed = None;
            self.follow(entry, cx);
            return self.rebuild(cx);
        }
        let shown = self.details.as_ref().map(|details| details.entry.item.id());
        let same = shown.and_then(find);
        if same.is_none() && self.renamed.is_some() {
            // Read before the renaming was done.
            return self.rebuild(cx);
        }
        let gone = same.is_none() && shown.is_some();
        // The one after it takes its place, or else the one before.
        let beside = || {
            let (before, after) = self.rows.split_at(self.row_of(shown?)?);
            let mut rows = after.iter().chain(before.iter().rev());
            rows.find_map(|row| find(row.key()))
        };
        let first = || find_entry(&listing, &root, "", &|_| true);
        let chosen = same.or_else(beside).or_else(first);
        if gone {
            // Saving it would bring it back.
            if let Some(details) = self.details.take() {
                let id = details.entry.item.id();
                index.update(cx, |index, _| index.drop_entry_edit(id));
            }
        }
        if let Some((directory, entry)) = chosen {
            if gone || self.details.is_none() {
                self.reveal(&directory);
            }
            self.show(entry, &directory, window, cx);
        }
        self.rebuild(cx);
    }

    /// Opens the folders that lead to this one, and it.
    fn reveal(&mut self, directory: &str) {
        let mut end = 0;
        for part in directory.split('/').filter(|part| !part.is_empty()) {
            end += part.len() + usize::from(end > 0);
            self.open.insert(directory[..end].to_string());
        }
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let mut rows = Vec::new();
        if let Some(listing) = &self.listing {
            let root = self.root(cx);
            add_rows(listing, &root, "", 0, &self.open, &mut rows);
        }
        self.rows = Rc::new(rows);
        cx.notify();
    }

    fn set_open(&mut self, directory: &str, open: bool, cx: &mut Context<Self>) {
        match open {
            true => self.open.insert(directory.to_string()),
            false => self.open.remove(directory),
        };
        self.rebuild(cx);
    }

    fn row_of(&self, key: &str) -> Option<usize> {
        self.rows.iter().position(|row| row.key() == key)
    }

    /// Keeps to the file shown under its new name, with anything typed since.
    fn follow(&mut self, entry: Entry, cx: &mut Context<Self>) {
        let Some(details) = &mut self.details else {
            return;
        };
        details.renaming = false;
        self.at = entry.item.id().to_string();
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
        let mut typed = fields.read(cx).form().values().clone();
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
                    let differs =
                        |fields: &&Entity<FieldForm>| *fields.read(cx).form().values() != metadata;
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
        self.leave_details(cx);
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
                let form = Form::props(
                    &asset.metadata_path,
                    image_library_metadata_fields(library),
                    metadata.clone(),
                );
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
        self.at = entry.item.id().to_string();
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
        });
        cx.notify();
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
        let content = serialized(path, fields.read(cx).form());
        let index = self.context.index(cx);
        index.update(cx, |index, cx| match content {
            Some(content) => index.edit_entry(path, content, cx),
            None => index.drop_entry_edit(path),
        });
        cx.notify();
    }

    /// Finishes with the file shown: saves it now, with a name that's still
    /// being typed, and has the documents that use it take over a new
    /// description.
    fn leave_details(&mut self, cx: &mut App) {
        let name = self.new_name(cx);
        self.renamed = None;
        let Some(details) = self.details.take() else {
            return;
        };
        let index = self.context.index(cx);
        index.update(cx, |index, cx| index.save_entries(cx));
        let metadata = details.metadata(cx);
        if name.is_none() && (details.renaming || alt(&metadata) == details.alt) {
            return;
        }
        let name = name.unwrap_or_else(|| details.entry.name.clone());
        if let Some(saved) = self.save(&details.entry, metadata, name, cx) {
            cx.spawn(async move |_| {
                if let Err(error) = saved.await {
                    log::error!("could not save an image's details: {error}");
                }
            })
            .detach();
        }
    }

    /// Saves a file with its details, under this name. Whatever mentions it is
    /// rewritten to match.
    fn save(
        &self,
        entry: &Entry,
        metadata: Map<String, Value>,
        filename: String,
        cx: &mut App,
    ) -> Option<Task<Result<(), String>>> {
        let root = self.context.root(cx);
        let groups = self.context.groups(cx);
        let saved = match (&entry.item, &self.place) {
            (MediaItem::File(file), place) => {
                let (path, media_root) = (file.path.clone(), place.root(&root));
                self.context.change(
                    move |_| {
                        rename_file_media_item(&root, &media_root, &groups, &path, &filename)
                            .map(drop)
                    },
                    cx,
                )
            }
            (MediaItem::Asset(asset), Place::Library { library, .. }) => {
                let (mut asset, library) = (asset.clone(), library.clone());
                // What to go back to should this fail: what's saved by now.
                if let Ok(extension) = metadata_extension(&asset.metadata_path) {
                    asset.metadata_source = serialize_image_library_metadata(&metadata, extension);
                }
                let config = self.context.config(cx);
                self.context.change(
                    move |_| {
                        save_library_edit(LibraryEdit {
                            root: &root,
                            config: &config,
                            groups: &groups,
                            library: &library,
                            asset: &asset,
                            metadata: &metadata,
                            filename: &filename,
                        })
                        .map(drop)
                    },
                    cx,
                )
            }
            _ => return None,
        };
        Some(cx.spawn(async move |_| {
            let stopped = || Err("The change was interrupted.".to_string());
            saved.await.unwrap_or_else(stopped)
        }))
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
        let Some(saved) = self.save(&entry, metadata, name.clone(), cx) else {
            return;
        };
        if let Some(details) = &mut self.details {
            details.renaming = true;
            details.error = None;
        }
        self.renamed = Some(renamed_id(entry.item.id(), &entry.item, &name));
        cx.spawn_in(window, async move |this, cx| {
            let Err(error) = saved.await else { return };
            this.update_in(cx, |this, window, cx| {
                let details = this.details.as_mut();
                let shown = details.filter(|details| details.entry.item.id() == entry.item.id());
                let Some(details) = shown else {
                    return notify_error(error, window, cx);
                };
                details.renaming = false;
                details.error = Some(error);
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

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(details) = &self.details else { return };
        let deleting = Moving {
            items: vec![details.entry.item.id().to_string()],
            folders: Vec::new(),
        };
        let place = self.place.clone();
        confirm_delete(&self.context, place, deleting, |_, _| {}, window, cx);
    }

    /// As in the Finder: up and down go through the rows, right and left open
    /// and close folders.
    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() || self.rows.is_empty() {
            return;
        }
        let rows = self.rows.clone();
        let at = self.row_of(&self.at);
        let row = at.map(|at| &rows[at]);
        let folder = row.and_then(|row| match &row.kind {
            RowKind::Folder {
                directory, open, ..
            } => Some((directory, *open)),
            RowKind::Entry(_) => None,
        });
        let next = match (event.keystroke.key.as_str(), folder) {
            ("right", Some((directory, false))) => {
                self.set_open(directory, true, cx);
                None
            }
            ("left", Some((directory, true))) => {
                self.set_open(directory, false, cx);
                None
            }
            // To the folder it's in.
            ("left", _) => at.and_then(|at| {
                let depth = rows[at].depth;
                (0..at).rev().find(|index| rows[*index].depth < depth)
            }),
            ("down", _) | ("right", Some(_)) => Some(at.map_or(0, |at| at + 1)),
            ("up", _) => Some(at.unwrap_or(rows.len()).saturating_sub(1)),
            ("home", _) => Some(0),
            ("end", _) => Some(rows.len() - 1),
            _ => return,
        };
        cx.stop_propagation();
        if let Some(row) = next.and_then(|next| rows.get(next)) {
            self.go_to(row, window, cx);
            self.scroll_to_row();
        }
    }

    fn scroll_to_row(&self) {
        if let Some(at) = self.row_of(&self.at) {
            self.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        }
    }

    /// The folder that files dropped at `position` go into: the one there, or
    /// the one of the file there. Beside the list that's the file shown, and
    /// below the rows it's the top.
    fn folder_at(&self, position: Point<Pixels>) -> Option<&str> {
        if !self.editable || !self.bounds.contains(&position) {
            return None;
        }
        if !self.list_bounds.contains(&position) {
            let shown = self.details.as_ref();
            return Some(shown.map_or("", |details| &details.folder));
        }
        let scrolled = self.scroll.0.borrow().base_handle.offset().y;
        let y = position.y - self.list_bounds.top() - LIST_PADDING - scrolled;
        let row = (y >= px(0.)).then(|| self.rows.get((y / ROW_HEIGHT) as usize));
        Some(row.flatten().map_or("", Row::folder))
    }

    fn drag_files(
        &mut self,
        event: &DragMoveEvent<ExternalPaths>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let into = self.folder_at(event.event.position).map(str::to_string);
        let into = into.filter(|_| !window.has_active_dialog(cx));
        if self.drop_into == into {
            return;
        }
        self.drop_into = into.clone();
        let closed = into.filter(|into| !into.is_empty() && !self.open.contains(into));
        self.spring = closed.map(|folder| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SPRING_DELAY).await;
                this.update(cx, |this, cx| {
                    if cx.has_active_drag() {
                        this.reveal(&folder);
                        this.rebuild(cx);
                    }
                })
                .ok();
            })
        });
        cx.notify();
    }

    fn drop_files(&mut self, files: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        let folder = self.folder_at(window.mouse_position());
        let Some(folder) = folder.map(str::to_string) else {
            return;
        };
        cx.stop_propagation();
        let pane = cx.weak_entity();
        let imported = move |landed: Vec<Imported>, _: &mut Window, cx: &mut App| {
            let first = landed.into_iter().next().map(|imported| match imported {
                Imported::Library { image_path, .. } => image_path,
                Imported::Public(path) => path,
            });
            pane.update(cx, |pane, _| pane.arriving = first).ok();
        };
        import_into(
            &self.context,
            &self.place,
            folder,
            files.paths(),
            Rc::new(imported),
            window,
            cx,
        );
        cx.notify();
    }

    fn go_to(&mut self, row: &Row, window: &mut Window, cx: &mut Context<Self>) {
        self.at = row.key().to_string();
        if let RowKind::Entry(entry) = &row.kind {
            self.arriving = None;
            self.show((**entry).clone(), &row.parent, window, cx);
        }
        cx.notify();
    }

    fn press(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        let rows = self.rows.clone();
        let Some(row) = rows.get(row) else { return };
        self.go_to(row, window, cx);
        if let RowKind::Folder {
            directory, open, ..
        } = &row.kind
        {
            self.set_open(directory, !open, cx);
        }
    }

    fn render_row(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let row = &self.rows[index];
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let (hover, selected) = (theme.list_hover, theme.sidebar_accent);
        let target = theme.primary.opacity(0.2);
        // Only one row stands out while files are dragged over them.
        let at = row.key() == self.at && self.drop_into.is_none();
        let line = |name: &str| {
            h_flex()
                .id(("media-row", index))
                .role(Role::TreeItem)
                .aria_label(name.to_string())
                .w_full()
                .h(ROW_HEIGHT)
                .pl(px(4. + INDENT * row.depth as f32))
                .pr_2()
                .gap_1p5()
                .rounded(theme.radius)
                .text_size(px(13.))
                .cursor_pointer()
                .map(|line| match at {
                    true => line.bg(selected),
                    false => line.hover(move |line| line.bg(hover)),
                })
                .on_click(cx.listener(move |this, _, window, cx| this.press(index, window, cx)))
        };
        let label = |name: &str| div().flex_1().min_w_0().truncate().child(name.to_string());
        match &row.kind {
            RowKind::Folder { name, open, .. } => {
                let (turned, icon) = match open {
                    true => (IconName::ChevronDown, IconName::FolderOpen),
                    false => (IconName::ChevronRight, IconName::Folder),
                };
                line(name)
                    .aria_expanded(*open)
                    .when(self.drop_into.as_deref() == Some(row.key()), |line| {
                        line.bg(target)
                    })
                    .child(Icon::new(turned).with_size(px(12.)).text_color(muted))
                    .child(
                        div()
                            .flex_none()
                            .size(px(20.))
                            .flex()
                            .items_center()
                            .child(Icon::new(icon).with_size(px(15.)).text_color(muted)),
                    )
                    .child(label(name))
                    .into_any_element()
            }
            RowKind::Entry(entry) => {
                let chosen = self
                    .details
                    .as_ref()
                    .is_some_and(|details| details.entry.item.id() == entry.item.id());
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
                    .aria_selected(chosen)
                    // Still what the details are of, with the keyboard at a folder.
                    .when(chosen && !at, |row| row.bg(hover))
                    // Where a folder has its triangle.
                    .child(div().flex_none().w(px(12.)))
                    .child(
                        div()
                            .flex_none()
                            .size(px(20.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .overflow_hidden()
                            .rounded(px(3.))
                            .text_color(muted)
                            .child(face),
                    )
                    .child(label(&entry.name))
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

    fn render_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let listing = self.listing.as_ref();
        let loading = listing.is_none_or(Listing::loading);
        let error = listing.and_then(Listing::error).cloned();
        let empty = self.rows.is_empty() && error.is_none();
        let pane = cx.entity();
        let measure = canvas(
            move |bounds, _, cx| pane.update(cx, |pane, _| pane.list_bounds = bounds),
            |_, _, _, _| {},
        );
        let target = cx.theme().primary.opacity(0.08);
        v_flex()
            .size_full()
            .when(self.drop_into.as_deref() == Some(""), |list| {
                list.bg(target)
            })
            .children(error.map(|error| div().p_2().child(problem("library-error", error))))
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
                v_flex()
                    .id("media-list")
                    .role(Role::Tree)
                    .aria_label(self.label.clone())
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::on_key))
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(measure.absolute().inset_0())
                    .child(
                        uniform_list(
                            "media-rows",
                            self.rows.len(),
                            cx.processor(|this, range: Range<usize>, _, cx| {
                                range.map(|index| this.render_row(index, cx)).collect()
                            }),
                        )
                        .track_scroll(&self.scroll)
                        .flex_1()
                        .p(LIST_PADDING),
                    ),
            )
    }

    /// Says where the files being dragged would go.
    fn render_drop_note(&self, cx: &App) -> Option<impl IntoElement> {
        let folder = self.drop_into.as_deref()?;
        let place = match folder {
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
                        .child(format!("Import into {place}")),
                ),
        )
    }

    fn render_details(&self, details: &Details, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let url = match &details.entry.item {
            MediaItem::Asset(asset) => asset.image_url.clone(),
            MediaItem::File(_) => None,
        };
        let plain = |text: String| div().text_sm().text_color(muted).child(text);
        let name = match url {
            Some(url) => labeled("CDN URL", plain(url).text_xs(), None, cx).into_any_element(),
            None if !self.editable => {
                labeled("Filename", plain(details.entry.name.clone()), None, cx).into_any_element()
            }
            None => {
                let input = Input::new(&details.filename)
                    .small()
                    .disabled(details.renaming)
                    .aria_label("Image filename");
                div()
                    .on_action(
                        cx.listener(|this, _: &Escape, window, cx| this.reset_name(window, cx)),
                    )
                    .child(labeled("Filename", input, self.name_error(cx), cx))
                    .into_any_element()
            }
        };
        let failure = self
            .context
            .index(cx)
            .read(cx)
            .entry_failure(details.entry.item.id())
            .map(|error| format!("Could not save image metadata: {error}"));
        v_flex()
            // Another file starts at the top.
            .id(SharedString::from(format!(
                "media-details:{}",
                details.entry.item.id()
            )))
            .size_full()
            .overflow_y_scroll()
            .bg(cx.theme().muted)
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(760.))
                    .mx_auto()
                    .p_3()
                    .gap_3()
                    .child(
                        preview_box(details.entry.preview.clone(), cx)
                            .h(px(260.))
                            .bg(cx.theme().background),
                    )
                    .children(
                        details.about.clone().map(|about| {
                            div().text_xs().text_center().text_color(muted).child(about)
                        }),
                    )
                    .children(
                        details
                            .error
                            .clone()
                            .or(failure)
                            .map(|error| problem("media-error", error)),
                    )
                    .children(details.entry.problems.clone().map(|problems| {
                        let message = format!("This entry can't be used: {problems}.");
                        Alert::warning("media-problems", message).small()
                    }))
                    .child(name)
                    .children(details.fields.clone())
                    .when(self.editable && details.entry.problems.is_none(), |form| {
                        form.child(
                            h_flex().pt_1().child(
                                Button::new("delete-media")
                                    .ghost()
                                    .small()
                                    .icon(IconName::Trash)
                                    .label("Delete")
                                    .text_color(cx.theme().danger)
                                    .disabled(details.renaming)
                                    .on_click(
                                        cx.listener(|this, _, window, cx| this.delete(window, cx)),
                                    ),
                            ),
                        )
                    }),
            )
    }
}

impl Render for LibraryPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !cx.has_active_drag() {
            self.drop_into = None;
            self.spring = None;
        }
        let border = cx.theme().border;
        let details = self.details.as_ref();
        let details = details.map(|details| self.render_details(details, cx).into_any_element());
        let pane = cx.entity();
        let measure = canvas(
            move |bounds, _, cx| {
                pane.update(cx, |pane, _| {
                    pane.bounds = bounds;
                    let third =
                        (bounds.size.width / 3.).clamp(*LIST_WIDTH.start(), *LIST_WIDTH.end());
                    pane.list_width.get_or_insert(third);
                })
            },
            |_, _, _, _| {},
        );
        let list = div().flex_none().h_full().border_r_1().border_color(border);
        h_flex()
            .id("library-pane")
            .relative()
            .size_full()
            .items_start()
            .when(self.editable, |pane| {
                pane.on_drag_move(cx.listener(Self::drag_files))
                    .on_drop(cx.listener(Self::drop_files))
            })
            .child(measure.absolute().inset_0())
            .child(
                list.map(|list| match self.list_width {
                    Some(width) => list.w(width).max_w(relative(0.5)),
                    None => list
                        .w(relative(1. / 3.))
                        .min_w(*LIST_WIDTH.start())
                        .max_w(*LIST_WIDTH.end()),
                })
                .child(self.render_list(cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .bg(cx.theme().muted)
                    .children(details),
            )
            .children(self.render_drop_note(cx))
    }
}

/// The first file that fits, and the folder it's in: files before folders, as
/// far down as it takes.
fn find_entry(
    listing: &Listing,
    root: &str,
    directory: &str,
    fits: &dyn Fn(&Entry) -> bool,
) -> Option<(String, Entry)> {
    let (folders, entries) = listing.inside(root, directory);
    let here = entries.into_iter().find(|entry| fits(entry));
    here.map(|entry| (directory.to_string(), entry))
        .or_else(|| {
            let mut folders = folders.into_iter();
            folders.find_map(|(_, directory)| find_entry(listing, root, &directory, fits))
        })
}

/// A folder's lines, with those of the folders open inside it.
fn add_rows(
    listing: &Listing,
    root: &str,
    directory: &str,
    depth: usize,
    open: &HashSet<String>,
    rows: &mut Vec<Row>,
) {
    let (folders, entries) = listing.inside(root, directory);
    let parent = directory;
    for (name, directory) in folders {
        let is_open = open.contains(&directory);
        let kind = RowKind::Folder {
            name,
            directory: directory.clone(),
            open: is_open,
        };
        rows.push(Row {
            depth,
            parent: parent.to_string(),
            kind,
        });
        if is_open {
            add_rows(listing, root, &directory, depth + 1, open, rows);
        }
    }
    rows.extend(entries.into_iter().map(|entry| Row {
        depth,
        parent: parent.to_string(),
        kind: RowKind::Entry(Box::new(entry)),
    }));
}

fn alt(metadata: &Map<String, Value>) -> Option<String> {
    metadata.get("alt")?.as_str().map(str::to_string)
}

/// A library entry's file as its form has it, unless that isn't valid.
fn serialized(path: &str, form: &Form) -> Option<String> {
    let extension = metadata_extension(path).ok()?;
    form.is_valid()
        .then(|| serialize_image_library_metadata(form.values(), extension))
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
    use super::{add_rows, describe, find_entry, renamed_id};
    use super::{FolderListing, Listing, MediaItem, Row, RowKind};
    use posto_core::FileEntry;
    use std::sync::Arc;

    fn listing() -> Listing {
        let file = |path: &str| FileEntry {
            name: path.rsplit('/').next().unwrap().to_string(),
            path: path.to_string(),
            ..FileEntry::default()
        };
        Listing::Folder(Arc::new(FolderListing {
            files: vec![
                file("/s/a/b/deep.png"),
                file("/s/a/one.png"),
                file("/s/z.png"),
            ],
            directories: vec!["/s/a".into(), "/s/a/b".into(), "/s/none".into()],
            error: None,
            loaded: true,
        }))
    }

    fn names(open: &[&str]) -> Vec<String> {
        let open = open.iter().map(|open| open.to_string()).collect();
        let mut rows = Vec::new();
        add_rows(&listing(), "/s", "", 0, &open, &mut rows);
        let name = |row: &Row| match &row.kind {
            RowKind::Folder { name, open, .. } => {
                format!(
                    "{}{}{name}",
                    "  ".repeat(row.depth),
                    if *open { "v " } else { "> " }
                )
            }
            RowKind::Entry(entry) => format!("{}{}", "  ".repeat(row.depth), entry.name),
        };
        rows.iter().map(name).collect()
    }

    #[test]
    fn folders_open_in_place() {
        assert_eq!(names(&[]), ["> a", "> none", "z.png"]);
        assert_eq!(
            names(&["a"]),
            ["v a", "  > b", "  one.png", "> none", "z.png"]
        );
        // Open inside one that's closed.
        assert_eq!(names(&["a/b"]), ["> a", "> none", "z.png"]);
    }

    #[test]
    fn a_drop_goes_into_the_folder_or_the_files_own() {
        let open = ["a".to_string(), "a/b".to_string()].into();
        let mut rows = Vec::new();
        add_rows(&listing(), "/s", "", 0, &open, &mut rows);
        let folders: Vec<_> = rows.iter().map(Row::folder).collect();
        // a, a/b, deep.png, one.png, none and z.png.
        assert_eq!(folders, ["a", "a/b", "a/b", "a", "none", ""]);
    }

    #[test]
    fn finds_the_first_file_and_its_folder() {
        let first = find_entry(&listing(), "/s", "", &|_| true).unwrap();
        assert_eq!((first.0.as_str(), first.1.name.as_str()), ("", "z.png"));
        let deep = find_entry(&listing(), "/s", "", &|entry| entry.name == "deep.png").unwrap();
        assert_eq!(deep.0, "a/b");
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
