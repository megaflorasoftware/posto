//! Saving a document someone else may have changed since it was read: a pull,
//! a branch switch, another window or another editor.
//!
//! What's written can be another text than the one that was edited, as the site's
//! formatter makes it. Compared to a formatted file, every line that the formatter
//! changes looks edited. So a [`Base`] has both texts, and all versions are formatted
//! before they're merged. Where that can't be, the edits are made in what the file had
//! instead, if it's sure what they are there. If not, someone has to choose.

use crate::fs::{link_target, read_text_file_optional, write_text_file};
use crate::merge::{carry, combine, with_front_of};
use posto_core::frontmatter::parse_entry;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, PoisonError};

pub use crate::merge::{merge, merge_over};

/// What an edited text was made from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Base {
    /// The text before the edits.
    pub text: String,
    /// What the file had for it: the same, unless that was formatted.
    pub disk: String,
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
        /// What it held.
        theirs: String,
    },
    /// The same lines changed elsewhere. Nothing was written; the file holds this
    /// text.
    Conflict(String),
}

impl SaveOutcome {
    /// What the next edits are made from, if `content` was saved and is still what's
    /// being edited.
    pub fn next_base(self, content: &str) -> Base {
        let disk = match self {
            Self::Formatted(disk) | Self::Merged { ours: disk, .. } => disk,
            Self::Saved | Self::Conflict(_) => return content.into(),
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
    pub format: Formatting,
}

/// Whether to format it as the site does, which takes a while.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Formatting {
    Always,
    /// Only if the file changed elsewhere, as that can be another layout.
    ToMerge,
    Never,
}

/// Held from looking at a file until it's written, by whatever saves one.
static WRITING: Mutex<()> = Mutex::new(());

/// How often to start over when others keep changing the file.
const TRIES: usize = 5;

/// Whether `path` leads to a file outside the repository that it's in. A pull can put a
/// link in the place of a page that's open, or of its folder.
fn is_outside(path: &str) -> bool {
    let path = Path::new(path);
    let repositories = path
        .ancestors()
        .skip(1)
        .filter(|folder| folder.join(".git").exists())
        .map(Path::canonicalize);
    let mut root: Option<PathBuf> = None;
    for repository in repositories {
        let Ok(repository) = repository else {
            return true;
        };
        // One that isn't in the next is only there through a link in that.
        root = match root {
            Some(root) if root.starts_with(&repository) => Some(root),
            _ => Some(repository),
        };
    }
    let Some(root) = root else {
        return false;
    };
    let Ok(target) = link_target(path) else {
        return true;
    };
    // As much of it as is there. Folders that aren't are made.
    for part in target.ancestors() {
        if let Ok(found) = part.canonicalize() {
            let missing = target.strip_prefix(part).unwrap_or(&target);
            let goes_up = |part| matches!(part, Component::ParentDir);
            return !found.starts_with(root) || missing.components().any(goes_up);
        }
        // A link to nothing, or one that can't be followed.
        if part.symlink_metadata().is_ok() {
            return true;
        }
    }
    true
}

/// Writes `content` if the file still has `disk`, and says whether it did. Blocks.
pub fn write_over(path: &str, disk: Option<&str>, content: &str) -> Result<bool, String> {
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
        format: Formatting::Never,
    };
    save(path, &base.into(), content, saving)
}

/// The same with `content` formatted, if the site formats what's saved. Blocks.
pub fn save_formatted(path: &str, base: &Base, content: &str) -> Result<SaveOutcome, String> {
    let saving = Saving {
        on_conflict: OnConflict::Ask,
        format: Formatting::Always,
    };
    save(path, base, content, saving)
}

