//! One library or folder of media, a folder at a time.

use super::drag::DragContents;
use super::grid::{file_cards, library_cards, CardGrid, CardState, GridEvent};
use super::index::{FolderListing, MediaFolder, MediaIndex};
use super::{problem, MediaContext, MediaDrag};
use gpui_kit::component::{v_flex, ActiveTheme as _};
use gpui_kit::{prelude::*, *};
use posto_core::project::media_library::ImageLibraryAsset;
use posto_core::{FileEntry, MediaLibrary};
use posto_engine::media::image_library_assets::LibrarySnapshot;
use posto_engine::media::image_library_selection::{
    all_items_selected, select_all_items, visible_library_items, LibraryItems, LibrarySelection,
};
use posto_engine::media::media_browser::{
    default_library_media, file_media_view, library_view, CardModes, FileMediaView, LibraryView,
    MarkdownMediaPick, MediaDragItem, MediaDragSelection, RichTextImagePicker,
};
use posto_richtext::markdown::media::{media_kind, MediaKind};
use serde_json::Map;
use std::sync::Arc;

#[derive(Clone)]
pub enum Place {
    /// A library, or only the part of it inside `subset`.
    Library {
        library: MediaLibrary,
        subset: String,
    },
    Folder(MediaFolder),
}

impl Place {
    pub fn library(library: MediaLibrary) -> Self {
        Self::Library {
            library,
            subset: String::new(),
        }
    }

    /// The folder it shows at the top.
    pub fn root(&self, site: &str) -> String {
        match self {
            Self::Library { library, subset } if subset.is_empty() => {
                format!("{site}/{}", library.base)
            }
            Self::Library { library, subset } => format!("{site}/{}/{subset}", library.base),
            Self::Folder(folder) => format!("{site}/{}", folder.name()),
        }
    }

    /// Names this place for dragging things around inside it.
    fn scope(&self) -> String {
        match self {
            Self::Library { library, .. } => format!("library:{}", library.collection),
            Self::Folder(folder) => folder.name().to_string(),
        }
    }
}

#[derive(Clone)]
pub enum MediaItem {
    File(FileEntry),
    Asset(ImageLibraryAsset),
}

impl MediaItem {
    pub fn id(&self) -> &str {
        match self {
            Self::File(file) => &file.path,
            Self::Asset(asset) => &asset.metadata_path,
        }
    }
}

pub enum BrowserEvent {
    Pick(MediaItem),
    Edit(MediaItem),
    Delete(MediaItem),
    /// Move what was dragged into this folder.
    Move(MediaDrag, String),
    /// Files from outside the app were dropped on this folder.
    Files(Vec<String>, String),
}

enum Listing {
    Library(Arc<LibrarySnapshot>),
    Folder(Arc<FolderListing>),
}

enum View {
    Library(LibraryView),
    Folder(FileMediaView),
}

/// A listing's view of one folder, kept until either changes.
struct Cached {
    listing: Listing,
    directory: String,
    view: View,
}

pub struct MediaBrowser {
    context: MediaContext,
    pub place: Place,
    /// The folder shown, relative to the place's root.
    directory: String,
    selection: LibrarySelection,
    modes: CardModes,
    /// In the sidebar, where things can be dragged.
    in_sidebar: bool,
    scroll: ScrollHandle,
    focus: FocusHandle,
    cached: Option<Cached>,
}

impl EventEmitter<BrowserEvent> for MediaBrowser {}

