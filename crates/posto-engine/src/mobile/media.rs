//! Media that is renamed, moved or published to a CDN, with everything on the
//! site that mentions it.

use crate::file_groups::{load_data_groups, load_physical_groups};
use crate::file_paths::names_for_question;
use crate::media::image_library_assets::load_library;
use crate::media::image_library_references::{left_behind_text, LeftBehind, MediaOutcome};
use crate::media::media_io::BackendMediaIo;
use crate::media::media_manage::{
    original_library_filename, rename_file_media_item, save_library_edit, LibraryEdit,
};
use crate::media::media_moves::{
    prepare_file_media_move, prepare_image_library_move, FileMediaMoveInput, ImageLibraryMoveInput,
};
use crate::media::public_media_files::{is_public_media_file, MediaFolder};
use crate::publish::cdn_plan::{count_pending_cdn_media, plan_cdn_publish, CdnPublishPlan};
use crate::publish::publish_notes::{delete_note, kept_copy_notes, upload_notes};
use posto_backend::fs;
use posto_core::project::detect::ProjectType;
use posto_core::project::entry_ids::{EntryIdSource, PATH_ENTRY_IDS};
use posto_core::project::media_library::ImageLibraryAsset;
use posto_core::project::registry::project_adapter;
use posto_core::{FileGroup, MediaLibrary, SiteConfig};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// A folder of files that the site serves as they are.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StaticMediaFolder {
    /// Relative to the site.
    pub path: String,
    pub label: String,
}

pub(super) fn static_media_folders(config: &SiteConfig) -> Vec<StaticMediaFolder> {
    let folders = MediaFolder::of_site(config).into_iter();
    let served = folders.filter(|folder| matches!(folder, MediaFolder::Static(_)));
    served
        .map(|folder| StaticMediaFolder {
            path: folder.path().to_string(),
            label: folder.label().to_string(),
        })
        .collect()
}

/// What to ask before a change to media: some files mention it in a way that
/// can't be updated. Nothing has changed yet. Calling again with `agreed` goes
/// on regardless.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaQuestion {
    pub title: String,
    pub message: String,
}

fn answer(agreed: bool) -> LeftBehind {
    match agreed {
        true => LeftBehind::Leave,
        false => LeftBehind::Ask,
    }
}

fn question(outcome: MediaOutcome) -> Option<MediaQuestion> {
    let MediaOutcome::Asks(files) = outcome else {
        return None;
    };
    Some(MediaQuestion {
        title: "Some files can't be updated".to_string(),
        message: format!(
            "{}\n\n{}",
            left_behind_text(&files),
            names_for_question(&files)
        ),
    })
}

/// The site's content, which may be in folders that aren't searched otherwise.
fn content(root: &str, config: &SiteConfig) -> Result<Vec<FileGroup>, String> {
    let mut groups = load_physical_groups(root)?;
    groups.extend(load_data_groups(root, Some(config)));
    Ok(groups)
}

fn library_named<'a>(config: &'a SiteConfig, name: &str) -> Result<&'a MediaLibrary, String> {
    let mut libraries = config.media_libraries.iter().flatten();
    let found = libraries.find(|library| library.collection == name);
    found.ok_or_else(|| format!("Unknown media library {name}"))
}

fn entry_ids(project: ProjectType) -> &'static dyn EntryIdSource {
    let ids = project_adapter(project).capabilities().entry_ids;
    ids.unwrap_or(&PATH_ENTRY_IDS)
}

/// Nothing is moved without the rest.
fn all_there(found: usize, wanted: &[String]) -> Result<(), String> {
    match found == wanted.len() {
        true => Ok(()),
        false => Err("Some of these files aren't there any more.".to_string()),
    }
}

/// Renames a file in a folder of media, which `media_root` is.
pub fn rename_media(
    root: String,
    config: SiteConfig,
    media_root: String,
    path: String,
    filename: String,
    agreed: bool,
) -> Result<Option<MediaQuestion>, String> {
    let groups = content(&root, &config)?;
    let left_behind = answer(agreed);
    rename_file_media_item(
        &root,
        &media_root,
        &config,
        &groups,
        &path,
        &filename,
        left_behind,
    )
    .map(question)
}

