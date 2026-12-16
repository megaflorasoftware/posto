//! Watches a site for changes made outside the app (other editors, git,
//! `astro sync`, …) so the editor can refresh.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use crate::events::FsChanged;
use crate::fs::SKIP_DIRS;
use crate::paths::PathExt as _;
use crate::proxy::lock;

/// Paths the project adapter doesn't care about, relative to the watched
/// root: everything under `prefix` or matching `glob` (`*` stays within one
/// folder, `**` crosses folders), except under `except_prefixes`.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IgnoreRule {
    pub prefix: Option<String>,
    pub glob: Option<String>,
    #[serde(default)]
    pub except_prefixes: Vec<String>,
}

/// One window's watcher. Watching a new root replaces the previous watch;
/// dropping the session stops it.
#[derive(Default)]
pub struct WatchSession {
    watcher: Mutex<Option<notify_debouncer_mini::Debouncer<notify::RecommendedWatcher>>>,
}

/// Paths whose changes the frontend doesn't care about: build output and
/// dependency churn, plus everything under `.astro` except the generated
/// collection schemas (the dev server rewrites other `.astro` files
/// constantly, which would otherwise spam refreshes).
fn adapter_ignored(rel: &str, rules: &[IgnoreRule]) -> bool {
    rules.iter().any(|rule| {
        let excepted = rule
            .except_prefixes
            .iter()
            .any(|prefix| rel.starts_with(prefix));
        if excepted {
            return false;
        }
        rule.prefix
            .as_ref()
            .is_some_and(|prefix| rel.starts_with(prefix))
            || rule
                .glob
                .as_ref()
                .is_some_and(|glob| wildcard_match(glob, rel))
    })
}

fn wildcard_match(pattern: &str, value: &str) -> bool {
    let pattern = pattern.as_bytes();
    let value = value.as_bytes();
    let (mut p, mut v, mut star, mut matched) = (0, 0, None, 0);
    while v < value.len() {
        if p < pattern.len() && (pattern[p] == b'?' && value[v] != b'/' || pattern[p] == value[v]) {
            p += 1;
            v += 1;
        } else if p < pattern.len() && pattern[p] == b'*' {
            let recursive = p + 1 < pattern.len() && pattern[p + 1] == b'*';
            p += if recursive { 2 } else { 1 };
            star = Some((p, recursive));
            matched = v;
        } else if let Some((after_star, recursive)) = star {
            if !recursive && value[matched] == b'/' {
                return false;
            }
            matched += 1;
            v = matched;
            p = after_star;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == b'*' {
        p += 1;
    }
    p == pattern.len()
}

fn watch_ignored(root: &str, path: &str, rules: &[IgnoreRule]) -> bool {
    let rel = match path.strip_prefix(root) {
        Some(rel) => rel.trim_start_matches('/'),
        None => return true,
    };
    if adapter_ignored(rel, rules) {
        return true;
    }
    rel.split('/').any(|segment| {
        matches!(
            segment,
            "node_modules" | ".git" | ".DS_Store" | ".vercel" | ".netlify" | "cache"
        ) || SKIP_DIRS.contains(&segment)
    })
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
        ignore_rules: Option<Vec<IgnoreRule>>,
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
    ignore_rules: Option<Vec<IgnoreRule>>,
    extra_paths: Option<Vec<String>>,
    workspace_root: Option<String>,
    on_change: impl Fn(FsChanged) + Send + 'static,
) -> Result<notify_debouncer_mini::Debouncer<notify::RecommendedWatcher>, String> {
    let emit_root = Path::new(&root).to_text();
    let ignore_rules = ignore_rules.unwrap_or_default();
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
                            || emit_workspace_root.as_ref().is_some_and(|workspace| {
                                crate::workspace::is_project_marker_change(workspace, path)
                            })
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
    fn watcher_globs_match_frontend_semantics() {
        assert!(wildcard_match("a/**/b/*.md", "a/nested/deep/b/post.md"));
        assert!(!wildcard_match("a/*/b/*.md", "a/nested/deep/b/post.md"));
    }

    #[test]
    fn watch_sessions_report_changes_until_dropped() {
        use std::sync::mpsc;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonical().unwrap();
        std::fs::create_dir_all(root.join("node_modules")).unwrap();
        let (sender, receiver) = mpsc::channel();
        let session = WatchSession::new();
        session
            .watch_root(root.to_text(), None, None, None, move |event| {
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
