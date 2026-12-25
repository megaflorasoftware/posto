//! The commands about a site's project and schemas, over
//! `posto_engine::mobile`.

use posto_backend::fs::FileGroup;
use posto_core::project::adapter::{ComponentFields, ComponentRef, InvalidationScope};
use posto_core::project::detect::ProjectType;
use posto_core::{Collection, FieldTemplateSchema, SiteConfig};
use posto_engine::mobile::{
    self, CollectionPreferences, EntryFile, ImportedComponent, InsertableComponent, LoadedProject,
    Page, PlannedFile, ReferenceEntry, RepositoryProjects, SiteGroup,
};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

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
pub async fn page_of_file(
    root: String,
    project: ProjectType,
    config: SiteConfig,
    file: String,
) -> Result<Option<Page>, String> {
    blocking(move || mobile::page_of_file(root, project, config, file)).await
}

#[tauri::command]
pub async fn file_of_page(
    root: String,
    project: ProjectType,
    config: SiteConfig,
    route: String,
) -> Result<Option<String>, String> {
    blocking(move || mobile::file_of_page(root, project, config, route)).await
}

#[tauri::command]
pub async fn reference_entries(
    root: String,
    project: ProjectType,
    collection: Collection,
    files: Vec<EntryFile>,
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
) -> Result<Vec<InsertableComponent>, String> {
    blocking(move || mobile::list_components(root, project, document_path)).await
}

#[tauri::command]
pub async fn imported_components(
    project: ProjectType,
    config: SiteConfig,
    document_path: String,
    statements: Vec<String>,
) -> Result<BTreeMap<String, ImportedComponent>, String> {
    blocking(move || {
        Ok(mobile::imported_components(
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