impl MediaBrowser {
    pub fn new(
        context: &MediaContext,
        place: Place,
        modes: CardModes,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&context.index(cx), |_, _, cx| cx.notify())
            .detach();
        Self {
            context: context.clone(),
            place,
            directory: String::new(),
            selection: LibrarySelection::default(),
            modes,
            in_sidebar: false,
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            cached: None,
        }
    }

    pub fn in_sidebar(mut self) -> Self {
        self.in_sidebar = true;
        self
    }

    pub fn root(&self, cx: &App) -> String {
        self.place.root(&self.context.root(cx))
    }

    pub fn directory(&self) -> &str {
        &self.directory
    }

    /// The absolute path of the folder shown.
    pub fn open_directory(&self, cx: &App) -> String {
        let root = self.root(cx);
        match self.directory.is_empty() {
            true => root,
            false => format!("{root}/{}", self.directory),
        }
    }

    pub fn selection(&self) -> &LibrarySelection {
        &self.selection
    }

    pub fn clear_selection(&mut self, cx: &mut Context<Self>) {
        self.selection.clear();
        cx.notify();
    }

    /// What can be selected in the folder shown.
    fn visible(&self, cx: &mut App) -> LibraryItems {
        let root = self.root(cx);
        match &self.place {
            Place::Library { library, .. } => {
                let library = MediaIndex::library(&self.context.index(cx), library, cx);
                visible_library_items(
                    &root,
                    &self.directory,
                    &library.directories,
                    &library.assets,
                )
            }
            Place::Folder(_) => LibraryItems::default(),
        }
    }

    /// Whether there is anything to select, and whether all of it is.
    pub fn selectable(&self, cx: &mut App) -> (bool, bool) {
        let visible = self.visible(cx);
        let any = visible.asset_ids.len() + visible.folders.len() > 0;
        (any, all_items_selected(&visible, &self.selection))
    }

    pub fn toggle_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let visible = self.visible(cx);
        if all_items_selected(&visible, &self.selection) {
            self.selection.clear();
        } else {
            self.selection = select_all_items(&visible, &self.selection);
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    fn listing(&self, cx: &mut App) -> Listing {
        let index = self.context.index(cx);
        match &self.place {
            Place::Library { library, .. } => {
                Listing::Library(MediaIndex::library(&index, library, cx))
            }
            Place::Folder(folder) => Listing::Folder(MediaIndex::folder(&index, *folder, cx)),
        }
    }

    /// Works out the folder shown again if anything about it changed.
    fn update_view(&mut self, cx: &mut Context<Self>) {
        let listing = self.listing(cx);
        let same = self.cached.as_ref().is_some_and(|cached| {
            cached.directory == self.directory
                && match (&cached.listing, &listing) {
                    (Listing::Library(old), Listing::Library(new)) => Arc::ptr_eq(old, new),
                    (Listing::Folder(old), Listing::Folder(new)) => Arc::ptr_eq(old, new),
                    _ => false,
                }
        });
        if same {
            return;
        }
        let root = self.root(cx);
        // A folder that was moved or deleted can't stay open.
        let directories = match &listing {
            Listing::Library(library) => (!library.loading).then_some(&library.directories),
            Listing::Folder(folder) => folder.loaded.then_some(&folder.directories),
        };
        if let Some(directories) = directories {
            while !self.directory.is_empty()
                && !directories.contains(&format!("{root}/{}", self.directory))
            {
                let parent = self.directory.rfind('/').unwrap_or(0);
                self.directory.truncate(parent);
            }
        }
        let view = match (&listing, &self.place) {
            (
                Listing::Library(library),
                Place::Library {
                    library: of,
                    subset,
                },
            ) => {
                let picker = RichTextImagePicker::new(
                    &self.context.root(cx),
                    "",
                    &self.context.config(cx),
                    None,
                    &Map::new(),
                    false,
                );
                let assets = match subset.is_empty() {
                    true => library.assets.clone(),
                    false => picker.library_assets(of, subset, &library.assets),
                };
                View::Library(library_view(
                    &root,
                    &self.directory,
                    &library.directories,
                    &assets,
                ))
            }
            (Listing::Folder(folder), _) => View::Folder(file_media_view(
                &root,
                &self.directory,
                &folder.directories,
                &folder.files,
            )),
            (Listing::Library(_), Place::Folder(_)) => return,
        };
        self.cached = Some(Cached {
            listing,
            directory: self.directory.clone(),
            view,
        });
    }

    fn item(&self, index: usize) -> Option<MediaItem> {
        match &self.cached.as_ref()?.view {
            View::Library(view) => view
                .assets
                .get(index)
                .map(|card| MediaItem::Asset(card.asset.clone())),
            View::Folder(view) => view.files.get(index).cloned().map(MediaItem::File),
        }
    }

    fn on_grid_event(&mut self, event: GridEvent, window: &mut Window, cx: &mut Context<Self>) {
        let item = |index: usize| self.item(index);
        match event {
            GridEvent::Open(directory) => {
                self.directory = directory;
                self.scroll.set_offset(Point::default());
                cx.notify();
            }
            GridEvent::Select(index) => {
                if let Some(item) = item(index) {
                    self.selection.toggle_asset(item.id());
                    self.focus.focus(window, cx);
                    cx.notify();
                }
            }
            GridEvent::SelectFolder(path) => {
                self.selection.toggle_directory(&path);
                self.focus.focus(window, cx);
                cx.notify();
            }
            GridEvent::Pick(index) => {
                if let Some(item) = item(index) {
                    cx.emit(BrowserEvent::Pick(item));
                }
            }
            GridEvent::Edit(index) => {
                if let Some(item) = item(index) {
                    cx.emit(BrowserEvent::Edit(item));
                }
            }
            GridEvent::Delete(index) => {
                if let Some(item) = item(index) {
                    cx.emit(BrowserEvent::Delete(item));
                }
            }
            GridEvent::Drop(drag, path) => cx.emit(BrowserEvent::Move(drag, path)),
        }
    }

    /// What dragging one item, the whole selection, or a folder carries.
    fn drag(&self, items: &[&MediaItem], folders: Vec<String>, cx: &App) -> Option<MediaDrag> {
        let root = self.context.root(cx);
        let media: Vec<_> = items
            .iter()
            .filter_map(|item| media_pick(&root, &self.place, item))
            .collect();
        let drag_items: Vec<_> = items
            .iter()
            .map(|item| MediaDragItem {
                id: item.id().to_string(),
                kind: Some(match item {
                    MediaItem::File(file) => media_kind(&file.path),
                    MediaItem::Asset(_) => MediaKind::Image,
                }),
            })
            .chain(
                folders
                    .into_iter()
                    .map(|id| MediaDragItem { id, kind: None }),
            )
            .collect();
        let entry = match (items, &self.place) {
            ([MediaItem::Asset(asset)], Place::Library { library, .. }) => {
                Some((library.collection.clone(), asset.entry_id.clone()))
            }
            _ => None,
        };
        (!drag_items.is_empty()).then(|| {
            MediaDrag::new(DragContents {
                selection: MediaDragSelection {
                    media,
                    items: drag_items,
                    from_sidebar: true,
                },
                scope: self.place.scope(),
                entry,
            })
        })
    }

    /// Everything selected, wherever it is, for dragging it together.
    fn selected_items(&self) -> Vec<MediaItem> {
        match self.cached.as_ref().map(|cached| &cached.listing) {
            Some(Listing::Library(library)) => library
                .assets
                .iter()
                .filter(|asset| self.selection.selected.contains(&asset.metadata_path))
                .cloned()
                .map(MediaItem::Asset)
                .collect(),
            Some(Listing::Folder(folder)) => folder
                .files
                .iter()
                .filter(|file| self.selection.selected.contains(&file.path))
                .cloned()
                .map(MediaItem::File)
                .collect(),
            None => Vec::new(),
        }
    }

    fn cards(&self, cx: &App) -> Vec<super::grid::Card> {
        let Some(cached) = &self.cached else {
            return Vec::new();
        };
        let selection = &self.selection;
        let movable = self.modes.inline_selection;
        let group = (self.in_sidebar && !selection.is_empty())
            .then(|| {
                let items = self.selected_items();
                let folders = selection.selected_directories.iter().cloned().collect();
                self.drag(&items.iter().collect::<Vec<_>>(), folders, cx)
            })
            .flatten();
        let state = |selected: bool, single: &dyn Fn() -> Option<MediaDrag>| CardState {
            selected,
            drag: match (self.in_sidebar, selected) {
                (false, _) => None,
                (true, true) => group.clone(),
                (true, false) => single(),
            },
        };
        let folder = |path: &str| {
            state(selection.selected_directories.contains(path), &|| {
                movable
                    .then(|| self.drag(&[], vec![path.to_string()], cx))
                    .flatten()
            })
        };
        match &cached.view {
            View::Library(view) => library_cards(
                view,
                |card| folder(&card.path),
                |card| {
                    let asset = &card.asset;
                    state(selection.selected.contains(&asset.metadata_path), &|| {
                        self.drag(&[&MediaItem::Asset(asset.clone())], Vec::new(), cx)
                    })
                },
            ),
            View::Folder(view) => file_cards(
                view,
                |card| folder(&card.path),
                |file| {
                    state(selection.selected.contains(&file.path), &|| {
                        self.drag(&[&MediaItem::File(file.clone())], Vec::new(), cx)
                    })
                },
            ),
        }
    }

    fn error(&self) -> Option<String> {
        Some(match &self.cached.as_ref()?.listing {
            Listing::Library(library) => {
                format!("Could not read image library: {}", library.error.as_ref()?)
            }
            Listing::Folder(folder) => {
                let error = folder.error.as_ref()?;
                match self.place {
                    Place::Folder(MediaFolder::Source) => {
                        format!("Could not read src images: {error}")
                    }
                    _ => format!("Could not read public media: {error}"),
                }
            }
        })
    }
}

