//! Where a site keeps the files its pages show, and the address each is
//! served at, read from the framework's config as far as that can be done
//! without running it.

use crate::js::decode_uri_component;
use crate::media::paths::{normalize_path, relative_media_path};
use crate::paths::below;
use crate::project::folders::is_within;
use crate::schema::matching::{is_named, INDEX};
use crate::types::{MediaEntry, PathKind, ProjectIo};
use serde::{Deserialize, Serialize};

/// A folder whose files the site serves as they are.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StaticFolder {
    /// Relative to the site; empty for the site itself.
    pub path: String,
    /// What its files' addresses start with, before the slash: nothing for a
    /// folder served at the top, or `/img`.
    pub url: String,
    /// Files and folders in it that aren't served, relative to the site.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub except: Vec<String>,
    /// Whether what starts with an underscore isn't served either.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub skips_underscored: bool,
    /// Why its files aren't on the site yet, and what to do about it, for a
    /// folder that the site's config doesn't mention.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unserved: Option<String>,
}

/// A file that the site serves as it is, by itself.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct StaticFile {
    pub path: String,
    pub url: String,
}

/// A folder of images that the framework takes from there when it builds.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SourceFolder {
    pub path: String,
    /// What content calls its files by, before the slash, as with an address.
    /// `None` when it uses their path from the document.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SiteLayout {
    /// New files go in the first, so there always is one. Of two folders with
    /// a file for the same address, the later serves it.
    pub static_folders: Vec<StaticFolder>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<StaticFile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_folders: Vec<SourceFolder>,
    /// What the address of a static file starts with: `/docs` for a site that
    /// isn't at the top of its domain, unless its framework adds that.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub base: String,
    /// Whether what shows the site's documents puts `base` there itself. Then
    /// it's understood in an address, and not written.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub adds_base: bool,
    /// Whether a page that is a folder's `index` has the images in it, and
    /// refers to them by their path from there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub page_files: bool,
    /// Whether a folder's `_index` is the page of the section that the folder
    /// is. Elsewhere it's a name like any other.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub section_pages: bool,
    /// What the site's collections call the files of folders, besides `index`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub index_names: Vec<String>,
}

impl Default for SiteLayout {
    fn default() -> Self {
        Self::of(vec![StaticFolder::at_top("public")])
    }
}

impl StaticFolder {
    pub fn at_top(path: &str) -> Self {
        Self {
            path: path.to_string(),
            ..Self::default()
        }
    }

    pub(crate) fn at(path: &str, url: &str) -> Self {
        Self {
            path: path.to_string(),
            url: mounted_at(url),
            ..Self::default()
        }
    }

    /// Whether it serves the file or folder at `path`, relative to the site.
    pub fn serves(&self, path: &str) -> bool {
        let Some(inner) = below(&self.path, path) else {
            return false;
        };
        let hidden =
            |name: &str| name.starts_with('.') || (self.skips_underscored && name.starts_with('_'));
        !inner.split('/').any(hidden) && !self.except.iter().any(|folder| is_within(path, folder))
    }

    /// What to call it.
    pub fn label(&self) -> &str {
        match self.path.as_str() {
            "" => "site",
            path => path,
        }
    }
}

/// `/img` for `img`, `/img/` and `./img`, and nothing for the top.
pub(crate) fn mounted_at(url: &str) -> String {
    match normalize_path(url).trim_matches('/') {
        "" => String::new(),
        url => format!("/{url}"),
    }
}

/// `encodeURIComponent`, plus `!'()*`, which it leaves alone and Markdown
/// doesn't.
pub fn encode_path_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Escapes a path for use in an address, leaving its slashes.
pub fn encode_path(path: &str) -> String {
    let encoded: Vec<_> = path.split('/').map(encode_path_segment).collect();
    encoded.join("/")
}

/// `path` relative to the site at `root`. Windows ignores case.
fn relative_to_site<'a>(root: &str, path: &'a str) -> Option<&'a str> {
    let bytes = root.as_bytes();
    let drive = bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && &bytes[1..3] == b":/";
    let start = path.get(..root.len())?;
    let same = match drive || root.starts_with("//") {
        true => start.eq_ignore_ascii_case(root),
        false => start == root,
    };
    same.then(|| path[root.len()..].strip_prefix('/'))?
}

