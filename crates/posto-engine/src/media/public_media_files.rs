//! The site's folders of static files and of images that aren't a library, and
//! importing into them.

use posto_backend::fs::FileMediaImportRequest;
use posto_backend::Backend;
use posto_core::frontmatter::can_have_frontmatter;
use posto_core::project::layout::{SourceFolder, StaticFolder};
use posto_core::{FileEntry, SiteConfig};
use posto_richtext::markdown::media::{media_kind, MediaKind};
use serde::Serialize;

/// Extensions of text files, which static folders also hold but the media
/// browser leaves out.
const TEXT_EXTENSIONS: &[&str] = &[
    "astro", "bash", "c", "cjs", "conf", "config", "cpp", "cs", "css", "csv", "env", "fish", "go",
    "gql", "graphql", "h", "hpp", "htm", "html", "ini", "java", "js", "json", "json5", "jsx", "kt",
    "kts", "less", "liquid", "lock", "log", "markdown", "md", "mdx", "mjs", "mustache", "njk",
    "php", "pug", "py", "rb", "rs", "sass", "scss", "sh", "sql", "svelte", "swift", "toml", "ts",
    "tsv", "tsx", "txt", "vue", "webc", "xml", "yaml", "yml", "zsh",
];

fn extension(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or("");
    name.rfind('.')
        .map_or(String::new(), |index| name[index + 1..].to_lowercase())
}

/// Media in a static folder is any file with an extension that isn't text.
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
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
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

/// A folder of media that isn't in a library.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum MediaFolder {
    /// Any file in a folder that the site serves as it is.
    Static(StaticFolder),
    /// The images in a folder that the site is built from.
    Source(SourceFolder),
    /// The files of one page, beside its own in this folder of the site.
    Page(String),
}

impl MediaFolder {
    /// The site's, in the order they're offered. New files go in the first
    /// static one.
    pub fn of_site(config: &SiteConfig) -> Vec<Self> {
        let sources = config.layout.source_folders.iter().cloned();
        let served = config.layout.static_folders.iter().enumerate();
        // Those of code and fonts have no media to choose from.
        let served = served.filter(|(index, folder)| {
            let name = folder.path.rsplit('/').next().unwrap_or_default();
            *index == 0 || !["css", "js", "styles", "scripts"].contains(&name)
        });
        sources
            .map(Self::Source)
            .chain(served.map(|(_, folder)| Self::Static(folder.clone())))
            .collect()
    }

    /// The one of the page at `document`, when it has its own.
    pub fn of_page(root: &str, config: &SiteConfig, document: &str) -> Option<Self> {
        config.layout.page_folder(root, document).map(Self::Page)
    }

    /// Relative to the site.
    pub fn path(&self) -> &str {
        match self {
            Self::Static(folder) => &folder.path,
            Self::Source(folder) => &folder.path,
            Self::Page(path) => path,
        }
    }

    pub fn root(&self, site: &str) -> String {
        match self.path() {
            "" => site.to_string(),
            path => format!("{site}/{path}"),
        }
    }

    pub fn label(&self) -> &str {
        match self {
            Self::Static(folder) => folder.label(),
            Self::Source(folder) => &folder.path,
            Self::Page(_) => "this page",
        }
    }

    /// Why files in it aren't on the site, if they aren't.
    pub fn unserved(&self) -> Option<&str> {
        match self {
            Self::Static(folder) => folder.unserved.as_deref(),
            _ => None,
        }
    }

    /// Whether its files can be added to, moved and deleted.
    pub fn is_editable(&self) -> bool {
        !matches!(self, Self::Source(_))
    }

    /// Whether there's any media directly in it.
    pub fn has_media(&self, site: &str) -> bool {
        let entries = std::fs::read_dir(self.root(site)).into_iter().flatten();
        entries
            .flatten()
            .any(|entry| is_public_media_file(&entry.file_name().to_string_lossy()))
    }

    /// Its media, and the folders to show. Blocks.
    pub fn list(&self, site: &str) -> Result<MediaDirectoryFiles, String> {
        let root = self.root(site);
        let relative = |path: &str| {
            let path = path.strip_prefix(site).unwrap_or(path);
            path.trim_start_matches('/').to_string()
        };
        match self {
            Self::Static(folder) => {
                let served = |path: &str| folder.serves(&relative(path));
                let mut listed = list(
                    root,
                    |path| is_public_media_file(path) && served(path),
                    false,
                )?;
                // A folder of pages isn't one of media. An empty one may
                // become that.
                let with_media =
                    directories_containing_files(&listed.directory_root, &listed.files);
                let is_empty = |path: &str| {
                    let mut files = posto_backend::fs::everything_in(path).into_iter();
                    files.all(|file| file.ends_with(".gitkeep") || file.ends_with(".keep"))
                };
                listed
                    .directories
                    .retain(|path| served(path) && (with_media.contains(path) || is_empty(path)));
                Ok(listed)
            }
            // Folders without an image anywhere below them are left out.
            Self::Source(_) => list(root, |path| media_kind(path) == MediaKind::Image, true),
            Self::Page(_) => {
                let mut listed = list(root.clone(), |_| true, true)?;
                // A folder with content is another page's.
                let pages: Vec<String> = listed
                    .files
                    .iter()
                    .filter(|file| can_have_frontmatter(&file.path))
                    .filter_map(|file| Some(format!("{}/", file.path.rsplit_once('/')?.0)))
                    .filter(|folder| *folder != format!("{root}/"))
                    .collect();
                let of_page = |path: &str| !pages.iter().any(|folder| path.starts_with(folder));
                listed
                    .files
                    .retain(|file| is_public_media_file(&file.path) && of_page(&file.path));
                listed.directories = directories_containing_files(&root, &listed.files);
                Ok(listed)
            }
        }
    }
}

/// Imports chosen files into `<media folder>/<directory>`, keeping only media.
/// Returns the new paths, calling `on_imported` as each lands; stops at the
/// first failure.
pub fn import_media_files(
    backend: &Backend,
    site: &str,
    folder: &MediaFolder,
    directory: &str,
    selected: &[String],
    on_imported: &mut dyn FnMut(&str),
) -> Result<Vec<String>, String> {
    let sources: Vec<&String> = selected
        .iter()
        .filter(|path| is_public_media_file(path))
        .collect();
    if !selected.is_empty() && sources.is_empty() {
        return Err("Choose media files to import, not text.".to_string());
    }
    let mut imported = Vec::new();
    for source in sources {
        let path = posto_backend::fs::import_file_media_item(
            backend,
            FileMediaImportRequest {
                repository_root: site.to_string(),
                media_root: folder.root(site),
                source_file_path: source.clone(),
                directory: directory.to_string(),
            },
        )?;
        on_imported(&path);
        imported.push(path);
    }
    Ok(imported)
}

/// Where files go that are dropped on a document without a library to put them
/// in: beside a page that has a folder, or where the site's static images are.
pub fn drop_folder(root: &str, config: &SiteConfig, document: &str) -> (MediaFolder, String) {
    if let Some(folder) = MediaFolder::of_page(root, config, document) {
        return (folder, String::new());
    }
    let folder = config.layout.static_folders.first().cloned();
    let folder = MediaFolder::Static(folder.unwrap_or_default());
    let top = folder.root(root);
    let usual = ["images", "img", "media", "uploads", "photos", "assets"];
    let directory = usual
        .into_iter()
        .find(|name| std::path::Path::new(&format!("{top}/{name}")).is_dir());
    (folder, directory.unwrap_or_default().to_string())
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
