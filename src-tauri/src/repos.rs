//! Commands for repositories cloned into app data, over
//! `posto_backend::repos`.

use posto_backend::repos::{self, CloneProgress, ManagedRepo};
use posto_backend::{Backend, FsChanged, WireEvent};
use tauri::{AppHandle, Emitter, State};

use crate::blocking;

/// Emits `clone-progress` while it downloads, then `fs-changed` for the new
/// root.
#[tauri::command]
pub async fn clone_repo(
    app: AppHandle,
    backend: State<'_, Backend>,
    url: String,
) -> Result<String, String> {
    let backend = backend.inner().clone();
    let progress_app = app.clone();
    let root = blocking(move || {
        repos::clone_repo(&backend, url, |progress| {
            let _ = progress_app.emit(CloneProgress::NAME, progress);
        })
    })
    .await?;
    let _ = app.emit(FsChanged::NAME, FsChanged::root(root.clone()));
    Ok(root)
}

#[tauri::command]
pub fn list_repos(backend: State<'_, Backend>) -> Result<Vec<ManagedRepo>, String> {
    repos::list_repos(&backend)
}

#[tauri::command]
pub async fn doctor_repo(
    backend: State<'_, Backend>,
    root: String,
    expected_url: String,
) -> Result<String, String> {
    let backend = backend.inner().clone();
    blocking(move || repos::doctor_repo(&backend, root, expected_url)).await
}

/// Emits `fs-changed` for `root` once it's gone.
#[tauri::command]
pub async fn remove_repo(
    app: AppHandle,
    backend: State<'_, Backend>,
    root: String,
) -> Result<(), String> {
    let backend = backend.inner().clone();
    let dir = root.clone();
    blocking(move || repos::remove_repo(&backend, dir)).await?;
    let _ = app.emit(FsChanged::NAME, FsChanged::root(root));
    Ok(())
}
