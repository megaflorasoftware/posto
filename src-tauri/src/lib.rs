//! The Tauri mobile app (apps/mobile), kept for Android and as an iOS Tauri
//! build. Its commands are thin wrappers over `posto_backend` and
//! `posto_engine::mobile`, with the names, arguments, results and events the
//! TypeScript in `packages/ipc` expects.

mod auth;
mod browser;
mod fs;
mod git;
mod media;
mod project;
mod repos;
mod settings;

use posto_backend::{AppDirs, Backend};
use tauri::Manager;

/// Runs blocking backend work on Tauri's blocking pool.
pub(crate) async fn blocking<T: Send + 'static>(
    task: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(task)
        .await
        .map_err(|error| error.to_string())?
}

/// The backend on the directories this platform gives the app.
fn backend(app: &tauri::AppHandle) -> Backend {
    let path = app.path();
    Backend::new(AppDirs {
        data: path.app_data_dir().ok(),
        cache: path.app_cache_dir().ok(),
        config: path.app_config_dir().ok(),
        log: path.app_log_dir().ok(),
    })
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            auth::auth_status,
            auth::retry_auth_status,
            auth::sign_in,
            auth::cancel_sign_in,
            auth::sign_out,
            auth::github_pages_url,
            auth::list_user_repos,
            auth::list_workflow_runs,
            browser::open_in_app_browser,
            browser::close_in_app_browser,
            fs::list_files,
            fs::list_dir_files,
            fs::list_dir_files_optional,
            fs::path_exists,
            fs::image_thumbnail,
            fs::list_directories,
            fs::list_child_directories,
            fs::read_text_file,
            fs::read_text_file_optional,
            fs::write_text_file,
            fs::delete_media_file,
            fs::rename_media_file,
            fs::move_media_file,
            fs::delete_media_directory,
            fs::move_media_directory,
            fs::create_image_library_directory,
            fs::create_file_media_directory,
            fs::create_public_media_directory,
            fs::delete_image_library_asset,
            fs::move_image_library_asset,
            fs::rename_image_library_asset,
            fs::delete_image_library_directory,
            fs::move_image_library_directory,
            fs::import_image_library_asset,
            fs::import_file_media_item,
            fs::import_public_media_file,
            fs::write_temp_image,
            fs::read_image_bytes,
            fs::probe_image_is_heif,
            media::media_credential_exists,
            media::media_credential_save,
            media::media_credential_delete,
            media::media_list_objects,
            media::media_inspect_file,
            media::media_placeholder,
            media::media_derive_remote,
            media::media_image_details,
            media::media_remote_image_details,
            media::media_publish,
            media::media_publish_recover,
            media::media_record_delete,
            media::media_pending_deletes,
            settings::get_last_root,
            settings::get_last_selection,
            settings::get_work_dir,
            settings::get_recent_roots,
            settings::get_developer_mode,
            settings::set_developer_mode,
            settings::set_last_root,
            git::changed_files,
            git::changed_files_preview,
            git::ignored_paths,
            git::revert_file,
            git::fetch_upstream,
            git::pull_upstream,
            git::publish,
            git::current_branch,
            git::list_branches,
            git::checkout_branch,
            project::repository_projects,
            project::load_project,
            project::affected_by,
            project::list_site,
            project::match_files,
            project::page_of_file,
            project::file_of_page,
            project::reference_options,
            project::create_referenced_entry,
            project::site_url,
            project::favicon,
            project::list_components,
            project::imported_components,
            project::component_fields,
            project::form_fields,
            project::save_file,
            project::save_data_entry,
            project::create_file,
            project::follow_filename_template,
            project::rename_entry,
            project::regenerate_filename,
            project::entry_deletion,
            project::delete_entry,
            project::collection_preferences,
            project::update_collection_preferences,
            project::update_field_template,
            project::update_collection_order,
            repos::clone_repo,
            repos::doctor_repo,
            repos::list_repos,
            repos::remove_repo
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application");
    // Managed before `run` creates the webview, so no command can arrive
    // ahead of it.
    app.manage(backend(app.handle()));
    app.run(|_, _| {});
}
