//! What the media manage dialogs do: create folders, rename and edit files and
//! library entries, and delete them (`FileMediaManageDialogs.tsx` and
//! `ImageLibraryManageDialogs.tsx`, without their markup).
//!
//! The dialogs call `onBeforeChange` to save open edits before they change
//! anything. The app does that before calling the save and delete functions
//! here, which block on disk and git.

use super::entry_save::{edited_entry, Both};
use super::image_library_metadata::edit_value_at_path;
use super::image_library_references::{
    apply_image_library_reference_updates, plan_reference_updates, ImageLibraryReferenceUpdatePlan,
    ImageLibraryRelocation, LeftBehind, LibraryChange, MediaChange, MediaOutcome, MediaRelocation,
};
use super::media_moves::metadata_alt;
use super::paths::{file_path_dirname, normalize_file_path};
use super::public_media_files::is_public_media_file;
use crate::current_file::FileChanges;
use crate::file_paths::names_for_question;
use posto_backend::media::deletes::DeleteIntent;
use posto_backend::save::{formatted, save_text_file, SaveOutcome};
use posto_core::media::sources::cdn_object_for_url;
use posto_core::project::entry_ids::{EntryFile, EntryIdSource};
use posto_core::project::media_library::ImageLibraryAsset;
use posto_core::{CdnSource, FileGroup, MediaLibrary, PathSegment, SiteConfig};
use serde_json::{Map, Value};

fn plural(count: usize, one: &str, many: String) -> String {
    if count == 1 {
        one.to_string()
    } else {
        many
    }
}

/// Whether a new folder name is usable: visible, and a single segment.
pub fn folder_name_invalid(name: &str) -> bool {
    let trimmed = name.trim();
    trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains(['\\', '/'])
        || trimmed.starts_with('.')
}

/// The New folder field's error, shown once something is typed.
pub fn folder_name_error(name: &str) -> Option<&'static str> {
    (!name.is_empty() && folder_name_invalid(name))
        .then_some("Enter a visible folder name without slashes.")
}

/// Creates a folder in a library or file media root. `repository_root` is
/// given for file media (such as `public`), which the backend checks belongs
/// to the repository.
pub fn create_media_folder(
    media_root: &str,
    repository_root: Option<&str>,
    current_directory: &str,
    name: &str,
) -> Result<(), String> {
    if folder_name_invalid(name) {
        return Err("Enter a visible folder name without slashes.".to_string());
    }
    let trimmed = name.trim();
    let directory = [current_directory, trimmed]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("/");
    match repository_root {
        Some(repository_root) => posto_backend::fs::create_file_media_directory(
            repository_root.to_string(),
            media_root.to_string(),
            directory,
        ),
        None => posto_backend::fs::create_image_library_directory(
            media_root.to_string(),
            [media_root, current_directory, trimmed]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join("/"),
        ),
    }
}

/// The delete dialogs' title.
pub fn delete_dialog_title(count: usize) -> String {
    plural(count, "Delete item?", format!("Delete {count} items?"))
}

/// The delete dialogs' explanation.
pub fn delete_dialog_text(count: usize) -> String {
    format!(
        "This deletes the selected {} and everything inside selected folders from the project. This cannot be undone in Posto.",
        if count == 1 { "item" } else { "items" }
    )
}

/// The delete dialogs' confirm button.
pub fn delete_button_label(count: usize) -> &'static str {
    if count == 1 {
        "Delete item"
    } else {
        "Delete items"
    }
}

/// The move dialogs' title.
pub fn move_dialog_title(count: usize) -> String {
    plural(count, "Move item", format!("Move {count} items"))
}

/// The edit dialogs' title.
pub fn edit_dialog_title(filename: &str) -> String {
    format!("Edit {filename}")
}

/// Where the file media move dialog moves things, from the folder it shows.
pub fn file_media_move_destination(media_root: &str, current_directory: &str) -> String {
    let root = normalize_file_path(media_root);
    let root = root.trim_end_matches('/');
    [root, current_directory]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("/")
}

/// Where the library move dialog moves things, from the folder it shows.
pub fn library_move_destination(library_root: &str, current_directory: &str) -> String {
    [library_root, current_directory]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("/")
}