/// What a document stores for an item, and where it is on disk.
fn media_pick(root: &str, place: &Place, item: &MediaItem) -> Option<MarkdownMediaPick> {
    let picker = RichTextImagePicker::new(
        root,
        "",
        &posto_core::PagesConfig::default(),
        None,
        &Map::new(),
        false,
    );
    match (item, place) {
        (MediaItem::Asset(asset), Place::Library { library, .. }) => {
            picker.pick_asset(&default_library_media(library), asset)
        }
        (MediaItem::File(file), Place::Folder(MediaFolder::Public)) => picker
            .pick_public(&file.path, &file.name)
            .filter(|pick| pick.kind == MediaKind::Image),
        // Where it's dropped decides the path, from the source.
        (MediaItem::File(file), _) => Some(MarkdownMediaPick {
            output_path: file.path.clone(),
            source_path: Some(file.path.clone()),
            label: file.name.clone(),
            kind: MediaKind::Image,
            alt: None,
        }),
        (MediaItem::Asset(_), Place::Folder(_)) => None,
    }
}

impl Focusable for MediaBrowser {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for MediaBrowser {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.update_view(cx);
        let empty = self.cached.as_ref().and_then(|cached| {
            let loading = match &cached.listing {
                Listing::Library(library) => library.loading,
                Listing::Folder(folder) => !folder.loaded,
            };
            match &cached.view {
                _ if loading => None,
                View::Library(view) => view.empty,
                View::Folder(view) => view.empty,
            }
        });
        let this = cx.weak_entity();
        let mut modes = self.modes;
        // Once something is selected, clicks go on selecting.
        modes.can_edit &= self.selection.is_empty();
        modes.can_delete &= self.selection.is_empty();
        let grid = CardGrid::new("media-grid", self.cards(cx), &self.scroll, {
            let this = this.clone();
            move |event, window, cx| {
                this.update(cx, |this, cx| this.on_grid_event(event, window, cx))
                    .ok();
            }
        })
        .min_width(if self.in_sidebar { 104. } else { 160. })
        .modes(modes);
        let takes_files = self.in_sidebar && self.modes.inline_selection;
        let grid = if takes_files {
            let onto = this.clone();
            grid.accepts(self.place.scope())
                .on_files(move |paths, folder, _, cx| {
                    onto.update(cx, |_, cx| cx.emit(BrowserEvent::Files(paths, folder)))
                        .ok();
                })
        } else {
            grid
        };
        let highlight = cx.theme().primary.opacity(0.08);
        v_flex()
            .id("media-browser")
            .track_focus(&self.focus)
            .size_full()
            .min_h_0()
            .gap_2()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && !this.selection.is_empty() {
                    cx.stop_propagation();
                    this.clear_selection(cx);
                }
            }))
            .when(takes_files, |browser| {
                browser
                    .drag_over::<ExternalPaths>(move |browser, _, _, _| browser.bg(highlight))
                    .on_drop(cx.listener(|this, files: &ExternalPaths, _, cx| {
                        cx.stop_propagation();
                        let folder = this.open_directory(cx);
                        let files = super::path_strings(files.paths());
                        cx.emit(BrowserEvent::Files(files, folder));
                    }))
            })
            .children(self.error().map(|error| problem("media-error", error)))
            .children(empty.map(|empty| {
                div()
                    .py_4()
                    .text_sm()
                    .text_center()
                    .text_color(cx.theme().muted_foreground)
                    .child(empty)
            }))
            .child(div().flex_1().min_h_0().child(grid))
    }
}
