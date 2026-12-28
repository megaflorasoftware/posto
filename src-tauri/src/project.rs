//! The commands about a site's project and schemas, over
//! `posto_engine::mobile`.

use posto_backend::fs::{FileEntry, FileGroup};
use posto_backend::Backend;
use posto_core::project::adapter::{ComponentFields, ComponentRef, InvalidationScope};
use posto_core::project::detect::ProjectType;
use posto_core::project::media_library::ImageLibraryAsset;
use posto_core::project::Project;
use posto_core::{Collection, DataEntryRef, Field, FieldTemplateSchema, SiteConfig};
use posto_engine::form_model::SelectValue;
use posto_engine::media::image_library_validation::ImageLibraryValidation;
use posto_engine::media::public_media_files::MediaDirectoryFiles;
use posto_engine::mobile::{
    self, CollectionPreferences, CreatedEntry, EntryDeletion, EntryPlace, FormFields,
    ImportedComponent, InsertableComponent, KnownEntry, LoadedProject, MediaChanged,
    MediaPublishPlan, Page, RenamedEntry, RepositoryProjects, SavedDataFile, SiteListing,
    ValidationNeeds, ValidationProgress,
};
use posto_engine::reference_entry::CreatedReference;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use tauri::ipc::Channel;
use tauri::State;

use crate::blocking;

#[tauri::command]
pub async fn repository_projects(root: String) -> Result<RepositoryProjects, String> {
    blocking(move || mobile::repository_projects(root)).await
}

#[tauri::command]
pub async fn load_project(root: String) -> Result<LoadedProject, String> {
    blocking(move || mobile::load_project(root)).await
}

#[tauri::command]
pub async fn affected_by(
    root: String,
    project: Project,
    config: SiteConfig,
    paths: Vec<String>,
) -> Result<Vec<InvalidationScope>, String> {
    blocking(move || Ok(mobile::affected_by(root, project, config, paths))).await
}

#[tauri::command]
pub async fn list_site(root: String, config: SiteConfig) -> Result<SiteListing, String> {
    blocking(move || mobile::list_site(root, config)).await
}

#[tauri::command]
pub async fn match_files(
    root: String,
    config: SiteConfig,
    paths: Vec<String>,
) -> Result<Vec<EntryPlace>, String> {
    blocking(move || Ok(mobile::match_files(root, config, paths))).await
}

#[tauri::command]
pub async fn page_of_file(
    root: String,
    project: Project,
    config: SiteConfig,
    file: String,
) -> Result<Option<Page>, String> {
    blocking(move || mobile::page_of_file(root, project, config, file)).await
}

#[tauri::command]
pub async fn file_of_page(
    root: String,
    project: Project,
    config: SiteConfig,
    route: String,
) -> Result<Option<String>, String> {
    blocking(move || mobile::file_of_page(root, project, config, route)).await
}

#[tauri::command]
pub async fn reference_options(
    root: String,
    project: Project,
    config: SiteConfig,
    collection: Collection,
    field: Field,
    files: Vec<FileEntry>,
) -> Result<Vec<SelectValue>, String> {
    blocking(move || {
        Ok(mobile::reference_options(
            root, project, config, collection, field, files,
        ))
    })
    .await
}

#[tauri::command]
pub async fn create_referenced_entry(
    root: String,
    project: Project,
    config: SiteConfig,
    collection: String,
    field: Field,
    values: Map<String, Value>,
) -> Result<CreatedReference, String> {
    blocking(move || {
        mobile::create_referenced_entry(root, project, config, collection, field, values)
    })
    .await
}

#[tauri::command]
pub async fn site_url(root: String, project: ProjectType) -> Result<Option<String>, String> {
    blocking(move || mobile::site_url(root, project)).await
}

#[tauri::command]
pub async fn favicon(backend: State<'_, Backend>, root: String) -> Result<Option<String>, String> {
    let backend = backend.inner().clone();
    blocking(move || Ok(mobile::favicon(&backend, root))).await
}

