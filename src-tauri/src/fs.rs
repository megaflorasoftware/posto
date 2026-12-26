//! The file system commands, over `posto_backend::fs`.

use posto_backend::fs::{
    self, FileEntry, FileGroup, ImageLibraryImportPlan, ImageLibraryImportResult,
};
use posto_backend::Backend;
use tauri::State;

use crate::blocking;

#[tauri::command]
pub fn list_files(root: String) -> Result<Vec<FileGroup>, String> {
    fs::list_files(root)
}

#[tauri::command]
pub fn list_dir_files(dir: String, extensions: Vec<String>) -> Result<Vec<FileEntry>, String> {
    fs::list_dir_files(dir, extensions)
}

#[tauri::command]
pub fn list_dir_files_optional(
    dir: String,
    extensions: Vec<String>,
) -> Result<Option<Vec<FileEntry>>, String> {
    fs::list_dir_files_optional(dir, extensions)
}

#[tauri::command]
pub fn path_exists(path: String, kind: Option<String>) -> Result<bool, String> {
    fs::path_exists(path, kind)
}

#[tauri::command]
pub async fn image_thumbnail(
    backend: State<'_, Backend>,
    path: String,
    max_width: u32,
    max_height: u32,
) -> Result<String, String> {
    let backend = backend.inner().clone();
    blocking(move || fs::image_thumbnail(&backend, path, max_width, max_height)).await
}

#[tauri::command]
pub fn list_directories(dir: String) -> Result<Vec<String>, String> {
    fs::list_directories(dir)
}

#[tauri::command]
pub fn list_child_directories(dir: String) -> Result<Vec<String>, String> {
    fs::list_child_directories(dir)
}

#[tauri::command]
pub fn read_text_file(path: String) -> Result<String, String> {
    fs::read_text_file(path)
}

#[tauri::command]
pub fn read_text_file_optional(path: String) -> Result<Option<String>, String> {
    fs::read_text_file_optional(path)
}

#[tauri::command]
pub fn write_text_file(path: String, content: String) -> Result<(), String> {
    fs::write_text_file(path, content)
}

#[tauri::command]
pub fn create_image_library_directory(
    library_root: String,
    directory_path: String,
) -> Result<(), String> {
    fs::create_image_library_directory(library_root, directory_path)
}

#[tauri::command]
pub fn create_file_media_directory(
    repository_root: String,
    media_root: String,
    directory: String,
) -> Result<(), String> {
    fs::create_file_media_directory(repository_root, media_root, directory)
}

#[tauri::command]
pub fn import_image_library_asset(
    backend: State<'_, Backend>,
    plan: ImageLibraryImportPlan,
) -> Result<ImageLibraryImportResult, String> {
    fs::import_image_library_asset(&backend, plan)
}

#[tauri::command]
pub fn read_image_bytes(path: String) -> Result<Vec<u8>, String> {
    fs::read_image_bytes(path)
}

#[tauri::command]
pub fn probe_image_is_heif(path: String) -> Result<bool, String> {
    fs::probe_image_is_heif(path)
}

#[tauri::command]
pub fn write_temp_image(
    backend: State<'_, Backend>,
    bytes: Vec<u8>,
    extension: String,
) -> Result<String, String> {
    fs::write_temp_image(&backend, bytes, extension)
}
