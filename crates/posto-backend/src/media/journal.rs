//! The on-disk record that lets an interrupted media publish be undone or
//! finished. It lives in the git directory, so it is never part of the site.

use crate::fs::{link_target, path_for_yours, refuse_gits_own};
use crate::paths::PathExt as _;
use crate::save::merge_over;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Component, Path, PathBuf};

const DIRECTORY: &str = "posto/media-publish";
const JOURNAL_FILE: &str = "journal.json";

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    /// Local files are being changed and nothing has been committed for certain.
    Applying,
    /// A commit exists, but whether it reached origin is unknown.
    Committed,
    /// The commit reached origin, so the publish can only move forward.
    Pushed,
}

/// A local file and the backup that restores it.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackedUpFile {
    /// Relative to the working directory; absolute in older journals.
    pub path: PathBuf,
    pub backup: String,
    /// A copy of what the publish writes to it. With that, edits made since can
    /// be told from the publish's own.
    #[serde(default)]
    pub written: Option<String>,
    /// The publish removes it.
    #[serde(default)]
    pub removed: bool,
}

/// Paths in a journal are relative to the repository, so the journal still
/// applies after the repository moves: iOS moves the app's data container,
/// with the repositories in it, on every app update. Journals written before
/// that hold absolute paths; see [`Journal::file_location`].
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Journal {
    pub phase: Phase,
    pub head_before: Option<String>,
    pub commit: Option<String>,
    pub parent: Option<String>,
    /// The git index, relative to the git directory; absolute in older
    /// journals.
    pub index_path: PathBuf,
    pub index_backup: Option<String>,
    pub files: Vec<BackedUpFile>,
}

/// Where a repository is now: its canonical working directory and its git
/// directory.
#[derive(Clone, Debug)]
pub struct Roots {
    pub workdir: PathBuf,
    pub git_dir: PathBuf,
}

impl Roots {
    /// How a journal records a file inside the working directory.
    pub fn relative_file(&self, path: &Path) -> PathBuf {
        path.strip_prefix(&self.workdir)
            .map_or_else(|_| path.to_path_buf(), Path::to_path_buf)
    }

    /// How a journal records a path inside the git directory.
    pub fn relative_git_path(&self, path: &Path) -> PathBuf {
        path.strip_prefix(&self.git_dir)
            .map_or_else(|_| path.to_path_buf(), Path::to_path_buf)
    }
}

pub fn directory(git_dir: &Path) -> PathBuf {
    git_dir.join(DIRECTORY)
}

pub fn exists(git_dir: &Path) -> bool {
    directory(git_dir).join(JOURNAL_FILE).exists()
}

/// Writes a file of its own at `path`, whatever was there. A site can come with a link in
/// its place, which would have another file written.
fn write_durably(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let mut file = std::fs::File::create_new(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn staged_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    path.with_file_name(format!(".{name}.posto-publish"))
}

/// Replaces a file in one step, so a crash leaves the old or new content intact.
/// Of a link, that's the file it leads to.
pub fn replace_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    replace_own_file(&link_target(path)?, bytes)
}

/// The same for a file that Posto keeps in the git directory.
pub(super) fn replace_own_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let staged = staged_path(path);
    let permissions = std::fs::metadata(path).ok().map(|file| file.permissions());
    let result = write_durably(&staged, bytes)
        .and_then(|()| match permissions {
            Some(permissions) => std::fs::set_permissions(&staged, permissions),
            None => Ok(()),
        })
        .and_then(|()| std::fs::rename(&staged, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&staged);
    }
    result
}

fn is_plain_name(name: &str) -> bool {
    let mut parts = Path::new(name).components();
    matches!(
        (parts.next(), parts.next()),
        (Some(Component::Normal(_)), None)
    )
}

/// A file without what a publish did to it, and with what was edited since.
fn undone(written: Option<Vec<u8>>, current: &[u8], original: &[u8]) -> Option<String> {
    let written = String::from_utf8(written?).ok()?;
    let (current, original) = (std::str::from_utf8(current), std::str::from_utf8(original));
    Some(merge_over(&written, current.ok()?, original.ok()?))
}

