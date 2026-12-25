//! The Jekyll adapter. Collections are the folders that Jekyll itself gives a
//! meaning: posts, drafts, those in `_config.yml`, and the pages around them.

use crate::body_syntax::{BodySyntax, TemplateSyntax};
use crate::js::glob_match;
use crate::project::adapter::{
    Capabilities, DerivedConfig, IgnoreRule, InvalidationRule, InvalidationScope, NewEntry,
    PathMatcher, ProjectAdapter, SchemaSources, StartingContent,
};
use crate::project::conventions::{
    add_apart, capitalized, date_of, derived, described, field, like_siblings, link_references,
    list, merged, name_of, site_files, starting_with, suggesting, Entries, DATED,
};
use crate::project::data_files::{data_collections, settings_file};
use crate::project::detect::{marker_paths, ProjectEvidence, ProjectType};
use crate::project::dev_server::FrameworkServer;
use crate::project::generic::project_type_rules;
use crate::project::layout::{jekyll_layout, SiteLayout};
use crate::project::routes::jekyll::jekyll_routes;
use crate::project::routes::{FileRoute, PageList, SiteFiles};
use crate::project::serving::{
    folder_or, jekyll_config, jekyll_output, jekyll_server, jekyll_setting,
};
use crate::schema::matching::{is_content_extension, new_entry_folder};
use crate::shortcodes::Shortcodes;
use crate::types::{Collection, Diagnostic, Field, InheritedValues, ProjectIo, SiteConfig};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

pub(crate) type Fields = Map<String, Value>;

/// Which files are Markdown, unless `markdown_ext` says so.
const MARKDOWN: &str = "markdown,mkdown,mkdn,mkd,md";

/// What Jekyll never reads, whatever the site excludes.
const EXCLUDED: [&str; 9] = [
    ".sass-cache",
    ".jekyll-cache",
    "gemfiles",
    "Gemfile",
    "node_modules",
    "vendor/bundle/",
    "vendor/cache/",
    "vendor/gems/",
    "vendor/ruby/",
];

/// What GitHub Pages' plugin leaves alone, though it makes pages of other
/// Markdown files without front matter.
const NOT_PAGES: [&str; 8] = [
    "LICENSE",
    "LICENCE",
    "COPYING",
    "CODE_OF_CONDUCT",
    "CONTRIBUTING",
    "ISSUE_TEMPLATE",
    "PULL_REQUEST_TEMPLATE",
    "README",
];

