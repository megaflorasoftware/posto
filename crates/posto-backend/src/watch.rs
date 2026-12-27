//! Watches a site for changes made outside the app (other editors, git,
//! `astro sync`, …) so the editor can refresh.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use crate::events::FsChanged;
use crate::paths::PathExt as _;
use crate::proxy::lock;
use posto_core::project::adapter::IgnoreRule;
use posto_core::project::folders::is_unwatched;
use posto_core::project::workspace::is_project_marker;

/// One window's watcher. Watching a new root replaces the previous watch;
/// dropping the session stops it.
#[derive(Default)]
pub struct WatchSession {
    watcher: Mutex<Option<notify_debouncer_mini::Debouncer<notify::RecommendedWatcher>>>,
}

fn watch_ignored(root: &str, path: &str, rules: &[IgnoreRule]) -> bool {
    path.strip_prefix(root)
        .is_none_or(|path| is_unwatched(path.trim_start_matches('/'), rules))
}

impl WatchSession {
    pub fn new() -> Self {
        Self::default()
    }

    /// Watches `root` recursively and reports changed absolute paths to
    /// `on_change`, debounced by half a second, from the watcher's thread.
    /// Paths matching `ignore_rules` or inside dependency and build folders
    /// are left out, except `extra_paths` (files outside `root` to watch
    /// too) and project markers under `workspace_root`. Replaces any
    /// previous watch; when this fails, the previous watch keeps running.
    pub fn watch_root(
        &self,
        root: String,
        ignore_rules: Vec<IgnoreRule>,
        extra_paths: Option<Vec<String>>,
        workspace_root: Option<String>,
        on_change: impl Fn(FsChanged) + Send + 'static,
    ) -> Result<(), String> {
        let watcher = watch(root, ignore_rules, extra_paths, workspace_root, on_change)?;
        *lock(&self.watcher) = Some(watcher);
        Ok(())
    }

    /// Stops watching.
    pub fn stop(&self) {
        lock(&self.watcher).take();
    }
}

fn watch(
    root: String,
    ignore_rules: Vec<IgnoreRule>,
    extra_paths: Option<Vec<String>>,
    workspace_root: Option<String>,
    on_change: impl Fn(FsChanged) + Send + 'static,
) -> Result<notify_debouncer_mini::Debouncer<notify::RecommendedWatcher>, String> {
    let emit_root = Path::new(&root).to_text();
    let extra_paths = extra_paths.unwrap_or_default();
    let emit_extra_paths: Vec<String> = extra_paths
        .iter()
        .map(|path| Path::new(path).to_text())
        .collect();
    let emit_workspace_root = workspace_root.clone();
    let mut debouncer = notify_debouncer_mini::new_debouncer(
        Duration::from_millis(500),
        move |result: notify_debouncer_mini::DebounceEventResult| {
            if let Ok(events) = result {
                let paths: Vec<String> = events
                    .iter()
                    .map(|event| event.path.to_text())
                    .filter(|path| {
                        emit_extra_paths.iter().any(|extra| extra == path)
                            || emit_workspace_root
                                .as_ref()
                                .is_some_and(|workspace| is_project_marker(workspace, path))
                            || !watch_ignored(&emit_root, path, &ignore_rules)
                    })
                    .collect();
                if !paths.is_empty() {
                    on_change(FsChanged::new(paths));
                }
            }
        },
    )
    .map_err(|e| e.to_string())?;
    debouncer
        .watcher()
        .watch(Path::new(&root), notify::RecursiveMode::Recursive)
        .map_err(|e| e.to_string())?;
    let extra_parents: HashSet<_> = extra_paths
        .iter()
        .filter_map(|extra| Path::new(extra).parent().map(Path::to_path_buf))
        .collect();
    for path in extra_parents {
        if path.is_dir() {
            debouncer
                .watcher()
                .watch(&path, notify::RecursiveMode::NonRecursive)
                .map_err(|e| e.to_string())?;
        }
    }
    if let Some(workspace) = workspace_root {
        if workspace != root {
            debouncer
                .watcher()
                .watch(Path::new(&workspace), notify::RecursiveMode::Recursive)
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(debouncer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watch_sessions_report_changes_until_dropped() {
        use std::sync::mpsc;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonical().unwrap();
        std::fs::create_dir_all(root.join("node_modules")).unwrap();
        let (sender, receiver) = mpsc::channel();
        let session = WatchSession::new();
        session
            .watch_root(root.to_text(), Vec::new(), None, None, move |event| {
                let _ = sender.send(event);
            })
            .unwrap();
        // Give the platform watcher a moment to start listening.
        std::thread::sleep(Duration::from_millis(200));
        std::fs::write(root.join("node_modules/ignored.js"), "").unwrap();
        std::fs::write(root.join("post.md"), "# Hi").unwrap();
        // Changes made before the watch started may come first.
        loop {
            let event = receiver.recv_timeout(Duration::from_secs(10)).unwrap();
            assert!(!event.paths.iter().any(|path| path.contains("node_modules")));
            if event.paths.iter().any(|path| path.ends_with("post.md")) {
                break;
            }
        }

        drop(session);
        // The callback (and its sender) go with the watcher. One write can be
        // reported twice, so a change may still be waiting.
        let end = loop {
            if let Err(end) = receiver.recv_timeout(Duration::from_secs(5)) {
                break end;
            }
        };
        assert_eq!(end, mpsc::RecvTimeoutError::Disconnected);
    }
}
