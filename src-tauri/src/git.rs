//! Git commands, over `posto_backend::git`. Each runs on the blocking pool.

use posto_backend::git::{self, BranchInfo, ChangedFile, CheckoutOutcome, PreviewWrite};
use posto_backend::FsChanged;
use posto_backend::WireEvent;
use tauri::{AppHandle, Emitter};

use crate::blocking;

#[tauri::command]
pub async fn changed_files_preview(
    root: String,
    writes: Vec<PreviewWrite>,
    removals: Vec<String>,
) -> Result<Vec<ChangedFile>, String> {
    blocking(move || git::changed_files_preview(root, writes, removals)).await
}

#[tauri::command]
pub async fn ignored_paths(root: String, paths: Vec<String>) -> Result<Vec<String>, String> {
    blocking(move || git::ignored_paths(root, paths)).await
}

#[tauri::command]
pub async fn changed_files(root: String) -> Result<Vec<ChangedFile>, String> {
    blocking(move || git::changed_files(root)).await
}

#[tauri::command]
pub async fn revert_file(root: String, path: String, status: Option<String>) -> Result<(), String> {
    blocking(move || git::revert_file(root, path, status)).await
}

#[tauri::command]
pub async fn fetch_upstream(root: String) -> Result<bool, String> {
    blocking(move || git::fetch_upstream(root)).await
}

/// Also emits `fs-changed` for `root`, since the merge rewrote files.
#[tauri::command]
pub async fn pull_upstream(app: AppHandle, root: String) -> Result<String, String> {
    let dir = root.clone();
    let result = blocking(move || git::pull_upstream(dir)).await?;
    let _ = app.emit(FsChanged::NAME, FsChanged::root(root));
    Ok(result)
}

#[tauri::command]
pub async fn current_branch(root: String) -> Result<Option<String>, String> {
    blocking(move || git::current_branch(root)).await
}

#[tauri::command]
pub async fn list_branches(root: String) -> Result<Vec<BranchInfo>, String> {
    blocking(move || git::list_branches(root)).await
}

/// Also emits `fs-changed` for `root` when the branch switched.
#[tauri::command]
pub async fn checkout_branch(
    app: AppHandle,
    root: String,
    name: String,
    create: bool,
    force: bool,
) -> Result<CheckoutOutcome, String> {
    let dir = root.clone();
    let outcome = blocking(move || git::checkout_branch(dir, name, create, force)).await?;
    if outcome.switched {
        let _ = app.emit(FsChanged::NAME, FsChanged::root(root));
    }
    Ok(outcome)
}

#[tauri::command]
pub async fn publish(root: String, message: Option<String>) -> Result<String, String> {
    blocking(move || git::publish(root, message)).await
}