/// The part a file has in a site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part<'a> {
    Page,
    /// In this folder: `_posts`, or `travel/_posts` for a category.
    Post(&'a str),
    Draft(&'a str),
    /// An entry of a collection from `_config.yml`.
    Entry(&'a str),
}

/// What `_config.yml` says.
pub(crate) struct JekyllSite {
    pub settings: Fields,
    /// GitHub builds the site, with plugins that aren't in its config.
    pub on_github: bool,
}

impl JekyllSite {
    pub fn read(root: &str, io: &dyn ProjectIo) -> Self {
        let gemfile = io.read_text_file_optional(&format!("{root}/Gemfile"));
        Self {
            settings: jekyll_config(root, io).unwrap_or_default(),
            on_github: match gemfile {
                Ok(Some(gems)) => gems.contains("github-pages"),
                Ok(None) => true,
                Err(_) => false,
            },
        }
    }

    pub fn text(&self, name: &str) -> Option<&str> {
        self.settings.get(name)?.as_str()
    }

    fn folder(&self, name: &str, default: &str) -> String {
        folder_or(self.text(name).map(str::to_string), default)
    }

    fn texts(&self, name: &str) -> impl Iterator<Item = &str> {
        let listed = match self.settings.get(name) {
            Some(Value::Array(items)) => items.as_slice(),
            Some(item) => std::slice::from_ref(item),
            None => &[],
        };
        listed.iter().filter_map(Value::as_str)
    }

    /// The types of Markdown files.
    pub fn markdown(&self) -> impl Iterator<Item = &str> {
        let own = self.text("markdown_ext").unwrap_or(MARKDOWN);
        own.split(',').map(str::trim)
    }

    pub fn is_markdown(&self, extension: &str) -> bool {
        self.markdown().any(|known| known == extension)
    }

    /// The types of files that can be pages.
    fn extensions(&self) -> Vec<&str> {
        self.markdown().chain(["html", "htm"]).collect()
    }

    /// The folder that the collections' folders are in; mostly the site's.
    pub fn collections_folder(&self) -> &str {
        self.text("collections_dir")
            .unwrap_or_default()
            .trim_matches('/')
    }

    /// A path from the folder that the collections are in.
    pub fn in_collections<'p>(&self, path: &'p str) -> Option<&'p str> {
        match self.collections_folder() {
            "" => Some(path),
            folder => path.strip_prefix(folder)?.strip_prefix('/'),
        }
    }

    /// The collections in the config, with their settings, in its order.
    pub fn collections(&self) -> Vec<(&str, Fields)> {
        match self.settings.get("collections") {
            Some(Value::Object(collections)) => collections
                .iter()
                .map(|(name, settings)| {
                    let settings = settings.as_object().cloned();
                    (name.as_str(), settings.unwrap_or_default())
                })
                .collect(),
            Some(Value::Array(names)) => names
                .iter()
                .filter_map(|name| Some((name.as_str()?, Fields::new())))
                .collect(),
            _ => Vec::new(),
        }
    }

    fn is_included(&self, path: &str) -> bool {
        self.texts("include")
            .any(|pattern| is_named_by(pattern, path) || is_named_by(pattern, name_of(path)))
    }

    /// The part the file at `path` has. `None` when Jekyll doesn't read it.
    pub fn part<'p>(&self, path: &'p str) -> Option<Part<'p>> {
        let ends = path.match_indices('/').map(|(end, _)| end);
        let parents: Vec<&str> = ends.map(|end| &path[..end]).collect();
        let excluded = self.texts("exclude").chain(EXCLUDED).any(|pattern| {
            let mut all = parents.iter().chain([&path]);
            all.any(|path| is_named_by(pattern, path)) || path.starts_with(pattern)
        });
        if excluded && !self.is_included(path) {
            return None;
        }
        for folder in &parents {
            let name = name_of(folder);
            if !name.starts_with(['_', '.', '#', '~']) {
                continue;
            }
            // Only posts can be in a folder of their category.
            let from_collections = self.in_collections(folder);
            match name {
                "_posts" if from_collections.is_some() => return Some(Part::Post(folder)),
                "_drafts" if from_collections.is_some() => return Some(Part::Draft(folder)),
                _ => {}
            }
            let is_collection = from_collections == Some(name)
                && self
                    .collections()
                    .iter()
                    .any(|(known, _)| *known == &name[1..]);
            if is_collection {
                return Some(Part::Entry(&name[1..]));
            }
            if !self.is_included(folder) {
                return None;
            }
        }
        let special = name_of(path).starts_with(['_', '.', '#', '~']);
        (!special || self.is_included(path)).then_some(Part::Page)
    }

    /// [`JekyllSite::part`] of a path from the site's folder, where that isn't
    /// the one Jekyll reads.
    fn part_in_site<'p>(&self, path: &'p str) -> Option<Part<'p>> {
        let inside = match self.folder("source", "").as_str() {
            "" => path,
            source => path.strip_prefix(source)?.strip_prefix('/')?,
        };
        self.part(inside)
    }

    /// Whether a file without front matter becomes a page all the same.
    pub fn is_bare_page(&self, path: &str) -> bool {
        let (name, extension) = name_of(path).rsplit_once('.').unwrap_or((path, ""));
        self.on_github
            && self.is_markdown(extension)
            && !NOT_PAGES
                .iter()
                .any(|known| known.eq_ignore_ascii_case(name))
    }

    /// The defaults for the files of a type (`posts`, `pages` or another
    /// collection's name), with the folder or glob they're for. Each replaces
    /// what the ones before it say.
    pub fn defaults(&self, kind: &str) -> Vec<(String, &Fields)> {
        let sets = self.settings.get("defaults").and_then(Value::as_array);
        let mut sets: Vec<(usize, bool, String, &Fields)> = sets
            .into_iter()
            .flatten()
            .filter_map(|set| {
                let of_scope = |name: &str| set.get("scope")?.get(name)?.as_str();
                // Also `post`, as it used to be.
                let applies = of_scope("type").is_none_or(|scope| {
                    scope == kind || (kind.strip_suffix('s') == Some(scope) && is_built_in(kind))
                });
                let path = of_scope("path").unwrap_or_default();
                let path = path.trim_start_matches('/');
                let length = path.len();
                // It's what a path starts with: `pro` is also for `projects.md`.
                let path = match path {
                    "" => String::new(),
                    path if path.contains('*') => path.trim_end_matches('/').to_string(),
                    path => match path.strip_suffix('/') {
                        Some(folder) => folder.to_string(),
                        None => format!("{}*", escaped(path)),
                    },
                };
                // Entries go by their path from the collections' folder.
                let path = match kind {
                    "pages" => path,
                    _ => {
                        let inner = self.in_collections(&path).unwrap_or(&path);
                        joined(self.collections_folder(), inner)
                    }
                };
                let values = set.get("values")?.as_object()?;
                applies.then_some((length, of_scope("type").is_some(), path, values))
            })
            .collect();
        sets.sort_by_key(|(length, typed, ..)| (*length, *typed));
        sets.into_iter()
            .map(|(_, _, path, values)| (path, values))
            .collect()
    }
}

