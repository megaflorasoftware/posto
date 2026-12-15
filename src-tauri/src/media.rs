//! CDN storage and media publish commands, over `posto_backend::media`.

use std::path::PathBuf;

use posto_backend::media;
use posto_backend::media::backfill::{RemoteDeriveRequest, RemoteDerived};
use posto_backend::media::deletes::DeleteIntent;
use posto_backend::media::probe::{FileInspection, ImageDetails};
use posto_backend::media::provider::{Credential, Listing, MediaSource};
use posto_backend::media::publish::{
    PublishProgress, PublishRequest, PublishSummary, RecoveryOutcome,
};
use tauri::ipc::Channel;

use crate::blocking;

#[tauri::command]
pub async fn media_credential_exists(source: MediaSource) -> Result<bool, String> {
    blocking(move || media::media_credential_exists(source)).await
}

#[tauri::command]
pub async fn media_credential_save(
    source: MediaSource,
    credential: Credential,
    prefix: String,
) -> Result<(), String> {
    media::media_credential_save(source, credential, prefix).await
}

#[tauri::command]
pub async fn media_credential_delete(source: MediaSource) -> Result<(), String> {
    blocking(move || media::media_credential_delete(source)).await
}

#[tauri::command]
pub async fn media_list_objects(source: MediaSource, prefix: String) -> Result<Listing, String> {
    media::media_list_objects(source, prefix).await
}

#[tauri::command]
pub async fn media_placeholder(path: PathBuf) -> Result<String, String> {
    blocking(move || media::media_placeholder(path)).await
}

#[tauri::command]
pub async fn media_derive_remote(request: RemoteDeriveRequest) -> Result<RemoteDerived, String> {
    media::media_derive_remote(request).await
}

#[tauri::command]
pub async fn media_inspect_file(path: PathBuf) -> Result<FileInspection, String> {
    blocking(move || media::media_inspect_file(path)).await
}

#[tauri::command]
pub async fn media_remote_image_details(
    url: String,
    needs_date: bool,
) -> Result<ImageDetails, String> {
    media::media_remote_image_details(url, needs_date).await
}

#[tauri::command]
pub async fn media_image_details(path: PathBuf) -> Result<ImageDetails, String> {
    blocking(move || media::media_image_details(path)).await
}

/// Streams each publish stage over `on_progress`.
#[tauri::command]
pub async fn media_publish(
    request: PublishRequest,
    on_progress: Channel<PublishProgress>,
) -> Result<PublishSummary, String> {
    media::media_publish(request, move |progress| {
        let _ = on_progress.send(progress);
    })
    .await
}

#[tauri::command]
pub async fn media_record_delete(root: String, intent: DeleteIntent) -> Result<(), String> {
    blocking(move || media::media_record_delete(root, intent)).await
}

#[tauri::command]
pub async fn media_pending_deletes(root: String) -> Result<Vec<DeleteIntent>, String> {
    blocking(move || media::media_pending_deletes(root)).await
}

#[tauri::command]
pub async fn media_publish_recover(root: String) -> Result<RecoveryOutcome, String> {
    blocking(move || media::media_publish_recover(root)).await
}