/// `name.slice(name.lastIndexOf(".") + 1)`: the whole name without a dot.
fn extension_after_dot(name: &str) -> &str {
    name.rfind('.').map_or(name, |index| &name[index + 1..])
}

/// A renamed file must stay visible, a single segment, and keep its type.
pub fn filename_error(original: &str, filename: &str) -> Option<String> {
    let original_extension = extension_after_dot(original);
    let invalid = filename.is_empty()
        || filename == "."
        || filename == ".."
        || filename.starts_with('.')
        || filename.contains(['\\', '/'])
        || extension_after_dot(filename).to_lowercase() != original_extension.to_lowercase();
    invalid.then(|| format!("Use a visible filename ending in .{original_extension}"))
}

/// Renames a file in a file media root and rewrites the references to it.
/// Keeping the name does nothing. A failure moves the file back.
pub fn rename_file_media_item(
    root: &str,
    media_root: &str,
    config: &SiteConfig,
    groups: &[FileGroup],
    file_path: &str,
    filename: &str,
    left_behind: LeftBehind,
) -> Result<MediaOutcome, String> {
    let source_path = normalize_file_path(file_path);
    let current = source_path.rsplit('/').next().unwrap_or("");
    if let Some(error) = filename_error(current, filename) {
        return Err(error);
    }
    if filename == current {
        return Ok(MediaOutcome::Done {
            plan: ImageLibraryReferenceUpdatePlan::default(),
            moved: Vec::new(),
        });
    }
    let target_path = format!("{}/{filename}", file_path_dirname(&source_path));
    let plan = plan_reference_updates(&MediaChange {
        root,
        config,
        groups,
        moved: vec![MediaRelocation {
            from: source_path.clone(),
            to: target_path.clone(),
        }],
        folders: Vec::new(),
        library: None,
        mentions: None,
    });
    if left_behind == LeftBehind::Ask && !plan.left_behind.is_empty() {
        return Ok(MediaOutcome::Asks(plan.left_behind));
    }
    posto_backend::fs::rename_media_file(
        media_root.to_string(),
        source_path.clone(),
        target_path.clone(),
    )?;
    if let Err(error) = apply_image_library_reference_updates(&plan) {
        let _ =
            posto_backend::fs::rename_media_file(media_root.to_string(), target_path, source_path);
        return Err(error);
    }
    Ok(MediaOutcome::Done {
        plan,
        moved: vec![(source_path, target_path)],
    })
}

/// What a delete got through. The dialog refreshes when anything was
/// deleted, even if a later item failed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeleteOutcome {
    /// The files and folders that are gone.
    pub deleted: Vec<String>,
    pub error: Option<String>,
    /// Nothing was deleted yet: the folders also have these files, which
    /// aren't media, as [`other_files`] has them.
    pub asks: Vec<String>,
}

impl DeleteOutcome {
    /// What an open file has to follow.
    pub fn changes(&self) -> FileChanges {
        FileChanges {
            removed: self.deleted.clone(),
            ..FileChanges::default()
        }
    }
}

/// The files in folders of media that aren't, by their path in the media
/// root: pages, say, on a site that serves its whole folder. Library entries'
/// own files, in `metadata`, belong to the media. Blocks.
pub fn other_files(
    media_root: &str,
    directories: &[String],
    metadata: &[ImageLibraryAsset],
) -> Vec<String> {
    let root = media_root.trim_end_matches('/');
    let is_other = |path: &String| {
        let hidden = path.split('/').any(|part| part.starts_with('.'));
        let known = || {
            let path = format!("{root}/{path}");
            metadata.iter().any(|asset| asset.metadata_path == path)
        };
        hidden || !(is_public_media_file(path) || known())
    };
    let files = directories.iter().flat_map(|directory| {
        let inside = directory.strip_prefix(root).unwrap_or(directory);
        let inside = inside.trim_start_matches('/').to_string();
        let files = posto_backend::fs::everything_in(directory).into_iter();
        files.map(move |file| format!("{inside}/{file}"))
    });
    files.filter(is_other).collect()
}

/// What the delete dialogs say about [`other_files`].
pub fn other_files_text(files: &[String]) -> Option<String> {
    let kind = match files.len() {
        0 => return None,
        1 => "a file that isn't media".to_string(),
        count => format!("{count} files that aren't media"),
    };
    Some(format!(
        "That includes {kind}: {}.",
        names_for_question(files)
    ))
}

