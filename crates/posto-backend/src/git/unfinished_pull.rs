//! The user's changes while a pull is under way. They're in git's stash then,
//! and nowhere else, so a pull that was cut short leaves them there.
//!
//! Putting them back goes by what each file holds, not by how far the pull
//! came: a file that already has what it should is left alone. So it can be
//! done again at any point, and nothing is ever applied twice. Where a folder
//! is in a file's way, or the other way around, only that file is affected.

use super::submodules::is_submodule;
use super::{err_str, Client};
use crate::fs::paths_for_yours;
use crate::paths::PathExt as _;
use git2::build::{CheckoutBuilder, TreeUpdateBuilder};
use git2::{DiffOptions, FileMode, MergeOptions, ObjectType, Oid, Tree, TreeWalkMode};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// What Posto calls its stashes. One is dropped as soon as what's in it is
/// back, so there's only one when that didn't happen.
pub(super) const STASH: &str = "posto-update";
/// What it called them when it could also leave one behind after an update that
/// did finish. Nobody knows what became of the changes in those since.
const OLD_STASH: &str = "posto-fetch";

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
    /// An earlier version of Posto left some, and they're still in the stash.
    Old(String),
}

/// What's at a path now.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Here {
    Nothing,
    File(Oid),
    Folder,
}

impl Here {
    /// Whether there's this version of a file, or no file if it's `None`.
    fn is(self, entry: Entry) -> bool {
        match entry {
            Some((id, _)) => self == Here::File(id),
            None => !matches!(self, Here::File(_)),
        }
    }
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

/// What's in the way of a file at `path`, by its own path: a folder there, or a
/// file where one of its folders should be.
pub(super) fn in_the_way(workdir: &Path, path: &str) -> Option<String> {
    let is_folder = |path: &str| {
        let found = std::fs::symlink_metadata(workdir.join(path)).ok()?;
        Some(found.is_dir())
    };
    let mut folders = path.match_indices('/').map(|(end, _)| &path[..end]);
    let file = folders.find(|folder| is_folder(folder) == Some(false));
    file.or_else(|| (is_folder(path) == Some(true)).then_some(path))
        .map(str::to_string)
}

/// Whether one of these files is to be where `path` has a folder, or in a folder
/// where `path` is a file.
fn is_blocked_by(files: &BTreeMap<String, (Oid, FileMode)>, path: &str) -> bool {
    let mut folders = path.match_indices('/').map(|(end, _)| &path[..end]);
    let inside = format!("{path}/");
    let mut after = files.range(inside.clone()..);
    folders.any(|folder| files.contains_key(folder))
        || after
            .next()
            .is_some_and(|(file, _)| file.starts_with(&inside))
}

/// Where the user's version of a file can go beside what's there, relative to
/// `workdir`: `about (yours)/index.md` when a file is called `about` now.
fn places_for_yours<'a>(workdir: &Path, path: &'a str) -> impl Iterator<Item = String> + 'a {
    let taken = in_the_way(workdir, path).unwrap_or_else(|| path.to_string());
    let inside = &path[taken.len()..];
    let taken = PathBuf::from(taken);
    (0..).filter_map(move |number| {
        let place = paths_for_yours(&taken).nth(number)?;
        Some(format!("{}{inside}", place.to_text()))
    })
}

/// Deletes a file, and the folders that are empty without it, as git does.
fn delete(workdir: &Path, path: &str) -> Result<(), String> {
    match std::fs::remove_file(workdir.join(path)) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            return Err(format!("could not delete {path}: {error}"));
        }
        _ => {}
    }
    let folders = path.rmatch_indices('/').map(|(end, _)| &path[..end]);
    for folder in folders {
        if std::fs::remove_dir(workdir.join(folder)).is_err() {
            break;
        }
    }
    Ok(())
}

