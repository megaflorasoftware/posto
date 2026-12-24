//! Settings commands, over `posto_backend::settings`.

use posto_backend::settings::{self, RootSelection};
use posto_backend::Backend;
use tauri::State;

#[tauri::command]
pub fn get_last_root(backend: State<'_, Backend>) -> Option<String> {
    settings::get_last_root(&backend)
}

#[tauri::command]
pub fn get_last_selection(backend: State<'_, Backend>) -> Option<RootSelection> {
    settings::get_last_selection(&backend)
}

#[tauri::command]
pub fn get_work_dir(backend: State<'_, Backend>, root: String) -> Option<String> {
    settings::get_work_dir(&backend, root)
}

#[tauri::command]
pub fn get_recent_roots(backend: State<'_, Backend>) -> Vec<String> {
    settings::get_recent_roots(&backend)
}

#[tauri::command]
pub fn get_developer_mode(backend: State<'_, Backend>) -> bool {
    settings::get_developer_mode(&backend)
}

#[tauri::command]
pub fn set_developer_mode(backend: State<'_, Backend>, enabled: bool) -> Result<(), String> {
    settings::set_developer_mode(&backend, enabled)
}

#[tauri::command]
pub fn set_last_root(backend: State<'_, Backend>, root: String, work_dir: Option<String>) {
    settings::set_last_root(&backend, root, work_dir);
}