/// The files that the user hasn't been told about.
fn unmentioned(others: Vec<String>, agreed: &[String]) -> Option<DeleteOutcome> {
    let all_known = others.iter().all(|file| agreed.contains(file));
    (!all_known).then(|| DeleteOutcome {
        asks: others,
        ..DeleteOutcome::default()
    })
}

/// Deletes files, then folders, from a file media root, stopping at the
/// first failure. Folders with files that aren't media need those `agreed` to.
pub fn delete_file_media_items(
    media_root: &str,
    files: &[String],
    directories: &[String],
    agreed: &[String],
) -> DeleteOutcome {
    if let Some(asks) = unmentioned(other_files(media_root, directories, &[]), agreed) {
        return asks;
    }
    let mut outcome = DeleteOutcome::default();
    let result = (|| {
        for file in files {
            posto_backend::fs::delete_media_file(media_root.to_string(), file.clone())?;
            outcome.deleted.push(file.clone());
        }
        for directory in directories {
            posto_backend::fs::delete_media_directory(media_root.to_string(), directory.clone())?;
            outcome.deleted.push(directory.clone());
        }
        Ok::<_, String>(())
    })();
    outcome.error = result.err();
    outcome
}

/// Where deleted CDN images are recorded so Publish can remove them.
#[derive(Clone, Debug)]
pub struct CdnDeleteContext {
    pub root: String,
    pub sources: Vec<CdnSource>,
}

fn record_cdn_delete(
    cdn: Option<&CdnDeleteContext>,
    asset: &ImageLibraryAsset,
) -> Result<(), String> {
    let (Some(cdn), Some(url)) = (cdn, &asset.image_url) else {
        return Ok(());
    };
    let Some(object) = cdn_object_for_url(&cdn.sources, url) else {
        return Ok(());
    };
    posto_backend::media::media_record_delete(
        cdn.root.clone(),
        DeleteIntent {
            source_name: object.source.name.clone(),
            key: object.key,
            url: url.clone(),
            metadata_path: Some(asset.metadata_path.clone()),
        },
    )
}

/// Deletes one library entry. A published image has no local file: its entry
/// is removed now, and its CDN object once Publish confirms the removal.
pub fn delete_library_asset(
    library_root: &str,
    asset: &ImageLibraryAsset,
    cdn: Option<&CdnDeleteContext>,
) -> Result<(), String> {
    if asset.image_url.is_some() {
        record_cdn_delete(cdn, asset)?;
        return posto_backend::fs::delete_media_file(
            library_root.to_string(),
            asset.metadata_path.clone(),
        );
    }
    let image_path = asset
        .image_path
        .as_ref()
        .ok_or_else(|| format!("{} has no image to delete.", asset.entry_id))?;
    if !std::path::Path::new(image_path).exists() {
        // An entry whose image is gone already.
        return posto_backend::fs::delete_media_file(
            library_root.to_string(),
            asset.metadata_path.clone(),
        );
    }
    posto_backend::fs::delete_image_library_asset(
        library_root.to_string(),
        image_path.clone(),
        asset.metadata_path.clone(),
    )
}

/// Deletes library entries, then folders, recording the CDN images inside
/// deleted folders. `library_assets` is every entry in the library.
pub fn delete_library_items(
    library_root: &str,
    assets: &[ImageLibraryAsset],
    directories: &[String],
    library_assets: &[ImageLibraryAsset],
    cdn: Option<&CdnDeleteContext>,
    agreed: &[String],
) -> DeleteOutcome {
    let others = other_files(library_root, directories, library_assets);
    if let Some(asks) = unmentioned(others, agreed) {
        return asks;
    }
    let mut outcome = DeleteOutcome::default();
    let result = (|| {
        for asset in assets {
            delete_library_asset(library_root, asset, cdn)?;
            outcome.deleted.push(asset.metadata_path.clone());
            outcome.deleted.extend(asset.image_path.clone());
        }
        for directory in directories {
            let prefix = format!("{directory}/");
            for asset in library_assets {
                if asset.metadata_path.starts_with(&prefix) {
                    record_cdn_delete(cdn, asset)?;
                }
            }
            posto_backend::fs::delete_image_library_directory(
                library_root.to_string(),
                directory.clone(),
            )?;
            outcome.deleted.push(directory.clone());
        }
        Ok::<_, String>(())
    })();
    outcome.error = result.err();
    outcome
}

