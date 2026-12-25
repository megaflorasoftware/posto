//! Repositories in the site's own, such as a theme. A pull or a branch switch
//! changes which version git records for one, but not the files in its folder:
//! those are to be fetched from a server of their own. Posto doesn't list what
//! differs, so it doesn't publish it either. A version that someone staged with
//! git is another matter: it's listed, published, and stays staged until then.

use super::{err_str, Client};
use crate::paths::PathExt as _;
use git2::{Delta, Diff, Index, IndexEntry, IndexTime, Oid, Repository, Tree};
use std::collections::HashSet;
use std::path::Path;

/// The mode that git records a submodule with.
const SUBMODULE: u32 = 0o160000;

pub(super) fn is_submodule(tree: &Tree, path: &str) -> bool {
    let found = tree.get_path(Path::new(path));
    found.is_ok_and(|found| found.filemode().cast_unsigned() == SUBMODULE)
}

pub(super) fn submodules_in(index: &Index) -> HashSet<String> {
    let modules = index.iter().filter(|entry| entry.mode == SUBMODULE);
    modules
        .map(|entry| String::from_utf8_lossy(&entry.path).into_owned())
        .collect()
}

/// A submodule that git's index has otherwise than the commit it's based on.
pub(super) struct Staged {
    pub path: String,
    /// What the commit has there.
    before: Option<Oid>,
    /// `None` when the submodule is to go.
    version: Option<Oid>,
}

impl Staged {
    pub fn status(&self) -> &'static str {
        match (self.before, self.version) {
            (None, _) => "A",
            (_, None) => "D",
            _ => "M",
        }
    }

    /// Whether `tree` has something else there than what this was to change.
    pub fn is_outdated(&self, tree: &Tree) -> bool {
        let there = recorded(tree, &self.path);
        there != self.before && there != self.version
    }
}

fn recorded(tree: &Tree, path: &str) -> Option<Oid> {
    Some(tree.get_path(Path::new(path)).ok()?.id())
}

/// The submodules among the differences between a commit and an index.
pub(super) fn staged_in(diff: &Diff) -> Vec<Staged> {
    let is_one = |file: &git2::DiffFile| file.mode() == git2::FileMode::Commit;
    let changes = diff.deltas().filter_map(|delta| {
        let (old, new) = (delta.old_file(), delta.new_file());
        let path = if is_one(&new) { new.path() } else { old.path() };
        (is_one(&old) || is_one(&new)).then_some(Staged {
            path: path?.to_text(),
            before: (delta.status() != Delta::Added).then(|| old.id()),
            version: is_one(&new).then(|| new.id()),
        })
    });
    changes.collect()
}

/// Has an index that is as `tree` say again what was staged before, except
/// where `tree` has files now.
pub(super) fn restage(index: &mut Index, tree: &Tree, staged: &[Staged]) -> Result<(), String> {
    for module in staged {
        let is_same = recorded(tree, &module.path) == module.before;
        let Some(version) = module.version else {
            if is_same {
                index.remove(Path::new(&module.path), 0).map_err(err_str)?;
            }
            continue;
        };
        let mut folders = module.path.match_indices('/');
        let is_file = |folder: &str| index.get_path(Path::new(folder), 0).is_some();
        let is_blocked = folders.any(|(end, _)| is_file(&module.path[..end]));
        if (is_same || is_submodule(tree, &module.path)) && !is_blocked {
            index
                .add(&index_entry(&module.path, version, SUBMODULE))
                .map_err(err_str)?;
        }
    }
    Ok(())
}

/// What an index has for a file that nobody looked at since.
pub(super) fn index_entry(path: &str, id: Oid, mode: u32) -> IndexEntry {
    let zero = IndexTime::new(0, 0);
    IndexEntry {
        ctime: zero,
        mtime: zero,
        dev: 0,
        ino: 0,
        mode,
        uid: 0,
        gid: 0,
        file_size: 0,
        id,
        flags: 0,
        flags_extended: 0,
        path: path.into(),
    }
}

impl Client {
    /// The submodules that someone staged with git.
    pub(super) fn staged_submodules(&self) -> Result<Vec<Staged>, String> {
        let Some(head) = self
            .repo
            .head()
            .ok()
            .and_then(|head| head.peel_to_tree().ok())
        else {
            return Ok(Vec::new());
        };
        let index = self.repo.index().map_err(err_str)?;
        let diff = self
            .repo
            .diff_tree_to_index(Some(&head), Some(&index), None);
        Ok(staged_in(&diff.map_err(err_str)?))
    }

    /// What to say about submodules that have another version than what's in
    /// their folder, or than what's staged, since the commit `before`.
    pub(super) fn outdated_text(&self, before: Oid) -> Result<String, String> {
        let workdir = self.workdir_path()?;
        let before = self.repo.find_commit(before).and_then(|old| old.tree());
        let before = before.map_err(err_str)?;
        let head = self.repo.head().and_then(|head| head.peel_to_tree());
        let head = head.map_err(err_str)?;
        let mut outdated = self.differing(&before, &head)?;
        let mut staged = self.staged_submodules()?;
        staged.retain(|module| outdated.contains(&module.path));
        outdated.retain(|path| !staged.iter().any(|module| module.path == *path));
        outdated.retain(|path| {
            // One that was never fetched has no version to be out of date.
            let folder = Repository::open(workdir.join(path));
            let here = folder.ok().and_then(|folder| folder.head().ok()?.target());
            is_submodule(&head, path) && here.is_some() && here != recorded(&head, path)
        });
        let mut text = match outdated.as_slice() {
            [] => String::new(),
            paths => format!(
                " There's a new version of {}, which is a git repository of its own, so its files \
                 here are still the old ones. To get the new ones, run git submodule update in a \
                 terminal.",
                paths.join(" and ")
            ),
        };
        if !staged.is_empty() {
            let paths: Vec<_> = staged.iter().map(|module| module.path.as_str()).collect();
            text += &format!(
                " {} changed there too. What you staged for that with git is still staged, and \
                 publishing replaces what's there with it.",
                paths.join(" and ")
            );
        }
        Ok(text)
    }
}