fn is_built_in(kind: &str) -> bool {
    matches!(kind, "posts" | "pages")
}

/// Whether a pattern of `include` or `exclude` is for this file or folder.
fn is_named_by(pattern: &str, path: &str) -> bool {
    let pattern = pattern.trim_start_matches('/');
    if pattern.contains(['*', '?', '[']) {
        // Its `*` takes slashes too.
        return glob_match(pattern, path) || glob_match(pattern, name_of(path));
    }
    pattern.trim_end_matches('/') == path
}

fn joined(folder: &str, path: &str) -> String {
    match (folder, path) {
        ("", path) => path.to_string(),
        (folder, "") => folder.to_string(),
        (folder, path) => format!("{folder}/{path}"),
    }
}

/// What the names in front matter are for in every site.
fn known_field(name: &str, layouts: &[String]) -> Option<Field> {
    let text = |description| described(field(name, "string"), description);
    let known = match name {
        "title" => field(name, "string"),
        "description" | "excerpt" => field(name, "text"),
        "layout" => suggesting(
            text("The template in _layouts, or in the theme, that the page is shown with."),
            layouts.to_vec(),
        ),
        "permalink" => text("Where the page is on the site, such as /about/."),
        "slug" => text("The end of the page's address, instead of the file's name."),
        "date" => described(
            field(name, "date"),
            "Without one, a post has the date in its file's name.",
        ),
        "last_modified_at" => field(name, "date"),
        "categories" | "tags" => list(field(name, "string")),
        "category" | "author" => field(name, "string"),
        "authors" | "redirect_from" => list(field(name, "string")),
        "published" => {
            let mut published = described(
                field(name, "boolean"),
                "When it's off, the page isn't on the site.",
            );
            published.options.build_default = Some(true.into());
            published
        }
        _ => return None,
    };
    Some(known)
}

/// The names of the layouts in the site's own folder.
fn layouts(root: &str, folder: &str, io: &dyn ProjectIo) -> Result<Vec<String>, String> {
    let folder = format!("{root}/{folder}");
    let listed = io.list_dir_files_optional(&folder, &["html", "htm", "md", "liquid"])?;
    let mut names: Vec<String> = listed
        .into_iter()
        .flatten()
        .filter_map(|file| {
            let inside = file.path.strip_prefix(&folder)?.strip_prefix('/')?;
            Some(inside.rsplit_once('.')?.0.to_string())
        })
        .collect();
    names.sort();
    Ok(names)
}