impl SiteLayout {
    pub(crate) fn of(static_folders: Vec<StaticFolder>) -> Self {
        Self {
            static_folders,
            files: Vec::new(),
            source_folders: Vec::new(),
            base: String::new(),
            adds_base: false,
            page_files: false,
            section_pages: false,
            index_names: Vec::new(),
        }
    }

    /// The folder that serves the file at `path`, relative to the site.
    pub fn static_folder(&self, path: &str) -> Option<&StaticFolder> {
        let serving = self
            .static_folders
            .iter()
            .filter(|folder| folder.serves(path));
        serving.max_by_key(|folder| folder.path.len())
    }

    /// The address a page uses for a file of the site at `root`, escaped.
    /// `None` when the site doesn't serve it as it is.
    pub fn url_of(&self, root: &str, file: &str) -> Option<String> {
        let (root, file) = (root.replace('\\', "/"), file.replace('\\', "/"));
        let path = relative_to_site(root.trim_end_matches('/'), &file)?;
        let base = if self.adds_base { "" } else { &self.base };
        if let Some(file) = self.files.iter().find(|file| file.path == path) {
            return Some(format!("{base}{}", encode_path(&file.url)));
        }
        // Windows also finds the folder in another case.
        let in_other_case = |folder: &&StaticFolder| {
            let start = path.get(..folder.path.len()).unwrap_or_default();
            !folder.path.is_empty()
                && start.eq_ignore_ascii_case(&folder.path)
                && path[start.len()..].starts_with('/')
        };
        let folder = self.static_folder(path).or_else(|| {
            let mut folders = self.static_folders.iter();
            folders.find(|folder| root.contains(':') && in_other_case(folder))
        })?;
        let inner = path[folder.path.len()..].trim_start_matches('/');
        let address = format!("{}/{inner}", folder.url);
        Some(format!("{base}{}", encode_path(&address)))
    }

    /// Whether a file with this name is the page of its section.
    pub fn is_section_page(&self, name: &str) -> bool {
        self.section_pages && name.starts_with("_index.")
    }

    /// Whether a file with this name is the page of its folder, in any
    /// language.
    pub fn is_folder_page(&self, name: &str) -> bool {
        self.is_index(name) || self.is_section_page(name)
    }

    /// Whether some collection has such a file for an entry that is a folder.
    /// [`Collection::is_index`](crate::types::Collection::is_index) knows which.
    pub fn is_index(&self, name: &str) -> bool {
        let mut others = self.index_names.iter();
        is_named(name, INDEX) || others.any(|index| is_named(name, index))
    }

    /// The folder of the page at `document`, relative to the site, when the
    /// files in it are the page's own: `content/posts/trip/index.md` has what's
    /// in `content/posts/trip`.
    pub fn page_folder(&self, root: &str, document: &str) -> Option<String> {
        let path = relative_to_site(root, document)?;
        let (folder, name) = path.rsplit_once('/')?;
        let has_files = self.page_files || self.static_folder(path).is_some();
        (self.is_folder_page(name) && has_files).then(|| folder.to_string())
    }

    /// What the text of a document has for a file of the site: its address if
    /// there is one, and otherwise, or when it's one of the page's own, its path
    /// from the document.
    pub fn reference(&self, root: &str, document: &str, file: &str) -> String {
        let (root, file) = (root.replace('\\', "/"), file.replace('\\', "/"));
        let root = root.trim_end_matches('/');
        let of_page = self.page_folder(root, document).is_some_and(|folder| {
            relative_to_site(root, &file).is_some_and(|path| below(&folder, path).is_some())
        });
        let from_source = || {
            let path = relative_to_site(root, &file)?;
            self.source_folders.iter().find_map(|folder| {
                let inner = below(&folder.path, path)?;
                Some(format!("{}/{}", folder.url.as_ref()?, encode_path(inner)))
            })
        };
        let address = (!of_page).then(|| self.url_of(root, &file).or_else(from_source));
        address.flatten().unwrap_or_else(|| {
            let path = relative_media_path(document, &file);
            // Markdown ends an address at some of these.
            match path.contains(|c: char| c.is_whitespace() || "()<>%?#".contains(c)) {
                true => encode_path(&path),
                false => path,
            }
        })
    }

