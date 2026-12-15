//! Selecting entries and folders in a library browser
//! (`packages/editor/src/imageLibrarySelection.ts`).

use super::image_library_items::image_library_items_in;
use posto_core::project::media_library::{ImageLibraryAsset, ImageLibraryHealth};
use std::collections::BTreeSet;

/// What one folder of a library offers for selection: valid entries by
/// metadata path, and subfolders by path.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LibraryItems {
    pub asset_ids: Vec<String>,
    pub folders: Vec<String>,
}

/// A selection: entries by metadata path and folders by path.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LibrarySelection {
    pub selected: BTreeSet<String>,
    pub selected_directories: BTreeSet<String>,
}

impl LibrarySelection {
    pub fn is_empty(&self) -> bool {
        self.selected.is_empty() && self.selected_directories.is_empty()
    }

    pub fn len(&self) -> usize {
        self.selected.len() + self.selected_directories.len()
    }

    pub fn toggle_asset(&mut self, id: &str) {
        if !self.selected.remove(id) {
            self.selected.insert(id.to_string());
        }
    }

    pub fn toggle_directory(&mut self, path: &str) {
        if !self.selected_directories.remove(path) {
            self.selected_directories.insert(path.to_string());
        }
    }

    pub fn clear(&mut self) {
        self.selected.clear();
        self.selected_directories.clear();
    }
}

/// The folders and selectable entries shown in one folder of a library.
pub fn visible_library_items(
    library_root: &str,
    current_directory: &str,
    directories: &[String],
    assets: &[ImageLibraryAsset],
) -> LibraryItems {
    let items = image_library_items_in(library_root, current_directory, directories, assets);
    LibraryItems {
        asset_ids: items
            .assets
            .iter()
            .filter(|asset| asset.health.contains(&ImageLibraryHealth::Valid))
            .map(|asset| asset.metadata_path.clone())
            .collect(),
        folders: items
            .folders
            .into_iter()
            .map(|folder| folder.path)
            .collect(),
    }
}

pub fn all_items_selected(visible: &LibraryItems, selection: &LibrarySelection) -> bool {
    visible.asset_ids.len() + visible.folders.len() > 0
        && visible
            .asset_ids
            .iter()
            .all(|id| selection.selected.contains(id))
        && visible
            .folders
            .iter()
            .all(|folder| selection.selected_directories.contains(folder))
}

/// Adds every visible item to the selection. A selected folder already covers
/// its contents, so items inside it are dropped from the selection.
pub fn select_all_items(visible: &LibraryItems, selection: &LibrarySelection) -> LibrarySelection {
    let folders: BTreeSet<String> = selection
        .selected_directories
        .iter()
        .chain(&visible.folders)
        .cloned()
        .collect();
    let inside = |path: &str| {
        folders
            .iter()
            .any(|folder| path != folder && path.starts_with(&format!("{folder}/")))
    };
    LibrarySelection {
        selected: selection
            .selected
            .iter()
            .chain(&visible.asset_ids)
            .filter(|id| !inside(id))
            .cloned()
            .collect(),
        selected_directories: folders
            .iter()
            .filter(|folder| !inside(folder))
            .cloned()
            .collect(),
    }
}

/// Entries chosen directly or inside a chosen folder.
pub fn selected_library_assets(
    assets: &[ImageLibraryAsset],
    selection: &LibrarySelection,
) -> Vec<ImageLibraryAsset> {
    assets
        .iter()
        .filter(|asset| {
            selection.selected.contains(&asset.metadata_path)
                || selection
                    .selected_directories
                    .iter()
                    .any(|folder| asset.metadata_path.starts_with(&format!("{folder}/")))
        })
        .cloned()
        .collect()
}
