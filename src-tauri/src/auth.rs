//! GitHub sign-in commands, over `posto_backend::auth`.

use posto_backend::auth::{
    self, AuthStatus, DeviceAuthorization, GitHubRepo, GitHubUser, WorkflowRun,
};
use posto_backend::{Backend, WireEvent};
use tauri::{AppHandle, Emitter, State};

use crate::blocking;

#[tauri::command]
pub async fn auth_status() -> Result<AuthStatus, String> {
    blocking(auth::auth_status).await
}

#[tauri::command]
pub async fn retry_auth_status() -> Result<AuthStatus, String> {
    blocking(auth::retry_auth_status).await
}

/// Resolves after authorization; the device code is emitted as
/// `auth-device-code` on the way.
#[tauri::command]
pub async fn sign_in(app: AppHandle, backend: State<'_, Backend>) -> Result<GitHubUser, String> {
    auth::sign_in(&backend, move |device| {
        let _ = app.emit(DeviceAuthorization::NAME, device);
    })
    .await
}

#[tauri::command]
pub fn cancel_sign_in(backend: State<'_, Backend>) {
    auth::cancel_sign_in(&backend);
}

#[tauri::command]
pub async fn sign_out() -> Result<(), String> {
    blocking(auth::sign_out).await
}

#[tauri::command]
pub async fn list_user_repos() -> Result<Vec<GitHubRepo>, String> {
    auth::list_user_repos().await
}

#[tauri::command]
pub async fn list_workflow_runs(
    owner: String,
    name: String,
    branch: String,
) -> Result<Vec<WorkflowRun>, String> {
    auth::list_workflow_runs(owner, name, branch).await
}

#[tauri::command]
pub async fn github_pages_url(owner: String, name: String) -> Result<Option<String>, String> {
    auth::github_pages_url(owner, name).await
}
