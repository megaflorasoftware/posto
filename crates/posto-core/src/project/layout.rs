//! Where a site keeps the files its pages show, and the address each is
//! served at, read from the framework's config as far as that can be done
//! without running it.

use crate::js::ast::ast::{Argument, CallExpression, Expression};
use crate::js::ast::{walk, Arena, GetSpan, Module, Visit};
use crate::js::modules::Modules;
use crate::js::{decode_uri_component, JsValue};
use crate::media::paths::{normalize_path, relative_media_path};
use crate::project::detect::{marker_paths, ProjectEvidence};
use crate::project::folders::{is_skipped_folder, is_within};
use crate::project::serving::{
    astro_server, astro_setting, data_value, eleventy_input, eleventy_server, hugo_server,
    hugo_value, jekyll_server, jekyll_value, site_folder,
};
use crate::types::{MediaEntry, PathKind, ProjectIo};
use serde::{Deserialize, Serialize};
use serde_json::Value;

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
    pub source_folders: Vec<SourceFolder>,
    /// What the text of a page has to put before the address of a static file:
    /// `/docs` for a site that isn't at the top of its domain, unless its
    /// framework adds that.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub base: String,
    /// Whether a page that is a folder's `index` has the images in it, and
    /// refers to them by their path from there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub page_files: bool,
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

    fn at(path: &str, url: &str) -> Self {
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

/// `path` below `folder`, both relative to the site.
fn below<'a>(folder: &str, path: &'a str) -> Option<&'a str> {
    if folder.is_empty() {
        return Some(path);
    }
    path.strip_prefix(folder)?.strip_prefix('/')
}

