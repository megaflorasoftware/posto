//! What media the site has, read once and shared by everything that shows it.

use crate::ui::PublishedSizes;
use gpui_kit::{prelude::*, *};
use posto_backend::format::{end_of_closing, end_of_quitting, Patience};
use posto_backend::save::tidy_while;
use posto_core::project::layout::SiteLayout;
use posto_core::project::media_library::image_srcset;
use posto_core::{FileEntry, MediaLibrary};
use posto_engine::current_file::AUTOSAVE_DELAY;
use posto_engine::editor_pane::left_unsaved_notice;
use posto_engine::file_paths::moved_path;
use posto_engine::form::{Form, Unsaved};
use posto_engine::media::entry_save::{save_entry, with_edits, Both, EntrySaved};
use posto_engine::media::image_library_assets::{
    load_library, store_key, LibrarySnapshot, LibraryStores,
};
use posto_engine::media::image_library_metadata::image_library_metadata_fields;
use posto_engine::media::public_media_files::MediaFolder;
use serde_json::{Map, Value};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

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

/// An edited library entry that hasn't been written yet, or couldn't be.
struct EntryEdit {
    values: Map<String, Value>,
    _save: Task<()>,
}

/// Files being formatted.
struct Tidying {
    paths: BTreeSet<String>,
    stopped: Arc<AtomicBool>,
}

/// Something about an entry's save that the user has to know.
pub enum EntryEvent {
    /// The same value changed elsewhere. Ask, then call
    /// [`MediaIndex::resolve_conflict`].
    Conflict(String),
    Failed(String),
}

impl EventEmitter<EntryEvent> for MediaIndex {}

pub struct MediaIndex {
    root: String,
    stores: LibraryStores,
    libraries: HashMap<String, LibraryState>,
    folders: HashMap<MediaFolder, FolderState>,
    edits: HashMap<String, EntryEdit>,
    /// By path, the values on disk that an entry's form started from, which
    /// tell what was edited here from what changed there.
    bases: HashMap<String, Map<String, Value>>,
    /// The entries whose edits wait for the user to choose.
    conflicts: HashSet<String>,
    /// While other work changes files, entries aren't written.
    held: usize,
    /// Why an entry's last save failed.
    failures: HashMap<String, String>,
    /// Files that were written and still have to be formatted, which takes too long
    /// to do here.
    untidy: BTreeSet<String>,
    tidying: Option<Tidying>,
    /// The forms of entries left with values that couldn't be saved. They're
    /// shown again when the entry is.
    left: HashMap<String, Form>,
}

impl MediaIndex {
    pub fn new(root: String, cx: &mut Context<Self>) -> Self {
        cx.on_app_quit(|this, _| {
            this.write_last(end_of_quitting());
            async {}
        })
        .detach();
        cx.on_release(|this, _| this.write_last(end_of_closing()))
            .detach();
        Self {
            root,
            stores: LibraryStores::default(),
            libraries: HashMap::new(),
            folders: HashMap::new(),
            edits: HashMap::new(),
            bases: HashMap::new(),
            conflicts: HashSet::new(),
            held: 0,
            failures: HashMap::new(),
            untidy: BTreeSet::new(),
            tidying: None,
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
    pub fn edit_entry(&mut self, path: &str, values: Map<String, Value>, cx: &mut Context<Self>) {
        let save = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(AUTOSAVE_DELAY).await;
            this.update(cx, |this, cx| this.save_entries(cx)).ok();
        });
        let edit = EntryEdit {
            values,
            _save: save,
        };
        self.edits.insert(path.to_string(), edit);
    }

    /// Forgets an entry's unsaved edit, because the entry is gone.
    pub fn drop_entry_edit(&mut self, path: &str) {
        self.edits.remove(path);
        self.left.remove(path);
        self.conflicts.remove(path);
        self.failures.remove(path);
    }

    /// Notes that an entry's form shows these values, as they were read.
    pub fn read_entry(&mut self, path: &str, values: &Map<String, Value>) {
        self.bases.insert(path.to_string(), values.clone());
    }

    /// What an entry's form should show now that the entry was read again: that,
    /// with what was typed since the form last did.
    pub fn with_edits(
        &mut self,
        path: &str,
        typed: &Map<String, Value>,
        read: &Map<String, Value>,
    ) -> Map<String, Value> {
        let values = match self.bases.get(path) {
            Some(base) => with_edits(base, typed, read),
            None => read.clone(),
        };
        self.read_entry(path, read);
        values
    }