#[tauri::command]
pub async fn list_components(
    root: String,
    project: Project,
    config: SiteConfig,
    document_path: String,
) -> Result<Vec<InsertableComponent>, String> {
    blocking(move || mobile::list_components(root, project, config, document_path)).await
}

#[tauri::command]
pub async fn imported_components(
    root: String,
    project: Project,
    config: SiteConfig,
    document_path: String,
    statements: Vec<String>,
) -> Result<BTreeMap<String, ImportedComponent>, String> {
    blocking(move || {
        Ok(mobile::imported_components(
            root,
            project,
            config,
            document_path,
            statements,
        ))
    })
    .await
}

#[tauri::command]
pub async fn component_fields(
    project: Project,
    config: SiteConfig,
    components: Vec<ComponentRef>,
) -> Result<Vec<Option<ComponentFields>>, String> {
    blocking(move || Ok(mobile::component_fields(project, config, components))).await
}

#[tauri::command]
pub async fn form_fields(
    root: String,
    collection: Option<Collection>,
    path: String,
    content: String,
    data_entry: Option<KnownEntry>,
) -> Result<FormFields, String> {
    blocking(move || {
        Ok(mobile::form_fields(
            root, collection, path, content, data_entry,
        ))
    })
    .await
}

#[tauri::command]
pub async fn save_file(path: String, base: String, content: String) -> Result<String, String> {
    blocking(move || mobile::save_file(path, base, content)).await
}

#[tauri::command]
pub async fn save_data_entry(
    path: String,
    base: String,
    disk: Option<String>,
    content: String,
    entry: DataEntryRef,
) -> Result<SavedDataFile, String> {
    blocking(move || mobile::save_data_entry(path, base, disk, content, entry)).await
}

#[tauri::command]
pub async fn create_file(
    root: String,
    project: Project,
    config: SiteConfig,
    group: FileGroup,
) -> Result<CreatedEntry, String> {
    blocking(move || mobile::create_file(root, project, config, group)).await
}

#[tauri::command]
pub async fn follow_filename_template(
    root: String,
    config: SiteConfig,
    path: String,
    content: String,
) -> Result<RenamedEntry, String> {
    blocking(move || mobile::follow_filename_template(root, config, path, content)).await
}

#[tauri::command]
pub async fn rename_entry(
    root: String,
    project: Project,
    config: SiteConfig,
    path: String,
    filename: String,
) -> Result<RenamedEntry, String> {
    blocking(move || mobile::rename_entry(root, project, config, path, filename)).await
}

#[tauri::command]
pub async fn regenerate_filename(
    root: String,
    project: Project,
    config: SiteConfig,
    path: String,
    content: String,
    template: String,
) -> Result<RenamedEntry, String> {
    blocking(move || mobile::regenerate_filename(root, project, config, path, content, template))
        .await
}

#[tauri::command]
pub async fn entry_deletion(
    root: String,
    config: SiteConfig,
    file: FileEntry,
) -> Result<EntryDeletion, String> {
    blocking(move || Ok(mobile::entry_deletion(root, config, file))).await
}

#[tauri::command]
pub async fn delete_entry(file: FileEntry, folder: Option<String>) -> Result<(), String> {
    blocking(move || mobile::delete_entry(file, folder)).await
}

#[tauri::command]
pub fn collection_preferences(source: String) -> CollectionPreferences {
    mobile::collection_preferences(source)
}

#[tauri::command]
pub async fn save_collection_preferences(
    root: String,
    collection: String,
    preferences: CollectionPreferences,
) -> Result<(), String> {
    blocking(move || mobile::save_collection_preferences(root, collection, preferences)).await
}

#[tauri::command]
pub async fn save_field_template(
    root: String,
    collection: String,
    path: Vec<String>,
    schema: Option<FieldTemplateSchema>,
) -> Result<(), String> {
    blocking(move || mobile::save_field_template(root, collection, path, schema)).await
}

#[tauri::command]
pub async fn save_collection_order(root: String, order: Vec<String>) -> Result<(), String> {
    blocking(move || mobile::save_collection_order(root, order)).await
}

