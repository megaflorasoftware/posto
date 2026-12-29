//! Media that is listed, renamed, moved, deleted or published to a CDN, with
//! everything on the site that mentions it.

use crate::file_groups::{load_data_groups, load_physical_groups};
use crate::file_paths::names_for_question;
use crate::media::image_library_assets::load_library;
use crate::media::image_library_references::{left_behind_text, LeftBehind, MediaOutcome};
use crate::media::image_library_selection::{selected_library_assets, LibrarySelection};
use crate::media::image_library_validation::{
    has_image_detail_fields, not_applicable_text, validate_image_library_assets,
    validation_sources, ImageLibraryValidation,
};
use crate::media::media_io::BackendMediaIo;
use crate::media::media_manage::{
    delete_dialog_text, delete_dialog_title, delete_file_media_items, delete_library_items,
    original_library_filename, other_files_text, rename_file_media_item, save_library_edit,
    CdnDeleteContext, DeleteOutcome, LibraryEdit,
};
use crate::media::media_moves::{
    prepare_file_media_move, prepare_image_library_move, FileMediaMoveInput, ImageLibraryMoveInput,
};
use crate::media::mentions::{documents_with, MentionedImage};
use crate::media::public_media_files::{import_media_files, MediaDirectoryFiles, MediaFolder};
use crate::publish::cdn_plan::{count_pending_cdn_media, plan_cdn_publish, CdnPublishPlan};
use crate::publish::publish_notes::{delete_note, kept_copy_notes, upload_notes};
use posto_backend::Backend;
use posto_core::project::layout::SourceFolder;
use posto_core::project::media_library::{ImageLibraryAsset, ImageLibraryHealth};
use posto_core::project::Project;
use posto_core::{CdnSource, FileGroup, MediaLibrary, SiteConfig};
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

fn folder_at(config: &SiteConfig, path: &str) -> MediaFolder {
    let folders = MediaFolder::of_site(config).into_iter();
    let served = folders.filter(|folder| matches!(folder, MediaFolder::Static(_)));
    let mut found = served.filter(|folder| folder.path() == path);
    found.next().unwrap_or_else(|| {
        // One that the site is built from, or that a field takes images from.
        MediaFolder::Source(SourceFolder {
            path: path.to_string(),
            url: None,
        })
    })
}

/// The media in a folder of the site, and the folders in it to show.
pub fn list_media(
    root: String,
    config: SiteConfig,
    folder: String,
) -> Result<MediaDirectoryFiles, String> {
    folder_at(&config, &folder).list(&root)
}

/// Copies files into a folder of static files, but for those that aren't media.
/// Returns their new paths.
pub fn import_media(
    backend: &Backend,
    root: String,
    config: SiteConfig,
    folder: String,
    directory: String,
    sources: Vec<String>,
) -> Result<Vec<String>, String> {
    let folder = folder_at(&config, &folder);
    import_media_files(backend, &root, &folder, &directory, &sources, &mut |_| {})
}

/// The documents that an image is in, by its file, its entry in a library or its
/// address on the web.
pub fn documents_with_image(
    root: String,
    config: SiteConfig,
    path: Option<String>,
    entry_id: Option<String>,
    url: Option<String>,
) -> Result<Vec<String>, String> {
    let mut groups = load_physical_groups(&root, &config)?;
    groups.extend(load_data_groups(&root, Some(&config)));
    let image = MentionedImage {
        layout: config.layout,
        root,
        path,
        entry_id,
        url,
    };
    Ok(documents_with(&image, &groups))
}

/// What to ask before a change to media. Nothing has changed yet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaQuestion {
    pub title: String,
    pub message: String,
    /// The files it's about. The same change goes on once it's given these as
    /// `agreed`.
    pub files: Vec<String>,
}

/// What became of a change to media.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaChanged {
    pub question: Option<MediaQuestion>,
    /// Files and folders, by their old and new paths.
    pub moved: Vec<(String, String)>,
    /// Files and folders that are gone.
    pub removed: Vec<String>,
    /// What went wrong after a part of it was done.
    pub error: Option<String>,
}

fn answer(agreed: &[String]) -> LeftBehind {
    match agreed.is_empty() {
        true => LeftBehind::Ask,
        false => LeftBehind::Leave,
    }
}

