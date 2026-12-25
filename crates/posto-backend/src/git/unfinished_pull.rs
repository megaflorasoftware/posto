//! The user's changes while a pull is under way. They're in git's stash then,
//! and nowhere else, so a pull that was cut short leaves them there.
//!
//! Putting them back goes by what each file holds, not by how far the pull
//! came: a file that already has what it should is left alone. So it can be
//! done again at any point, and nothing is ever applied twice.

use super::{err_str, Client};
use crate::fs::paths_for_yours;
use crate::paths::PathExt as _;
use git2::build::{CheckoutBuilder, TreeUpdateBuilder};
use git2::{DiffOptions, FileMode, MergeOptions, ObjectType, Oid, Tree, TreeWalkMode};
use std::collections::BTreeSet;
use std::path::Path;

/// What Posto calls its stashes.
pub(super) const STASH: &str = "posto-fetch";

/// A file in a tree.
type Entry = Option<(Oid, FileMode)>;

/// The user's versions that lost to the server's: the files, and where theirs
/// are now.
pub(super) type Kept = Vec<(String, String)>;

/// What became of changes that an unfinished pull left in the stash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Unfinished {
    /// There were none, or they were back already.
    Nothing,
    PutBack(String),
    /// They're for another branch, and still in the stash.
    Elsewhere(String),
}

fn entry(tree: &Tree, path: &str) -> Entry {
    let found = tree.get_path(Path::new(path)).ok()?;
    let mode = match found.filemode() {
        0o120000 => FileMode::Link,
        0o100755 => FileMode::BlobExecutable,
        0o100644 | 0o100664 => FileMode::Blob,
        _ => return None,
    };
    Some((found.id(), mode))
}

/// What to say about the user's versions of files that changed on the server
/// too.
pub(super) fn kept_text(kept: &Kept) -> String {
    match kept.as_slice() {
        [] => String::new(),
        [(path, yours)] if path == yours => {
            format!(" {path} was deleted there. You had changed it, so it's still here.")
        }
        [(path, yours)] => {
            format!(" {path} changed there too, so your version is now {yours}.")
        }
        _ => {
            let yours: Vec<_> = kept.iter().map(|(_, yours)| yours.as_str()).collect();
            format!(
                " Some files changed there too. Your versions are: {}.",
                yours.join(", ")
            )
        }
    }
}

/// What a stash comes to on top of HEAD.
#[derive(Default)]
struct Restored {
    /// Something was written or deleted.
    changed: bool,
    kept: Kept,
}

impl Client {
    /// Posto's stashes, the newest first, with the branch each is from.
    fn own_stashes(&mut self) -> Result<Vec<(Oid, String)>, String> {
        let mut found = Vec::new();
        self.repo
            .stash_foreach(|_, message, oid| {
                let branch = message
                    .strip_prefix("On ")
                    .and_then(|message| message.strip_suffix(STASH)?.strip_suffix(": "));
                found.extend(branch.map(|branch| (*oid, branch.to_string())));
                true
            })
            .map_err(err_str)?;
        Ok(found)
    }

    fn drop_stash(&mut self, stash: Oid) -> Result<(), String> {
        let mut place = None;
        self.repo
            .stash_foreach(|index, _, oid| {
                if *oid == stash {
                    place = Some(index);
                }
                place.is_none()
            })
            .map_err(err_str)?;
        match place {
            Some(index) => self.repo.stash_drop(index).map_err(err_str),
            None => Ok(()),
        }
    }

    /// Puts back the changes in one of Posto's stashes, and drops it. Where the
    /// server changed the same, its version stays and the user's goes beside
    /// it.
    pub(super) fn put_back(&mut self, stash: Oid) -> Result<Kept, String> {
        let restored = self.restore(stash)?;
        self.drop_stash(stash)?;
        Ok(restored.kept)
    }

    /// Finishes what a pull that was cut short left. The repository has to be
    /// locked.
    pub(crate) fn recover_pull(&mut self) -> Result<Unfinished, String> {
        let stashes = self.own_stashes()?;
        if stashes.is_empty() {
            return Ok(Unfinished::Nothing);
        }
        let branch = self.current_branch()?;
        let (here, elsewhere): (Vec<_>, Vec<_>) = stashes
            .into_iter()
            .partition(|(_, from)| branch.as_ref() == Some(from));
        let mut changed = false;
        let mut kept = Kept::new();
        for (stash, _) in here {
            changed |= self.undo_checkout(stash)?;
            let restored = self.restore(stash)?;
            self.drop_stash(stash)?;
            changed |= restored.changed;
            kept.extend(restored.kept);
        }
        if changed || !kept.is_empty() {
            return Ok(Unfinished::PutBack(format!(
                "The last update from the server didn't finish. Your unpublished changes are \
                 back.{}",
                kept_text(&kept)
            )));
        }
        Ok(match elsewhere.first() {
            Some((_, branch)) => Unfinished::Elsewhere(format!(
                "An update of the branch {branch} didn't finish, and your unpublished changes \
                 to it are in git's stash. Switch to {branch}, then reopen this project to get \
                 them back."
            )),
            None => Unfinished::Nothing,
        })
    }

