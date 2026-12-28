//! Saving a document someone else may have changed since it was read: a pull,
//! a branch switch, another window or another editor.
//!
//! What's written can be another text than the one that was edited, as the site's
//! formatter makes it. Compared to a formatted file, every line that the formatter
//! changes looks edited. So a [`Base`] has both texts, and what changed is told from
//! two that are formatted, or from two that aren't.

use crate::fs::{read_text_file_optional, write_text_file};
use git2::{merge_file, FileFavor, MergeFileInput, MergeFileOptions};
use std::sync::{Mutex, PoisonError};

/// What an edited text was made from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Base {
    /// The text before the edits.
    pub text: String,
    /// What the file had for it: the same, unless that was formatted.
    pub disk: String,
}

impl Base {
    fn is_formatted(&self) -> bool {
        self.text != self.disk
    }
}

impl<T: Into<String>> From<T> for Base {
    fn from(text: T) -> Self {
        let text = text.into();
        Self {
            disk: text.clone(),
            text,
        }
    }
}

/// Three versions of a file to merge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Versions {
    pub base: String,
    pub ours: String,
    pub theirs: String,
}

impl Versions {
    fn merge(&self) -> Option<String> {
        merge(&self.base, &self.ours, &self.theirs)
    }

    pub fn merge_over(&self) -> String {
        merge_over(&self.base, &self.ours, &self.theirs)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveOutcome {
    /// The file holds exactly what was saved.
    Saved,
    /// The file holds this text: what was saved, as the site formats it.
    Formatted(String),
    /// The file had changed elsewhere, in other lines. It now holds both
    /// changes.
    Merged {
        text: String,
        /// What it would hold without the other change.
        ours: String,
    },
    /// The same lines changed elsewhere. Nothing was written.
    Conflict {
        /// What the file holds.
        disk: String,
        /// All versions as the site formats them, if it does.
        formatted: Option<Box<Versions>>,
    },
}

impl SaveOutcome {
    /// What the next edits are made from, if `content` was saved and is still what's
    /// being edited.
    pub fn next_base(self, content: &str) -> Base {
        let disk = match self {
            Self::Formatted(disk) | Self::Merged { ours: disk, .. } => disk,
            Self::Saved | Self::Conflict { .. } => return content.into(),
        };
        Base {
            text: content.to_string(),
            disk,
        }
    }
}

/// What to do when the same lines changed in two places.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnConflict {
    /// Write nothing, for the user to be asked.
    Ask,
    /// Take ours for those lines.
    KeepOurs,
}

/// How to save.
#[derive(Clone, Copy, Debug)]
pub struct Saving {
    pub on_conflict: OnConflict,
    /// Whether to format it as the site does, which takes a while.
    pub format: bool,
}

/// Held from looking at a file until it's written, by whatever saves one.
static WRITING: Mutex<()> = Mutex::new(());

/// How often to start over when others keep changing the file.
const TRIES: usize = 5;

/// Writes `content` if the file still has `disk`. Blocks.
fn write_over(path: &str, disk: Option<&str>, content: &str) -> Result<bool, String> {
    let _one = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let now = read_text_file_optional(path.to_string())?;
    if now.as_deref() != disk {
        return Ok(false);
    }
    if disk != Some(content) {
        write_text_file(path.to_string(), content.to_string())?;
    }
    Ok(true)
}

/// Writes `content`, which was made by editing `base`. Fails without writing
/// if what's in the file now can't be read. Blocks.
pub fn save_text_file(path: &str, base: &str, content: &str) -> Result<SaveOutcome, String> {
    let saving = Saving {
        on_conflict: OnConflict::Ask,
        format: false,
    };
    save(path, &base.into(), content, saving)
}

/// The same with `content` formatted, if the site formats what's saved. Blocks.
pub fn save_formatted(path: &str, base: &Base, content: &str) -> Result<SaveOutcome, String> {
    let saving = Saving {
        on_conflict: OnConflict::Ask,
        format: true,
    };
    save(path, base, content, saving)
}

/// Saves text. Blocks.
pub fn save(path: &str, base: &Base, content: &str, saving: Saving) -> Result<SaveOutcome, String> {
    save_with(path, base, content, saving, &|disk, formatted| {
        let versions = Versions {
            base: base.text.clone(),
            ours: content.to_string(),
            theirs: disk.to_string(),
        };
        let clean = formatted.and_then(Versions::merge);
        clean.or_else(|| versions.merge()).or_else(|| {
            let keeps = saving.on_conflict == OnConflict::KeepOurs;
            keeps.then(|| formatted.unwrap_or(&versions).merge_over())
        })
    })
}

/// How to put edits in what the file has now, which is the first argument. The other
/// has all versions formatted, if the site does that. `None` for a conflict.
pub type Merge<'a> = &'a dyn Fn(&str, Option<&Versions>) -> Option<String>;

/// Saves what `merge` can merge. Blocks.
pub fn save_with(
    path: &str,
    base: &Base,
    content: &str,
    saving: Saving,
    merge: Merge,
) -> Result<SaveOutcome, String> {
    // For all of it, however often something is formatted.
    let deadline = Deadline::new();
    let format = |text: &str| {
        let format = || deadline.try_format(path, text);
        saving.format.then(format).flatten()
    };
    // Before looking at the file, as it can take a while.
    let formatted = format(content);
    let ours = formatted.as_deref().unwrap_or(content);
    for _ in 0..TRIES {
        // A file that is gone is written again, as it always was.
        let disk = read_text_file_optional(path.to_string())
            .map_err(|error| format!("{error} It wasn't saved."))?;
        let known = [&base.disk, content, ours];
        let Some(disk) = disk.as_deref().filter(|disk| !known.contains(disk)) else {
            if write_over(path, disk.as_deref(), ours)? {
                return Ok(match formatted {
                    Some(text) if text != content => SaveOutcome::Formatted(text),
                    _ => SaveOutcome::Saved,
                });
            }
            continue;
        };
        let versions = formatted.as_ref().and_then(|ours| {
            Some(Versions {
                base: match base.is_formatted() {
                    true => base.disk.clone(),
                    false => format(&base.disk)?,
                },
                ours: ours.clone(),
                theirs: format(disk)?,
            })
        });
        let Some(merged) = merge(disk, versions.as_ref()) else {
            return Ok(SaveOutcome::Conflict {
                disk: disk.to_string(),
                formatted: versions.map(Box::new),
            });
        };
        let text = format(&merged).unwrap_or(merged);
        if write_over(path, Some(disk), &text)? {
            return Ok(SaveOutcome::Merged {
                text,
                ours: ours.to_string(),
            });
        }
    }
    Err(format!("{path} keeps changing, so it wasn't saved."))
}

/// Formats a file that was saved without that, unless it changes meanwhile. For when
/// saving can't wait. Blocks.
pub fn tidy(path: &str) {
    tidy_while(path, &|| true);
}

/// The same, as long as `goes_on` says so. Blocks.
pub fn tidy_while(path: &str, goes_on: &dyn Fn() -> bool) {
    let Ok(Some(disk)) = read_text_file_optional(path.to_string()) else {
        return;
    };
    if let Some(text) = try_format(path, &disk).filter(|text| *text != disk) {
        if !goes_on() {
            return;
        }
        if let Err(error) = write_over(path, Some(&disk), &text) {
            eprintln!("could not format {path}: {error}");
        }
    }
}

/// How long a save waits for formatters.
struct Deadline(#[cfg(feature = "desktop")] std::time::Instant);

impl Deadline {
    fn new() -> Self {
        Self(
            #[cfg(feature = "desktop")]
            crate::format::deadline(),
        )
    }

    /// `None` if the site has no formatter or that failed, and on phones, which can't
    /// run one.
    fn try_format(&self, path: &str, content: &str) -> Option<String> {
        #[cfg(feature = "desktop")]
        return crate::format::try_format(path, content, self.0);
        #[cfg(not(feature = "desktop"))]
        {
            let _ = (path, content);
            None
        }
    }
}

/// `content` as the site has files at `path` formatted. `None` if it has no formatter
/// or that failed. Blocks.
pub fn try_format(path: &str, content: &str) -> Option<String> {
    Deadline::new().try_format(path, content)
}

/// The same, or `content` as it is. Blocks.
pub fn formatted(path: &str, content: String) -> String {
    try_format(path, &content).unwrap_or(content)
}

/// The same for several files, by their paths. Blocks.
pub fn format_all(files: Vec<(String, String)>) -> Vec<String> {
    #[cfg(feature = "desktop")]
    return crate::format::format_all(files);
    #[cfg(not(feature = "desktop"))]
    files.into_iter().map(|(_, content)| content).collect()
}

/// Both sides' changes to `base`, unless they touch the same lines.
pub fn merge(base: &str, ours: &str, theirs: &str) -> Option<String> {
    merge_files(base, ours, theirs, false)
}

/// Both sides' changes to `base`, and ours where they touch the same lines.
pub fn merge_over(base: &str, ours: &str, theirs: &str) -> String {
    merge_files(base, ours, theirs, true).unwrap_or_else(|| ours.to_string())
}

fn merge_files(base: &str, ours: &str, theirs: &str, ours_wins: bool) -> Option<String> {
    if ours == base || ours == theirs {
        return Some(theirs.to_string());
    }
    if theirs == base {
        return Some(ours.to_string());
    }
    // Only with an empty side can the result be empty, and git2 reads that from
    // a null pointer.
    if ours.is_empty() || theirs.is_empty() {
        return ours_wins.then(|| ours.to_string());
    }
    let mut options = MergeFileOptions::new();
    if ours_wins {
        options.favor(FileFavor::Ours);
    }
    // `merge_file` uses libgit2 without setting it up, which corrupts the
    // thread's memory if nothing else has. Reading an id sets it up.
    git2::Oid::from_str("0").ok()?;
    let input = |text| {
        let mut input = MergeFileInput::new();
        input.content(text);
        input
    };
    let (base, ours, theirs) = (
        input(base.as_bytes()),
        input(ours.as_bytes()),
        input(theirs.as_bytes()),
    );
    let merged = merge_file(&base, &ours, &theirs, Some(&mut options)).ok()?;
    if !merged.is_automergeable() {
        return None;
    }
    String::from_utf8(merged.content().to_vec()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str =
        "---\ntitle: One\ndate: 2026-01-01\ndraft: true\n---\n\nFirst.\n\nSecond.\n\nThird.\n";

    fn file(content: &str) -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("post.md").to_string_lossy().into_owned();
        std::fs::write(&path, content).unwrap();
        (dir, path)
    }

    #[test]
    fn saves_over_the_text_that_was_edited() {
        let (_dir, path) = file(BASE);
        let saved = save_text_file(&path, BASE, "new\n").unwrap();
        assert_eq!(saved, SaveOutcome::Saved);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new\n");
    }

    #[test]
    fn keeps_both_changes_to_different_lines() {
        let (_dir, path) = file(&BASE.replace("Third.", "Third, pulled."));
        let ours = BASE.replace("title: One", "title: Two");
        let both = ours.replace("Third.", "Third, pulled.");
        let saved = save_text_file(&path, BASE, &ours).unwrap();
        assert_eq!(
            saved,
            SaveOutcome::Merged {
                text: both.clone(),
                ours
            }
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), both);
    }

    #[test]
    fn leaves_the_file_alone_when_the_same_line_changed() {
        let theirs = BASE.replace("First.", "Theirs.");
        let (_dir, path) = file(&theirs);
        let saved = save_text_file(&path, BASE, &BASE.replace("First.", "Ours.")).unwrap();
        assert_eq!(
            saved,
            SaveOutcome::Conflict {
                disk: theirs.clone(),
                formatted: None
            }
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), theirs);
    }