    /// Follows a file or folder that has another path now. Saved to the old
    /// one, an entry would be there twice.
    pub fn moved(&mut self, from: &str, to: &str) {
        let follow = |path: String| moved_path(&path, from, to).unwrap_or(path);
        let edits = std::mem::take(&mut self.edits).into_iter();
        self.edits = edits.map(|(path, edit)| (follow(path), edit)).collect();
        let bases = std::mem::take(&mut self.bases).into_iter();
        self.bases = bases.map(|(path, base)| (follow(path), base)).collect();
        let untidy = std::mem::take(&mut self.untidy).into_iter();
        self.untidy = untidy.map(follow).collect();
        let conflicts = std::mem::take(&mut self.conflicts).into_iter();
        self.conflicts = conflicts.map(follow).collect();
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
        let notice = left_unsaved_notice(&SiteLayout::default(), form.path(), &form.unsaved())?;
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
        // What couldn't be written is still what the user wants.
        let metadata = match self.edits.get(path) {
            Some(edit) => &edit.values.clone(),
            None => {
                self.read_entry(path, metadata);
                metadata
            }
        };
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

    /// The entries whose edits couldn't be written.
    pub fn unwritten(&self) -> Vec<String> {
        let failed = self.edits.keys();
        let mut failed: Vec<_> = failed
            .filter(|path| self.failures.contains_key(*path))
            .cloned()
            .collect();
        failed.sort();
        failed
    }

    /// Writes edited entries now, or once files aren't being changed any more.
    pub fn save_entries(&mut self, cx: &mut Context<Self>) {
        self.write_entries(cx);
        self.tidy(cx);
    }

    /// Formats what was written, once files aren't being changed any more.
    fn tidy(&mut self, cx: &mut Context<Self>) {
        if self.untidy.is_empty() || self.held > 0 || self.tidying.is_some() {
            return;
        }
        let paths = std::mem::take(&mut self.untidy);
        let stopped = Arc::new(AtomicBool::new(false));
        self.tidying = Some(Tidying {
            paths: paths.clone(),
            stopped: stopped.clone(),
        });
        let done = cx.background_executor().spawn({
            let stopped = stopped.clone();
            async move {
                for path in paths {
                    tidy_while(&path, &|| !stopped.load(Ordering::SeqCst));
                }
            }
        });
        cx.spawn(async move |this, cx| {
            done.await;
            this.update(cx, |this, cx| {
                let is_this = |tidying: &mut Tidying| Arc::ptr_eq(&tidying.stopped, &stopped);
                if this.tidying.take_if(is_this).is_some() {
                    this.tidy(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Leaves the files that are being formatted as they are, for later.
    fn stop_tidying(&mut self) {
        if let Some(tidying) = self.tidying.take() {
            tidying.stopped.store(true, Ordering::SeqCst);
            self.untidy.extend(tidying.paths);
        }
    }

    fn write_entries(&mut self, cx: &mut Context<Self>) {
        if self.edits.is_empty() || self.held > 0 {
            return;
        }
        for path in self.edits.keys().cloned().collect::<Vec<_>>() {
            if !self.conflicts.contains(&path) {
                if let Some(event) = self.write_entry(path, Both::Ask) {
                    cx.emit(event);
                }
            }
        }
        cx.notify();
    }

    /// Saves entries, then keeps others from being saved until [`Self::release`],
    /// because work is about to change files underneath them.
    pub fn hold(&mut self, cx: &mut Context<Self>) {
        self.write_entries(cx);
        self.held += 1;
        self.stop_tidying();
    }

    pub fn release(&mut self, cx: &mut Context<Self>) {
        self.held = self.held.saturating_sub(1);
        self.save_entries(cx);
    }

    /// Settles an [`EntryEvent::Conflict`]: writes the user's values, or gives
    /// all the edits to the entry up for what's on disk.
    pub fn resolve_conflict(&mut self, path: &str, keep_ours: bool, cx: &mut Context<Self>) {
        self.conflicts.remove(path);
        if keep_ours {
            if let Some(event) = self.write_entry(path.to_string(), Both::KeepOurs) {
                cx.emit(event);
            }
            self.tidy(cx);
        } else {
            self.edits.remove(path);
            // For the form to show.
            self.files_changed(&[path.to_string()], cx);
        }
        cx.notify();
    }

    /// Writes one entry's edits. These files are a few lines long, and writing
    /// them in place keeps every save in order.
    fn write_entry(&mut self, path: String, both: Both) -> Option<EntryEvent> {
        let edit = self.edits.remove(&path)?;
        let base = self.bases.get(&path).cloned().unwrap_or_default();
        let failed = self.failures.remove(&path);
        match save_entry(&path, &base, &edit.values, both) {
            Ok(EntrySaved::Saved) => {
                self.untidy.insert(path.clone());
                self.bases.insert(path, edit.values);
                None
            }
            Ok(EntrySaved::Gone) => None,
            Ok(EntrySaved::Conflict) => {
                self.edits.insert(path.clone(), edit);
                self.conflicts
                    .insert(path.clone())
                    .then_some(EntryEvent::Conflict(path))
            }
            Err(error) => {
                log::error!("could not save {path}: {error}");
                self.edits.insert(path.clone(), edit);
                self.failures.insert(path, error.clone());
                // Said once, however often it's tried.
                (failed.as_ref() != Some(&error)).then_some(EntryEvent::Failed(error))
            }
        }
    }

    /// Writes what's left when there's no one to ask any more.
    fn write_last(&mut self, end: Instant) {
        for path in self.edits.keys().cloned().collect::<Vec<_>>() {
            self.write_entry(path, Both::KeepOurs);
        }
        self.stop_tidying();
        let patience = Arc::new(Patience::default());
        patience.ends_at(end);
        let paths = std::mem::take(&mut self.untidy);
        patience.during(|| {
            paths
                .iter()
                .for_each(|path| drop(tidy_while(path, &|| true)))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{EntryEvent, MediaIndex};
    use gpui_kit::{prelude::*, TestAppContext};
    use posto_core::MediaLibrary;
    use serde_json::{json, Map, Value};
    use std::cell::RefCell;
    use std::path::Path;
    use std::rc::Rc;

    fn alt(text: &str) -> Map<String, Value> {
        json!({ "alt": text }).as_object().cloned().expect("map")
    }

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
        std::fs::write(at("trip/a.yml"), "alt: Old\n").expect("entry");
        let index = cx.new(|cx| MediaIndex::new(at(""), cx));
        index.update(cx, |index, cx| {
            index.read_entry(&at("trip/a.yml"), &alt("Old"));
            index.edit_entry(&at("trip/a.yml"), alt("A"), cx);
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

    #[gpui_kit::test]
    fn asks_when_an_entry_changed_elsewhere_too(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().expect("temp dir");
        let file = dir.path().join("a.yml");
        let path = file.to_string_lossy().into_owned();
        let read = || std::fs::read_to_string(&file).expect("entry");
        let index = cx.new(|cx| MediaIndex::new(String::new(), cx));
        let asked = Rc::new(RefCell::new(Vec::new()));
        cx.update(|cx| {
            let asked = asked.clone();
            cx.subscribe(&index, move |_, event, _| {
                asked.borrow_mut().push(match event {
                    EntryEvent::Conflict(path) => path.clone(),
                    EntryEvent::Failed(error) => error.clone(),
                })
            })
            .detach();
        });
        for (keep_ours, expected) in [(true, "Ours"), (false, "Theirs")] {
            std::fs::write(&file, "alt: Theirs\ncredit: Ada\n").expect("entry");
            index.update(cx, |index, cx| {
                index.read_entry(&path, &alt("Old"));
                index.edit_entry(&path, alt("Ours"), cx);
                index.save_entries(cx);
                index.save_entries(cx);
            });
            assert_eq!(asked.take(), std::slice::from_ref(&path), "once");
            assert_eq!(read(), "alt: Theirs\ncredit: Ada\n");
            index.update(cx, |index, cx| {
                assert!(index.is_editing(&path), "the form keeps what was typed");
                index.resolve_conflict(&path, keep_ours, cx);
                assert!(!index.is_editing(&path));
            });
            assert_eq!(read(), format!("alt: {expected}\ncredit: Ada\n"));
        }
    }

    #[gpui_kit::test]
    fn edits_wait_for_files_to_be_changed_and_for_what_cannot_be_written(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().expect("temp dir");
        let file = dir.path().join("a.yml");
        let path = file.to_string_lossy().into_owned();
        let index = cx.new(|cx| MediaIndex::new(String::new(), cx));
        std::fs::write(&file, "alt: Old\n").expect("entry");
        index.update(cx, |index, cx| {
            index.read_entry(&path, &alt("Old"));
            index.hold(cx);
            index.edit_entry(&path, alt("New"), cx);
            index.save_entries(cx);
            assert_eq!(std::fs::read_to_string(&file).expect("entry"), "alt: Old\n");
            std::fs::write(&file, b"alt: Caf\xe9\n").expect("entry");
            index.release(cx);
            assert_eq!(index.unwritten(), std::slice::from_ref(&path));
            assert_eq!(std::fs::read(&file).expect("entry"), b"alt: Caf\xe9\n");
            std::fs::write(&file, "alt: Old\n").expect("entry");
            index.save_entries(cx);
            assert!(index.unwritten().is_empty());
        });
        assert_eq!(std::fs::read_to_string(&file).expect("entry"), "alt: New\n");
    }
}