pub(super) fn is_folder(tree: &Tree, path: &str) -> bool {
    let found = tree.get_path(Path::new(path));
    found.is_ok_and(|found| found.kind() == Some(ObjectType::Tree))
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
    /// Posto's stashes by this name, the newest first, with the branch each is
    /// from.
    fn own_stashes(&mut self, name: &str) -> Result<Vec<(Oid, String)>, String> {
        let mut found = Vec::new();
        self.repo
            .stash_foreach(|_, message, oid| {
                let branch = message
                    .strip_prefix("On ")
                    .and_then(|message| message.strip_suffix(name)?.strip_suffix(": "));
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
        let stashes = self.own_stashes(STASH)?;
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
            None => self
                .old_stashes()?
                .map_or(Unfinished::Nothing, Unfinished::Old),
        })
    }

    /// Mentions what an earlier version left in the stash, once.
    fn old_stashes(&mut self) -> Result<Option<String>, String> {
        let told_of = self.repo.commondir().join("posto/told-stashes");
        let told = std::fs::read_to_string(&told_of).unwrap_or_default();
        let mut stashes = self.own_stashes(OLD_STASH)?;
        stashes.retain(|(stash, _)| !told.contains(&stash.to_string()));
        let Some((newest, branch)) = stashes.first() else {
            return Ok(None);
        };
        let mut place = 0;
        self.repo
            .stash_foreach(|index, _, oid| {
                place = index;
                oid != newest
            })
            .map_err(err_str)?;
        let made = self.repo.find_commit(*newest).map_err(err_str)?.time();
        let made = Duration::from_secs(made.seconds().try_into().unwrap_or_default());
        let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH + made);
        let when = match since.map_or(0, |since| since.as_secs() / (24 * 60 * 60)) {
            0 => "today".to_string(),
            1 => "yesterday".to_string(),
            days => format!("{days} days ago"),
        };
        let more = match stashes.len() {
            1 => String::new(),
            count => format!(" There are {} older ones too.", count - 1),
        };
        let message = format!(
            "An earlier version of Posto left changes to the branch {branch} in git's stash, \
             {when}. They may be out of date, so they stay there. In a terminal, git stash show \
             -p stash@{{{place}}} shows them, and git stash apply stash@{{{place}}} puts them \
             back.{more}"
        );
        let stashes = stashes.iter().map(|(stash, _)| format!("{stash}\n"));
        let _ = std::fs::write(told_of, told + &stashes.collect::<String>());
        Ok(Some(message))
    }

    /// The paths that differ between two trees.
    pub(super) fn differing(&self, old: &Tree, new: &Tree) -> Result<Vec<String>, String> {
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

    /// What's at a path now, with a file's content as git would keep it.
    fn here(&self, path: &Path) -> Result<Here, String> {
        match std::fs::symlink_metadata(path) {
            Ok(found) if found.is_dir() => Ok(Here::Folder),
            Ok(_) => self.repo.blob_path(path).map(Here::File).map_err(err_str),
            Err(_) => Ok(Here::Nothing),
        }
    }

    /// Whether a file has nothing but what one of these versions has: all of it,
    /// or the start, when writing it was cut short.
    fn is_from(&self, here: Here, versions: &[Entry]) -> bool {
        let here = match here {
            Here::Nothing => return true,
            Here::Folder => return false,
            Here::File(id) => id,
        };
        let content = |id: Oid| Some(self.repo.find_blob(id).ok()?.content().to_vec());
        let written = content(here).unwrap_or_default();
        versions.iter().flatten().any(|(id, _)| {
            *id == here || content(*id).is_some_and(|whole| whole.starts_with(&written))
        })
    }

    /// Writes files whose way is clear.
    fn write_files(
        &self,
        head: &Tree,
        files: &BTreeMap<String, (Oid, FileMode)>,
    ) -> Result<(), String> {
        let workdir = self.workdir_path()?;
        let mut update = TreeUpdateBuilder::new();
        let mut checkout = CheckoutBuilder::new();
        let mut writes = false;
        for (path, file) in files {
            // Where HEAD has a folder, git takes it that there's nothing to do.
            if is_folder(head, path) {
                self.write_file(*file, &workdir.join(path))
                    .map_err(|error| format!("could not write {path}: {error}"))?;
                continue;
            }
            update.upsert(path.as_str(), file.0, file.1);
            checkout.path(path.as_str());
            writes = true;
        }
        // Without a path, a checkout is for every file.
        if !writes {
            return Ok(());
        }
        let nothing = self.repo.treebuilder(None).and_then(|tree| tree.write());
        let nothing = nothing.and_then(|tree| self.repo.find_tree(tree));
        let tree = nothing
            .and_then(|nothing| update.create_updated(&self.repo, &nothing))
            .and_then(|tree| self.repo.find_object(tree, Some(ObjectType::Tree)))
            .map_err(err_str)?;
        checkout
            .force()
            .disable_pathspec_match(true)
            .update_index(false);
        self.repo
            .checkout_tree(&tree, Some(&mut checkout))
            .map_err(err_str)
    }

    /// Writes one file as git keeps it, all at once, so that half of one is
    /// never taken for a whole.
    fn write_file(&self, (id, mode): (Oid, FileMode), place: &Path) -> std::io::Result<()> {
        let blob = self.repo.find_blob(id).map_err(std::io::Error::other)?;
        let draft = self.repo.commondir().join("posto/yours");
        let _ = std::fs::remove_file(&draft);
        #[cfg(unix)]
        if mode == FileMode::Link {
            use std::os::unix::ffi::OsStrExt as _;
            let target = std::ffi::OsStr::from_bytes(blob.content());
            std::os::unix::fs::symlink(target, &draft)?;
        }
        if !cfg!(unix) || mode != FileMode::Link {
            std::fs::write(&draft, blob.content())?;
        }
        #[cfg(unix)]
        if mode == FileMode::BlobExecutable {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&draft, std::fs::Permissions::from_mode(0o755))?;
        }
        if let Some(folder) = place.parent() {
            std::fs::create_dir_all(folder)?;
        }
        std::fs::rename(&draft, place)
    }

    /// Has git's index say that these files are as they are at HEAD, so that
    /// nothing is staged.
    fn unstage(&self, head: &Tree, paths: &BTreeSet<String>) -> Result<(), String> {
        let mut index = self.repo.index().map_err(err_str)?;
        for path in paths {
            let _ = index.conflict_remove(Path::new(path));
            index.remove_path(Path::new(path)).map_err(err_str)?;
            let found = head.get_path(Path::new(path)).ok();
            if let Some(found) = found.filter(|_| !is_folder(head, path)) {
                let zero = git2::IndexTime::new(0, 0);
                index
                    .add(&git2::IndexEntry {
                        ctime: zero,
                        mtime: zero,
                        dev: 0,
                        ino: 0,
                        mode: found.filemode().cast_unsigned(),
                        uid: 0,
                        gid: 0,
                        file_size: 0,
                        id: found.id(),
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
        let mut deleted = false;
        let mut undone = BTreeMap::new();
        let mut changes: Vec<_> = paths
            .iter()
            .filter(|path| !is_submodule(&head, path) && !is_submodule(&incoming, path))
            .map(|path| (path, entry(&head, path), entry(&incoming, path)))
            .collect();
        // What the update added can be in the way of what it removed.
        changes.sort_by_key(|(_, old, _)| old.is_some());
        for (path, old, new) in changes {
            let here = self.here(&workdir.join(path))?;
            let is_update =
                here.is(new) || (here != Here::Nothing && self.is_from(here, &[old, new]));
            if here.is(old) || !is_update {
                continue;
            }
            match old {
                None => {
                    delete(&workdir, path)?;
                    deleted = true;
                }
                Some(old) if in_the_way(&workdir, path).is_none() => {
                    undone.insert(path.clone(), old);
                }
                Some(_) => {}
            }
        }
        self.write_files(&head, &undone)?;
        self.unstage(&head, &paths)?;
        Ok(deleted || !undone.is_empty())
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
            if is_submodule(&base, &path) || is_submodule(&edited, &path) {
                continue;
            }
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
        let mut in_place: BTreeMap<String, (Oid, FileMode)> = BTreeMap::new();
        let mut beside = Vec::new();
        let mut changes: Vec<_> = files
            .iter()
            .map(|(path, yours, together)| {
                let theirs = entry(&head, path);
                // One the server deleted stays where it was.
                let wanted = together.unwrap_or(theirs.or(*yours));
                (path, *yours, theirs, wanted, together.is_none())
            })
            .collect();
        // What goes can be in the way of what comes, and the server's version
        // comes before the user's.
        changes.sort_by_key(|(_, _, theirs, wanted, _)| match wanted {
            None => 0,
            wanted if wanted == theirs => 1,
            _ => 2,
        });
        for (path, yours, theirs, wanted, conflicts) in changes {
            let here = self.here(&workdir.join(path))?;
            let is_there = here.is(wanted);
            // Something that's neither was written since, so it stays.
            let fits = is_there
                || self.is_from(here, &[theirs, yours, entry(&base, path), wanted])
                    && in_the_way(&workdir, path).is_none()
                    && !is_blocked_by(&in_place, path);
            if fits && !is_there {
                restored.changed = true;
                match wanted {
                    Some(wanted) => drop(in_place.insert(path.clone(), wanted)),
                    None => delete(&workdir, path)?,
                }
            }
            let Some(yours) = yours else { continue };
            if !fits || (conflicts && theirs.is_some()) {
                beside.push((path, yours));
            } else if conflicts {
                restored.kept.push((path.clone(), path.clone()));
            }
        }
        self.write_files(&head, &in_place)?;
        for (path, yours) in beside {
            // One with the same content is from when this was cut short.
            let place = places_for_yours(&workdir, path).find(|place| {
                let is_free = in_the_way(&workdir, place).is_none();
                let here = self.here(&workdir.join(place));
                is_free
                    && here.is_ok_and(|here| [Here::Nothing, Here::File(yours.0)].contains(&here))
            });
            let place = place.ok_or_else(|| format!("there's no place for your {path}"))?;
            self.write_file(yours, &workdir.join(&place))
                .map_err(|error| {
                    format!("your version of {path} couldn't be put beside it: {error}")
                })?;
            restored.kept.push((path.clone(), place));
        }
        restored.kept.sort();
        let paths = files.into_iter().map(|(path, ..)| path).collect();
        self.unstage(&head, &paths)?;
        Ok(restored)
    }
}
