//! Path helpers that accept either separator, so Windows paths from the
//! backend compare and split like the forward-slash paths the rest of the
//! app uses. And where a path is once a file or folder has moved.

use posto_core::FileEntry;
use std::collections::BTreeMap;

/// Backslashes become forward slashes.
pub fn normalize_file_path(path: &str) -> String {
    path.replace('\\', "/")
}

/// The last segment, ignoring trailing slashes.
pub fn file_path_basename(path: &str) -> String {
    let normalized = normalize_file_path(path);
    let trimmed = normalized.trim_end_matches('/');
    let start = trimmed.rfind('/').map_or(0, |separator| separator + 1);
    trimmed[start..].to_string()
}

/// Everything before the last segment: `/` for a file at the root and empty
/// for a bare name.
pub fn file_path_dirname(path: &str) -> String {
    let normalized = normalize_file_path(path);
    let trimmed = normalized.trim_end_matches('/');
    match trimmed.rfind('/') {
        None => String::new(),
        Some(0) => "/".to_string(),
        Some(separator) => trimmed[..separator].to_string(),
    }
}

/// Where `path` is after a file or folder moved, if it's that or in it.
pub fn moved_path(path: &str, from: &str, to: &str) -> Option<String> {
    let below = path.strip_prefix(from)?;
    (below.is_empty() || below.starts_with('/')).then(|| format!("{to}{below}"))
}

/// Whether `path` is this file or folder, or in it.
pub fn is_at_or_below(path: &str, folder: &str) -> bool {
    moved_path(path, folder, folder).is_some()
}

/// [`moved_path`] for an entry's key: its path, and for one of several in a
/// document what tells it apart.
pub fn moved_key(key: &str, path: &str, moved: &str) -> Option<String> {
    let entry = key.strip_prefix(path)?;
    (entry.is_empty() || entry.starts_with('#')).then(|| format!("{moved}{entry}"))
}

/// Has a sidebar entry follow a move. Returns whether it did.
pub fn move_entry(file: &mut FileEntry, from: &str, to: &str) -> bool {
    let Some(path) = moved_path(&file.path, from, to) else {
        return false;
    };
    if file.name == file_path_basename(&file.path) {
        file.name = file_path_basename(&path);
    }
    if let Some(key) = &mut file.key {
        *key = moved_key(key, &file.path, &path).unwrap_or_else(|| path.clone());
    }
    if let Some(folder) = &mut file.folder {
        *folder = moved_path(folder, from, to).unwrap_or_else(|| file_path_dirname(&path));
    }
    file.path = path;
    true
}

/// Files by name for a question: all of them if they're few, and otherwise a
/// folder with how many are in it.
pub fn names_for_question(files: &[String]) -> String {
    const FEW: usize = 6;
    if files.len() <= FEW {
        return files.join(", ");
    }
    let mut parts: BTreeMap<&str, usize> = BTreeMap::new();
    for file in files {
        let part = file.split_inclusive('/').next().unwrap_or(file);
        *parts.entry(part).or_default() += 1;
    }
    let shown: Vec<_> = parts
        .iter()
        .take(2 * FEW)
        .map(|(part, count)| match part.strip_suffix('/') {
            Some(folder) if *count == 1 => format!("{folder} (1 file)"),
            Some(folder) => format!("{folder} ({count} files)"),
            None => part.to_string(),
        })
        .collect();
    match parts.len() - shown.len() {
        0 => shown.join(", "),
        more => format!("{} and {more} more", shown.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_in_a_folder_moves_with_it() {
        let moved = |path| moved_path(path, "/s/trip", "/s/tour");
        assert_eq!(moved("/s/trip/a.md").as_deref(), Some("/s/tour/a.md"));
        assert_eq!(moved("/s/trip").as_deref(), Some("/s/tour"));
        assert_eq!(moved("/s/trips/a.md"), None);
        let mut file = FileEntry {
            name: "Ada".into(),
            path: "/s/trip/people.yml".into(),
            key: Some("/s/trip/people.yml#people:0".into()),
            folder: Some("/s/trip".into()),
            ..FileEntry::default()
        };
        assert!(move_entry(&mut file, "/s/trip", "/s/tour"));
        assert_eq!(file.name, "Ada");
        assert_eq!(file.key.as_deref(), Some("/s/tour/people.yml#people:0"));
        assert_eq!(file.folder.as_deref(), Some("/s/tour"));
        assert!(!move_entry(&mut file, "/s/trip", "/s/tour"));
    }

    #[test]
    fn many_files_are_named_by_their_folders() {
        let files = |names: &[&str]| names.iter().map(|name| name.to_string()).collect();
        let few: Vec<String> = files(&["a.jpg", "build/b.jpg"]);
        assert_eq!(names_for_question(&few), "a.jpg, build/b.jpg");
        let mut many: Vec<String> = files(&[".draft/a.md", "cover.jpg"]);
        many.extend((0..40).map(|index| format!("build/{index}.jpg")));
        assert_eq!(
            names_for_question(&many),
            ".draft (1 file), build (40 files), cover.jpg"
        );
        let flat: Vec<String> = (10..40).map(|index| format!("{index}.jpg")).collect();
        assert!(names_for_question(&flat).ends_with("21.jpg and 18 more"));
    }

    #[test]
    fn normalizes_native_windows_separators() {
        assert_eq!(
            normalize_file_path("C:\\Projects\\Site\\public"),
            "C:/Projects/Site/public"
        );
    }

    #[test]
    fn finds_basenames_and_parent_directories_for_either_separator() {
        assert_eq!(
            file_path_basename("C:\\Projects\\Site\\public\\hero.png"),
            "hero.png"
        );
        assert_eq!(
            file_path_dirname("C:\\Projects\\Site\\public\\hero.png"),
            "C:/Projects/Site/public"
        );
        assert_eq!(file_path_basename("/site/public/images/"), "images");
        assert_eq!(file_path_dirname("/site/public/images/"), "/site/public");
        assert_eq!(file_path_dirname("/post.md"), "/");
        assert_eq!(file_path_dirname("post.md"), "");
    }
}