/// Moves files and folders to another folder in `media_root`.
pub fn move_media(
    root: String,
    config: SiteConfig,
    media_root: String,
    files: Vec<String>,
    folders: Vec<String>,
    destination: String,
    agreed: bool,
) -> Result<Option<MediaQuestion>, String> {
    let mut listed = fs::list_dir_files(media_root.clone(), Vec::new())?;
    listed.retain(|file| is_public_media_file(&file.path));
    let moving_files: Vec<_> = listed
        .iter()
        .filter(|file| files.contains(&file.path))
        .cloned()
        .collect();
    all_there(moving_files.len(), &files)?;
    prepare_file_media_move(FileMediaMoveInput {
        groups: content(&root, &config)?,
        directories: fs::list_directories(media_root.clone())?,
        root,
        config,
        media_root,
        files: listed,
        moving_files,
        moving_directories: folders,
        destination_directory: destination,
    })?
    .execute(answer(agreed))
    .map(question)
}

/// Saves the edited values of a library's entry, and its image's new name if it
/// gets one.
#[allow(clippy::too_many_arguments)]
pub fn save_library_image(
    root: String,
    project: ProjectType,
    config: SiteConfig,
    library: String,
    asset: ImageLibraryAsset,
    metadata: Map<String, Value>,
    filename: Option<String>,
    agreed: bool,
) -> Result<Option<MediaQuestion>, String> {
    save_library_edit(LibraryEdit {
        root: &root,
        config: &config,
        groups: &content(&root, &config)?,
        library: library_named(&config, &library)?,
        entry_ids: entry_ids(project),
        asset: &asset,
        metadata: &metadata,
        filename: &filename.unwrap_or_else(|| original_library_filename(&asset)),
        left_behind: answer(agreed),
    })
    .map(question)
}

/// Moves a library's entries, by the paths of their metadata, and its folders
/// to another folder in it.
#[allow(clippy::too_many_arguments)]
pub fn move_library_images(
    root: String,
    project: ProjectType,
    config: SiteConfig,
    library: String,
    entries: Vec<String>,
    folders: Vec<String>,
    destination: String,
    agreed: bool,
) -> Result<Option<MediaQuestion>, String> {
    let library = library_named(&config, &library)?.clone();
    let (assets, directories) = load_library(&root, &library)?;
    let moving_assets: Vec<_> = assets
        .iter()
        .filter(|asset| entries.contains(&asset.metadata_path))
        .cloned()
        .collect();
    all_there(moving_assets.len(), &entries)?;
    prepare_image_library_move(ImageLibraryMoveInput {
        groups: content(&root, &config)?,
        library_root: format!("{root}/{}", library.base),
        root,
        library,
        entry_ids: entry_ids(project),
        config,
        directories,
        assets,
        moving_assets,
        moving_directories: folders,
        destination_directory: destination,
    })?
    .execute(answer(agreed))
    .map(question)
}

/// What the next publish would do with media for a CDN, and what the publish
/// dialog says about it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaPublishPlan {
    #[serde(flatten)]
    pub plan: CdnPublishPlan,
    pub upload_notes: Vec<String>,
    pub delete_note: Option<String>,
    /// Why some images keep their local copy, or don't upload.
    pub kept_notes: Vec<String>,
}

pub fn plan_media_publish(root: String, config: SiteConfig) -> Result<MediaPublishPlan, String> {
    let groups = content(&root, &config)?;
    let plan = plan_cdn_publish(&root, &config, &groups, &BackendMediaIo)?;
    Ok(MediaPublishPlan {
        upload_notes: upload_notes(&plan, config.cdn_sources.as_deref().unwrap_or_default()),
        delete_note: delete_note(&plan),
        kept_notes: kept_copy_notes(&plan.warnings),
        plan,
    })
}

/// How many images wait for a CDN, without reading them.
pub fn count_pending_media(root: String, config: SiteConfig) -> Result<usize, String> {
    count_pending_cdn_media(&root, &config)
}