/// Works out a site's collections.
struct Derive<'a> {
    root: &'a str,
    io: &'a dyn ProjectIo,
    site: &'a JekyllSite,
    /// The folder Jekyll reads, which `source` can move.
    source: String,
    config_file: &'static str,
    layouts: Vec<String>,
}

impl Derive<'_> {
    fn at(&self, path: &str) -> String {
        joined(&self.source, path)
    }

    /// The defaults for a type, as its entries inherit them.
    fn inherited(&self, kind: &str) -> Vec<InheritedValues> {
        let defaults = self.site.defaults(kind).into_iter();
        defaults
            .map(|(path, values)| InheritedValues {
                path: self.at(&path),
                source: self.config_file.to_string(),
                values: values.clone(),
                joined: vec!["categories".into()],
            })
            .collect()
    }

    fn collection(
        &self,
        name: &str,
        kind: &str,
        files: Vec<String>,
        offered: &[&str],
        also: &[&str],
        more: Vec<InheritedValues>,
    ) -> (Collection, Entries) {
        let mut entries = Entries::read(self.root, files, self.io);
        let mut inherited = self.inherited(kind);
        inherited.extend(more);
        let used = entries.usage.used_values("layout");
        let layouts = merged([self.layouts.clone(), used]);
        let suggested: BTreeMap<_, _> = ["categories", "category", "tags", "author", "authors"]
            .into_iter()
            .map(|name| (name, entries.usage.used_values(name)))
            .collect();
        let known = |name: &str| {
            let field = known_field(name, &layouts)?;
            Some(match suggested.get(name) {
                Some(used) => suggesting(field, used.clone()),
                None => field,
            })
        };
        let collection = Collection {
            name: name.to_string(),
            label: Some(capitalized(name)),
            fields: entries.fields(offered, also, &inherited, &known),
            filename_fallback: Some(entries.filename(kind == "posts" && name == "posts")),
            inherited: (!inherited.is_empty()).then_some(inherited),
            ..Collection::default()
        };
        (collection, entries)
    }

    /// Posts or drafts: in one folder, or in one for each category.
    fn dated(&self, name: &str, files: BTreeMap<String, Vec<String>>) -> Collection {
        let offered: &[&str] = match name {
            "posts" => &["title", "date", "categories", "tags"],
            _ => &["title", "categories", "tags"],
        };
        let folders: Vec<String> = files.keys().cloned().collect();
        let categories = folders.iter().filter_map(|folder| {
            let inside = folder.strip_prefix(&self.at(self.site.collections_folder()));
            let inside = inside.unwrap_or(folder).trim_start_matches('/');
            let (parents, _) = inside.rsplit_once('/')?;
            let names = parents.split('/').map(Value::from).collect();
            Some(InheritedValues {
                path: folder.clone(),
                source: folder.clone(),
                values: Map::from_iter([("categories".to_string(), Value::Array(names))]),
                joined: vec!["categories".into()],
            })
        });
        let categories = categories.collect();
        let files = files.into_values().flatten().collect();
        let (mut collection, _) =
            self.collection(name, "posts", files, offered, &["layout"], categories);
        match folders.as_slice() {
            [folder] => collection.path.clone_from(folder),
            folders => {
                collection.path = self.at(self.site.collections_folder());
                let base = match collection.path.as_str() {
                    "" => String::new(),
                    path => format!("{path}/"),
                };
                let globs = folders.iter().map(|folder| {
                    let inside = folder.strip_prefix(&base).unwrap_or(folder);
                    format!("{}/**", escaped(inside))
                });
                collection.include = Some(globs.collect());
            }
        }
        collection
    }

    /// The pages: those at the top, and in each folder that has any.
    fn pages(&self, files: Vec<String>) -> Collection {
        let base = match self.source.as_str() {
            "" => String::new(),
            source => format!("{source}/"),
        };
        let inside = |path: &str| path.strip_prefix(&base).unwrap_or(path).to_string();
        let mut folders: Vec<String> = files
            .iter()
            .filter_map(|path| Some(inside(path).split_once('/')?.0.to_string()))
            .collect();
        folders.sort();
        folders.dedup();
        let types = self.site.extensions();
        let types = types.into_iter().filter(|name| is_content_extension(name));
        let pages = format!("*.{{{}}}", types.collect::<Vec<_>>().join(","));
        let mut include = vec![pages.clone()];
        let (special, plain): (Vec<_>, Vec<_>) =
            folders.iter().partition(|folder| folder.starts_with('_'));
        for folder in plain.iter().chain(&special) {
            include.push(format!("{}/**/{pages}", escaped(folder)));
        }
        // Posts and other folders that aren't pages can be inside.
        let hidden = plain
            .iter()
            .map(|folder| format!("{}/**/_*/**", escaped(folder)));
        let mut exclude: Vec<String> = hidden.collect();
        exclude.extend(self.site.texts("exclude").map(|pattern| {
            let pattern = pattern.trim_matches('/');
            match name_of(pattern).contains('.') || pattern.contains('*') {
                true => pattern.to_string(),
                false => format!("{pattern}/**"),
            }
        }));
        if !files
            .iter()
            .any(|path| name_of(path).eq_ignore_ascii_case("README.md"))
        {
            exclude.push("**/README.md".into());
        }
        let also = ["layout", "permalink"];
        let (collection, _) =
            self.collection("pages", "pages", files, &["title"], &also, Vec::new());
        Collection {
            path: self.source.clone(),
            include: Some(include),
            exclude: Some(exclude),
            ..collection
        }
    }
}

