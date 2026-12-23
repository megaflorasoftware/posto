//! What media the site has, read once and shared by everything that shows it.

use crate::ui::PublishedSizes;
use gpui_kit::{prelude::*, *};
use posto_core::project::media_library::image_srcset;
use posto_core::{FileEntry, MediaLibrary};
use posto_engine::current_file::AUTOSAVE_DELAY;
use posto_engine::media::image_library_assets::{
    load_library, store_key, LibrarySnapshot, LibraryStores,
};
use posto_engine::media::public_media_files::{public_media_files, source_image_files};
use std::collections::HashMap;
use std::sync::Arc;

/// Media that isn't in a library.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MediaFolder {
    /// Any file in `public`.
    Public,
    /// The images in `src`.
    Source,
}

impl MediaFolder {
    pub fn name(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Source => "src",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct FolderListing {
    pub files: Vec<FileEntry>,
    pub directories: Vec<String>,
    pub error: Option<String>,
    /// It has been read at least once.
    pub loaded: bool,
}

#[derive(Default)]
struct FolderState {
    listing: Arc<FolderListing>,
    loading: bool,
    /// Something changed while it was being read.
    stale: bool,
}

struct LibraryState {
    library: MediaLibrary,
    snapshot: Arc<LibrarySnapshot>,
}

/// An edited library entry that hasn't been written yet.
struct EntryEdit {
    content: String,
    _save: Task<()>,
}

pub struct MediaIndex {
    root: String,
    stores: LibraryStores,
    libraries: HashMap<String, LibraryState>,
    folders: HashMap<MediaFolder, FolderState>,
    edits: HashMap<String, EntryEdit>,
    /// Why an entry's last save failed.
    failures: HashMap<String, String>,
}

impl MediaIndex {
    pub fn new(root: String, cx: &mut Context<Self>) -> Self {
        cx.on_app_quit(|this, cx| {
            this.save_entries(cx);
            async {}
        })
        .detach();
        cx.on_release(|this, _| this.write_entries()).detach();
        Self {
            root,
            stores: LibraryStores::default(),
            libraries: HashMap::new(),
            folders: HashMap::new(),
            edits: HashMap::new(),
            failures: HashMap::new(),
        }
    }

    /// A library's entries, which start being read the first time.
    pub fn library(
        this: &Entity<Self>,
        library: &MediaLibrary,
        cx: &mut App,
    ) -> Arc<LibrarySnapshot> {
        let key = store_key(&this.read(cx).root, library);
        if let Some(state) = this.read(cx).libraries.get(&key) {
            return state.snapshot.clone();
        }
        this.update(cx, |this, cx| {
            this.load_library(library, cx);
            let snapshot = Arc::new(LibrarySnapshot {
                loading: true,
                ..LibrarySnapshot::default()
            });
            let state = LibraryState {
                library: library.clone(),
                snapshot: snapshot.clone(),
            };
            this.libraries.insert(key, state);
            snapshot
        })
    }

    fn load_library(&mut self, library: &MediaLibrary, cx: &mut Context<Self>) {
        if !self.stores.request_load(&self.root, library) {
            return;
        }
        let (root, library) = (self.root.clone(), library.clone());
        cx.spawn(async move |this, cx| loop {
            let load = {
                let (root, library) = (root.clone(), library.clone());
                cx.background_executor()
                    .spawn(async move { load_library(&root, &library) })
            };
            let loaded = load.await;
            let again = this.update(cx, |this, cx| {
                let again = this.stores.loaded(&root, &library, loaded);
                let snapshot = LibrarySnapshot {
                    loading: false,
                    ..this.stores.snapshot(&root, &library)
                };
                let sizes = &mut cx.default_global::<PublishedSizes>().0;
                sizes.extend(snapshot.assets.iter().filter_map(|asset| {
                    let srcset = image_srcset(&library, &asset.metadata)?;
                    Some((asset.image_url.clone()?, srcset.to_string()))
                }));
                if let Some(state) = this.libraries.get_mut(&store_key(&root, &library)) {
                    state.snapshot = Arc::new(snapshot);
                }
                cx.notify();
                again
            });
            if !again.unwrap_or(false) {
                break;
            }
        })
        .detach();
    }

    /// A folder's files, which start being read the first time.
    pub fn folder(this: &Entity<Self>, folder: MediaFolder, cx: &mut App) -> Arc<FolderListing> {
        if let Some(state) = this.read(cx).folders.get(&folder) {
            return state.listing.clone();
        }
        this.update(cx, |this, cx| this.load_folder(folder, cx));
        Arc::default()
    }

    fn load_folder(&mut self, folder: MediaFolder, cx: &mut Context<Self>) {
        let state = self.folders.entry(folder).or_default();
        if state.loading {
            state.stale = true;
            return;
        }
        state.loading = true;
        let root = self.root.clone();
        let list = cx.background_executor().spawn(async move {
            match folder {
                MediaFolder::Public => public_media_files(&root),
                MediaFolder::Source => source_image_files(&root),
            }
        });
        cx.spawn(async move |this, cx| {
            let listed = list.await;
            this.update(cx, |this, cx| {
                let state = this.folders.entry(folder).or_default();
                state.loading = false;
                state.listing = Arc::new(match listed {
                    Ok(listed) => FolderListing {
                        files: listed.files,
                        directories: listed.directories,
                        error: None,
                        loaded: true,
                    },
                    // What was there stays in view.
                    Err(error) => FolderListing {
                        error: Some(error),
                        loaded: true,
                        ..(*state.listing).clone()
                    },
                });
                if std::mem::take(&mut state.stale) {
                    this.load_folder(folder, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Reads again everything that has been shown.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.reload(|_, _| true, |_, _| true, cx);
    }

    pub fn files_changed(&mut self, paths: &[String], cx: &mut Context<Self>) {
        self.reload(
            |root, library| LibraryStores::touches(root, library, paths),
            |root, folder| {
                let inside = format!("{root}/{}", folder.name());
                paths.iter().any(|path| path.starts_with(&inside))
            },
            cx,
        );
    }

    fn reload(
        &mut self,
        library_changed: impl Fn(&str, &MediaLibrary) -> bool,
        folder_changed: impl Fn(&str, MediaFolder) -> bool,
        cx: &mut Context<Self>,
    ) {
        let libraries = self.libraries.values().map(|state| state.library.clone());
        for library in libraries.collect::<Vec<_>>() {
            if library_changed(&self.root, &library) {
                self.load_library(&library, cx);
            }
        }
        for folder in self.folders.keys().copied().collect::<Vec<_>>() {
            if folder_changed(&self.root, folder) {
                self.load_folder(folder, cx);
            }
        }
    }

    /// Takes an edit to a library entry's file, to be saved once typing
    /// pauses.
    pub fn edit_entry(&mut self, path: &str, content: String, cx: &mut Context<Self>) {
        let save = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(AUTOSAVE_DELAY).await;
            this.update(cx, |this, cx| this.save_entries(cx)).ok();
        });
        let edit = EntryEdit {
            content,
            _save: save,
        };
        self.edits.insert(path.to_string(), edit);
    }

    /// Forgets an entry's unsaved edit, because it is no longer valid.
    pub fn drop_entry_edit(&mut self, path: &str) {
        self.edits.remove(path);
    }

    /// Whether an entry has an edit that isn't written yet.
    pub fn is_editing(&self, path: &str) -> bool {
        self.edits.contains_key(path)
    }

    pub fn entry_failure(&self, path: &str) -> Option<&String> {
        self.failures.get(path)
    }

    /// Writes edited entries now.
    pub fn save_entries(&mut self, cx: &mut Context<Self>) {
        if !self.edits.is_empty() {
            self.write_entries();
            cx.notify();
        }
    }

    /// These files are a few lines long, and writing them in place keeps every
    /// save in order.
    fn write_entries(&mut self) {
        for (path, edit) in self.edits.drain() {
            match posto_backend::fs::write_text_file(path.clone(), edit.content) {
                Ok(()) => {
                    self.failures.remove(&path);
                }
                Err(error) => {
                    log::error!("could not save {path}: {error}");
                    self.failures.insert(path, error);
                }
            }
        }
    }
}
