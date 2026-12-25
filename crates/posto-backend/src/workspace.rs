//! Finds the sites in a repository by their marker files, for project
//! detection.

use crate::paths::PathExt as _;
use crate::NativeIo;
use posto_core::project::detect::{project_inventory, ProjectMarker};
use posto_core::project::folders::is_skipped_folder;
pub use posto_core::project::workspace::ProjectInventory;
use posto_core::project::workspace::SCAN_DEPTH;
use posto_core::{PathKind, ProjectIo as _};
use std::collections::BTreeMap;
use std::path::Path;

fn scan_dir(dir: &Path, depth: usize, output: &mut Vec<ProjectInventory>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let entries: BTreeMap<String, PathKind> = entries
        .flatten()
        .filter_map(|entry| {
            let kind = entry.file_type().ok()?;
            let kind = if kind.is_dir() {
                PathKind::Directory
            } else if kind.is_file() {
                PathKind::File
            } else {
                return None;
            };
            Some((entry.file_name().to_string_lossy().into_owned(), kind))
        })
        .collect();
    let text = dir.to_text();
    let is_there = |marker: &ProjectMarker| match marker.path.split_once('/') {
        None => Ok(entries.get(marker.path) == Some(&marker.kind)),
        Some((folder, _)) if entries.get(folder) == Some(&PathKind::Directory) => {
            NativeIo.path_exists(&format!("{text}/{}", marker.path), Some(marker.kind))
        }
        Some(_) => Ok(false),
    };
    // One that can't be read doesn't keep the others from being found.
    if let Ok(inventory) = project_inventory(&text, &NativeIo, is_there) {
        if !inventory.markers.is_empty() {
            output.push(inventory);
        }
    }
    if depth == SCAN_DEPTH {
        return;
    }
    for (name, kind) in &entries {
        if *kind == PathKind::Directory && !name.starts_with('.') && !is_skipped_folder(name) {
            scan_dir(&dir.join(name), depth + 1, output);
        }
    }
}

/// Every folder with project markers under `root`, at most three levels
/// down, skipping hidden folders and build output.
pub fn scan_projects(root: String) -> Result<Vec<ProjectInventory>, String> {
    let path = Path::new(&root);
    if !path.is_dir() {
        return Err(format!("Not a directory: {root}"));
    }
    let mut output = Vec::new();
    scan_dir(path, 0, &mut output);
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_is_bounded_and_skips_hidden_trees() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("apps/site")).unwrap();
        std::fs::write(dir.path().join("pnpm-workspace.yaml"), "packages: [apps/*]").unwrap();
        std::fs::write(dir.path().join("apps/site/astro.config.mjs"), "").unwrap();
        std::fs::create_dir_all(dir.path().join("apps/site/.posto")).unwrap();
        std::fs::write(
            dir.path().join("apps/site/.posto/index.json"),
            r#"{"project":"hugo"}"#,
        )
        .unwrap();
        std::fs::create_dir_all(dir.path().join(".hidden/site")).unwrap();
        std::fs::write(dir.path().join(".hidden/site/astro.config.mjs"), "").unwrap();

        let inventory = scan_projects(dir.path().to_text()).unwrap();
        assert_eq!(inventory.len(), 2);
        assert!(inventory
            .iter()
            .any(|item| item.markers.contains(&"pnpm-workspace.yaml".into())));
        assert!(inventory
            .iter()
            .any(|item| item.markers.contains(&"astro.config.mjs".into())));
        let site = inventory
            .iter()
            .find(|item| item.dir.ends_with("apps/site"))
            .unwrap();
        assert_eq!(site.posto_index.as_deref(), Some(r#"{"project":"hugo"}"#));
        assert!(!site
            .markers
            .iter()
            .any(|marker| marker.starts_with("project:")));
    }
}
