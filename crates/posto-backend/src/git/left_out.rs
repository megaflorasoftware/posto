//! What a publish leaves out: what a site's tools write into it, unless the
//! site commits it.
//!
//! Git is told to ignore it for as long as a [`Client`] is open, so changes,
//! staging, stashing and switching branches all treat it alike. As with a
//! `.gitignore`, that changes nothing for files git already tracks. Nor does it
//! say that a file can be made again: a checkout doesn't overwrite them.

use super::{err_str, Client};
use crate::media::journal;
use crate::paths::PathExt as _;
use crate::workspace::scan_projects;
use crate::NativeIo;
use posto_core::project::adapter::IgnoreRule;
use posto_core::project::detect::{detect_project, ProjectType};
use posto_core::project::folders::{is_within, unpublished};
use posto_core::project::registry::project_adapter;
use posto_core::project::workspace::{scan_workspace, workspace_projects};
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::Path;

/// In any folder. Not worth mentioning to the user.
const FINDER_STATE: &str = ".DS_Store";
pub(super) fn is_finder_state(path: &str) -> bool {
    path.rsplit('/').next() == Some(FINDER_STATE)
}

/// Keep an empty folder in git, and say nothing about what's put in it later.
const PLACEHOLDERS: [&str; 3] = [".gitkeep", ".keep", ".gitignore"];

/// A file or folder in the selected project that isn't published.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeftOut {
    /// Relative to the repository, like a changed file's. A folder's ends
    /// with a slash.
    pub path: String,
    /// What ignores it in the selected project's `.gitignore`.
    ignore: Vec<String>,
}

/// `path` as a pattern that matches only itself, anchored to the folder of
/// the `.gitignore`.
fn pattern(path: &str) -> String {
    let mut pattern = String::from("/");
    for character in path.chars() {
        if matches!(character, '\\' | '*' | '?' | '[') {
            pattern.push('\\');
        }
        pattern.push(character);
    }
    pattern
}

fn ignore_lines(path: &str, folder: bool, rule: &IgnoreRule, site: &str) -> Vec<String> {
    let slash = if folder { "/" } else { "" };
    if rule.except.is_empty() {
        return vec![format!("{}{slash}", pattern(path))];
    }
    // Git can't make an exception for something in an ignored folder, but it
    // can when each thing in the folder is ignored instead.
    let except = rule
        .except
        .iter()
        .map(|except| format!("!{}/", pattern(&join(site, except))));
    std::iter::once(format!("{}/*", pattern(path)))
        .chain(except)
        .collect()
}

fn join(folder: &str, path: &str) -> String {
    match folder {
        "" => path.to_string(),
        folder => format!("{folder}/{path}"),
    }
}

/// What tools write in each project of the repository, by the project's
/// folder in it.
fn written_by_tools(workdir: &Path, scope: &Path) -> BTreeMap<String, Vec<IgnoreRule>> {
    let root = workdir.to_text();
    let inventory = scan_projects(root.clone()).unwrap_or_default();
    let mut projects: Vec<(String, ProjectType)> =
        workspace_projects(&root, &scan_workspace(&root, &inventory))
            .into_iter()
            .map(|project| (project.dir, project.info.kind))
            .collect();
    let selected = workdir.join(scope).to_text();
    if !projects.iter().any(|(dir, _)| *dir == selected) {
        let kind = detect_project(&selected, &NativeIo).map(|project| project.kind);
        projects.push((selected, kind.unwrap_or(ProjectType::Generic)));
    }
    let relative = |dir: &str| {
        let inside = dir.strip_prefix(&root).unwrap_or_default();
        inside.trim_start_matches('/').to_string()
    };
    let mut written: BTreeMap<String, Vec<IgnoreRule>> = projects
        .into_iter()
        .map(|(dir, kind)| {
            let rules = unpublished(project_adapter(kind), &dir, &NativeIo);
            (relative(&dir), rules)
        })
        .collect();
    // A package that isn't a site may be built for the site to use.
    for package in &inventory {
        if package
            .markers
            .iter()
            .any(|marker| marker == "package.json")
        {
            written.entry(relative(&package.dir)).or_insert_with(|| {
                vec![IgnoreRule {
                    path: "node_modules".into(),
                    except: Vec::new(),
                }]
            });
        }
    }
    written
}

impl Client {
    /// Whether the site keeps this output in git on purpose, as a site does
    /// that's served from its `docs` folder. New files in it are published
    /// then too. Only what's committed and not removed since says so.
    fn commits(&self, index: &git2::Index, path: &str) -> bool {
        let folder = format!("{path}/");
        let start = match index.find_prefix(folder.as_str()) {
            Ok(start) => start,
            // The folder itself is tracked when it's a submodule.
            Err(_) => return self.is_committed(index, path),
        };
        (start..index.len())
            .map_while(|position| index.get(position))
            .map(|entry| String::from_utf8_lossy(&entry.path).into_owned())
            .take_while(|file| file.starts_with(&folder))
            .filter(|file| {
                let name = file.rsplit('/').next().unwrap_or(file);
                !PLACEHOLDERS.contains(&name)
            })
            .any(|file| self.is_committed(index, &file))
    }