/// A folder's name as part of a glob.
pub(crate) fn escaped(name: &str) -> String {
    let mut out = String::new();
    for char in name.chars() {
        if "*?[]{}()!+@\\".contains(char) {
            out.push('\\');
        }
        out.push(char);
    }
    out
}

/// Posts that Jekyll passes over, which is easily missed.
fn undated_posts(posts: &[&str]) -> Option<Diagnostic> {
    let undated: Vec<&str> = posts
        .iter()
        .copied()
        .filter(|path| date_of(name_of(path)).is_none())
        .collect();
    let first = undated.first()?;
    let today = chrono::Local::now().format("%Y-%m-%d");
    let (subject, them) = match undated.len() {
        1 => (format!("{first} has"), "it"),
        count => (format!("{first} and {} more posts have", count - 1), "them"),
    };
    Some(Diagnostic {
        feature: "collections".into(),
        collection: Some("posts".into()),
        code: "undated-post".into(),
        message: format!(
            "{subject} no date in the file's name, so Jekyll leaves {them} out of the site. \
             Rename it to {today}-{}, for example.",
            name_of(first)
        ),
    })
}

pub(crate) fn load_jekyll_config(
    root: &str,
    io: &dyn ProjectIo,
) -> Result<Option<DerivedConfig>, String> {
    let site = JekyllSite::read(root, io);
    let source = site.folder("source", "");
    let layouts_folder = joined(&source, &site.folder("layouts_dir", "_layouts"));
    let config_files = marker_paths(ProjectEvidence::JekyllConfig);
    let mut config_file = config_files[0];
    for path in config_files {
        if io.path_exists(&format!("{root}/{path}"), None)? {
            config_file = path;
            break;
        }
    }
    let derive = Derive {
        root,
        io,
        site: &site,
        config_file,
        layouts: layouts(root, &layouts_folder, io)?,
        source,
    };

    let files = site_files(root, &jekyll_output(root, io), &site.extensions(), io)?;
    let mut posts: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut drafts: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut entries: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut pages = Vec::new();
    for path in &files {
        let Some(part) = site.part_in_site(path) else {
            continue;
        };
        let into = match part {
            Part::Post(folder) => posts.entry(derive.at(folder)).or_default(),
            Part::Draft(folder) => drafts.entry(derive.at(folder)).or_default(),
            Part::Entry(name) => entries.entry(name.to_string()).or_default(),
            Part::Page => {
                let has_fields = io.front_matter(&format!("{root}/{path}")).is_some();
                if !has_fields && !site.is_bare_page(path) {
                    continue;
                }
                &mut pages
            }
        };
        into.push(path.clone());
    }

    let mut content = Vec::new();
    // There's always a place for the first one.
    if posts.is_empty() {
        posts.insert(
            derive.at(&joined(site.collections_folder(), "_posts")),
            Vec::new(),
        );
    }
    let all: Vec<&str> = posts.values().flatten().map(String::as_str).collect();
    let diagnostics = undated_posts(&all).into_iter().collect();
    content.push(derive.dated("posts", posts));
    if !drafts.is_empty() {
        content.push(derive.dated("drafts", drafts));
    }
    for (name, _) in site.collections() {
        // These two have a meaning of their own.
        if matches!(name, "posts" | "drafts") {
            continue;
        }
        let files = entries.remove(name).unwrap_or_default();
        let folder = joined(site.collections_folder(), &format!("_{name}"));
        let (collection, _) =
            derive.collection(name, name, files, &["title"], &["layout"], Vec::new());
        content.push(Collection {
            path: derive.at(&folder),
            ..collection
        });
    }
    if !pages.is_empty() {
        add_apart(&mut content, vec![derive.pages(pages)], "site");
    }
    let data_folder = derive.at(&site.folder("data_dir", "_data"));
    let data = data_collections(root, &data_folder, io)?;
    // These themes say who wrote a post by a key of _data/authors.yml.
    let theme = ["theme", "remote_theme"]
        .into_iter()
        .filter_map(|name| site.text(name));
    let theme: String = theme.collect();
    let by_key = ["minimal-mistakes", "jekyll-theme-chirpy"]
        .iter()
        .any(|name| theme.contains(name))
        && data.iter().any(|entry| entry.name == "authors");
    if by_key {
        let posts = content.iter_mut().find(|entry| entry.name == "posts");
        if let Some(posts) = posts {
            if !posts.fields.iter().any(|field| field.name == "author") {
                posts.fields.extend(known_field("author", &[]));
            }
        }
    }
    add_apart(&mut content, data, "data");
    let certain: &[&str] = if by_key { &["author", "authors"] } else { &[] };
    link_references(root, &mut content, &files, certain, io);
    add_apart(&mut content, settings_file(root, config_file, io)?, "file");
    Ok(derived(content, diagnostics))
}