    #[test]
    fn without_asking_ours_wins_only_in_the_lines_both_changed() {
        let theirs = BASE
            .replace("First.", "Theirs.")
            .replace("Third.", "Third, pulled.");
        let (_dir, path) = file(&theirs);
        let saving = Saving {
            on_conflict: OnConflict::KeepOurs,
            format: false,
        };
        let ours = BASE.replace("First.", "Ours.");
        save(&path, &BASE.into(), &ours, saving).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            theirs.replace("Theirs.", "Ours.")
        );
    }

    #[test]
    fn writes_a_missing_file_again() {
        let (_dir, path) = file(BASE);
        std::fs::remove_file(&path).unwrap();
        let saved = save_text_file(&path, BASE, "new\n").unwrap();
        assert_eq!(saved, SaveOutcome::Saved);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new\n");
    }

    /// Reading an empty result from libgit2 ended the app.
    #[test]
    fn merges_files_that_are_or_become_empty() {
        assert_eq!(merge(BASE, BASE, "").as_deref(), Some(""));
        assert_eq!(merge(BASE, "", BASE).as_deref(), Some(""));
        assert_eq!(merge(BASE, "", "").as_deref(), Some(""));
        assert_eq!(merge("", "", "new\n").as_deref(), Some("new\n"));
        // One changed what the other deleted.
        let changed = BASE.replace("First.", "Ours.");
        assert_eq!(merge(BASE, &changed, ""), None);
        assert_eq!(merge(BASE, "", &changed), None);
        assert_eq!(merge_over(BASE, &changed, ""), changed);
        assert_eq!(merge_over(BASE, "", &changed), "");
    }

    #[test]
    fn merges_crlf_files() {
        let base = BASE.replace('\n', "\r\n");
        let theirs = base.replace("Third.", "Third, pulled.");
        let ours = base.replace("title: One", "title: Two");
        let both = ours.replace("Third.", "Third, pulled.");
        assert_eq!(merge(&base, &ours, &theirs), Some(both));
    }

    #[test]
    fn leaves_a_file_alone_that_it_cannot_read() {
        let (_dir, path) = file(BASE);
        std::fs::write(&path, b"Caf\xe9\n").unwrap();
        let error = save_text_file(&path, BASE, "new\n").unwrap_err();
        assert!(error.contains("UTF-8"), "{error}");
        assert_eq!(std::fs::read(&path).unwrap(), b"Caf\xe9\n");
    }

    #[cfg(unix)]
    #[test]
    fn saves_through_a_link_and_keeps_it() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let (dir, path) = file(BASE);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o750)).unwrap();
        let link = |name: &str, to: &str| {
            symlink(to, dir.path().join(name)).unwrap();
            dir.path().join(name).to_string_lossy().into_owned()
        };
        let (first, _) = (link("link.md", "post.md"), link("loop.md", "loop.md"));
        let second = link("second.md", &first);
        assert_eq!(
            save_text_file(&second, BASE, "new\n"),
            Ok(SaveOutcome::Saved)
        );
        for link in [&first, &second] {
            assert!(std::fs::symlink_metadata(link).unwrap().is_symlink());
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new\n");
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o750);
        // One whose file is gone brings that back.
        std::fs::remove_file(&path).unwrap();
        save_text_file(&first, "new\n", "again\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "again\n");
        let circle = dir.path().join("loop.md").to_string_lossy().into_owned();
        assert!(write_text_file(circle, "x".into()).is_err());
    }

    #[test]
    fn leaves_a_read_only_file_alone() {
        let (dir, path) = file(BASE);
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&path, permissions.clone()).unwrap();
        let error = save_text_file(&path, BASE, "new\n").unwrap_err();
        assert!(error.contains("read-only"), "{error}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), BASE);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        std::fs::set_permissions(&path, permissions).unwrap();
    }
}