    fn is_committed(&self, index: &git2::Index, path: &str) -> bool {
        let path = Path::new(path);
        index.get_path(path, 0).is_some() && self.head_contains(path)
    }

    /// Whether `path` is or holds a file that would show up as a new one.
    fn holds_new_file(&self, workdir: &Path, index: &git2::Index, path: &str) -> bool {
        let absolute = workdir.join(path);
        let Ok(metadata) = absolute.symlink_metadata() else {
            return false;
        };
        if self.repo.is_path_ignored(path).unwrap_or(false) {
            return false;
        }
        if !metadata.is_dir() {
            return index.get_path(Path::new(path), 0).is_none();
        }
        std::fs::read_dir(&absolute).is_ok_and(|entries| {
            entries.flatten().any(|entry| {
                let name = entry.file_name();
                self.holds_new_file(workdir, index, &join(path, &name.to_string_lossy()))
            })
        })
    }

    /// Has git ignore what tools wrote anywhere in the repository, for what
    /// this client does next. Returns what that leaves out of the selected
    /// project, apart from what git ignores anyway.
    pub(super) fn leave_out_generated(&self) -> Result<Vec<LeftOut>, String> {
        self.repo.clear_ignore_rules().map_err(err_str)?;
        let workdir = self.workdir_path()?;
        let mut index = self.repo.index().map_err(err_str)?;
        index.read(false).map_err(err_str)?;
        let mut ignored = vec![FINDER_STATE.to_string()];
        let mut left_out = Vec::new();
        for (site, rules) in written_by_tools(&workdir, &self.scope) {
            for rule in rules {
                let path = join(&site, &rule.path);
                let written: Vec<String> = if rule.except.is_empty() {
                    let ours = self.commits(&index, &path);
                    (!ours).then(|| path.clone()).into_iter().collect()
                } else {
                    let entries = std::fs::read_dir(workdir.join(&path));
                    entries
                        .into_iter()
                        .flatten()
                        .flatten()
                        .map(|entry| join(&path, &entry.file_name().to_string_lossy()))
                        .filter(|child| {
                            let mut excepts = rule.except.iter();
                            !excepts.any(|except| is_within(child, &join(&site, except)))
                        })
                        .collect()
                };
                let written: Vec<String> = written
                    .into_iter()
                    .filter(|path| self.holds_new_file(&workdir, &index, path))
                    .collect();
                if written.is_empty() {
                    continue;
                }
                ignored.extend(written.iter().map(|path| pattern(path)));
                let scope = self.scope.to_text();
                let in_scope = match scope.as_str() {
                    "" => Some(path.as_str()),
                    scope => path
                        .strip_prefix(scope)
                        .and_then(|inside| inside.strip_prefix('/')),
                };
                if let Some(in_scope) = in_scope {
                    let folder = workdir
                        .join(&path)
                        .symlink_metadata()
                        .is_ok_and(|metadata| metadata.is_dir());
                    let site = site.strip_prefix(&scope).unwrap_or(&site);
                    left_out.push(LeftOut {
                        ignore: ignore_lines(in_scope, folder, &rule, site.trim_start_matches('/')),
                        path: format!("{path}{}", if folder { "/" } else { "" }),
                    });
                }
            }
        }
        self.repo
            .add_ignore_rule(&ignored.join("\n"))
            .map_err(err_str)?;
        Ok(left_out)
    }

    /// Adds what's left out to the selected project's `.gitignore`, so that
    /// other tools leave it out too.
    pub fn ignore_left_out(&self) -> Result<(), String> {
        let _lock = self.lock()?;
        let left_out = self.leave_out_generated()?;
        if left_out.is_empty() {
            return Ok(());
        }
        let path = self.workdir_path()?.join(&self.scope).join(".gitignore");
        let mut content = match std::fs::read(&path) {
            Ok(content) => content,
            Err(error) if error.kind() == ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(format!("Could not read .gitignore: {error}")),
        };
        let newline: &[u8] = match content.windows(2).any(|pair| pair == b"\r\n") {
            true => b"\r\n",
            false => b"\n",
        };
        if !content.is_empty() && !content.ends_with(b"\n") {
            content.extend(newline);
        }
        for line in left_out.iter().flat_map(|left_out| &left_out.ignore) {
            content.extend(line.as_bytes());
            content.extend(newline);
        }
        journal::replace_file(&path, &content)
            .map_err(|error| format!("Could not update .gitignore: {error}"))
    }
}
