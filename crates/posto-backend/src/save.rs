//! Saving a document someone else may have changed since it was read: a pull,
//! a branch switch, another window or another editor.

use crate::fs::{read_text_file, write_text_file};
use git2::{merge_file, MergeFileInput};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveOutcome {
    /// The file holds exactly what was saved.
    Saved,
    /// The file had changed elsewhere, in other lines. It now holds both
    /// changes: this text.
    Merged(String),
    /// The same lines changed elsewhere. Nothing was written; the file holds
    /// this text.
    Conflict(String),
}

/// Writes `content`, which was made by editing `base`. Blocks.
pub fn save_text_file(path: &str, base: &str, content: &str) -> Result<SaveOutcome, String> {
    // A file that is gone is written again, as it always was.
    let disk = read_text_file(path.to_string()).ok();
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

/// Both sides' changes to `base`, unless they touch the same lines.
pub fn merge(base: &str, ours: &str, theirs: &str) -> Option<String> {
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
    let merged = merge_file(&base, &ours, &theirs, None).ok()?;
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
    fn writes_a_missing_file_again() {
        let (_dir, path) = file(BASE);
        std::fs::remove_file(&path).unwrap();
        let saved = save_text_file(&path, BASE, "new\n").unwrap();
        assert_eq!(saved, SaveOutcome::Saved);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new\n");
    }

    #[test]
    fn merges_crlf_files() {
        let base = BASE.replace('\n', "\r\n");
        let theirs = base.replace("Third.", "Third, pulled.");
        let ours = base.replace("title: One", "title: Two");
        let both = ours.replace("Third.", "Third, pulled.");
        assert_eq!(merge(&base, &ours, &theirs), Some(both));
    }
}