impl Journal {
    pub fn load(git_dir: &Path) -> Result<Option<Self>, String> {
        let path = directory(git_dir).join(JOURNAL_FILE);
        let source = match std::fs::read(&path) {
            Ok(source) => source,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(format!("Could not read the publish journal: {error}")),
        };
        serde_json::from_slice(&source)
            .map(Some)
            .map_err(|error| format!("The publish journal is unreadable: {error}"))
    }

    pub fn save(&self, git_dir: &Path) -> Result<(), String> {
        let source = serde_json::to_vec_pretty(self).map_err(|error| error.to_string())?;
        replace_own_file(&directory(git_dir).join(JOURNAL_FILE), &source)
            .map_err(|error| format!("Could not save the publish journal: {error}"))
    }

    /// The git index as it is now.
    pub fn index_location(&self, roots: &Roots) -> PathBuf {
        if self.index_path.is_relative() {
            return roots.git_dir.join(&self.index_path);
        }
        // An older journal: the index sits directly in the git directory.
        match self.index_path.file_name() {
            Some(name) => roots.git_dir.join(name),
            None => self.index_path.clone(),
        }
    }

    /// Where a backed-up file is now. An older journal's absolute path is
    /// rebased from the working directory it was written under onto the
    /// current one, since the journal belongs to this repository wherever it
    /// was then (an app update moved it, say, and the old one is gone).
    pub fn file_location(&self, file: &BackedUpFile, roots: &Roots) -> Result<PathBuf, String> {
        if file.path.is_relative() {
            if !file
                .path
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
            {
                return Err(format!(
                    "The publish journal names a file outside the project: {}",
                    file.path.display()
                ));
            }
            return Ok(roots.workdir.join(&file.path));
        }
        if file.path.starts_with(&roots.workdir) {
            return Ok(file.path.clone());
        }
        Ok(self
            .written_workdir(roots)
            .and_then(|written| file.path.strip_prefix(written).ok().map(Path::to_path_buf))
            .map_or_else(
                || file.path.clone(),
                |relative| roots.workdir.join(relative),
            ))
    }

    /// The working directory an older journal's absolute paths were written
    /// under. Its index path gives the git directory then, and the git
    /// directory sits where it does now relative to the working directory
    /// (`.git`, in a clone).
    fn written_workdir(&self, roots: &Roots) -> Option<PathBuf> {
        if self.index_path.is_relative() {
            return None;
        }
        let git_dir = roots.git_dir.canonical().ok()?;
        let inner = git_dir.strip_prefix(&roots.workdir).ok()?;
        let mut written = self.index_path.parent()?.to_path_buf();
        if inner.as_os_str().is_empty() || !written.ends_with(inner) {
            return None;
        }
        for _ in inner.components() {
            written.pop();
        }
        Some(written)
    }

    /// Puts every changed file back, but for edits that were made to it since.
    /// A backup that is already gone was restored by an earlier attempt, so
    /// recovery can safely run more than once.
    pub fn restore_files(&self, roots: &Roots) -> Result<(), String> {
        let backups = directory(&roots.git_dir);
        let files = self
            .files
            .iter()
            .map(|file| {
                let names = [Some(&file.backup), file.written.as_ref()];
                let mut names = names.into_iter().flatten();
                if !names.all(|name| is_plain_name(name)) {
                    return Err("The publish journal names a backup elsewhere".to_string());
                }
                let path = self.file_location(file, roots)?;
                refuse_gits_own(&path)?;
                Ok((path, file))
            })
            .collect::<Result<Vec<_>, String>>()?;
        for (path, file) in files {
            let path = link_target(&path).unwrap_or(path);
            // A crash mid-write can strand the staged copy beside the file.
            let _ = std::fs::remove_file(staged_path(&path));
            let backup = backups.join(&file.backup);
            if !backup.exists() {
                continue;
            }
            let failed =
                |error: std::io::Error| format!("Could not restore {}: {error}", path.display());
            let written = file.written.as_ref().map(|name| backups.join(name));
            let current = std::fs::read(&path).ok();
            if let Some(current) = current.filter(|_| file.removed || written.is_some()) {
                let original = std::fs::read(&backup).map_err(failed)?;
                let written = written.and_then(|written| std::fs::read(written).ok());
                if current != original && written.as_ref() != Some(&current) {
                    match undone(written, &current, &original) {
                        Some(content) => replace_file(&path, content.as_bytes()),
                        // Another file is there now, so this goes beside it.
                        None => std::fs::copy(&backup, path_for_yours(&path)).map(|_| ()),
                    }
                    .map_err(failed)?;
                    std::fs::remove_file(&backup).map_err(failed)?;
                    continue;
                }
            }
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("Could not restore a file: {error}"))?;
            }
            std::fs::rename(&backup, &path)
                .or_else(|_| std::fs::copy(&backup, &path).map(|_| ()))
                .map_err(|error| format!("Could not restore {}: {error}", path.display()))?;
        }
        Ok(())
    }
}