/// The filename the library edit dialog starts with.
pub fn original_library_filename(asset: &ImageLibraryAsset) -> String {
    asset
        .image_path
        .as_deref()
        .or(Some(asset.entry_id.as_str()))
        .and_then(|path| path.rsplit('/').next())
        .unwrap_or("")
        .to_string()
}

/// The library edit dialog's filename error. Published images can't be
/// renamed, so they never have one.
pub fn library_filename_error(asset: &ImageLibraryAsset, filename: &str) -> Option<String> {
    if asset.image_url.is_some() {
        return None;
    }
    filename_error(&original_library_filename(asset), filename)
}

/// Everything the library edit dialog's Save needs.
#[derive(Clone, Debug)]
pub struct LibraryEdit<'a> {
    pub root: &'a str,
    pub config: &'a SiteConfig,
    pub groups: &'a [FileGroup],
    pub library: &'a MediaLibrary,
    /// How the framework names the library's entries.
    pub entry_ids: &'a dyn EntryIdSource,
    pub asset: &'a ImageLibraryAsset,
    /// The edited values.
    pub metadata: &'a Map<String, Value>,
    pub filename: &'a str,
    pub left_behind: LeftBehind,
}

/// Saves a library entry: rewrites its metadata, renames its files when the
/// filename changed, and rewrites references to it. Form errors are the
/// caller's to check first, as the dialog disables Save. A failure puts the
/// entry back.
pub fn save_library_edit(edit: LibraryEdit) -> Result<MediaOutcome, String> {
    let LibraryEdit {
        root,
        config,
        groups,
        library,
        entry_ids,
        asset,
        metadata,
        filename,
        left_behind,
    } = edit;
    let plan_with = |relocation: ImageLibraryRelocation| {
        plan_reference_updates(&MediaChange {
            root,
            config,
            groups,
            moved: Vec::new(),
            folders: Vec::new(),
            library: Some(LibraryChange {
                library,
                entry_ids,
                relocations: &[relocation],
            }),
            mentions: None,
        })
    };
    if let Some(error) = library_filename_error(asset, filename) {
        return Err(error);
    }
    let library_root = format!("{root}/{}", library.base);
    let original = original_library_filename(asset);
    let image_reference = asset.image_path.as_ref().or(asset.image_url.as_ref());

    // What's in the file now, with the edits: others may have changed it since.
    let disk = posto_backend::fs::read_text_file(asset.metadata_path.clone())?;
    let edited = |values: &Map<String, Value>| {
        let text = edited_entry(
            &asset.metadata_path,
            &disk,
            &asset.metadata,
            values,
            Both::Ask,
        )?;
        let name = asset.metadata_path.rsplit('/').next().unwrap_or_default();
        text.ok_or_else(|| {
            format!("{name} was changed elsewhere in the same place, so nothing was saved. Open it again to see how.")
        })
    };
    let write =
        |before: &str, after: &str| match save_text_file(&asset.metadata_path, before, after)? {
            SaveOutcome::Conflict(_) => Err(format!(
                "{} changed while it was saved.",
                asset.metadata_path
            )),
            _ => Ok(()),
        };

    let Some(image_path) = asset.image_path.as_ref().filter(|_| filename != original) else {
        let serialized = edited(metadata)?;
        let next_alt = metadata_alt(metadata);
        let (Some(image_reference), Some(next_alt)) = (image_reference, next_alt) else {
            write(&disk, &formatted(&asset.metadata_path, serialized))?;
            return Ok(MediaOutcome::Done {
                plan: ImageLibraryReferenceUpdatePlan::default(),
                moved: Vec::new(),
            });
        };
        let plan = plan_with(ImageLibraryRelocation {
            old_entry_id: asset.entry_id.clone(),
            new_entry_id: asset.entry_id.clone(),
            old_image_path: image_reference.clone(),
            new_image_path: image_reference.clone(),
            new_alt: Some(next_alt),
        });
        let serialized = formatted(&asset.metadata_path, serialized);
        write(&disk, &serialized)?;
        if let Err(error) = apply_image_library_reference_updates(&plan) {
            let _ = write(&serialized, &disk);
            return Err(error);
        }
        return Ok(MediaOutcome::Done {
            plan,
            moved: Vec::new(),
        });
    };

    let image_directory = &image_path[..image_path.rfind('/').unwrap_or(0)];
    let metadata_directory = &asset.metadata_path[..asset.metadata_path.rfind('/').unwrap_or(0)];
    let image_extension = extension_after_dot(&original);
    // The filename check guarantees the same extension, so this cut is safe.
    let stem = &filename[..filename.len().saturating_sub(image_extension.len() + 1)];
    let extension_name = asset
        .metadata_path
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_lowercase();
    let target_image_path = format!("{image_directory}/{filename}");
    let target_metadata_path = format!("{metadata_directory}/{stem}.{extension_name}");
    let image_field: Vec<PathSegment> = library
        .image_field_path
        .iter()
        .map(|key| PathSegment::Key(key.clone()))
        .collect();
    let next_metadata = edit_value_at_path(
        metadata,
        &image_field,
        Some(Value::String(format!("./{filename}"))),
    );
    let serialized = edited(&next_metadata)?;
    let relative_metadata = target_metadata_path
        .get(library_root.len() + 1..)
        .unwrap_or_default();
    let plan = plan_with(ImageLibraryRelocation {
        old_entry_id: asset.entry_id.clone(),
        new_entry_id: entry_ids.derive(&EntryFile::at(relative_metadata)),
        old_image_path: image_path.clone(),
        new_image_path: target_image_path.clone(),
        new_alt: metadata_alt(&next_metadata),
    });
    if left_behind == LeftBehind::Ask && !plan.left_behind.is_empty() {
        return Ok(MediaOutcome::Asks(plan.left_behind));
    }
    let serialized = formatted(&target_metadata_path, serialized);
    // Formatting it takes a while.
    if posto_backend::fs::read_text_file(asset.metadata_path.clone())? != disk {
        return Err(format!(
            "{} changed while it was saved.",
            asset.metadata_path
        ));
    }
    posto_backend::fs::rename_image_library_asset(
        library_root.clone(),
        image_path.clone(),
        asset.metadata_path.clone(),
        target_image_path.clone(),
        target_metadata_path.clone(),
        serialized,
    )?;
    if let Err(error) = apply_image_library_reference_updates(&plan) {
        let _ = posto_backend::fs::rename_image_library_asset(
            library_root,
            target_image_path,
            target_metadata_path,
            image_path.clone(),
            asset.metadata_path.clone(),
            disk,
        );
        return Err(error);
    }
    Ok(MediaOutcome::Done {
        plan,
        moved: vec![
            (image_path.clone(), target_image_path),
            (asset.metadata_path.clone(), target_metadata_path),
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_folder_names() {
        for name in ["", " ", ".", "..", "a/b", "a\\b", ".hidden"] {
            assert!(folder_name_invalid(name), "{name:?}");
        }
        assert!(!folder_name_invalid(" trips "));
        assert_eq!(folder_name_error(""), None);
        assert_eq!(
            folder_name_error(".git"),
            Some("Enter a visible folder name without slashes.")
        );
    }

    #[test]
    fn checks_filenames() {
        assert_eq!(filename_error("a.JPG", "b.jpg"), None);
        let error = Some("Use a visible filename ending in .JPG".to_string());
        for name in ["", ".", "..", ".b.jpg", "x/b.jpg", "b.png", "b"] {
            assert_eq!(filename_error("a.JPG", name), error, "{name:?}");
        }
    }

    #[test]
    fn words_the_dialogs() {
        assert_eq!(delete_dialog_title(1), "Delete item?");
        assert_eq!(delete_dialog_title(3), "Delete 3 items?");
        assert_eq!(delete_button_label(2), "Delete items");
        assert_eq!(move_dialog_title(2), "Move 2 items");
        assert!(delete_dialog_text(1).starts_with("This deletes the selected item and"));
        assert_eq!(
            file_media_move_destination("/site/public//", ""),
            "/site/public"
        );
        assert_eq!(
            file_media_move_destination("/site/public", "a/b"),
            "/site/public/a/b"
        );
        assert_eq!(library_move_destination("/site/lib", ""), "/site/lib");
    }
}
