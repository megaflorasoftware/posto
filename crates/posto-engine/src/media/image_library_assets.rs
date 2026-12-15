//! One shared, reloadable index of each image library's entries
//! (`hooks/useImageLibraryAssets.ts`).
//!
//! The hook shares a store per repository library among components and
//! reloads it when the file watcher reports a change inside. Here
//! [`LibraryStores`] holds those stores; the app calls [`LibraryStores::request_load`]
//! when it wants fresh entries, runs [`load_library`] off the UI thread when
//! that says to, and reports with [`LibraryStores::loaded`]. A request that
//! arrives mid-load queues one more pass, so the newest files are never
//! missed.

use posto_core::project::media_library::{
    discover_image_library_assets, matches_image_library_path, ImageLibraryAsset,
    ImageLibraryMetadataFile,
};
use posto_core::MediaLibrary;
use std::collections::HashMap;

/// What a library view shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LibrarySnapshot {
    pub assets: Vec<ImageLibraryAsset>,
    pub directories: Vec<String>,
    pub error: Option<String>,
    pub loading: bool,
}

/// Identifies a store: the same library of the same site shares one.
pub fn store_key(root: &str, library: &MediaLibrary) -> String {
    serde_json::json!([
        root,
        library.collection,
        library.base,
        library.patterns,
        library.metadata_extensions,
        library.image_field_path,
    ])
    .to_string()
}

/// Reads a library's entries and folders.
pub fn load_library(
    root: &str,
    library: &MediaLibrary,
) -> Result<(Vec<ImageLibraryAsset>, Vec<String>), String> {
    let library_root = format!("{root}/{}", library.base);
    let files = posto_backend::fs::list_dir_files(library_root.clone(), Vec::new())?;
    let directories = posto_backend::fs::list_directories(library_root.clone())?;
    let extensions: Vec<String> = library
        .metadata_extensions
        .iter()
        .filter_map(|extension| serde_json::to_value(extension).ok())
        .filter_map(|value| value.as_str().map(str::to_string))
        .collect();
    let mut documents = Vec::new();
    for file in &files {
        let extension = file.name.rsplit('.').next().unwrap_or("").to_lowercase();
        let relative = file.path.get(library_root.len() + 1..).unwrap_or_default();
        if extensions.contains(&extension) && matches_image_library_path(library, relative) {
            documents.push(ImageLibraryMetadataFile {
                path: file.path.clone(),
                content: posto_backend::fs::read_text_file(file.path.clone())?,
            });
        }
    }
    let paths: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
    Ok((
        discover_image_library_assets(library, root, &documents, &paths),
        directories,
    ))
}

#[derive(Clone, Debug, Default)]
struct Store {
    snapshot: LibrarySnapshot,
    reload_queued: bool,
}

/// Every library index the app has open.
#[derive(Clone, Debug, Default)]
pub struct LibraryStores {
    stores: HashMap<String, Store>,
}

impl LibraryStores {
    pub fn snapshot(&self, root: &str, library: &MediaLibrary) -> LibrarySnapshot {
        self.stores
            .get(&store_key(root, library))
            .map(|store| store.snapshot.clone())
            .unwrap_or_default()
    }

    /// Asks for fresh entries. True means start [`load_library`] now; false
    /// means a load is running, and one more will be asked for when it ends.
    pub fn request_load(&mut self, root: &str, library: &MediaLibrary) -> bool {
        let store = self.stores.entry(store_key(root, library)).or_default();
        if store.snapshot.loading {
            store.reload_queued = true;
            return false;
        }
        store.snapshot.loading = true;
        true
    }

    /// After [`load_library`]. True means load again: a request came in while
    /// this one ran.
    pub fn loaded(
        &mut self,
        root: &str,
        library: &MediaLibrary,
        result: Result<(Vec<ImageLibraryAsset>, Vec<String>), String>,
    ) -> bool {
        let Some(store) = self.stores.get_mut(&store_key(root, library)) else {
            return false;
        };
        match result {
            Ok((assets, directories)) => {
                store.snapshot.assets = assets;
                store.snapshot.directories = directories;
                store.snapshot.error = None;
            }
            // A failed load keeps the entries it had.
            Err(error) => store.snapshot.error = Some(error),
        }
        store.snapshot.loading = false;
        if store.reload_queued {
            store.reload_queued = false;
            store.snapshot.loading = true;
            return true;
        }
        false
    }

    /// Whether a file-watcher report touches this library, so it should
    /// reload.
    pub fn touches(root: &str, library: &MediaLibrary, paths: &[String]) -> bool {
        let library_root = format!("{root}/{}", library.base);
        let prefix = format!("{library_root}/");
        paths
            .iter()
            .any(|path| *path == library_root || path.starts_with(&prefix))
    }
}
