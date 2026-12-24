//! Path spelling shared by the media modules (`packages/editor/src/filePaths.ts`
//! and the small `normalize`/`relative`/`dirname` helpers the components
//! repeat). Paths are strings because the TypeScript compares them as text.

/// Forward slashes only.
pub fn normalize_file_path(path: &str) -> String {
    path.replace('\\', "/")
}

/// Forward slashes and no trailing slash.
pub fn normalize_directory(path: &str) -> String {
    normalize_file_path(path).trim_end_matches('/').to_string()
}

pub fn file_path_basename(path: &str) -> String {
    let normalized = normalize_directory(path);
    match normalized.rfind('/') {
        Some(index) => normalized[index + 1..].to_string(),
        None => normalized,
    }
}

pub fn file_path_dirname(path: &str) -> String {
    let normalized = normalize_directory(path);
    match normalized.rfind('/') {
        None => String::new(),
        Some(0) => "/".to_string(),
        Some(index) => normalized[..index].to_string(),
    }
}

/// `path.slice(0, path.lastIndexOf("/"))`: everything before the last slash,
/// or the whole path minus its last character when there is none, as
/// JavaScript's `slice(0, -1)` would give.
pub fn slice_dirname(path: &str) -> String {
    match path.rfind('/') {
        Some(index) => path[..index].to_string(),
        None => {
            let mut chars = path.chars();
            chars.next_back();
            chars.as_str().to_string()
        }
    }
}

/// The last segment after a slash.
pub fn slice_basename(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_string()
}

/// `path` relative to `root` ("" when equal), or `None` outside it.
pub fn relative_to(root: &str, path: &str) -> Option<String> {
    let base = normalize_directory(root);
    let target = normalize_directory(path);
    if target == base {
        return Some(String::new());
    }
    target.strip_prefix(&format!("{base}/")).map(str::to_string)
}

/// The parent of a root-relative folder ("" at the top).
pub fn parent_folder(path: &str) -> String {
    path.rfind('/')
        .map_or(String::new(), |index| path[..index].to_string())
}

/// `[a, b].filter(Boolean).join("/")`.
pub fn join_present(parts: &[&str]) -> String {
    parts
        .iter()
        .filter(|part| !part.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join("/")
}

/// The lowercase extension after the last dot of the file name, or "".
pub fn extension_of(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    name.rfind('.')
        .map_or(String::new(), |dot| name[dot + 1..].to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_typescript_helpers() {
        assert_eq!(file_path_basename("a\\b/c.jpg/"), "c.jpg");
        assert_eq!(file_path_dirname("/a/b.jpg"), "/a");
        assert_eq!(file_path_dirname("/b.jpg"), "/");
        assert_eq!(file_path_dirname("b.jpg"), "");
        assert_eq!(relative_to("/root/", "/root/a/b"), Some("a/b".to_string()));
        assert_eq!(relative_to("/root", "/root"), Some(String::new()));
        assert_eq!(relative_to("/root", "/rooted/a"), None);
        assert_eq!(parent_folder("a/b/c"), "a/b");
        assert_eq!(parent_folder("a"), "");
        assert_eq!(join_present(&["/m", "", "x"]), "/m/x");
        assert_eq!(extension_of("/a/B.JPG"), "jpg");
        assert_eq!(extension_of("/a/noext"), "");
    }
}