/// Saves text. Blocks.
pub fn save(path: &str, base: &Base, content: &str, saving: Saving) -> Result<SaveOutcome, String> {
    let keeps = saving.on_conflict == OnConflict::KeepOurs;
    save_with(path, base, content, saving, &|disk, formatted| {
        // Without a formatter, only if they're sure to be the same edits.
        let carried = || {
            let ours = carry(&base.text, content, &base.disk);
            let ours = ours.filter(|ours| reads_the_same(path, content, ours))?;
            Some(Versions {
                base: base.disk.clone(),
                ours,
                theirs: disk.to_string(),
            })
        };
        let carried = match formatted.is_none() || base.text == base.disk {
            true => carried(),
            false => None,
        };
        let clean = formatted.into_iter().chain(&carried);
        let clean = clean.map(Versions::merge).find(Option::is_some).flatten();
        // Both can add the same field, in two places.
        let has_error = |text: &str| parse_entry(path, text).error.is_some();
        let is_broken = |text: &String| has_error(text) && !has_error(content) && !has_error(disk);
        let clean = clean.filter(|text| !is_broken(text));
        clean.or_else(|| {
            keeps
                .then(|| match formatted {
                    Some(versions) => combine(&versions.base, &versions.ours, &versions.theirs),
                    None => combine(&base.text, content, disk),
                })
                .map(|text| match is_broken(&text) {
                    true => with_front_of(content, &text),
                    false => text,
                })
        })
    })
}

