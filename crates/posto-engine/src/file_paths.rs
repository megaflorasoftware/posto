//! Path helpers that accept either separator, so Windows paths from the
//! backend compare and split like the forward-slash paths the rest of the
//! app uses.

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

#[cfg(test)]
mod tests {
    use super::*;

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
