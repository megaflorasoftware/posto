//! Which page each of a site's files makes, and which file a page comes from.
//!
//! An adapter works out what it can from the framework's conventions
//! ([`ProjectAdapter::file_routes`]). A framework that can list its own pages
//! ([`ProjectAdapter::page_list`]) knows better, but has to be run, so what it
//! says is added to the [`RouteIndex`] when it's there.
//!
//! [`ProjectAdapter::file_routes`]: crate::project::adapter::ProjectAdapter::file_routes
//! [`ProjectAdapter::page_list`]: crate::project::adapter::ProjectAdapter::page_list

mod changes;

pub use changes::pages_may_change;

use crate::js::decode_uri_component;
use crate::project::data_document::data_document_format;
use crate::types::{FileEntry, FileGroup, ProjectIo, SiteConfig};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use unicode_normalization::UnicodeNormalization;

/// A page that a file makes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileRoute {
    /// The file, by [`FileEntry::key`].
    pub file: String,
    /// The page's path as it is in an address, with escapes, without the path
    /// that all of the site's pages are under.
    pub route: String,
    /// The page is sure to be there. Otherwise only the dev server knows.
    pub certain: bool,
    /// `.posto/` gives another file the same address, so nobody knows which of
    /// them is there.
    pub shared: bool,
}

impl FileRoute {
    /// `path` is as in the file system, without escapes.
    pub fn new(file: &str, path: &str, certain: bool) -> Self {
        Self {
            file: file.to_string(),
            route: encoded_path(path),
            certain,
            shared: false,
        }
    }
}

/// A path with everything escaped that an address can't have as it is.
fn encoded_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~!$&'()*+,;=:@".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// A route as people read it.
pub fn readable_route(route: &str) -> String {
    decode_uri_component(route).unwrap_or_else(|| route.to_string())
}

/// What the ways to write one page's address have in common: `/a`, `/a/`,
/// `/a.html` and `/a/index.html`, with or without escapes.
fn page_key(route: &str) -> String {
    let path = route.split(['?', '#']).next().unwrap_or_default();
    // A file name with accents can be composed differently than an address.
    let path: String = readable_route(path).nfc().collect();
    let path = path
        .strip_suffix(".html")
        .or_else(|| path.strip_suffix(".htm"))
        .unwrap_or(&path);
    let path = match path.strip_suffix("/index") {
        Some(folder) => folder,
        None => path,
    };
    path.trim_end_matches('/').to_string()
}

/// Whether two routes lead to the same page.
pub fn routes_equal(left: &str, right: &str) -> bool {
    left == right || page_key(left) == page_key(right)
}

/// Whether an address that a framework gives is that of a page rather than a
/// feed or an image.
pub(crate) fn is_page(route: &str) -> bool {
    let name = route.rsplit('/').next().unwrap_or_default();
    !name.contains('.') || name.ends_with(".html") || name.ends_with(".htm")
}

/// Marks the routes that several files have.
pub(crate) fn mark_shared(routes: &mut [FileRoute]) {
    let mut files: HashMap<String, usize> = HashMap::new();
    for page in routes.iter() {
        *files.entry(page_key(&page.route)).or_default() += 1;
    }
    for page in routes {
        page.shared = files[&page_key(&page.route)] > 1;
    }
}

/// The pages of a site by file, and its files by page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RouteIndex {
    /// In the adapter's order, which for a file puts the likeliest first.
    routes: Vec<FileRoute>,
    by_file: HashMap<String, Vec<usize>>,
    by_page: HashMap<String, usize>,
}

impl RouteIndex {
    /// `conventional` is what the adapter makes of the files, and `listed`
    /// what the framework said when it last listed its pages. Files it didn't
    /// mention, such as a new one or a draft, keep their conventional routes.
    pub fn new(conventional: Vec<FileRoute>, listed: &[FileRoute]) -> Self {
        let known: HashSet<_> = listed.iter().map(|page| page.file.as_str()).collect();
        let others = conventional
            .into_iter()
            .filter(|page| !known.contains(page.file.as_str()));
        let mut index = Self::default();
        for page in listed
            .iter()
            .filter(|page| is_page(&page.route))
            .cloned()
            .chain(others)
        {
            index.add(page);
        }
        index
    }

    fn add(&mut self, page: FileRoute) {
        let number = self.routes.len();
        let pages = self.by_file.entry(page.file.clone()).or_default();
        if pages
            .iter()
            .any(|known| routes_equal(&self.routes[*known].route, &page.route))
        {
            return;
        }
        pages.push(number);
        if page.shared {
            self.routes.push(page);
            return;
        }
        let first = self.by_page.entry(page_key(&page.route)).or_insert(number);
        if page.certain && *first != number && !self.routes[*first].certain {
            *first = number;
        }
        self.routes.push(page);
    }

    /// The pages of the file with this key, the likeliest first.
    pub fn routes_of(&self, file: &str) -> Vec<FileRoute> {
        let pages = self.by_file.get(file).into_iter().flatten();
        pages.map(|page| self.routes[*page].clone()).collect()
    }

    /// The key of the file whose page is at `route`.
    pub fn file_at(&self, route: &str) -> Option<&str> {
        let page = self.by_page.get(&page_key(route))?;
        Some(&self.routes[*page].file)
    }