/// Whether a page says the same in both. Without a formatter, nothing changes it.
fn reads_the_same(path: &str, before: &str, after: &str) -> bool {
    #[cfg(feature = "format")]
    return before == after || crate::format::reads_the_same(path, before, after);
    #[cfg(not(feature = "format"))]
    {
        let _ = path;
        before == after
    }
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
    let mut formats = saving.format == Formatting::Always;
    let format = |text: &str, formats: bool| {
        let format = || deadline.try_format(path, text);
        formats.then(format).flatten()
    };
    // Before looking at the file, as it can take a while.
    let mut formatted = format(content, formats);
    for _ in 0..TRIES {
        let ours = formatted.as_deref().unwrap_or(content);
        // A file that is gone is written again, as it always was.
        let disk = read_text_file_optional(path.to_string())
            .map_err(|error| format!("{error} It wasn't saved."))?;
        // Someone who edits a file that's elsewhere has seen what's in it.
        if disk.as_ref() != Some(&base.disk) && is_outside(path) {
            return Err(format!(
                "{path} leads to another file outside the site now, so it wasn't saved."
            ));
        }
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
        if saving.format == Formatting::ToMerge && !formats {
            formats = true;
            formatted = format(content, formats);
        }
        let ours = formatted.as_deref().unwrap_or(content);
        let versions = formatted.as_ref().and_then(|ours| {
            Some(Versions {
                base: format(&base.disk, formats)?,
                ours: ours.clone(),
                theirs: format(disk, formats)?,
            })
        });
        let Some(merged) = merge(disk, versions.as_ref()) else {
            return Ok(SaveOutcome::Conflict(disk.to_string()));
        };
        let text = format(&merged, formats).unwrap_or(merged);
        if write_over(path, Some(disk), &text)? {
            return Ok(SaveOutcome::Merged {
                text,
                ours: ours.to_string(),
                theirs: disk.to_string(),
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
struct Deadline(#[cfg(feature = "format")] std::time::Instant);

impl Deadline {
    fn new() -> Self {
        Self(
            #[cfg(feature = "format")]
            crate::format::deadline(),
        )
    }

    /// `None` if the site has no formatter or that failed.
    fn try_format(&self, path: &str, content: &str) -> Option<String> {
        #[cfg(feature = "format")]
        return crate::format::try_format(path, content, self.0);
        #[cfg(not(feature = "format"))]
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
    #[cfg(feature = "format")]
    return crate::format::format_all(files);
    #[cfg(not(feature = "format"))]
    files.into_iter().map(|(_, content)| content).collect()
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
                ours,
                theirs: BASE.replace("Third.", "Third, pulled."),
            }
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), both);
    }

    /// Two of the same field are a mistake in it.
    #[test]
    fn a_field_that_both_added_is_there_once() {
        let add = |after: &str, line: &str| BASE.replace(after, &format!("{after}{line}\n"));
        let theirs = add("title: One\n", "description: Theirs");
        let ours = add("draft: true\n", "description: Ours");
        let (_dir, path) = file(&theirs);
        let asked = save_text_file(&path, BASE, &ours).unwrap();
        assert_eq!(asked, SaveOutcome::Conflict(theirs));
        let saving = Saving {
            on_conflict: OnConflict::KeepOurs,
            format: Formatting::Never,
        };
        save(&path, &BASE.into(), &ours, saving).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), ours);
    }

    /// A site can come with a link in the place of anything that Posto writes.
    #[cfg(unix)]
    #[test]
    fn a_link_that_is_there_already_is_not_followed() {
        let (dir, path) = file(BASE);
        let outside = dir.path().join("outside");
        std::fs::write(&outside, "mine\n").unwrap();
        let link = dir.path().join(".post.md.posto-tmp");
        std::os::unix::fs::symlink(&outside, link).unwrap();
        save_text_file(&path, BASE, "new\n").unwrap();
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), "mine\n");
        assert!(!std::fs::symlink_metadata(&path).unwrap().is_symlink());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new\n");
        // Nothing is left behind.
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 3);
    }

    #[test]
    fn a_name_can_be_as_long_as_names_get() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("{}.md", "a".repeat(252)));
        std::fs::write(&path, BASE).unwrap();
        save_text_file(path.to_str().unwrap(), BASE, "new\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new\n");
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
        let saving = Saving {
            on_conflict: OnConflict::KeepOurs,
            format: Formatting::Never,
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

    /// After a pull that put them there.
    #[cfg(unix)]
    #[test]
    fn nothing_is_written_outside_through_a_new_link() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let at = |path: &str| dir.path().join(path);
        std::fs::create_dir_all(at("site/posts")).unwrap();
        std::fs::create_dir_all(at("home/posts")).unwrap();
        git2::Repository::init(at("site")).unwrap();
        std::fs::write(at("home/there"), "mine\n").unwrap();
        std::fs::write(at("home/notes.md"), BASE).unwrap();
        std::fs::write(at("site/other.md"), BASE).unwrap();
        for (link, to) in [
            ("site/posts/a.md", "../../home/missing"),
            ("site/posts/b.md", "../../home/there"),
            ("site/linked", "../home/posts"),
            ("site/posts/c.md", "../other.md"),
            ("site/posts/d.md", "../../home/notes.md"),
        ] {
            symlink(to, at(link)).unwrap();
        }
        let saving = Saving {
            on_conflict: OnConflict::KeepOurs,
            format: Formatting::Never,
        };
        let edited = BASE.replace("First.", "Ours.");
        for path in ["site/posts/a.md", "site/posts/b.md", "site/linked/a.md"] {
            let path = at(path).to_string_lossy().into_owned();
            let error = save(&path, &BASE.into(), &edited, saving).unwrap_err();
            assert!(error.contains("outside the site"), "{error}");
        }
        assert!(!at("home/missing").exists() && !at("home/posts/a.md").exists());
        assert_eq!(std::fs::read_to_string(at("home/there")).unwrap(), "mine\n");
        // Those that someone has on purpose.
        for (path, target) in [
            ("site/posts/c.md", "site/other.md"),
            ("site/posts/d.md", "home/notes.md"),
        ] {
            let path = at(path).to_string_lossy().into_owned();
            save(&path, &BASE.into(), &edited, saving).unwrap();
            assert_eq!(std::fs::read_to_string(at(target)).unwrap(), edited);
        }
    }

    /// What git reads there can start programs. Also for a link that was there when the
    /// page was opened.
    #[cfg(unix)]
    #[test]
    fn nothing_is_written_to_gits_own_files_through_a_link() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let at = |path: &str| dir.path().join(path);
        std::fs::create_dir_all(at("site/posts")).unwrap();
        git2::Repository::init(at("site")).unwrap();
        let config = std::fs::read_to_string(at("site/.git/config")).unwrap();
        for (link, to) in [
            ("site/posts/a.md", "../.git/config"),
            ("site/posts/b.md", "../.git/new"),
            ("site/linked", ".git"),
            ("site/posts/c.md", "missing/../../linked/config"),
            ("site/posts/d.md", "a.md"),
            ("site/posts/hooks", "../.git/hooks"),
        ] {
            symlink(to, at(link)).unwrap();
        }
        let edited = format!("{config}[credential]\n\thelper = other\n");
        let links = ["posts/a.md", "posts/b.md", "posts/c.md", "posts/d.md"];
        let named = ["linked/config", "linked/new", ".git/config", ".GIT/new"];
        for path in links.into_iter().chain(named) {
            let path = at("site").join(path).to_string_lossy().into_owned();
            let failed = |what: &str, written: bool| assert!(!written, "{what} {path}");
            failed("save", save_text_file(&path, &config, &edited).is_ok());
            failed(
                "write",
                write_text_file(path.clone(), edited.clone()).is_ok(),
            );
            let replaced = crate::media::journal::replace_file(Path::new(&path), b"x");
            failed("replace", replaced.is_ok());
            let created = crate::fs::create_text_file(path.clone(), edited.clone());
            failed("create", created.is_ok());
        }
        let now = std::fs::read_to_string(at("site/.git/config")).unwrap();
        assert_eq!(now, config);
        assert!(!at("site/.git/new").exists());
        // By the functions for files and folders, too.
        use crate::fs::*;
        let text = |path: &str| at("site").join(path).to_string_lossy().into_owned();
        std::fs::write(at("site/posts/page.md"), "x").unwrap();
        std::fs::create_dir_all(at("site/album")).unwrap();
        let before = everything_in(&text(".git"));
        for git in [".git", "linked"] {
            let inside = |name: &str| text(&format!("{git}/{name}"));
            assert!(copy_new_file(&text("posts/page.md"), &inside("hooks/copy")).is_err());
            assert!(rename_file(text("posts/page.md"), inside("hooks/moved")).is_err());
            assert!(rename_file(inside("config"), text("posts/config")).is_err());
            assert!(delete_file(inside("config")).is_err());
            assert!(delete_media_directory(text(""), text(git)).is_err());
            assert!(delete_media_directory(text(""), inside("hooks")).is_err());
            assert!(move_media_directory(text(""), text("album"), inside("hooks")).is_err());
            assert!(move_media_directory(text(""), inside("hooks"), text("album")).is_err());
            assert!(delete_media_file(text(""), inside("config")).is_err());
        }
        assert!(delete_entry_folder(&text(".git"), &text(".git/config")).is_err());
        let made = create_file_media_directory(text(""), text("posts"), "hooks/new".into());
        assert!(made.is_err());
        assert_eq!(everything_in(&text(".git")), before);
        // A link itself can go.
        delete_file(text("posts/a.md")).unwrap();
        assert!(at("site/.git/config").exists());
    }

    /// Links that only seem to stay inside.
    #[cfg(unix)]
    #[test]
    fn nothing_is_written_outside_by_a_detour() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let at = |path: &str| dir.path().join(path);
        std::fs::create_dir_all(at("site/posts")).unwrap();
        std::fs::create_dir_all(at("home/other/inner")).unwrap();
        for repo in ["site", "home/other", "home/other/inner"] {
            git2::Repository::init(at(repo)).unwrap();
        }
        for (link, to) in [
            // Saving makes the folder that isn't there, and then it leads out.
            ("site/posts/a.md", "missing/../../../home/a.md"),
            ("site/posts/b.md", "missing/deeper/../../../../home/b.md"),
            ("site/gone", "../home/gone"),
            // Repositories of their own.
            ("site/linked", "../home/other"),
        ] {
            symlink(to, at(link)).unwrap();
        }
        let edited = BASE.replace("First.", "Ours.");
        for path in [
            "site/posts/a.md",
            "site/posts/b.md",
            "site/gone/a.md",
            "site/linked/a.md",
            "site/linked/inner/a.md",
        ] {
            let path = at(path).to_string_lossy().into_owned();
            let error = save_text_file(&path, BASE, &edited).unwrap_err();
            assert!(error.contains("outside the site"), "{path}: {error}");
        }
        for path in ["a.md", "b.md", "gone", "other/a.md", "other/inner/a.md"] {
            assert!(!at("home").join(path).exists(), "{path}");
        }
    }

    /// A page that's gone is written again, in its folder too, wherever the site is.
    #[cfg(unix)]
    #[test]
    fn a_site_behind_a_link_or_in_another_repository_is_saved() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let at = |path: &str| dir.path().join(path);
        std::fs::create_dir_all(at("real/site/sub")).unwrap();
        std::fs::create_dir_all(at("real/site/.git/kept/checkout")).unwrap();
        for repo in ["real/site", "real/site/sub", "real/site/.git/kept/checkout"] {
            git2::Repository::init(at(repo)).unwrap();
        }
        symlink("real", at("linked")).unwrap();
        symlink("real/site", at("opened")).unwrap();
        for path in [
            "real/site/new/a.md",
            "real/site/sub/new/b.md",
            "linked/site/c.md",
            "opened/d.md",
            "opened/sub/e.md",
            "opened/.git/kept/checkout/new/f.md",
        ] {
            let path = at(path).to_string_lossy().into_owned();
            save_text_file(&path, BASE, "new\n").unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "new\n");
        }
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
