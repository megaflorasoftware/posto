//! Listing the files of `public` and the images of `src`, and importing into
//! `public` (`hooks/usePublicMediaFiles.ts`).

use posto_backend::fs::PublicMediaImportRequest;
use posto_backend::Backend;
use posto_core::FileEntry;
use posto_richtext::markdown::media::{media_kind, MediaKind};

/// Extensions of text files, which `public` also holds but the media browser
/// leaves out.
const TEXT_EXTENSIONS: &[&str] = &[
    "astro", "bash", "c", "cjs", "conf", "config", "cpp", "cs", "css", "csv", "env", "fish", "go",
    "gql", "graphql", "h", "hpp", "htm", "html", "ini", "java", "js", "json", "json5", "jsx", "kt",
    "kts", "less", "liquid", "lock", "log", "markdown", "md", "mdx", "mjs", "mustache", "njk",
    "php", "pug", "py", "rb", "rs", "sass", "scss", "sh", "sql", "svelte", "swift", "toml", "ts",
    "tsv", "tsx", "txt", "vue", "xml", "yaml", "yml", "zsh",
];

fn extension(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or("");
    name.rfind('.')
        .map_or(String::new(), |index| name[index + 1..].to_lowercase())
}

/// Media in `public` is any file with an extension that isn't text.
pub fn is_public_media_file(path: &str) -> bool {
    let extension = extension(path);
    !extension.is_empty() && !TEXT_EXTENSIONS.contains(&extension.as_str())
}

/// Folders under `root` holding one of `files`, at any depth, sorted.
pub fn directories_containing_files(root: &str, files: &[FileEntry]) -> Vec<String> {
    let normalized = root.replace('\\', "/");
    let normalized = normalized.trim_end_matches('/');
    let prefix = format!("{normalized}/");
    let mut directories = std::collections::BTreeSet::new();
    for file in files {
        let path = file.path.replace('\\', "/");
        let mut directory = path[..path.rfind('/').unwrap_or(0)].to_string();
        while directory.starts_with(&prefix) {
            directories.insert(directory.clone());
            directory.truncate(directory.rfind('/').unwrap_or(0));
        }
    }
    directories.into_iter().collect()
}

/// The browsable files of a media folder, and its folders.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MediaDirectoryFiles {
    pub directory_root: String,
    pub files: Vec<FileEntry>,
    pub directories: Vec<String>,
}

fn list(
    directory_root: String,
    accepts: impl Fn(&str) -> bool,
    image_directories_only: bool,
) -> Result<MediaDirectoryFiles, String> {
    let Some(listed) =
        posto_backend::fs::list_dir_files_optional(directory_root.clone(), Vec::new())?
    else {
        return Ok(MediaDirectoryFiles {
            directory_root,
            ..MediaDirectoryFiles::default()
        });
    };
    let files: Vec<FileEntry> = listed
        .into_iter()
        .filter(|file| accepts(&file.path))
        .collect();
    let directories = if image_directories_only {
        directories_containing_files(&directory_root, &files)
    } else {
        posto_backend::fs::list_directories(directory_root.clone())?
    };
    Ok(MediaDirectoryFiles {
        directory_root,
        files,
        directories,
    })
}

/// Media in `<root>/public`, and every folder there.
pub fn public_media_files(root: &str) -> Result<MediaDirectoryFiles, String> {
    list(format!("{root}/public"), is_public_media_file, false)
}

/// Astro source images, browsable as a generic, read-only image library.
/// Folders without an image anywhere below them are left out.
pub fn source_image_files(root: &str) -> Result<MediaDirectoryFiles, String> {
    list(
        format!("{root}/src"),
        |path| media_kind(path) == MediaKind::Image,
        true,
    )
}

/// Imports chosen files into `public/<directory>`, keeping only media. Returns
/// the new paths, calling `on_imported` as each lands; stops at the first
/// failure.
pub fn import_public_media(
    backend: &Backend,
    repository_root: &str,
    directory: &str,
    selected: &[String],
    on_imported: &mut dyn FnMut(&str),
) -> Result<Vec<String>, String> {
    let sources: Vec<&String> = selected
        .iter()
        .filter(|path| is_public_media_file(path))
        .collect();
    if !selected.is_empty() && sources.is_empty() {
        return Err("Choose non-text media files to import into public.".to_string());
    }
    let mut imported = Vec::new();
    for source in sources {
        let path = posto_backend::fs::import_public_media_file(
            backend,
            PublicMediaImportRequest {
                repository_root: repository_root.to_string(),
                source_file_path: source.clone(),
                directory: directory.to_string(),
            },
        )?;
        on_imported(&path);
        imported.push(path);
    }
    Ok(imported)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_is_anything_but_text() {
        assert!(is_public_media_file("/site/public/a.PDF"));
        assert!(is_public_media_file("/site/public/font.woff2"));
        assert!(!is_public_media_file("/site/public/robots.txt"));
        assert!(!is_public_media_file("/site/public/CNAME"));
        assert!(!is_public_media_file("/site/public/data.JSON"));
    }

    #[test]
    fn lists_every_folder_above_a_file() {
        let file = |path: &str| FileEntry {
            name: path.rsplit('/').next().unwrap_or("").to_string(),
            path: path.to_string(),
            ..FileEntry::default()
        };
        assert_eq!(
            directories_containing_files(
                "/site/src/",
                &[
                    file("/site/src/a/b/c.png"),
                    file("/site/src/d.png"),
                    file("/site/src/a/e.png")
                ]
            ),
            ["/site/src/a", "/site/src/a/b"]
        );
    }
}