#[tauri::command]
pub async fn list_media(
    root: String,
    config: SiteConfig,
    folder: String,
) -> Result<MediaDirectoryFiles, String> {
    blocking(move || mobile::list_media(root, config, folder)).await
}

#[tauri::command]
pub fn import_media(
    backend: State<'_, Backend>,
    root: String,
    config: SiteConfig,
    folder: String,
    directory: String,
    sources: Vec<String>,
) -> Result<Vec<String>, String> {
    mobile::import_media(&backend, root, config, folder, directory, sources)
}

#[tauri::command]
pub async fn rename_media(
    root: String,
    config: SiteConfig,
    folder: String,
    path: String,
    filename: String,
    agreed: Vec<String>,
) -> Result<MediaChanged, String> {
    blocking(move || mobile::rename_media(root, config, folder, path, filename, agreed)).await
}

#[tauri::command]
pub async fn move_media(
    root: String,
    config: SiteConfig,
    folder: String,
    files: Vec<String>,
    folders: Vec<String>,
    destination: String,
    agreed: Vec<String>,
) -> Result<MediaChanged, String> {
    blocking(move || mobile::move_media(root, config, folder, files, folders, destination, agreed))
        .await
}

#[tauri::command]
pub async fn delete_media(
    root: String,
    config: SiteConfig,
    folder: String,
    files: Vec<String>,
    folders: Vec<String>,
    agreed: Vec<String>,
) -> Result<MediaChanged, String> {
    blocking(move || {
        Ok(mobile::delete_media(
            root, config, folder, files, folders, agreed,
        ))
    })
    .await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn save_library_image(
    root: String,
    project: Project,
    config: SiteConfig,
    library: String,
    asset: ImageLibraryAsset,
    metadata: Map<String, Value>,
    filename: Option<String>,
    agreed: Vec<String>,
) -> Result<MediaChanged, String> {
    blocking(move || {
        mobile::save_library_image(
            root, project, config, library, asset, metadata, filename, agreed,
        )
    })
    .await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn move_library_images(
    root: String,
    project: Project,
    config: SiteConfig,
    library: String,
    entries: Vec<String>,
    folders: Vec<String>,
    destination: String,
    agreed: Vec<String>,
) -> Result<MediaChanged, String> {
    blocking(move || {
        mobile::move_library_images(
            root,
            project,
            config,
            library,
            entries,
            folders,
            destination,
            agreed,
        )
    })
    .await
}

#[tauri::command]
pub async fn delete_library_images(
    root: String,
    config: SiteConfig,
    library: String,
    entries: Vec<String>,
    folders: Vec<String>,
    agreed: Vec<String>,
) -> Result<MediaChanged, String> {
    blocking(move || mobile::delete_library_images(root, config, library, entries, folders, agreed))
        .await
}

#[tauri::command]
pub async fn library_validation_needs(
    root: String,
    config: SiteConfig,
    library: String,
    entries: Vec<String>,
    folders: Vec<String>,
) -> Result<ValidationNeeds, String> {
    blocking(move || mobile::library_validation_needs(root, config, library, entries, folders))
        .await
}

/// Says how far it is over `on_progress`.
#[tauri::command]
pub async fn validate_library_images(
    root: String,
    config: SiteConfig,
    library: String,
    entries: Vec<String>,
    folders: Vec<String>,
    on_progress: Channel<ValidationProgress>,
) -> Result<ImageLibraryValidation, String> {
    let report = move |progress| {
        let _ = on_progress.send(progress);
    };
    blocking(move || {
        mobile::validate_library_images(root, config, library, entries, folders, report)
    })
    .await
}

#[tauri::command]
pub async fn plan_media_publish(
    root: String,
    config: SiteConfig,
) -> Result<MediaPublishPlan, String> {
    blocking(move || mobile::plan_media_publish(root, config)).await
}

#[tauri::command]
pub async fn count_pending_media(root: String, config: SiteConfig) -> Result<usize, String> {
    blocking(move || mobile::count_pending_media(root, config)).await
}