/// `/img` for `img`, `/img/` and `./img`, and nothing for the top.
fn mounted_at(url: &str) -> String {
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
    fn of(static_folders: Vec<StaticFolder>) -> Self {
        Self {
            static_folders,
            source_folders: Vec::new(),
            base: String::new(),
            page_files: false,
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
        Some(format!("{}{}", self.base, encode_path(&address)))
    }

    /// The folder of the page at `document`, relative to the site, when the
    /// files in it are the page's own: `content/posts/trip/index.md` has what's
    /// in `content/posts/trip`.
    pub fn page_folder(&self, root: &str, document: &str) -> Option<String> {
        let path = relative_to_site(root, document)?;
        let (folder, name) = path.rsplit_once('/')?;
        let (stem, _) = name.split_once('.')?;
        let is_index = stem == "index" || (stem == "_index" && self.page_files);
        let has_files = self.page_files || self.static_folder(path).is_some();
        (is_index && has_files).then(|| folder.to_string())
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
    fn outside(mut self, output: &[String]) -> Self {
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

fn is_folder(root: &str, path: &str, io: &dyn ProjectIo) -> bool {
    io.path_exists(&format!("{root}/{path}"), Some(PathKind::Directory))
        .unwrap_or(false)
}

pub(crate) fn astro_layout(root: &str, io: &dyn ProjectIo, output: &[String]) -> SiteLayout {
    let folder = |setting, default| site_folder(astro_setting(root, setting, io), default);
    SiteLayout {
        source_folders: vec![SourceFolder {
            path: folder("srcDir", "src"),
            url: None,
        }],
        base: astro_server(root, io).base_path,
        page_files: true,
        ..SiteLayout::of(vec![StaticFolder::at_top(&folder("publicDir", "public"))])
    }
    .outside(output)
}

/// A member of a config's object, whose keys come in any case.
fn member<'a>(value: &'a Value, name: &str) -> Option<&'a Value> {
    let members = value.as_object()?;
    let mut members = members.iter();
    members
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value)
}

/// The folders that Hugo mounts in place of its own, and where.
fn hugo_mounts(root: &str, io: &dyn ProjectIo) -> Vec<(String, String)> {
    let mounts = hugo_value(root, "module", io)
        .and_then(|module| member(&module, "mounts").cloned())
        .or_else(|| {
            // It can have a file of its own.
            hugo_value_in(root, "module", "mounts", io)
        });
    let mounts = mounts.as_ref().and_then(Value::as_array);
    let text = |mount: &Value, name| member(mount, name)?.as_str().map(str::to_string);
    mounts
        .into_iter()
        .flatten()
        .filter_map(|mount| Some((text(mount, "source")?, text(mount, "target")?)))
        .collect()
}

fn hugo_value_in(root: &str, file: &str, key: &str, io: &dyn ProjectIo) -> Option<Value> {
    let paths = ["toml", "yaml", "yml", "json"]
        .map(|extension| format!("config/_default/{file}.{extension}"));
    data_value(root, paths, key, io)
}

pub(crate) fn hugo_layout(root: &str, io: &dyn ProjectIo, output: &[String]) -> SiteLayout {
    let mounts = hugo_mounts(root, io);
    // `static/img` for the target of one of its component folders.
    let mounted = |component: &str| -> Vec<(String, String)> {
        mounts
            .iter()
            .filter_map(|(source, target)| {
                let target = target.trim_matches('/');
                let url = match target == component {
                    true => "",
                    false => target.strip_prefix(component)?.strip_prefix('/')?,
                };
                let source = site_folder(Some(source.clone()), "");
                (!source.is_empty()).then(|| (source, mounted_at(url)))
            })
            .collect()
    };
    let mut folders: Vec<_> = mounted("static")
        .iter()
        .map(|(path, url)| StaticFolder::at(path, url))
        .collect();
    if folders.is_empty() {
        let configured = match hugo_value(root, "staticDir", io) {
            Some(Value::String(path)) => vec![path],
            Some(Value::Array(paths)) => {
                let paths = paths.iter().filter_map(Value::as_str);
                paths.map(str::to_string).collect()
            }
            _ => vec!["static".to_string()],
        };
        folders = configured
            .into_iter()
            .map(|path| site_folder(Some(path), ""))
            .filter(|path| !path.is_empty())
            .map(|path| StaticFolder::at_top(&path))
            .collect();
    }
    let mut sources = mounted("assets");
    if sources.is_empty() {
        let path = hugo_value(root, "assetDir", io);
        let path = path.and_then(|path| path.as_str().map(str::to_string));
        sources.push((site_folder(path, "assets"), String::new()));
    }
    SiteLayout {
        source_folders: sources
            .into_iter()
            .filter(|(path, _)| is_folder(root, path, io))
            .map(|(path, url)| SourceFolder {
                path,
                url: Some(url),
            })
            .collect(),
        base: hugo_server(root, io).base_path,
        page_files: true,
        ..SiteLayout::of(folders)
    }
    .outside(output)
}

/// What an Eleventy config asks to be copied, and what else is told in calls.
#[derive(Default)]
struct EleventyCalls {
    /// A path, and where it's copied to if that says.
    copies: Vec<(String, Option<String>)>,
    /// Whether the site's base path is added to addresses in its pages.
    adds_base: bool,
}

struct EleventyVisit<'a> {
    module: Module<'a>,
    calls: EleventyCalls,
}

impl<'a> Visit<'a> for EleventyVisit<'a> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        // The calls of a chain are inside the last one.
        walk::walk_call_expression(self, call);
        let Expression::StaticMemberExpression(method) = &call.callee else {
            return;
        };
        let Some(first) = call.arguments.first().and_then(Argument::as_expression) else {
            return;
        };
        match method.property.name.as_str() {
            "addPassthroughCopy" => match self.module.literal(first) {
                Some(JsValue::String(path)) => self.calls.copies.push((path, None)),
                Some(JsValue::Object(paths)) => {
                    let copies = paths.into_iter().filter_map(|(path, to)| match to {
                        JsValue::String(to) => Some((path, Some(to))),
                        _ => None,
                    });
                    self.calls.copies.extend(copies);
                }
                _ => {}
            },
            "addPlugin" => {
                let name = self.module.text(first.span());
                self.calls.adds_base |= name.ends_with("HtmlBasePlugin");
            }
            _ => {}
        }
    }
}