pub fn prepare_directory(git_dir: &Path) -> Result<PathBuf, String> {
    let path = directory(git_dir);
    if path.exists() {
        std::fs::remove_dir_all(&path)
            .map_err(|error| format!("Could not clear old publish backups: {error}"))?;
    }
    std::fs::create_dir_all(&path)
        .map_err(|error| format!("Could not prepare publish backups: {error}"))?;
    Ok(path)
}

/// Saves a recoverable copy of a file before it changes.
pub fn back_up(directory: &Path, source: &Path, name: &str) -> Result<(), String> {
    let target = directory.join(name);
    // Copying keeps the file's permissions along with its content.
    std::fs::copy(source, &target)
        .and_then(|_| sync(&target))
        .map_err(|error| format!("Could not back up {}: {error}", source.display()))
}

/// Waits until a file is on the disk. Windows does this only for files open
/// for writing, and a copy of a read-only file can't be opened so.
fn sync(path: &Path) -> std::io::Result<()> {
    let writable = std::fs::OpenOptions::new().write(true).open(path);
    match writable {
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => match cfg!(windows) {
            true => Ok(()),
            false => std::fs::File::open(path)?.sync_all(),
        },
        file => file?.sync_all(),
    }
}

pub fn write_backup(directory: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    write_durably(&directory.join(name), bytes)
        .map_err(|error| format!("Could not save publish backups: {error}"))
}