    /// The files of the site at `root` that could be at an address from its
    /// top, the likeliest first. It may lack the site's base path, which
    /// templates often add.
    pub fn files_at(&self, root: &str, address: &str) -> Vec<String> {
        let Some(whole) = address.strip_prefix('/').map(|_| address) else {
            return Vec::new();
        };
        let path = &whole[..whole.find(['?', '#']).unwrap_or(whole.len())];
        // Malformed escapes stay as they are.
        let decode = |text: &str| decode_uri_component(text).unwrap_or_else(|| text.to_string());
        let mut addresses = Vec::new();
        for text in [path, whole] {
            let text = decode(text);
            let inner = text
                .strip_prefix(&self.base)
                .filter(|inner| !self.base.is_empty() && inner.starts_with('/'));
            addresses.extend(inner.map(str::to_string));
            addresses.push(text);
        }
        let mut folders: Vec<(&str, &str)> = self
            .static_folders
            .iter()
            .map(|folder| (&*folder.path, &*folder.url))
            .rev()
            .collect();
        folders.sort_by_key(|(_, url)| std::cmp::Reverse(url.len()));
        folders.extend(
            self.source_folders
                .iter()
                .filter_map(|folder| Some((&*folder.path, folder.url.as_deref()?))),
        );
        let mut files: Vec<String> = Vec::new();
        for address in &addresses {
            let own = self.files.iter().filter(|file| file.url == *address);
            files.extend(own.map(|file| format!("{root}/{}", file.path)));
            for (folder, url) in &folders {
                let Some(inner) = address.strip_prefix(url).filter(|i| i.starts_with('/')) else {
                    continue;
                };
                let top = normalize_path(&format!("{root}/{folder}"));
                let file = normalize_path(&format!("{top}{inner}"));
                if is_within(&file, &top) && !files.contains(&file) {
                    files.push(file);
                }
            }
        }
        files
    }

    /// The file at an address from the site's top: the first there is, or else
    /// where it would be.
    pub fn file_at(
        &self,
        root: &str,
        address: &str,
        exists: impl Fn(&str) -> bool,
    ) -> Option<String> {
        first_existing(self.files_at(root, address), exists)
    }

    /// The folders image fields choose from, when nothing says otherwise.
    pub fn media(&self) -> Vec<MediaEntry> {
        let source = |folder: &SourceFolder| MediaEntry {
            name: folder.path.clone(),
            input: folder.path.clone(),
            output: match &folder.url {
                Some(url) => format!("{url}/"),
                None => folder.path.clone(),
            },
            relative: folder.url.is_none().then_some(true),
            ..MediaEntry::default()
        };
        let served = self
            .static_folders
            .iter()
            .enumerate()
            .map(|(index, folder)| MediaEntry {
                name: match index {
                    0 => "default".to_string(),
                    _ => folder.path.clone(),
                },
                input: folder.path.clone(),
                output: format!("{}/", folder.url),
                ..MediaEntry::default()
            });
        // A path from the document says more than an address.
        let (relative, rooted): (Vec<_>, Vec<_>) = self
            .source_folders
            .iter()
            .partition(|folder| folder.url.is_none());
        relative
            .into_iter()
            .map(source)
            .chain(served)
            .chain(rooted.into_iter().map(source))
            .collect()
    }

    /// Leaves out what the framework's builds write, so that nothing is ever
    /// put there.
    pub(crate) fn outside(mut self, output: &[String]) -> Self {
        let written = |path: &str| output.iter().any(|folder| is_within(path, folder));
        self.static_folders.retain(|folder| !written(&folder.path));
        for folder in &mut self.static_folders {
            let inside = output
                .iter()
                .filter(|path| below(&folder.path, path).is_some());
            folder.except.extend(inside.cloned());
        }
        if self.static_folders.is_empty() {
            let usual = ["public", "static"].into_iter().find(|path| !written(path));
            let folder = StaticFolder::at_top(usual.unwrap_or("assets"));
            self.static_folders.push(folder);
        }
        self
    }
}

/// The first of some files that's there, or else the first.
pub fn first_existing(files: Vec<String>, exists: impl Fn(&str) -> bool) -> Option<String> {
    let found = (files.len() > 1).then(|| files.iter().position(|file| exists(file)));
    files.into_iter().nth(found.flatten().unwrap_or(0))
}

pub(crate) fn is_folder(root: &str, path: &str, io: &dyn ProjectIo) -> bool {
    io.path_exists(&format!("{root}/{path}"), Some(PathKind::Directory))
        .unwrap_or(false)
}