pub struct JekyllAdapter;

pub static JEKYLL_ADAPTER: JekyllAdapter = JekyllAdapter;

impl ProjectAdapter for JekyllAdapter {
    fn kind(&self) -> ProjectType {
        ProjectType::Jekyll
    }

    fn layout(&self, root: &str, io: &dyn ProjectIo) -> SiteLayout {
        jekyll_layout(root, io, &jekyll_output(root, io))
    }

    fn load_derived_config(
        &self,
        root: &str,
        io: &dyn ProjectIo,
    ) -> Result<Option<DerivedConfig>, String> {
        load_jekyll_config(root, io)
    }

    fn body_syntax(&self, path: &str, shortcodes: &Arc<Shortcodes>) -> BodySyntax {
        BodySyntax::for_markdown(path, TemplateSyntax::LIQUID, Some(shortcodes))
    }

    fn schema_sources(&self, _root: &str, _io: &dyn ProjectIo) -> Option<SchemaSources> {
        None
    }

    fn invalidations(&self, root: &str, _config: Option<&SiteConfig>) -> Vec<InvalidationRule> {
        let settings = marker_paths(ProjectEvidence::JekyllConfig);
        let settings: Vec<_> = settings
            .into_iter()
            .chain(["Gemfile"])
            .map(|path| PathMatcher::exact(format!("{root}/{path}")))
            .collect();
        let with = |globs: &[&str]| -> Vec<PathMatcher> {
            let globs = globs.iter();
            let globs = globs.map(|glob| PathMatcher::glob(format!("{root}/{glob}")));
            settings.iter().cloned().chain(globs).collect()
        };
        let mut rules: Vec<_> = project_type_rules(root).collect();
        rules.push(InvalidationRule {
            paths: with(&["**CNAME"]),
            refresh: InvalidationScope::SiteUrl,
        });
        rules.push(InvalidationRule {
            paths: with(&["**.html"]),
            refresh: InvalidationScope::Routes,
        });
        rules.push(InvalidationRule {
            paths: with(&["**.yml", "**.yaml", "**.json", "**.toml", "**_layouts/**"]),
            refresh: InvalidationScope::DerivedConfig,
        });
        rules
    }