    /// The paths that differ between two trees.
    fn differing(&self, old: &Tree, new: &Tree) -> Result<Vec<String>, String> {
        let mut options = DiffOptions::new();
        let diff = self
            .repo
            .diff_tree_to_tree(Some(old), Some(new), Some(&mut options))
            .map_err(err_str)?;
        let paths = diff.deltas().filter_map(|delta| {
            let file = [delta.new_file(), delta.old_file()];
            file.iter()
                .find_map(|file| file.path().map(|path| path.to_text()))
        });
        Ok(paths.collect())
    }

    /// What a file holds now, as git would keep it.
    fn blob_here(&self, path: &Path) -> Result<Option<Oid>, String> {
        match std::fs::symlink_metadata(path) {
            Ok(found) if found.is_dir() => Err(format!(
                "there's a folder where a file should be: {}",
                path.to_text()
            )),
            Ok(_) => self.repo.blob_path(path).map(Some).map_err(err_str),
            Err(_) => Ok(None),
        }
    }

    /// Whether a file has nothing but what one of these versions has: all of it,
    /// or the start, when writing it was cut short.
    fn is_from(&self, here: Option<Oid>, versions: &[Entry]) -> bool {
        let Some(here) = here else { return true };
        let content = |id: Oid| Some(self.repo.find_blob(id).ok()?.content().to_vec());
        let written = content(here).unwrap_or_default();
        versions.iter().flatten().any(|(id, _)| {
            *id == here || content(*id).is_some_and(|whole| whole.starts_with(&written))
        })
    }

