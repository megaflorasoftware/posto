//! Moving public media and image-library entries between folders, with every
//! reference in the site's content following them
//! (`packages/editor/src/mediaMoves.ts`).
//!
//! The TypeScript takes an `onBeforeChange` callback that saves open edits
//! between checking a move and making it. Here that's two calls: `prepare_*`
//! checks the move and changes nothing, the app saves its open edits, then
//! `execute` plans the reference rewrites, moves, and rewrites. A failure
//! moves everything already moved back.

use super::image_library_references::{
    apply_image_library_reference_updates, plan_reference_updates, ImageLibraryRelocation,
    LeftBehind, LibraryChange, MediaChange, MediaOutcome, MediaRelocation,
};
use super::ordered_map::OrderedMap;
use super::paths::{
    file_path_basename, file_path_dirname, normalize_directory, normalize_file_path,
};
use posto_core::project::entry_ids::EntryIdSource;
use posto_core::project::media_library::ImageLibraryAsset;
use posto_core::{FileEntry, FileGroup, MediaLibrary, SiteConfig};
use serde_json::{Map, Value};
use std::collections::HashSet;

/// The entry's `alt`, when it's a string.
pub(crate) fn metadata_alt(metadata: &Map<String, Value>) -> Option<String> {
    metadata
        .get("alt")
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// What the move dialog for public (or any file-based) media was asked to do.
#[derive(Clone, Debug, Default)]
pub struct FileMediaMoveInput {
    pub root: String,
    pub config: SiteConfig,
    pub media_root: String,
    pub groups: Vec<FileGroup>,
    /// Every folder below the media root.
    pub directories: Vec<String>,
    /// Every file below the media root.
    pub files: Vec<FileEntry>,
    pub moving_files: Vec<FileEntry>,
    pub moving_directories: Vec<String>,
    pub destination_directory: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Operation {
    from: String,
    to: String,
}

/// A checked file-media move, ready for [`FileMediaMove::execute`].
#[derive(Clone, Debug)]
pub struct FileMediaMove {
    input: FileMediaMoveInput,
    destination: String,
    files: Vec<Operation>,
    directories: Vec<Operation>,
}

/// Checks a move without changing anything. The errors are the dialog's.
pub fn prepare_file_media_move(input: FileMediaMoveInput) -> Result<FileMediaMove, String> {
    let destination = normalize_directory(&input.destination_directory);
    let files: Vec<Operation> = input
        .moving_files
        .iter()
        .map(|file| Operation {
            from: normalize_file_path(&file.path),
            to: format!("{destination}/{}", file_path_basename(&file.path)),
        })
        .collect();
    let directories: Vec<Operation> = input
        .moving_directories
        .iter()
        .map(|from| Operation {
            from: normalize_directory(from),
            to: format!("{destination}/{}", file_path_basename(from)),
        })
        .collect();
    let moving_file_paths: HashSet<String> = input
        .moving_files
        .iter()
        .map(|file| normalize_file_path(&file.path))
        .collect();
    let existing_file_paths: HashSet<String> = input
        .files
        .iter()
        .map(|file| normalize_file_path(&file.path))
        .collect();
    let existing_directories: HashSet<String> = input
        .directories
        .iter()
        .map(|directory| normalize_directory(directory))
        .collect();
    let inside_moving = |directory: &str| {
        directories.iter().any(|operation| {
            directory == operation.from || directory.starts_with(&format!("{}/", operation.from))
        })
    };
    let stationary_directories: HashSet<&String> = existing_directories
        .iter()
        .filter(|directory| !inside_moving(directory))
        .collect();

    let mut targets = HashSet::new();
    for operation in &files {
        if operation.from == operation.to {
            return Err("One or more selected files are already in that folder.".to_string());
        }
        if targets.contains(&operation.to)
            || existing_directories.contains(&operation.to)
            || (existing_file_paths.contains(&operation.to)
                && !moving_file_paths.contains(&operation.to))
        {
            return Err(
                "A file or folder with that name already exists in the destination.".to_string(),
            );
        }
        targets.insert(operation.to.clone());
    }
    let mut directory_targets = HashSet::new();
    for operation in &directories {
        if destination == operation.from || destination.starts_with(&format!("{}/", operation.from))
        {
            return Err("A folder cannot be moved into itself.".to_string());
        }
        if operation.from == operation.to {
            return Err("One or more selected folders are already in that folder.".to_string());
        }
        if directory_targets.contains(&operation.to)
            || existing_file_paths.contains(&operation.to)
            || stationary_directories.contains(&operation.to)
        {
            return Err(
                "A file or folder with that name already exists in the destination.".to_string(),
            );
        }
        directory_targets.insert(operation.to.clone());
    }
    Ok(FileMediaMove {
        input,
        destination,
        files,
        directories,
    })
}

impl FileMediaMove {
    /// Where every moved file ends up, including files inside moved folders.
    pub fn relocations(&self) -> Vec<MediaRelocation> {
        let mut targets: OrderedMap<String> = self
            .files
            .iter()
            .map(|operation| (operation.from.clone(), operation.to.clone()))
            .collect();
        let mut ordered = self.directories.clone();
        // Deepest first, so a nested folder's own move wins. The sort is
        // stable, as JavaScript's is.
        ordered.sort_by_key(|operation| std::cmp::Reverse(operation.from.len()));
        for file in &self.input.files {
            let path = normalize_file_path(&file.path);
            if targets.contains_key(&path) {
                continue;
            }
            if let Some(directory) = ordered
                .iter()
                .find(|operation| path.starts_with(&format!("{}/", operation.from)))
            {
                let moved = format!("{}{}", directory.to, &path[directory.from.len()..]);
                targets.set(path, moved);
            }
        }
        targets
            .into_iter()
            .map(|(from, to)| MediaRelocation { from, to })
            .collect()
    }

    /// Plans the reference rewrites, moves the files and folders, then
    /// rewrites. Call after saving open edits.
    pub fn execute(&self, left_behind: LeftBehind) -> Result<MediaOutcome, String> {
        let folders = self.directories.iter().map(|operation| MediaRelocation {
            from: operation.from.clone(),
            to: operation.to.clone(),
        });
        let plan = plan_reference_updates(&MediaChange {
            root: &self.input.root,
            config: &self.input.config,
            groups: &self.input.groups,
            moved: self.relocations(),
            folders: folders.collect(),
            library: None,
            mentions: None,
        });
        if left_behind == LeftBehind::Ask && !plan.left_behind.is_empty() {
            return Ok(MediaOutcome::Asks(plan.left_behind));
        }
        let media_root = &self.input.media_root;
        let mut moved_files = Vec::new();
        let mut moved_directories = Vec::new();
        let result = (|| {
            for operation in &self.files {
                posto_backend::fs::move_media_file(
                    media_root.clone(),
                    operation.from.clone(),
                    self.destination.clone(),
                )?;
                moved_files.push(operation);
            }
            for operation in &self.directories {
                posto_backend::fs::move_media_directory(
                    media_root.clone(),
                    operation.from.clone(),
                    self.destination.clone(),
                )?;
                moved_directories.push(operation);
            }
            apply_image_library_reference_updates(&plan)
        })();
        if result.is_err() {
            for operation in moved_directories.iter().rev() {
                let _ = posto_backend::fs::move_media_directory(
                    media_root.clone(),
                    operation.to.clone(),
                    file_path_dirname(&operation.from),
                );
            }
            for operation in moved_files.iter().rev() {
                let _ = posto_backend::fs::move_media_file(
                    media_root.clone(),
                    operation.to.clone(),
                    file_path_dirname(&operation.from),
                );
            }
        }
        let moved = self.files.iter().chain(&self.directories);
        let moved = moved.map(|operation| (operation.from.clone(), operation.to.clone()));
        result.map(|()| MediaOutcome::Done {
            plan,
            moved: moved.collect(),
        })
    }
}

/// What the move dialog for an image library was asked to do.
#[derive(Clone, Debug)]
pub struct ImageLibraryMoveInput {
    pub root: String,
    pub library: MediaLibrary,
    /// How the framework names the library's entries.
    pub entry_ids: &'static dyn EntryIdSource,
    pub config: SiteConfig,
    pub groups: Vec<FileGroup>,
    pub library_root: String,
    /// Every folder in the library.
    pub directories: Vec<String>,
    /// Every entry in the library.
    pub assets: Vec<ImageLibraryAsset>,
    pub moving_assets: Vec<ImageLibraryAsset>,
    pub moving_directories: Vec<String>,
    pub destination_directory: String,
}

#[derive(Clone, Debug)]
struct AssetTarget {
    asset: ImageLibraryAsset,
    image_path: String,
    metadata_path: String,
}

#[derive(Clone, Debug)]
struct DirectoryTarget {
    directory_path: String,
    target: String,
}

/// A checked image-library move, ready for [`ImageLibraryMove::execute`].
#[derive(Clone, Debug)]
pub struct ImageLibraryMove {
    input: ImageLibraryMoveInput,
    destination: String,
    assets: Vec<AssetTarget>,
    directories: Vec<DirectoryTarget>,
}

fn last_segment(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn before_last_slash(path: &str) -> String {
    super::paths::slice_dirname(path)
}

/// Checks a move without changing anything. The errors are the dialog's.
pub fn prepare_image_library_move(
    input: ImageLibraryMoveInput,
) -> Result<ImageLibraryMove, String> {
    let moving_directories = &input.moving_directories;
    let moves_published_image = input
        .moving_assets
        .iter()
        .any(|asset| asset.image_url.is_some())
        || input.assets.iter().any(|asset| {
            asset.image_url.is_some()
                && moving_directories
                    .iter()
                    .any(|directory| asset.metadata_path.starts_with(&format!("{directory}/")))
        });
    if moves_published_image {
        return Err("Images already published to the CDN can't be moved.".to_string());
    }
    let destination = normalize_directory(&input.destination_directory);
    let assets: Vec<AssetTarget> = input
        .moving_assets
        .iter()
        .map(|asset| AssetTarget {
            asset: asset.clone(),
            image_path: format!(
                "{destination}/{}",
                last_segment(asset.image_path.as_deref().unwrap_or(""))
            ),
            metadata_path: format!("{destination}/{}", last_segment(&asset.metadata_path)),
        })
        .collect();
    let directories: Vec<DirectoryTarget> = moving_directories
        .iter()
        .map(|directory_path| DirectoryTarget {
            directory_path: directory_path.clone(),
            target: format!("{destination}/{}", last_segment(directory_path)),
        })
        .collect();

    let paths_of = |asset: &ImageLibraryAsset| -> Vec<String> {
        match &asset.image_path {
            Some(image) => vec![image.clone(), asset.metadata_path.clone()],
            None => vec![asset.metadata_path.clone()],
        }
    };
    let existing: HashSet<String> = input.assets.iter().flat_map(paths_of).collect();
    let sources: HashSet<String> = input.moving_assets.iter().flat_map(paths_of).collect();
    let mut target_paths = HashSet::new();
    for asset in &input.moving_assets {
        let Some(image_path) = &asset.image_path else {
            return Err(format!("{} has no image to move.", asset.entry_id));
        };
        let targets: Vec<String> = [image_path, &asset.metadata_path]
            .iter()
            .map(|path| format!("{destination}/{}", last_segment(path)))
            .collect();
        if targets.iter().any(|path| sources.contains(path)) {
            return Err("One or more selected images are already in that folder.".to_string());
        }
        if targets.iter().any(|path| {
            target_paths.contains(path) || (existing.contains(path) && !sources.contains(path))
        }) {
            return Err(
                "A file with that name already exists in the destination folder.".to_string(),
            );
        }
        target_paths.extend(targets);
    }
    let mut directory_targets = HashSet::new();
    for directory_path in moving_directories {
        if destination == *directory_path || destination.starts_with(&format!("{directory_path}/"))
        {
            return Err("A folder cannot be moved into itself.".to_string());
        }
        let target = format!("{destination}/{}", last_segment(directory_path));
        if target == *directory_path {
            return Err("One or more selected folders are already in that folder.".to_string());
        }
        let taken = input.directories.iter().any(|directory| {
            *directory == target
                && !moving_directories.iter().any(|moving| {
                    directory == moving || directory.starts_with(&format!("{moving}/"))
                })
        });
        if directory_targets.contains(&target) || taken {
            return Err(
                "A folder with that name already exists in the destination folder.".to_string(),
            );
        }
        directory_targets.insert(target);
    }
    Ok(ImageLibraryMove {
        input,
        destination,
        assets,
        directories,
    })
}

impl ImageLibraryMove {
    fn relocation_for(&self, asset: &ImageLibraryAsset) -> Option<ImageLibraryRelocation> {
        let image_path = asset.image_path.as_ref()?;
        let (new_image_path, new_metadata_path) = match self
            .assets
            .iter()
            .find(|operation| operation.asset.metadata_path == asset.metadata_path)
        {
            Some(direct) => (direct.image_path.clone(), direct.metadata_path.clone()),
            None => {
                let directory = self.directories.iter().find(|operation| {
                    let prefix = format!("{}/", operation.directory_path);
                    asset.metadata_path.starts_with(&prefix) && image_path.starts_with(&prefix)
                })?;
                let length = directory.directory_path.len();
                (
                    format!("{}{}", directory.target, &image_path[length..]),
                    format!("{}{}", directory.target, &asset.metadata_path[length..]),
                )
            }
        };
        let library_root_length = self.input.library_root.len() + 1;
        let relative = new_metadata_path.get(library_root_length..).unwrap_or("");
        Some(ImageLibraryRelocation {
            old_entry_id: asset.entry_id.clone(),
            new_entry_id: self.input.entry_ids.derive(relative, None),
            old_image_path: image_path.clone(),
            new_image_path,
            new_alt: metadata_alt(&asset.metadata),
        })
    }

    /// Every entry that moves, directly or inside a moved folder.
    pub fn relocations(&self) -> Vec<ImageLibraryRelocation> {
        self.input
            .assets
            .iter()
            .filter_map(|asset| self.relocation_for(asset))
            .collect()
    }

    /// Plans the reference rewrites, moves the entries and folders, then
    /// rewrites. Call after saving open edits.
    pub fn execute(&self, left_behind: LeftBehind) -> Result<MediaOutcome, String> {
        let input = &self.input;
        let folders = self.directories.iter().map(|operation| MediaRelocation {
            from: operation.directory_path.clone(),
            to: operation.target.clone(),
        });
        let plan = plan_reference_updates(&MediaChange {
            root: &input.root,
            config: &input.config,
            groups: &input.groups,
            moved: Vec::new(),
            folders: folders.collect(),
            library: Some(LibraryChange {
                library: &input.library,
                entry_ids: input.entry_ids,
                relocations: &self.relocations(),
            }),
            mentions: None,
        });
        if left_behind == LeftBehind::Ask && !plan.left_behind.is_empty() {
            return Ok(MediaOutcome::Asks(plan.left_behind));
        }
        let library_root = &input.library_root;
        let mut moved_assets = Vec::new();
        let mut moved_directories = Vec::new();
        let result = (|| {
            for operation in &self.assets {
                posto_backend::fs::move_image_library_asset(
                    library_root.clone(),
                    operation.asset.image_path.clone().unwrap_or_default(),
                    operation.asset.metadata_path.clone(),
                    self.destination.clone(),
                )?;
                moved_assets.push(operation);
            }
            for operation in &self.directories {
                posto_backend::fs::move_image_library_directory(
                    library_root.clone(),
                    operation.directory_path.clone(),
                    self.destination.clone(),
                )?;
                moved_directories.push(operation);
            }
            apply_image_library_reference_updates(&plan)
        })();
        if result.is_err() {
            for operation in moved_directories.iter().rev() {
                let _ = posto_backend::fs::move_image_library_directory(
                    library_root.clone(),
                    operation.target.clone(),
                    before_last_slash(&operation.directory_path),
                );
            }
            for operation in moved_assets.iter().rev() {
                let _ = posto_backend::fs::move_image_library_asset(
                    library_root.clone(),
                    operation.image_path.clone(),
                    operation.metadata_path.clone(),
                    before_last_slash(&operation.asset.metadata_path),
                );
            }
        }
        let assets = self.assets.iter().flat_map(|operation| {
            let AssetTarget {
                asset,
                image_path,
                metadata_path,
            } = operation;
            let image = asset.image_path.clone();
            let image = image.map(|from| (from, image_path.clone()));
            image
                .into_iter()
                .chain([(asset.metadata_path.clone(), metadata_path.clone())])
        });
        let directories = self.directories.iter();
        let directories = directories
            .map(|operation| (operation.directory_path.clone(), operation.target.clone()));
        result.map(|()| MediaOutcome::Done {
            plan,
            moved: assets.chain(directories).collect(),
        })
    }
}
