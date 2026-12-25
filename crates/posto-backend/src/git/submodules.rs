//! Repositories in the site's own, such as a theme. A pull or a branch switch
//! changes which version git records for one, but not the files in its folder:
//! those are to be fetched from a server of their own. Posto doesn't list what
//! differs, so it doesn't publish it either.

use super::{err_str, Client};
use git2::{Repository, Tree};
use std::collections::HashSet;
use std::path::Path;

/// The mode that git records a submodule with.
const SUBMODULE: u32 = 0o160000;

pub(super) fn is_submodule(tree: &Tree, path: &str) -> bool {
    let found = tree.get_path(Path::new(path));
    found.is_ok_and(|found| found.filemode().cast_unsigned() == SUBMODULE)
}

pub(super) fn submodules_in(index: &git2::Index) -> HashSet<String> {
    let modules = index.iter().filter(|entry| entry.mode == SUBMODULE);
    modules
        .map(|entry| String::from_utf8_lossy(&entry.path).into_owned())
        .collect()
}

impl Client {
    /// What to say about submodules that have another version than what's in
    /// their folder, since the commit `before`.
    pub(super) fn outdated_text(&self, before: git2::Oid) -> Result<String, String> {
        let workdir = self.workdir_path()?;
        let before = self.repo.find_commit(before).and_then(|old| old.tree());
        let before = before.map_err(err_str)?;
        let head = self.repo.head().and_then(|head| head.peel_to_tree());
        let head = head.map_err(err_str)?;
        let mut outdated = self.differing(&before, &head)?;
        outdated.retain(|path| {
            // One that was never fetched has no version to be out of date.
            let folder = Repository::open(workdir.join(path));
            let here = folder.ok().and_then(|folder| folder.head().ok()?.target());
            let recorded = head.get_path(Path::new(path)).map(|found| found.id()).ok();
            is_submodule(&head, path) && here.is_some() && here != recorded
        });
        Ok(match outdated.as_slice() {
            [] => String::new(),
            paths => format!(
                " There's a new version of {}, which is a git repository of its own, so its files \
                 here are still the old ones. To get the new ones, run git submodule update in a \
                 terminal.",
                paths.join(" and ")
            ),
        })
    }
}