    fn file_routes(&self, site: &SiteFiles) -> Vec<FileRoute> {
        jekyll_routes(site)
    }

    fn page_list(&self, _root: &str, _io: &dyn ProjectIo) -> Option<PageList> {
        None
    }

    fn site_address(&self, root: &str, io: &dyn ProjectIo) -> Option<String> {
        jekyll_setting(root, "url", io)
    }

    fn dev_server(&self, root: &str, io: &dyn ProjectIo) -> Result<FrameworkServer, String> {
        jekyll_server(root, io)
    }

    fn output_paths(&self, root: &str, io: &dyn ProjectIo) -> Vec<String> {
        jekyll_output(root, io)
    }

    fn watch_ignores(&self) -> Vec<IgnoreRule> {
        Vec::new()
    }

    /// The layout that the others have. Without one, a post is a bare text.
    fn starting_content(
        &self,
        entry: &NewEntry,
        io: &dyn ProjectIo,
    ) -> Result<Option<StartingContent>, String> {
        let Some(collection) = entry.collection else {
            return Ok(None);
        };
        let mut more = like_siblings(entry, &["layout"], io)?;
        let given = collection.inherited.iter().flatten();
        let mut given = given.filter(|given| given.applies_to(entry.path));
        let inherits = given.any(|given| given.values.contains_key("layout"));
        let site = JekyllSite::read(entry.root, io);
        let is_post = matches!(
            site.part_in_site(entry.path),
            Some(Part::Post(_) | Part::Draft(_))
        );
        if more.is_empty() && !inherits && is_post {
            let folder = joined(
                &site.folder("source", ""),
                &site.folder("layouts_dir", "_layouts"),
            );
            if layouts(entry.root, &folder, io)?
                .iter()
                .any(|name| name == "post")
            {
                more.insert("layout".into(), "post".into());
            }
        }
        Ok(Some(starting_with(entry, &more)))
    }

    /// Posts are what's in a folder for them, whatever the collection is called
    /// and whoever described it.
    fn settle(&self, root: &str, config: &mut SiteConfig, io: &dyn ProjectIo) {
        let site = JekyllSite::read(root, io);
        for collection in &mut config.content {
            let entry = new_entry_folder(collection).map(|folder| format!("{folder}/untitled.md"));
            let part = entry.as_deref().and_then(|path| site.part_in_site(path));
            if let (Some(Part::Post(_)), Some(name)) = (part, &mut collection.filename_fallback) {
                if !name.starts_with(DATED) {
                    name.insert_str(0, DATED);
                }
            }
        }
    }

    /// Jekyll takes a post's date from its name, and leaves out one without.
    fn entry_name(&self, path: &str, wanted: &str) -> String {
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        let is_post = folder.split('/').any(|name| name == "_posts");
        match date_of(name).filter(|_| is_post && date_of(wanted).is_none()) {
            Some(date) => format!("{date}{wanted}"),
            None => wanted.to_string(),
        }
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            derives_collections: true,
            component_blocks: None,
            entry_ids: None,
        }
    }
}
