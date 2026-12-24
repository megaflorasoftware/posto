//! Project detection's command, over `posto_backend::workspace`.

use posto_backend::workspace::{self, ProjectInventory};

#[tauri::command]
pub fn scan_projects(root: String) -> Result<Vec<ProjectInventory>, String> {
    workspace::scan_projects(root)
}