    /// Writes files as given, and deletes those without content.
    fn write_files(&self, head: &Tree, files: &[(String, Entry)]) -> Result<(), String> {
        let workdir = self.workdir_path()?;
        let mut update = TreeUpdateBuilder::new();
        let mut checkout = CheckoutBuilder::new();
        checkout
            .force()
            .disable_pathspec_match(true)
            .update_index(false);
        let mut writes = false;
        for (path, entry) in files {
            match entry {
                Some((oid, mode)) => {
                    update.upsert(path.as_str(), *oid, *mode);
                    checkout.path(path.as_str());
                    writes = true;
                }
                None => match std::fs::remove_file(workdir.join(path)) {
                    Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                        return Err(format!("could not delete {path}: {error}"));
                    }
                    _ => {}
                },
            }
        }
        // Without a path, a checkout is for every file.
        if !writes {
            return Ok(());
        }
        let tree = update.create_updated(&self.repo, head).map_err(err_str)?;
        let tree = self
            .repo
            .find_object(tree, Some(ObjectType::Tree))
            .map_err(err_str)?;
        self.repo
            .checkout_tree(&tree, Some(&mut checkout))
            .map_err(err_str)
    }

    /// Has git's index say that these files are as they are at HEAD, so that
    /// nothing is staged.
    fn unstage(&self, head: &Tree, paths: &BTreeSet<String>) -> Result<(), String> {
        let mut index = self.repo.index().map_err(err_str)?;
        for path in paths {
            let _ = index.conflict_remove(Path::new(path));
            index.remove_path(Path::new(path)).map_err(err_str)?;
            if let Some((id, mode)) = entry(head, path) {
                let zero = git2::IndexTime::new(0, 0);
                index
                    .add(&git2::IndexEntry {
                        ctime: zero,
                        mtime: zero,
                        dev: 0,
                        ino: 0,
                        mode: u32::from(mode),
                        uid: 0,
                        gid: 0,
                        file_size: 0,
                        id,
                        flags: 0,
                        flags_extended: 0,
                        path: path.clone().into_bytes(),
                    })
                    .map_err(err_str)?;
            }
        }
        index.write().map_err(err_str)
    }

    /// Takes back the files of an update that a pull had begun to write when it
    /// was cut short, before it moved the branch. The commits still have them.
    fn undo_checkout(&self, stash: Oid) -> Result<bool, String> {
        let base = self
            .repo
            .find_commit(stash)
            .and_then(|stash| stash.parent(0))
            .map_err(err_str)?;
        let head = self
            .repo
            .head()
            .and_then(|head| head.peel_to_commit())
            .map_err(err_str)?;
        if base.id() != head.id() {
            return Ok(false);
        }
        let Some(incoming) = self.incoming_tree(&head)? else {
            return Ok(false);
        };
        let head = head.tree().map_err(err_str)?;
        let workdir = self.workdir_path()?;
        let paths: BTreeSet<_> = self.differing(&head, &incoming)?.into_iter().collect();
        let mut undone = Vec::new();
        for path in &paths {
            let old = entry(&head, path);
            let new = entry(&incoming, path);
            let here = self.blob_here(&workdir.join(path))?;
            let is = |entry: Entry| here == entry.map(|(oid, _)| oid);
            if !is(old) && (is(new) || (here.is_some() && self.is_from(here, &[old, new]))) {
                undone.push((path.clone(), old));
            }
        }
        self.write_files(&head, &undone)?;
        self.unstage(&head, &paths)?;
        Ok(!undone.is_empty())
    }

    fn restore(&self, stash: Oid) -> Result<Restored, String> {
        let stash = self.repo.find_commit(stash).map_err(err_str)?;
        let base = stash
            .parent(0)
            .and_then(|base| base.tree())
            .map_err(err_str)?;
        let edited = stash.tree().map_err(err_str)?;
        let head = self
            .repo
            .head()
            .and_then(|head| head.peel_to_tree())
            .map_err(err_str)?;
        let mut options = MergeOptions::new();
        options.find_renames(false);
        let merged = self
            .repo
            .merge_trees(&base, &head, &edited, Some(&options))
            .map_err(err_str)?;
        let conflicted: BTreeSet<Vec<u8>> = merged
            .conflicts()
            .map_err(err_str)?
            .filter_map(Result::ok)
            .filter_map(|conflict| {
                let entry = conflict.our.or(conflict.their).or(conflict.ancestor)?;
                Some(entry.path)
            })
            .collect();

        // Each file with the user's version of it, and with what it comes to
        // together with the server's; `None` where the two don't go together.
        let mut files: Vec<(String, Entry, Option<Entry>)> = Vec::new();
        for path in self.differing(&base, &edited)? {
            let together = (!conflicted.contains(path.as_bytes())).then(|| {
                let found = merged.get_path(Path::new(&path), 0)?;
                let yours = entry(&edited, &path).or(entry(&head, &path));
                Some((found.id, yours.map_or(FileMode::Blob, |(_, mode)| mode)))
            });
            files.push((path.clone(), entry(&edited, &path), together));
        }
        // The files that git didn't know are in a commit of their own.
        if let Some(new) = stash.parent(2).ok().and_then(|new| new.tree().ok()) {
            new.walk(TreeWalkMode::PreOrder, |folder, found| {
                if found.kind() == Some(ObjectType::Blob) {
                    let name = String::from_utf8_lossy(found.name_bytes());
                    let path = format!("{folder}{name}");
                    let (yours, theirs) = (entry(&new, &path), entry(&head, &path));
                    let same = theirs.is_none() || theirs == yours;
                    files.push((path, yours, same.then_some(yours)));
                }
                git2::TreeWalkResult::Ok
            })
            .map_err(err_str)?;
        }

        let workdir = self.workdir_path()?;
        let mut restored = Restored::default();
        let mut in_place = Vec::new();
        let mut beside = Vec::new();
        for (path, yours, together) in &files {
            let theirs = entry(&head, path);
            let wanted = match together {
                Some(together) => *together,
                // One the server deleted stays where it was.
                None => theirs.or(*yours),
            };
            if together.is_none() && yours.is_some() {
                match theirs {
                    Some(_) => beside.push((path, *yours)),
                    None => restored.kept.push((path.clone(), path.clone())),
                }
            }
            let here = self.blob_here(&workdir.join(path))?;
            let is = |entry: Entry| here == entry.map(|(oid, _)| oid);
            if is(wanted) {
                continue;
            }
            // Something that's neither was written since, so it stays.
            if self.is_from(here, &[theirs, *yours, entry(&base, path), wanted]) {
                in_place.push((path.clone(), wanted));
            } else if yours.is_some() && !beside.iter().any(|(known, _)| *known == path) {
                beside.push((path, *yours));
            }
        }
        self.write_files(&head, &in_place)?;
        restored.changed = !in_place.is_empty();
        for (path, yours) in beside {
            let Some((yours, _)) = yours else { continue };
            let place = workdir.join(path);
            let mut places = paths_for_yours(&place);
            // One with the same content is from when this was cut short.
            let place = places.find(|place| match self.blob_here(place) {
                Ok(here) => here.is_none() || here == Some(yours),
                Err(_) => false,
            });
            let place = place.unwrap_or_else(|| workdir.join(path));
            let blob = self.repo.find_blob(yours).map_err(err_str)?;
            // All at once, so that half of one is never taken for a whole.
            let draft = self.repo.commondir().join("posto/yours");
            let written = std::fs::write(&draft, blob.content());
            written
                .and_then(|()| std::fs::rename(&draft, &place))
                .map_err(|error| {
                    format!("your version of {path} couldn't be put beside it: {error}")
                })?;
            let place = place.strip_prefix(&workdir).unwrap_or(&place).to_text();
            restored.kept.push((path.clone(), place));
        }
        restored.kept.sort();
        let paths = files.into_iter().map(|(path, ..)| path).collect();
        self.unstage(&head, &paths)?;
        Ok(restored)
    }
}