    /// The keys of all files with a page at `route`.
    pub fn files_at<'a>(&'a self, route: &str) -> impl Iterator<Item = &'a str> {
        let page = page_key(route);
        let pages = self.routes.iter();
        let same = pages.filter(move |known| page_key(&known.route) == page);
        same.map(|known| known.file.as_str())
    }

    /// Every page that's sure to be there, those nearest to the site's first
    /// page first. Without the pages for errors.
    pub fn certain_routes(&self) -> Vec<String> {
        let mut routes: Vec<_> = self
            .routes
            .iter()
            .filter(|page| page.certain)
            .filter(|page| !["/404", "/500"].contains(&page_key(&page.route).as_str()))
            .map(|page| page.route.clone())
            .collect();
        routes.sort_by_cached_key(|route| (page_key(route).matches('/').count(), route.clone()));
        routes.dedup();
        routes
    }
}

/// What an adapter has to work with.
pub struct SiteFiles<'a> {
    pub root: &'a str,
    pub config: &'a SiteConfig,
    pub groups: &'a [FileGroup],
    pub io: &'a dyn ProjectIo,
}

impl<'a> SiteFiles<'a> {
    /// The files in the sidebar, with their path from the site's folder.
    pub(crate) fn entries(&self) -> impl Iterator<Item = (&'a FileEntry, &'a str)> + '_ {
        self.groups
            .iter()
            .filter(|group| group.kind.as_deref() != Some("styles"))
            .flat_map(|group| &group.files)
            .filter_map(|file| {
                let path = file.path.strip_prefix(self.root)?.strip_prefix('/')?;
                Some((file, path))
            })
    }

    /// A file's front matter, if it has any. What a data file says makes it no
    /// page.
    pub(crate) fn front_matter(&self, path: &str) -> Option<Map<String, Value>> {
        if data_document_format(path).is_some() {
            return None;
        }
        let found = self.io.front_matter(&format!("{}/{path}", self.root))?;
        Some(found.values.clone())
    }
}

/// `folder/name.ext` as `folder/`, `name` and `ext`.
pub(crate) fn split_path(path: &str) -> (&str, &str, &str) {
    let name = path.rfind('/').map_or(0, |slash| slash + 1);
    match path[name..].rfind('.') {
        Some(dot) => (
            &path[..name],
            &path[name..name + dot],
            &path[name + dot + 1..],
        ),
        None => (&path[..name], &path[name..], ""),
    }
}

/// The file and address of each page.
pub(crate) type Listed = Vec<(String, String)>;

/// How to have a framework list its pages.
pub struct PageList {
    /// Runs in the site's folder. [`PageList::SCRATCH`] in it stands for a
    /// folder for what the framework may write.
    pub command: String,
    pub environment: &'static [(&'static str, &'static str)],
    /// Reads what the command prints.
    pub(crate) parse: fn(&str) -> Option<Listed>,
}

impl PageList {
    pub const SCRATCH: &'static str = "{scratch}";

    /// The pages in what the command printed. `None` when it isn't a list.
    /// Pages of files outside of the site, such as a theme's from a package,
    /// and of those in `output`, are left out.
    pub fn routes(
        &self,
        root: &str,
        base_path: &str,
        output: &[String],
        printed: &str,
    ) -> Option<Vec<FileRoute>> {
        let pages = (self.parse)(printed)?;
        let origin = most_common(pages.iter().filter_map(|(_, address)| origin(address)));
        let routes = pages.iter().filter_map(|(file, address)| {
            let file = file.replace('\\', "/");
            let file = file.strip_prefix(&format!("{root}/")).unwrap_or(&file);
            let file = file.strip_prefix("./").unwrap_or(file);
            let written = output
                .iter()
                .any(|folder| file.starts_with(&format!("{folder}/")));
            if written || file.starts_with(['/', '.']) || file.contains(':') {
                return None;
            }
            // Another language's pages can be on a server of their own.
            if self::origin(address) != origin {
                return None;
            }
            let key = format!("{root}/{file}");
            let Some(origin) = origin else {
                return Some(FileRoute::new(&key, address, true));
            };
            let route = without_base(&address[origin.len()..], base_path);
            Some(FileRoute {
                file: key,
                route: if route.is_empty() { "/" } else { route }.to_string(),
                certain: true,
                shared: false,
            })
        });
        Some(routes.collect())
    }
}

/// `https://example.org` of an address that has it.
fn origin(address: &str) -> Option<&str> {
    let host = address.find("//")? + 2;
    if host > 2 && !address[..host].ends_with("://") {
        return None;
    }
    let end = address[host..].find('/');
    Some(&address[..end.map_or(address.len(), |end| host + end)])
}

fn most_common<'a>(values: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for value in values {
        match counts.iter_mut().find(|(known, _)| *known == value) {
            Some((_, count)) => *count += 1,
            None => counts.push((value, 1)),
        }
    }
    let most = counts.iter().map(|(_, count)| *count).max()?;
    counts
        .into_iter()
        .find(|(_, count)| *count == most)
        .map(|(value, _)| value)
}

/// A path on the server as a route of the site. One outside of the path that
/// the site's pages are under stays as it is.
pub fn without_base<'a>(path: &'a str, base: &str) -> &'a str {
    match path.strip_prefix(base) {
        Some("") => "/",
        Some(route) if route.starts_with('/') => route,
        _ => path,
    }
}
