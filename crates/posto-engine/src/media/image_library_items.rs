//! The folders and entries one folder of an image library shows
//! (`packages/editor/src/imageLibraryItems.ts`).

use super::paths::{normalize_directory, relative_to, slice_dirname};
use posto_core::js::locale_compare;
use posto_core::project::media_library::ImageLibraryAsset;

/// A subfolder card: its display name and absolute path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderItem {
    pub name: String,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LibraryFolderItems {
    pub folders: Vec<FolderItem>,
    pub assets: Vec<ImageLibraryAsset>,
}

/// The immediate subfolders of `current_directory` (relative to the root,
/// "" for the root itself), sorted by name, and the entries directly in it.
pub fn folder_items_in(
    root_directory: &str,
    current_directory: &str,
    directories: &[String],
) -> Vec<FolderItem> {
    let current = current_path(root_directory, current_directory);
    let mut folders: Vec<FolderItem> = directories
        .iter()
        .filter_map(|directory| {
            let location = relative_to(&current, directory)?;
            (!location.is_empty() && !location.contains('/')).then(|| FolderItem {
                name: location,
                path: directory.clone(),
            })
        })
        .collect();
    folders.sort_by(|a, b| locale_compare(&a.name, &b.name));
    folders
}

/// The absolute folder a browser shows.
pub fn current_path(root_directory: &str, current_directory: &str) -> String {
    let root = normalize_directory(root_directory);
    if current_directory.is_empty() {
        root
    } else {
        format!("{root}/{current_directory}")
    }
}

pub fn image_library_items_in(
    root_directory: &str,
    current_directory: &str,
    directories: &[String],
    assets: &[ImageLibraryAsset],
) -> LibraryFolderItems {
    let current = normalize_directory(&current_path(root_directory, current_directory));
    LibraryFolderItems {
        folders: folder_items_in(root_directory, current_directory, directories),
        assets: assets
            .iter()
            .filter(|asset| {
                normalize_directory(&slice_dirname(&normalize_directory(&asset.metadata_path)))
                    == current
            })
            .cloned()
            .collect(),
    }
}
