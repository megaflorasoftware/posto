//! Paths as text with `/`, as they are in a site's settings and globs. None of
//! these look at the disk.

/// `path` below `folder`, both relative to the same place. Everything is below
/// the empty folder.
pub(crate) fn below<'a>(folder: &str, path: &'a str) -> Option<&'a str> {
    match folder.trim_end_matches('/') {
        "" => Some(path),
        folder => path.strip_prefix(folder)?.strip_prefix('/'),
    }
}

pub(crate) fn joined(folder: &str, path: &str) -> String {
    match (folder.trim_end_matches('/'), path) {
        ("", path) => path.to_string(),
        (folder, "") => folder.to_string(),
        (folder, path) => format!("{folder}/{path}"),
    }
}

/// The last part of a path.
pub(crate) fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub(crate) fn folder_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

/// A file's name without its extension.
pub(crate) fn stem(path: &str) -> &str {
    let name = name_of(path);
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

pub(crate) fn extension(path: &str) -> Option<&str> {
    let (_, extension) = name_of(path).rsplit_once('.')?;
    Some(extension)
}

/// A path as a glob that only matches itself.
pub(crate) fn literal(path: &str) -> String {
    let mut glob = String::with_capacity(path.len());
    for char in path.chars() {
        if "\\*?[]{}()!+@|".contains(char) {
            glob.push('\\');
        }
        glob.push(char);
    }
    glob
}

/// A name for people: `blog-posts` as `Blog posts`.
pub(crate) fn capitalized(name: &str) -> String {
    let words = name.replace(['-', '_'], " ");
    let mut chars = words.trim().chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => name.to_string(),
    }
}
