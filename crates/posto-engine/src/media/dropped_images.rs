//! Which dropped files are images, and which library folder a drop landed on
//! (`packages/editor/src/droppedImages.ts`).

use super::paths::normalize_directory;
use regex::Regex;
use std::sync::LazyLock;

static DROPPED_IMAGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\.(?:avif|gif|hei[cf]|jpe?g|png|svg|tiff?|webp)$").expect("image pattern")
});

pub fn dropped_image_paths(paths: &[String]) -> Vec<String> {
    paths
        .iter()
        .filter(|path| DROPPED_IMAGE.is_match(path))
        .cloned()
        .collect()
}

/// A folder to fall back on when the pointer isn't over a folder card, such
/// as the folder a library browser is showing, with whether the pointer is
/// inside its area.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectoryDropFallback {
    pub directory: String,
    pub contains_pointer: bool,
}

/// The library folder a file drop targets. The UI hit-tests the pointer and
/// passes the folder card under it (`hovered_directory`, the card's
/// `data-media-directory-path` in the TypeScript); `None` without a pointer or
/// any image among the paths, or when the drop is outside `media_root`.
pub fn dropped_image_directory(
    paths: &[String],
    has_pointer: bool,
    media_root: &str,
    hovered_directory: Option<&str>,
    fallback: Option<&DirectoryDropFallback>,
) -> Option<String> {
    if !has_pointer || dropped_image_paths(paths).is_empty() {
        return None;
    }
    let root = normalize_directory(media_root);
    let inside = |directory: &str| directory == root || directory.starts_with(&format!("{root}/"));
    if let Some(directory) = hovered_directory.filter(|directory| !directory.is_empty()) {
        if inside(directory) {
            return Some(directory.to_string());
        }
    }
    let fallback = fallback?;
    let directory = normalize_directory(&fallback.directory);
    (!directory.is_empty() && inside(&directory) && fallback.contains_pointer).then_some(directory)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn keeps_only_images() {
        assert_eq!(
            dropped_image_paths(&paths(&["/a/b.JPG", "/a/c.txt", "/a/d.tiff", "/a/e.jpeg"])),
            paths(&["/a/b.JPG", "/a/d.tiff", "/a/e.jpeg"])
        );
    }

    #[test]
    fn picks_the_hovered_folder_then_the_fallback() {
        let images = paths(&["/x/photo.png"]);
        let root = "/site/public/";
        assert_eq!(
            dropped_image_directory(&images, true, root, Some("/site/public/trips"), None)
                .as_deref(),
            Some("/site/public/trips")
        );
        let fallback = DirectoryDropFallback {
            directory: "/site/public/a\\".to_string(),
            contains_pointer: true,
        };
        assert_eq!(
            dropped_image_directory(&images, true, root, Some("/elsewhere"), Some(&fallback))
                .as_deref(),
            Some("/site/public/a")
        );
        let outside = DirectoryDropFallback {
            contains_pointer: false,
            ..fallback.clone()
        };
        assert_eq!(
            dropped_image_directory(&images, true, root, None, Some(&outside)),
            None
        );
        assert_eq!(
            dropped_image_directory(&images, false, root, Some(root), None),
            None
        );
        assert_eq!(
            dropped_image_directory(&paths(&["/a.txt"]), true, root, Some(root), None),
            None
        );
    }
}