impl From<MediaOutcome> for MediaChanged {
    fn from(outcome: MediaOutcome) -> Self {
        match outcome {
            MediaOutcome::Done { moved, .. } => Self {
                moved,
                ..Self::default()
            },
            MediaOutcome::Asks(files) => Self {
                question: Some(MediaQuestion {
                    title: "Some files can't be updated".to_string(),
                    message: format!(
                        "{}\n\n{}",
                        left_behind_text(&files),
                        names_for_question(&files)
                    ),
                    files,
                }),
                ..Self::default()
            },
        }
    }
}

/// What a delete of `count` files and folders did, or asks.
fn deleted(outcome: DeleteOutcome, count: usize) -> MediaChanged {
    let about_others = other_files_text(&outcome.asks);
    MediaChanged {
        question: about_others.map(|others| MediaQuestion {
            title: delete_dialog_title(count),
            message: format!("{} {others}", delete_dialog_text(count)),
            files: outcome.asks,
        }),
        moved: Vec::new(),
        removed: outcome.deleted,
        error: outcome.error,
    }
}

/// The site's content, which may be in folders that aren't searched otherwise.
fn content(root: &str, config: &SiteConfig) -> Result<Vec<FileGroup>, String> {
    let mut groups = load_physical_groups(root, config)?;
    groups.extend(load_data_groups(root, Some(config)));
    Ok(groups)
}

fn library_named<'a>(config: &'a SiteConfig, name: &str) -> Result<&'a MediaLibrary, String> {
    let mut libraries = config.media_libraries.iter().flatten();
    let found = libraries.find(|library| library.collection == name);
    found.ok_or_else(|| format!("Unknown media library {name}"))
}

/// Nothing is moved without the rest.
fn all_there(found: usize, wanted: &[String]) -> Result<(), String> {
    match found == wanted.len() {
        true => Ok(()),
        false => Err("Some of these files aren't there any more.".to_string()),
    }
}

/// Renames a file in a folder of static files.
pub fn rename_media(
    root: String,
    config: SiteConfig,
    folder: String,
    path: String,
    filename: String,
    agreed: Vec<String>,
) -> Result<MediaChanged, String> {
    let groups = content(&root, &config)?;
    let media_root = folder_at(&config, &folder).root(&root);
    rename_file_media_item(
        &root,
        &media_root,
        &config,
        &groups,
        &path,
        &filename,
        answer(&agreed),
    )
    .map(MediaChanged::from)
}

/// Moves files and folders to another folder in one of static files.
pub fn move_media(
    root: String,
    config: SiteConfig,
    folder: String,
    files: Vec<String>,
    folders: Vec<String>,
    destination: String,
    agreed: Vec<String>,
) -> Result<MediaChanged, String> {
    let folder = folder_at(&config, &folder);
    let listed = folder.list(&root)?;
    let chosen = listed.files.iter();
    let chosen = chosen.filter(|file| files.contains(&file.path));
    let moving_files: Vec<_> = chosen.cloned().collect();
    all_there(moving_files.len(), &files)?;
    prepare_file_media_move(FileMediaMoveInput {
        groups: content(&root, &config)?,
        media_root: folder.root(&root),
        root,
        config,
        directories: listed.directories,
        files: listed.files,
        moving_files,
        moving_directories: folders,
        destination_directory: destination,
    })?
    .execute(answer(&agreed))
    .map(MediaChanged::from)
}

/// Deletes files, and folders with all that's in them, from one of static
/// files. Asks first about files that aren't media.
pub fn delete_media(
    root: String,
    config: SiteConfig,
    folder: String,
    files: Vec<String>,
    folders: Vec<String>,
    agreed: Vec<String>,
) -> MediaChanged {
    let media_root = folder_at(&config, &folder).root(&root);
    let outcome = delete_file_media_items(&media_root, &files, &folders, &agreed);
    deleted(outcome, files.len() + folders.len())
}

/// Saves the edited values of a library's entry, and its image's new name if it
/// gets one.
#[allow(clippy::too_many_arguments)]
pub fn save_library_image(
    root: String,
    project: Project,
    config: SiteConfig,
    library: String,
    asset: ImageLibraryAsset,
    metadata: Map<String, Value>,
    filename: Option<String>,
    agreed: Vec<String>,
) -> Result<MediaChanged, String> {
    save_library_edit(LibraryEdit {
        root: &root,
        config: &config,
        groups: &content(&root, &config)?,
        library: library_named(&config, &library)?,
        entry_ids: project.library_ids(&config, &library),
        asset: &asset,
        metadata: &metadata,
        filename: &filename.unwrap_or_else(|| original_library_filename(&asset)),
        left_behind: answer(&agreed),
    })
    .map(MediaChanged::from)
}