/// Removes the journal last, so an interrupted cleanup is simply retried.
pub fn clear(git_dir: &Path) -> Result<(), String> {
    let path = directory(git_dir);
    match std::fs::remove_file(path.join(JOURNAL_FILE)) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("Could not clear the publish journal: {error}")),
    }
    match std::fs::remove_dir_all(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("Could not clear publish backups: {error}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn replacing_a_file_keeps_its_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("photo.yaml");
        std::fs::write(&file, "original").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640)).unwrap();

        replace_file(&file, b"rewritten").unwrap();

        let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o640);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "rewritten");
    }

    #[cfg(unix)]
    #[test]
    fn replacing_a_file_never_writes_through_a_link_that_is_there() {
        let dir = tempfile::tempdir().unwrap();
        let (outside, missing) = (dir.path().join("mine"), dir.path().join("missing"));
        std::fs::write(&outside, "mine").unwrap();
        for target in [&outside, &missing] {
            let file = dir.path().join("post.md");
            std::fs::write(&file, "original").unwrap();
            std::os::unix::fs::symlink(target, staged_path(&file)).unwrap();

            replace_file(&file, b"rewritten").unwrap();

            assert_eq!(std::fs::read_to_string(&file).unwrap(), "rewritten");
            assert!(!std::fs::symlink_metadata(&file).unwrap().is_symlink());
            assert!(std::fs::symlink_metadata(staged_path(&file)).is_err());
        }
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), "mine");
        assert!(!missing.exists());
    }

    fn journal(index_path: PathBuf, files: Vec<BackedUpFile>) -> Journal {
        Journal {
            phase: Phase::Applying,
            head_before: None,
            commit: None,
            parent: None,
            index_path,
            index_backup: None,
            files,
        }
    }

    /// A repository at `<dir>/<name>`, with its git directory inside it.
    fn roots(dir: &Path, name: &str) -> Roots {
        let workdir = dir.join(name);
        std::fs::create_dir_all(workdir.join(".git")).unwrap();
        let workdir = workdir.canonical().unwrap();
        Roots {
            git_dir: workdir.join(".git"),
            workdir,
        }
    }

    #[test]
    fn restoring_is_repeatable_and_clears_stranded_copies() {
        let dir = tempfile::tempdir().unwrap();
        let roots = roots(dir.path(), "site");
        let backups = prepare_directory(&roots.git_dir).unwrap();
        let file = roots.workdir.join("photo.yaml");
        std::fs::write(&file, "original").unwrap();
        back_up(&backups, &file, "file-0").unwrap();
        std::fs::write(&file, "rewritten").unwrap();
        std::fs::write(staged_path(&file), "half written").unwrap();
        let journal = journal(
            PathBuf::from("index"),
            vec![BackedUpFile {
                path: roots.relative_file(&file),
                backup: "file-0".to_string(),
                ..BackedUpFile::default()
            }],
        );

        journal.restore_files(&roots).unwrap();
        journal.restore_files(&roots).unwrap();

        assert_eq!(std::fs::read_to_string(&file).unwrap(), "original");
        assert!(!staged_path(&file).exists());
    }

    /// A journal that isn't Posto's could name anything.
    #[test]
    fn nothing_is_restored_from_elsewhere_or_to_gits_own_files() {
        let dir = tempfile::tempdir().unwrap();
        let roots = roots(dir.path(), "site");
        let config = roots.git_dir.join("config");
        prepare_directory(&roots.git_dir).unwrap();
        std::fs::write(&config, "mine").unwrap();
        std::fs::write(roots.workdir.join("payload"), "theirs").unwrap();
        std::fs::write(directory(&roots.git_dir).join("file-0"), "theirs").unwrap();
        for (path, backup) in [
            (".git/config", "file-0"),
            ("post.md", "../../../payload"),
            ("post.md", ""),
        ] {
            let file = BackedUpFile {
                path: path.into(),
                backup: backup.to_string(),
                ..BackedUpFile::default()
            };
            let journal = journal(PathBuf::from("index"), vec![file]);
            assert!(journal.restore_files(&roots).is_err(), "{path} {backup}");
        }
        assert_eq!(std::fs::read_to_string(&config).unwrap(), "mine");
        assert!(!roots.workdir.join("post.md").exists());
    }

    /// Such as in another editor, after a crash and before Posto is back.
    #[test]
    fn restoring_keeps_edits_made_since() {
        let dir = tempfile::tempdir().unwrap();
        let roots = roots(dir.path(), "site");
        let backups = prepare_directory(&roots.git_dir).unwrap();
        let (page, image) = (
            roots.workdir.join("post.md"),
            roots.workdir.join("harbor.jpg"),
        );
        std::fs::write(&page, "image: ./harbor.jpg\n\nFirst.\n\nSecond.\n").unwrap();
        std::fs::write(&image, "original").unwrap();
        back_up(&backups, &page, "file-0").unwrap();
        back_up(&backups, &image, "file-1").unwrap();
        let published = "image: https://cdn/harbor.jpg\n\nFirst.\n\nSecond.\n";
        write_backup(&backups, "file-0-written", published.as_bytes()).unwrap();
        std::fs::write(&page, published.replace("Second.", "Second, edited.")).unwrap();
        std::fs::write(&image, "another").unwrap();
        let file = |path: &Path, backup: &str| BackedUpFile {
            path: roots.relative_file(path),
            backup: backup.to_string(),
            ..BackedUpFile::default()
        };
        let journal = journal(
            PathBuf::from("index"),
            vec![
                BackedUpFile {
                    written: Some("file-0-written".into()),
                    ..file(&page, "file-0")
                },
                BackedUpFile {
                    removed: true,
                    ..file(&image, "file-1")
                },
            ],
        );

        journal.restore_files(&roots).unwrap();
        journal.restore_files(&roots).unwrap();

        assert_eq!(
            std::fs::read_to_string(&page).unwrap(),
            "image: ./harbor.jpg\n\nFirst.\n\nSecond, edited.\n"
        );
        let read = |name: &str| std::fs::read_to_string(roots.workdir.join(name)).unwrap();
        assert_eq!(read("harbor.jpg"), "another");
        assert_eq!(read("harbor (yours).jpg"), "original");
    }

    #[test]
    fn paths_are_kept_relative_to_the_repository() {
        let dir = tempfile::tempdir().unwrap();
        let roots = roots(dir.path(), "site");
        let file = roots.workdir.join("src/data/photo.yaml");
        assert_eq!(
            roots.relative_file(&file),
            PathBuf::from("src/data/photo.yaml")
        );
        assert_eq!(
            roots.relative_git_path(&roots.git_dir.join("index")),
            PathBuf::from("index")
        );

        // The same journal, read after the repository moved.
        let moved = Roots {
            workdir: PathBuf::from("/moved/site"),
            git_dir: PathBuf::from("/moved/site/.git"),
        };
        let journal = journal(
            PathBuf::from("index"),
            vec![BackedUpFile {
                path: roots.relative_file(&file),
                backup: "file-0".to_string(),
                ..BackedUpFile::default()
            }],
        );
        assert_eq!(
            journal.file_location(&journal.files[0], &moved).unwrap(),
            PathBuf::from("/moved/site/src/data/photo.yaml")
        );
        assert_eq!(
            journal.index_location(&moved),
            PathBuf::from("/moved/site/.git/index")
        );
    }

    #[test]
    fn old_absolute_journals_are_rebased_onto_the_moved_repository() {
        let dir = tempfile::tempdir().unwrap();
        let roots = roots(dir.path(), "new-container/site");
        // Written in a container that an app update has since replaced.
        let old = dir.path().canonical().unwrap().join("old-container/site");
        let backups = prepare_directory(&roots.git_dir).unwrap();
        let file = roots.workdir.join("src/photo.yaml");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "original").unwrap();
        back_up(&backups, &file, "file-0").unwrap();
        std::fs::write(&file, "rewritten").unwrap();
        let journal = journal(
            old.join(".git/index"),
            vec![BackedUpFile {
                path: old.join("src/photo.yaml"),
                backup: "file-0".to_string(),
                ..BackedUpFile::default()
            }],
        );

        assert_eq!(journal.index_location(&roots), roots.git_dir.join("index"));
        assert_eq!(
            journal.file_location(&journal.files[0], &roots).unwrap(),
            file
        );
        journal.restore_files(&roots).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "original");
        assert!(!old.exists());
    }

    #[test]
    fn old_absolute_journals_that_still_fit_are_read_as_written() {
        let dir = tempfile::tempdir().unwrap();
        let roots = roots(dir.path(), "site");
        let file = roots.workdir.join("photo.yaml");
        let journal = journal(
            roots.git_dir.join("index"),
            vec![BackedUpFile {
                path: file.clone(),
                backup: "file-0".to_string(),
                ..BackedUpFile::default()
            }],
        );
        assert_eq!(
            journal.file_location(&journal.files[0], &roots).unwrap(),
            file
        );
        assert_eq!(journal.index_location(&roots), roots.git_dir.join("index"));
    }

    #[test]
    fn journal_paths_cannot_leave_the_repository() {
        let dir = tempfile::tempdir().unwrap();
        let roots = roots(dir.path(), "site");
        let journal = journal(
            PathBuf::from("index"),
            vec![BackedUpFile {
                path: PathBuf::from("../elsewhere.yaml"),
                backup: "file-0".to_string(),
                ..BackedUpFile::default()
            }],
        );
        assert!(journal.file_location(&journal.files[0], &roots).is_err());
        assert!(journal.restore_files(&roots).is_err());
    }
}
