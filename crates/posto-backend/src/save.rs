//! Saving a document someone else may have changed since it was read: a pull,
//! a branch switch, another window or another editor.

use crate::fs::{read_text_file_optional, write_text_file};
use git2::{merge_file, FileFavor, MergeFileInput, MergeFileOptions};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveOutcome {
    /// The file holds exactly what was saved.
    Saved,
    /// The file holds this text: what was saved, as the site formats it.
    Formatted(String),
    /// The file had changed elsewhere, in other lines. It now holds both
    /// changes: this text.
    Merged(String),
    /// The same lines changed elsewhere. Nothing was written; the file holds
    /// this text.
    Conflict(String),
}

/// Writes `content`, which was made by editing `base`. Fails without writing
/// if what's in the file now can't be read. Blocks.
pub fn save_text_file(path: &str, base: &str, content: &str) -> Result<SaveOutcome, String> {
    // A file that is gone is written again, as it always was.
    let disk = read_text_file_optional(path.to_string())
        .map_err(|error| format!("{error} It wasn't saved."))?;
    match disk {
        Some(disk) if disk == content => Ok(SaveOutcome::Saved),
        Some(disk) if disk != base => match merge(base, content, &disk) {
            Some(merged) => {
                if merged != disk {
                    write_text_file(path.to_string(), merged.clone())?;
                }
                Ok(SaveOutcome::Merged(merged))
            }
            None => Ok(SaveOutcome::Conflict(disk)),
        },
        _ => write_text_file(path.to_string(), content.to_string()).map(|()| SaveOutcome::Saved),
    }
}

/// The same with `content` formatted, if the site formats what's saved. Blocks.
pub fn save_formatted(path: &str, base: &str, content: &str) -> Result<SaveOutcome, String> {
    let formatted = formatted(path, content.to_string());
    if formatted == content {
        return save_text_file(path, base, content);
    }
    match save_text_file(path, base, &formatted)? {
        SaveOutcome::Saved => return Ok(SaveOutcome::Formatted(formatted)),
        SaveOutcome::Conflict(_) => {}
        outcome => return Ok(outcome),
    }
    // Formatting changes more lines than the edit did, which may be all there is to
    // the conflict.
    match save_text_file(path, base, content)? {
        SaveOutcome::Merged(merged) => {
            let text = self::formatted(path, merged.clone());
            if text != merged {
                write_text_file(path.to_string(), text.clone())?;
            }
            Ok(SaveOutcome::Merged(text))
        }
        outcome => Ok(outcome),
    }
}

/// The same, when there's no one to ask: where both changed the same lines,
/// `content` has them. Returns what the file has now.
pub fn save_over(path: &str, base: &str, content: &str) -> Result<String, String> {
    match save_formatted(path, base, content)? {
        SaveOutcome::Saved => Ok(content.to_string()),
        SaveOutcome::Formatted(text) | SaveOutcome::Merged(text) => Ok(text),
        SaveOutcome::Conflict(disk) => {
            let merged = formatted(path, merge_over(base, content, &disk));
            write_text_file(path.to_string(), merged.clone())?;
            Ok(merged)
        }
    }
}

/// `content` as the site has files at `path` formatted. Phones can't run a
/// formatter. Blocks.
pub fn formatted(path: &str, content: String) -> String {
    #[cfg(feature = "desktop")]
    return crate::format::formatted(path, content);
    #[cfg(not(feature = "desktop"))]
    {
        let _ = path;
        content
    }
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
        assert_eq!(saved, SaveOutcome::Merged(both.clone()));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), both);
    }

    #[test]
    fn leaves_the_file_alone_when_the_same_line_changed() {
        let theirs = BASE.replace("First.", "Theirs.");
        let (_dir, path) = file(&theirs);
        let saved = save_text_file(&path, BASE, &BASE.replace("First.", "Ours.")).unwrap();
        assert_eq!(saved, SaveOutcome::Conflict(theirs.clone()));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), theirs);
    }

    #[test]
    fn without_asking_ours_wins_only_in_the_lines_both_changed() {
        let theirs = BASE
            .replace("First.", "Theirs.")
            .replace("Third.", "Third, pulled.");
        let (_dir, path) = file(&theirs);
        save_over(&path, BASE, &BASE.replace("First.", "Ours.")).unwrap();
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
