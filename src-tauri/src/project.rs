//! The commands about a site's project and schemas, over
//! `posto_engine::mobile`.

use posto_backend::fs::FileGroup;
use posto_core::project::adapter::{ComponentFields, ComponentRef, FileRoute, InvalidationScope};
use posto_core::project::detect::ProjectType;
use posto_core::{Collection, FieldTemplateSchema, SiteConfig};
use posto_engine::mobile::{
    self, CollectionPreferences, ComponentList, LoadedProject, PlannedFile, ReferenceEntry,
    RepositoryProjects, SiteFile, SiteGroup,
};
use serde_json::{Map, Value};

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
    project: ProjectType,
    config: SiteConfig,
    paths: Vec<String>,
) -> Result<Vec<InvalidationScope>, String> {
    blocking(move || Ok(mobile::affected_by(root, project, config, paths))).await
}

#[tauri::command]
pub async fn list_site(root: String, config: SiteConfig) -> Result<Vec<SiteGroup>, String> {
    blocking(move || mobile::list_site(root, config)).await
}

#[tauri::command]
pub async fn match_files(
    root: String,
    config: SiteConfig,
    paths: Vec<String>,
) -> Result<Vec<Option<String>>, String> {
    blocking(move || Ok(mobile::match_files(root, config, paths))).await
}

#[tauri::command]
pub async fn file_routes(
    root: String,
    project: ProjectType,
    files: Vec<SiteFile>,
) -> Result<Vec<Option<FileRoute>>, String> {
    blocking(move || Ok(mobile::file_routes(root, project, files))).await
}

#[tauri::command]
pub async fn reference_entries(
    root: String,
    project: ProjectType,
    collection: Collection,
    files: Vec<SiteFile>,
) -> Result<Vec<ReferenceEntry>, String> {
    blocking(move || Ok(mobile::reference_entries(root, project, collection, files))).await
}

#[tauri::command]
pub async fn site_url(root: String, project: ProjectType) -> Result<Option<String>, String> {
    blocking(move || mobile::site_url(root, project)).await
}

#[tauri::command]
pub async fn list_components(
    root: String,
    project: ProjectType,
    document_path: String,
) -> Result<ComponentList, String> {
    blocking(move || mobile::list_components(root, project, document_path)).await
}

#[tauri::command]
pub async fn component_fields(
    project: ProjectType,
    config: SiteConfig,
    components: Vec<ComponentRef>,
) -> Result<Vec<Option<ComponentFields>>, String> {
    blocking(move || Ok(mobile::component_fields(project, config, components))).await
}

#[tauri::command]
pub async fn plan_new_file(
    root: String,
    config: SiteConfig,
    group: FileGroup,
) -> Result<PlannedFile, String> {
    blocking(move || Ok(mobile::plan_new_file(root, config, group))).await
}

#[tauri::command]
pub async fn plan_new_entry(
    root: String,
    config: SiteConfig,
    collection: String,
    values: Map<String, Value>,
) -> Result<PlannedFile, String> {
    blocking(move || mobile::plan_new_entry(root, config, collection, values)).await
}

#[tauri::command]
pub async fn rename_target(
    root: String,
    config: SiteConfig,
    path: String,
    content: String,
) -> Result<Option<String>, String> {
    blocking(move || Ok(mobile::rename_target(root, config, path, content))).await
}

#[tauri::command]
pub fn collection_preferences(source: String) -> CollectionPreferences {
    mobile::collection_preferences(source)
}

#[tauri::command]
pub fn update_collection_preferences(
    source: Option<String>,
    preferences: CollectionPreferences,
) -> String {
    mobile::update_collection_preferences(source, preferences)
}

#[tauri::command]
pub fn update_field_template(
    source: Option<String>,
    path: String,
    schema: Option<FieldTemplateSchema>,
) -> String {
    mobile::update_field_template(source, path, schema)
}

#[tauri::command]
pub fn update_collection_order(source: Option<String>, order: Vec<String>) -> String {
    mobile::update_collection_order(source, order)
}
