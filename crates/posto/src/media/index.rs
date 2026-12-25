//! What media the site has, read once and shared by everything that shows it.

use crate::ui::PublishedSizes;
use gpui_kit::{prelude::*, *};
use posto_core::project::media_library::image_srcset;
use posto_core::{FileEntry, MediaLibrary};
use posto_engine::current_file::AUTOSAVE_DELAY;
use posto_engine::editor_pane::left_unsaved_notice;
use posto_engine::file_paths::moved_path;
use posto_engine::form::{Form, Unsaved};
use posto_engine::media::image_library_assets::{
    load_library, store_key, LibrarySnapshot, LibraryStores,
};
use posto_engine::media::image_library_metadata::image_library_metadata_fields;
use posto_engine::media::public_media_files::MediaFolder;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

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
    /// The forms of entries left with values that couldn't be saved. They're
    /// shown again when the entry is.
    left: HashMap<String, Form>,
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
            left: HashMap::new(),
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
    pub fn folder(this: &Entity<Self>, folder: &MediaFolder, cx: &mut App) -> Arc<FolderListing> {
        if let Some(state) = this.read(cx).folders.get(folder) {
            return state.listing.clone();
        }
        this.update(cx, |this, cx| this.load_folder(folder, cx));
        Arc::default()
    }

    fn load_folder(&mut self, folder: &MediaFolder, cx: &mut Context<Self>) {
        let state = self.folders.entry(folder.clone()).or_default();
        if state.loading {
            state.stale = true;
            return;
        }
        state.loading = true;
        let (root, folder) = (self.root.clone(), folder.clone());
        let list = cx.background_executor().spawn({
            let folder = folder.clone();
            async move { folder.list(&root) }
        });
        cx.spawn(async move |this, cx| {
            let listed = list.await;
            this.update(cx, |this, cx| {
                let state = this.folders.entry(folder.clone()).or_default();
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
                    this.load_folder(&folder, cx);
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
                let inside = folder.root(root);
                paths.iter().any(|path| path.starts_with(&inside))
            },
            cx,
        );
    }

    fn reload(
        &mut self,
        library_changed: impl Fn(&str, &MediaLibrary) -> bool,
        folder_changed: impl Fn(&str, &MediaFolder) -> bool,
        cx: &mut Context<Self>,
    ) {
        let libraries = self.libraries.values().map(|state| state.library.clone());
        for library in libraries.collect::<Vec<_>>() {
            if library_changed(&self.root, &library) {
                self.load_library(&library, cx);
            }
        }
        for folder in self.folders.keys().cloned().collect::<Vec<_>>() {
            if folder_changed(&self.root, &folder) {
                self.load_folder(&folder, cx);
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

    /// Forgets an entry's unsaved edit, because the entry is gone.
    pub fn drop_entry_edit(&mut self, path: &str) {
        self.edits.remove(path);
        self.left.remove(path);
    }

    /// Follows a file or folder that has another path now. Saved to the old
    /// one, an entry would be there twice.
    pub fn moved(&mut self, from: &str, to: &str) {
        let follow = |path: String| moved_path(&path, from, to).unwrap_or(path);
        let edits = std::mem::take(&mut self.edits).into_iter();
        self.edits = edits.map(|(path, edit)| (follow(path), edit)).collect();
        let failures = std::mem::take(&mut self.failures).into_iter();
        self.failures = failures.map(|(path, why)| (follow(path), why)).collect();
        let left = std::mem::take(&mut self.left).into_iter();
        self.left = left
            .map(|(path, mut form)| {
                let path = follow(path);
                form.set_path(&path);
                (path, form)
            })
            .collect();
    }

    /// Keeps an entry's form that's no longer shown if it has values that
    /// couldn't be saved. Returns what to tell the user then.
    pub fn leave(&mut self, form: &Form) -> Option<String> {
        let notice = left_unsaved_notice(form.path(), &form.unsaved())?;
        self.left.insert(form.path().to_string(), form.clone());
        Some(notice)
    }

    /// The form of an entry, as it was left if that was with values that
    /// couldn't be saved.
    pub fn entry_form(
        &mut self,
        path: &str,
        library: &MediaLibrary,
        metadata: &Map<String, Value>,
    ) -> Form {
        let fields = image_library_metadata_fields(library);
        match self.left.remove(path) {
            Some(mut form) => {
                form.set_values(metadata.clone());
                form.set_record_fields(fields);
                form
            }
            None => Form::record(path, fields, metadata),
        }
    }

    /// What was left without being saved, by file, for those still there.
    pub fn unsaved(&self) -> Vec<(String, Vec<Unsaved>)> {
        let left = self.left.iter();
        let left = left.filter(|(path, _)| Path::new(path).exists());
        let mut left: Vec<_> = left
            .map(|(path, form)| (path.clone(), form.unsaved()))
            .collect();
        left.sort_by(|(a, _), (b, _)| a.cmp(b));
        left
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

#[cfg(test)]
mod tests {
    use super::MediaIndex;
    use gpui_kit::{prelude::*, TestAppContext};
    use posto_core::MediaLibrary;
    use serde_json::json;
    use std::path::Path;

    #[gpui_kit::test]
    fn values_that_could_not_be_saved_are_kept(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().expect("temp dir");
        let at = |name: &str| format!("{}/{name}", dir.path().to_string_lossy());
        std::fs::write(at("a.yml"), "width: 4\n").expect("entry");
        let library: MediaLibrary = serde_json::from_value(json!({
            "collection": "photos", "base": "photos", "patterns": ["**/*.yml"],
            "metadataExtensions": ["yml"], "imageFieldPath": ["image"],
            "fields": [{ "name": "width", "type": "number", "options": { "min": 1 } }],
        }))
        .expect("library");
        let metadata = json!({ "width": 4 }).as_object().cloned().expect("map");
        let index = cx.new(|cx| MediaIndex::new(at(""), cx));
        index.update(cx, |index, _| {
            let mut form = index.entry_form(&at("a.yml"), &library, &metadata);
            assert_eq!(index.leave(&form), None, "there's nothing to keep");
            form.set_number(&["width".into()], Some(-5.0));
            let notice = index.leave(&form).expect("a notice");
            assert!(notice.contains("a.yml"), "{notice}");
            assert_eq!(index.unsaved().len(), 1, "quitting asks");

            std::fs::rename(at("a.yml"), at("b.yml")).expect("renamed");
            index.moved(&at("a.yml"), &at("b.yml"));
            assert_eq!(index.unsaved()[0].0, at("b.yml"));
            let form = index.entry_form(&at("b.yml"), &library, &metadata);
            assert_eq!(form.unsaved().len(), 1, "it's shown again");
            assert!(index.unsaved().is_empty());

            index.leave(&form);
            std::fs::remove_file(at("b.yml")).expect("removed");
            assert!(index.unsaved().is_empty(), "nothing to ask about");
        });
    }

    #[gpui_kit::test]
    fn an_edit_is_saved_where_its_entry_went(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().expect("temp dir");
        let at = |name: &str| format!("{}/{name}", dir.path().to_string_lossy());
        std::fs::create_dir(at("trip")).expect("folder");
        let index = cx.new(|cx| MediaIndex::new(at(""), cx));
        index.update(cx, |index, cx| {
            index.edit_entry(&at("trip/a.yml"), "alt: A\n".into(), cx);
            std::fs::rename(at("trip"), at("tour")).expect("renamed");
            index.moved(&at("trip"), &at("tour"));
            index.save_entries(cx);
        });
        assert!(!Path::new(&at("trip")).exists());
        assert_eq!(
            std::fs::read_to_string(at("tour/a.yml")).expect("saved"),
            "alt: A\n"
        );
    }
}