/// Moves a library's entries, by the paths of their metadata, and its folders
/// to another folder in it.
#[allow(clippy::too_many_arguments)]
pub fn move_library_images(
    root: String,
    project: Project,
    config: SiteConfig,
    library: String,
    entries: Vec<String>,
    folders: Vec<String>,
    destination: String,
    agreed: Vec<String>,
) -> Result<MediaChanged, String> {
    let library = library_named(&config, &library)?.clone();
    let (assets, directories) = load_library(&root, &library)?;
    let moving_assets: Vec<_> = assets
        .iter()
        .filter(|asset| entries.contains(&asset.metadata_path))
        .cloned()
        .collect();
    all_there(moving_assets.len(), &entries)?;
    let entry_ids = project.library_ids(&config, &library.collection);
    prepare_image_library_move(ImageLibraryMoveInput {
        groups: content(&root, &config)?,
        library_root: format!("{root}/{}", library.base),
        root,
        library,
        entry_ids,
        config,
        directories,
        assets,
        moving_assets,
        moving_directories: folders,
        destination_directory: destination,
    })?
    .execute(answer(&agreed))
    .map(MediaChanged::from)
}

/// Deletes a library's entries, by the paths of their metadata, and folders.
/// Publish deletes those that are on a CDN from there. Asks first about files
/// that aren't the library's.
pub fn delete_library_images(
    root: String,
    config: SiteConfig,
    library: String,
    entries: Vec<String>,
    folders: Vec<String>,
    agreed: Vec<String>,
) -> Result<MediaChanged, String> {
    let library = library_named(&config, &library)?;
    let (assets, _) = load_library(&root, library)?;
    let chosen = assets.iter();
    let chosen = chosen.filter(|asset| entries.contains(&asset.metadata_path));
    let chosen: Vec<_> = chosen.cloned().collect();
    let cdn = CdnDeleteContext {
        sources: config.cdn_sources.clone().unwrap_or_default(),
        root: root.clone(),
    };
    let library_root = format!("{root}/{}", library.base);
    let outcome = delete_library_items(
        &library_root,
        &chosen,
        &folders,
        &assets,
        Some(&cdn),
        &agreed,
    );
    Ok(deleted(outcome, chosen.len() + folders.len()))
}

/// The usable entries among these, and in these folders.
fn chosen_images(
    root: &str,
    library: &MediaLibrary,
    entries: Vec<String>,
    folders: Vec<String>,
) -> Result<Vec<ImageLibraryAsset>, String> {
    let (mut assets, _) = load_library(root, library)?;
    assets.retain(|asset| asset.health.contains(&ImageLibraryHealth::Valid));
    let selection = LibrarySelection {
        selected: entries.into_iter().collect(),
        selected_directories: folders.into_iter().collect(),
    };
    Ok(selected_library_assets(&assets, &selection))
}

/// What validating entries needs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidationNeeds {
    /// Why there's nothing to validate in the library.
    pub not_applicable: Option<String>,
    /// The CDN sources it uploads to, which need a password first.
    pub sources: Vec<CdnSource>,
}

pub fn library_validation_needs(
    root: String,
    config: SiteConfig,
    library: String,
    entries: Vec<String>,
    folders: Vec<String>,
) -> Result<ValidationNeeds, String> {
    let library = library_named(&config, &library)?;
    if !has_image_detail_fields(library) {
        return Ok(ValidationNeeds {
            not_applicable: Some(not_applicable_text(library)),
            sources: Vec::new(),
        });
    }
    let assets = chosen_images(&root, library, entries, folders)?;
    let sources = config.cdn_sources.as_deref().unwrap_or_default();
    Ok(ValidationNeeds {
        not_applicable: None,
        sources: validation_sources(library, &assets, sources),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationProgress {
    pub done: usize,
    pub total: usize,
}

/// Brings entries up to date with their images, and with the library's schema.
pub fn validate_library_images(
    root: String,
    config: SiteConfig,
    library: String,
    entries: Vec<String>,
    folders: Vec<String>,
    mut on_progress: impl FnMut(ValidationProgress),
) -> Result<ImageLibraryValidation, String> {
    let library = library_named(&config, &library)?;
    let assets = chosen_images(&root, library, entries, folders)?;
    Ok(validate_image_library_assets(
        library,
        &assets,
        config.cdn_sources.as_deref().unwrap_or_default(),
        &BackendMediaIo,
        &mut |done, total| on_progress(ValidationProgress { done, total }),
    ))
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