/// The folder a copied path is, and where its files are served: `src/img/**`
/// is `src/img`.
fn eleventy_copy(
    root: &str,
    input: &str,
    path: &str,
    to: Option<&str>,
    io: &dyn ProjectIo,
) -> Option<StaticFolder> {
    let path = path.trim_start_matches("./");
    let parts: Vec<_> = path.split('/').filter(|part| !part.is_empty()).collect();
    let fixed = parts
        .iter()
        .position(|part| part.contains(['*', '{', '[', '?', '!']))
        .unwrap_or(parts.len());
    let folder = parts[..fixed].join("/");
    if folder.split('/').any(|part| part == "..") {
        return None;
    }
    if fixed == parts.len() {
        // A single file, or a package's.
        let is_file = io.path_exists(&format!("{root}/{folder}"), Some(PathKind::File));
        let named_as_file = || {
            let name = parts.last().copied().unwrap_or_default();
            name.contains('.') && !is_folder(root, &folder, io)
        };
        if is_file.unwrap_or(false) || named_as_file() {
            return None;
        }
    } else if to.is_some() && path.contains("**") {
        // These are all copied into the same folder, whatever theirs is.
        return None;
    }
    if folder.split('/').any(is_skipped_folder) {
        return None;
    }
    let url = match to {
        Some(to) => to,
        // Left out of the address, as it is for pages.
        None if folder == input => "",
        None => below(input, &folder).unwrap_or(&folder),
    };
    Some(StaticFolder::at(&folder, url))
}

pub(crate) fn eleventy_layout(root: &str, io: &dyn ProjectIo, output: &[String]) -> SiteLayout {
    let arena = Arena::default();
    let modules = Modules::new(&arena, io);
    let mut paths = marker_paths(ProjectEvidence::EleventyConfig).into_iter();
    let module = paths.find_map(|path| modules.module(&format!("{root}/{path}")));
    let calls = module.map(|module| {
        let mut visit = EleventyVisit {
            module,
            calls: EleventyCalls::default(),
        };
        visit.visit_program(module.program);
        visit.calls
    });
    let calls = calls.unwrap_or_default();
    let input = site_folder(eleventy_input(root, io), "");
    let mut folders: Vec<StaticFolder> = Vec::new();
    for (path, to) in &calls.copies {
        let folder = eleventy_copy(root, &input, path, to.as_deref(), io);
        folders.extend(folder.filter(|folder| !folders.contains(folder)));
    }
    // New files go where the others of their kind are.
    let rank = |folder: &StaticFolder| {
        let name = folder.path.rsplit('/').next().unwrap_or_default();
        let holds = |words: &[&str]| words.iter().any(|word| name.contains(word));
        match () {
            () if holds(&["css", "js", "style", "script", "font"]) => 3,
            () if folder.path.is_empty() => 2,
            () if folder.url.is_empty() => 0,
            () => 1,
        }
    };
    folders.sort_by_key(rank);
    let base = match calls.adds_base {
        true => String::new(),
        false => eleventy_server(root, io).base_path,
    };
    SiteLayout {
        base,
        ..SiteLayout::of(folders)
    }
    .outside(output)
}

/// Jekyll serves the site's folder, but for what it keeps to itself.
pub(crate) fn jekyll_layout(root: &str, io: &dyn ProjectIo, output: &[String]) -> SiteLayout {
    let source = jekyll_value(root, "source", io);
    let source = source.and_then(|source| source.as_str().map(str::to_string));
    let excluded = jekyll_value(root, "exclude", io);
    let excluded = excluded.iter().filter_map(Value::as_array).flatten();
    let except = excluded
        .filter_map(Value::as_str)
        .chain(["vendor", "node_modules"])
        .map(|path| path.trim_matches('/').to_string())
        .collect();
    let folder = StaticFolder {
        except,
        skips_underscored: true,
        ..StaticFolder::at_top(&site_folder(source, ""))
    };
    SiteLayout {
        base: jekyll_server(root, io)
            .map(|server| server.base_path)
            .unwrap_or_default(),
        ..SiteLayout::of(vec![folder])
    }
    .outside(output)
}

/// A guess for a framework Posto doesn't know. Those with a `static` folder
/// tend to build into `public`, and a page at the top is served as it is.
pub(crate) fn generic_layout(root: &str, io: &dyn ProjectIo) -> SiteLayout {
    let is_file = |path: &str| {
        let kind = Some(PathKind::File);
        io.path_exists(&format!("{root}/{path}"), kind)
            .unwrap_or(false)
    };
    let mut usual = ["static", "public"].into_iter();
    let folder = match usual.find(|path| is_folder(root, path, io)) {
        Some(path) => path,
        None if is_file("index.html") && !is_file("package.json") => "",
        None => "public",
    };
    SiteLayout::of(vec![StaticFolder::at_top(folder)])
}
