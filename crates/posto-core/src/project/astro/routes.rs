//! Astro's pages: the files in `src/pages`, what its dynamic pages make of the
//! entries of content collections, and Starlight's docs.

use crate::js::ast::{Arena, ExportName};
use crate::js::eval::{Evaluator, External, Function, Node, Properties, Value};
use crate::js::modules::Modules;
use crate::js::JsValue;
use crate::project::astro::config::{astro_config, old_ids, OldIds};
use crate::project::astro::config_source::{has_no_loader, source_folder};
use crate::project::entry_ids::{collection_entry_id, path_entry_id};
use crate::project::js_config::{text, JsConfig};
use crate::project::routes::{split_path, FileRoute, SiteFiles};
use crate::schema::matching::{collection_files, path_in_collection};
use crate::types::FileEntry;
use regex::Regex;
use std::collections::HashSet;
use std::sync::LazyLock;

/// Extensions of files in the pages folder that are pages. Scripts there make
/// feeds and images.
const PAGES: [&str; 10] = [
    "astro", "md", "mdx", "markdown", "mdown", "mkdn", "mkd", "mdwn", "html", "htm",
];

/// The part of a page's path that comes from its entry: `[...slug]` or `[id]`.
static PARAMETER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[(\.\.\.)?(\w+)\]").unwrap());

/// One entry of a content collection.
struct Entry<'a> {
    file: &'a FileEntry,
    collection: &'a str,
    id: String,
    /// Its `id`, where that's its file and `slug` is the ID.
    file_id: Option<String>,
}

struct DynamicPage {
    /// `/blog/[...slug]`
    pattern: String,
    /// Those it reads, by name.
    collections: Vec<String>,
    parameters: Vec<Part>,
    /// Only the values together may name an entry, as a year and a week do. It
    /// has a page if no other entry has the same.
    together: bool,
}

pub(crate) fn astro_routes(site: &SiteFiles) -> Vec<FileRoute> {
    // Set to something that can't be worked out, anything here would be a guess.
    let Some(source) = source_folder(site.root, site.io) else {
        return Vec::new();
    };
    let config = astro_config(site.root, site.io);
    let entries = collection_entries(site, &source);

    let arena = Arena::default();
    let modules = Modules::new(&arena, site.io);
    let mut routes = Vec::new();
    let mut dynamic = Vec::new();
    for (file, pattern) in pages(site, &source) {
        for (pattern, own) in localized(&config, &pattern) {
            if !pattern.contains('[') {
                routes.push(FileRoute::new(&file, &pattern, own));
            } else if let Some(page) = dynamic_page(&modules, &file, pattern) {
                dynamic.push(page);
            }
        }
    }
    name_collections(&mut dynamic, &entries);
    // The likeliest first.
    dynamic.sort_by_key(|page| page.together);
    for page in &dynamic {
        let rendered = entries
            .iter()
            .filter(|entry| page.collections.iter().any(|name| name == entry.collection));
        let paths: Vec<_> = rendered
            .filter_map(|entry| Some((entry, page.path_of(entry)?)))
            .collect();
        if page.together {
            let different: HashSet<_> = paths.iter().map(|(_, path)| path).collect();
            if paths.len() < 2 || different.len() < paths.len() {
                continue;
            }
        }
        let pages = paths.iter();
        routes.extend(pages.map(|(entry, path)| FileRoute::new(entry.file.key(), path, false)));
    }
    if config.imports("@astrojs/starlight") {
        let docs = entries.iter().filter(|entry| entry.collection == "docs");
        routes.extend(docs.map(|entry| {
            let id = if entry.id == "index" { "" } else { &entry.id };
            FileRoute::new(entry.file.key(), &format!("/{id}"), true)
        }));
    }
    if config.text(&["trailingSlash"]).as_deref() == Some("always") {
        for page in &mut routes {
            if !page.route.ends_with('/') {
                page.route.push('/');
            }
        }
    }
    routes
}

/// The entries of the site's collections. A file can be in several of them.
fn collection_entries<'a>(site: &SiteFiles<'a>, source: &str) -> Vec<Entry<'a>> {
    let id = |file: &FileEntry, path: &str| match &file.data_entry {
        Some(entry) => entry.id.clone(),
        None => path_entry_id(path, own_slug(file)),
    };
    let old_ids = old_ids(site.root, site.io);
    let collections = site.config.content.iter();
    let mut entries: Vec<_> = collections
        .flat_map(|collection| {
            let old_ids = old_ids.filter(|_| has_no_loader(collection, source));
            let files = collection_files(collection, site.root, site.groups);
            files.map(move |file| {
                let path = path_in_collection(collection, site.root, &file.path);
                let path = path.unwrap_or(&file.name);
                Entry {
                    file,
                    collection: &collection.name,
                    id: match old_ids {
                        Some(OldIds::Instead) if own_slug(file).is_none() => path.to_string(),
                        _ if collection.plain_entry_ids == Some(true) => {
                            collection_entry_id(collection, path, None)
                        }
                        _ => id(file, path),
                    },
                    file_id: (old_ids == Some(OldIds::Beside)).then(|| path.to_string()),
                }
            })
        })
        .collect();
    // Without schemas, before Astro has run, collections are folders.
    if site.config.content.is_empty() {
        let content = format!("{source}/content/");
        let content = content.trim_start_matches('/');
        entries.extend(site.entries().filter_map(|(file, path)| {
            let (collection, path) = path.strip_prefix(content)?.split_once('/')?;
            Some(Entry {
                file,
                collection,
                id: id(file, path),
                file_id: None,
            })
        }));
    }
    entries
}

/// The `slug` in an entry's frontmatter, which Astro takes as it is.
fn own_slug(file: &FileEntry) -> Option<&str> {
    let slug = file.frontmatter.as_ref()?.get("slug")?.as_str();
    Some(slug).filter(|slug| !slug.is_empty())
}

/// The files in the pages folder, with the path each is served at.
fn pages(site: &SiteFiles, source: &str) -> Vec<(String, String)> {
    let folder = match source {
        "" => format!("{}/pages", site.root),
        source => format!("{}/{source}/pages", site.root),
    };
    let files = site.io.list_dir_files_optional(&folder, &PAGES);
    let files = files.ok().flatten().unwrap_or_default().into_iter();
    files
        .filter_map(|file| {
            let path = file.path.strip_prefix(&folder)?.to_string();
            if path.contains("/_") {
                return None;
            }
            let (parent, name, _) = split_path(&path);
            let pattern = match name {
                "index" if parent == "/" => parent,
                "index" => parent.trim_end_matches('/'),
                _ => path.rsplit_once('.')?.0,
            };
            Some((file.path.clone(), pattern.to_string()))
        })
        .collect()
}

/// A page's path, and its paths in the languages that fall back to its own.
/// Says of each whether the page is sure to be there.
fn localized(config: &JsConfig, pattern: &str) -> Vec<(String, bool)> {
    let mut paths = vec![(pattern.to_string(), true)];
    let JsValue::Object(fallback) = config.get(&["i18n", "fallback"]) else {
        return paths;
    };
    let is_locale = |folder: &str| match config.get(&["i18n", "locales"]) {
        JsValue::Array(locales) => locales
            .iter()
            .any(|locale| text(locale).or(text(locale.get("path"))) == Some(folder)),
        _ => false,
    };
    let first = pattern[1..].split('/').next().unwrap_or_default();
    let prefixed = is_locale(first)
        || *config.get(&["i18n", "routing", "prefixDefaultLocale"]) == JsValue::Bool(true);
    let (language, page) = match text(config.get(&["i18n", "defaultLocale"])) {
        Some(language) if !prefixed => (language, pattern),
        _ => (first, &pattern[1 + first.len()..]),
    };
    for (to, from) in fallback {
        if text(from) == Some(language) {
            let path = format!("/{to}{page}");
            paths.push((path.trim_end_matches('/').to_string(), false));
        }
    }
    paths
}

/// What a dynamic page makes of its entries, if it makes a page of each.
fn dynamic_page(modules: &Modules, file: &str, pattern: String) -> Option<DynamicPage> {
    let names: Vec<_> = PARAMETER
        .captures_iter(&pattern)
        .map(|parameter| parameter[2].to_string())
        .collect();
    let page = Page(Evaluator::new(modules));
    let paths = ExportName::Named("getStaticPaths".into());
    let mut collection = None;
    let mut parameters = None;
    let mut together = false;
    match page.0.export(file, &paths) {
        Some(Value::Function(paths)) => {
            let given = page.paths_of(&paths, vec![Value::Given]);
            let mut kinds = given.iter().filter_map(|params| {
                let parts = names.iter().map(|name| page.part(params.get(name)?));
                parts.collect::<Option<Vec<_>>>()
            });
            parameters = kinds.clone().find(|parts| of_one_entry(parts));
            if parameters.is_none() {
                parameters = kinds.find(|parts| may_be_of_one_entry(parts));
                together = parameters.is_some();
            }
            // What it's given is `paginate`, which spreads a list over pages.
            let understood = !given.is_empty() || paths.takes_arguments();
            if understood && parameters.is_none() {
                return None;
            }
        }
        Some(_) => {}
        // Rendered on request, with the address naming the entry.
        None => {
            let read = page.0.variables(file);
            collection = read.iter().find_map(|value| page.collection_of(value));
        }
    }
    let parameters = match parameters {
        Some(parameters) => parameters,
        // Likely the entry's ID, wherever it comes from.
        None if matches!(&names[..], [name] if name == "id" || name == "slug") => {
            vec![Part::Id(None)]
        }
        None if names.len() == 1 && collection.is_some() => vec![Part::Id(None)],
        None => return None,
    };
    let known = parameters.iter().find_map(Part::collection);
    Some(DynamicPage {
        pattern,
        collections: known.or(collection).into_iter().collect(),
        parameters,
        together,
    })
}

/// Whether these name one entry. One entry has only one ID, so two of them are
/// those of several.
fn of_one_entry(parts: &[Part]) -> bool {
    let ids = parts.iter().filter(|part| part.is_id());
    ids.count() < 2 && parts.iter().any(Part::names_entry)
}

/// Whether these may name one entry together, though none does alone.
fn may_be_of_one_entry(parts: &[Part]) -> bool {
    let fields = parts.iter().filter(|part| matches!(part, Part::Field(..)));
    fields.count() > 1
}

/// What a parameter of a page is of the entry the page is for. Those of an
/// entry know its collection, if that's clear.
#[derive(Clone, Debug, PartialEq)]
enum Part {
    /// The entry's ID, or `slug` as it used to be called.
    Id(Option<String>),
    /// What's written as its `id`, which used to be its file.
    FileId(Option<String>),
    /// Its ID a folder at a time, over several parameters.
    IdFolders(Option<String>),
    Field(Option<String>, String),
    Text(String),
    Joined(Vec<Part>),
}

impl Part {
    fn is_id(&self) -> bool {
        matches!(self, Self::Id(_) | Self::FileId(_))
    }

    fn collection(&self) -> Option<String> {
        match self {
            Self::Id(name) | Self::FileId(name) | Self::IdFolders(name) | Self::Field(name, _) => {
                name.clone()
            }
            Self::Joined(parts) => parts.iter().find_map(Self::collection),
            Self::Text(_) => None,
        }
    }

    /// Whether it tells the entry from others. A page for each category or
    /// author isn't an entry's.
    fn names_entry(&self) -> bool {
        match self {
            Self::Id(_) | Self::FileId(_) | Self::IdFolders(_) => true,
            Self::Field(_, name) => {
                let name = name.to_lowercase();
                let addresses = ["slug", "path", "link", "url"];
                name == "id" || addresses.iter().any(|word| name.contains(word))
            }
            Self::Joined(parts) => parts.iter().any(Self::names_entry),
            Self::Text(_) => false,
        }
    }
}

/// Reads the script of a page.
struct Page<'m, 'a>(Evaluator<'m, 'a>);

impl<'a> Page<'_, 'a> {
    /// The parameters of each kind of path that a function returns, or puts in
    /// the list it returns.
    fn paths_of(&self, function: &Function<'a>, args: Vec<Value<'a>>) -> Vec<Properties<'a>> {
        self.0.step(Vec::new(), || {
            let mut paths = self.paths_in(&self.0.apply(function, args.clone()));
            for effect in self.0.effects(function, args) {
                let Some((list, method, given)) = self.0.method(&effect) else {
                    continue;
                };
                let given = given.first().map(|given| self.0.value(given));
                match (method, given) {
                    ("push", Some(path)) => paths.extend(self.paths_in(&path)),
                    ("forEach", Some(Value::Function(each))) => {
                        let item = Value::item_of(self.0.value(&list));
                        paths.extend(self.paths_of(&each, vec![item]));
                    }
                    _ => {}
                }
            }
            paths
        })
    }

    /// The same of a path or a list of them.
    fn paths_in(&self, value: &Value<'a>) -> Vec<Properties<'a>> {
        self.0.step(Vec::new(), || match value {
            // `Promise.all(posts.map(…))`
            Value::Call(function, args) if function.is_named(&["Promise", "all"]) => {
                let list = args.first().map(|list| self.0.value(list));
                list.map(|list| self.paths_in(&list)).unwrap_or_default()
            }
            Value::Node(node) => {
                if let Some(path) = self.0.object(node) {
                    let params = match path.get("params") {
                        Some(Value::Node(params)) => self.0.object(params),
                        _ => None,
                    };
                    return params.into_iter().collect();
                }
                if let Some(items) = self.0.items(node) {
                    return items.iter().flat_map(|item| self.paths_in(item)).collect();
                }
                let Some((list, method, given)) = self.0.method(node) else {
                    return Vec::new();
                };
                let list = self.0.value(&list);
                let each = given.first().map(|each| self.0.value(each));
                match (method, each) {
                    ("map" | "flatMap", Some(Value::Function(each))) => {
                        self.paths_of(&each, vec![Value::item_of(list)])
                    }
                    ("reduce", Some(Value::Function(each))) => {
                        self.paths_of(&each, vec![Value::Unknown, Value::item_of(list)])
                    }
                    // Sorted, filtered or flattened.
                    _ => self.paths_in(&list),
                }
            }
            _ => Vec::new(),
        })
    }

    /// The collection that a list has entries of, or an entry is from.
    fn collection_of(&self, value: &Value<'a>) -> Option<String> {
        self.0.step(None, || match value {
            Value::Call(function, args)
                if function.is_from_content(&["getCollection", "getLiveCollection"]) =>
            {
                self.0.text(&self.0.value(args.first()?))
            }
            Value::Call(function, args)
                if function.is_from_content(&["getEntry", "getEntryBySlug", "getLiveEntry"]) =>
            {
                let entry = self.0.value(args.get(1)?);
                // Always the same one isn't what the page is about.
                match self.0.text(&entry) {
                    Some(_) => None,
                    None => self.0.text(&self.0.value(args.first()?)),
                }
            }
            Value::Node(node) => {
                let (list, _, _) = self.0.method(node)?;
                self.collection_of(&self.0.value(&list))
            }
            _ => None,
        })
    }

    /// What a value is of the entry, as far as it can be told.
    fn part(&self, value: &Value<'a>) -> Option<Part> {
        if let Some(text) = self.0.text(value) {
            return Some(Part::Text(text));
        }
        self.0.step(None, || match value {
            Value::Item(list, path) => {
                let path: Vec<_> = path.iter().map(String::as_str).collect();
                match path[..] {
                    // `const [lang, ...slug] = post.id.split('/')`
                    [] => match self.part(list)? {
                        part @ Part::IdFolders(_) => Some(part),
                        _ => None,
                    },
                    // The other entry's ID is what a reference is stored as.
                    ["data", field] | ["data", field, "id" | "slug"] => {
                        Some(Part::Field(self.collection_of(list), field.to_string()))
                    }
                    [.., "id"] if !path.contains(&"data") => {
                        Some(Part::FileId(self.collection_of(list)))
                    }
                    [.., "slug"] if !path.contains(&"data") => {
                        Some(Part::Id(self.collection_of(list)))
                    }
                    _ => None,
                }
            }
            Value::Node(node) => self.part_of_node(node),
            // `String(post.id)`
            Value::Call(_, args) => self.id_given(args),
            _ => None,
        })
    }

    fn part_of_node(&self, node: &Node<'a>) -> Option<Part> {
        if let Some(pieces) = self.0.pieces(node) {
            let parts = pieces.into_iter().map(|piece| match piece {
                Ok(text) => Some(Part::Text(text)),
                Err(value) => self.part(&value),
            });
            return Some(Part::Joined(parts.collect::<Option<_>>()?));
        }
        if let Some(values) = self.0.alternatives(node) {
            return values.iter().find_map(|value| self.part(value));
        }
        if let Some((receiver, method, args)) = self.0.method(node) {
            return match self.part(&self.0.value(&receiver)) {
                Some(Part::Id(collection) | Part::FileId(collection)) if method == "split" => {
                    Some(Part::IdFolders(collection))
                }
                // Joined again, or tidied up.
                Some(part) => Some(part),
                None => self.id_given(&args),
            };
        }
        self.id_given(&self.0.given_to(node))
    }

    /// The ID that a function is given, which may well return it as it is:
    /// `getPath(post.id)`.
    fn id_given(&self, args: &[Node<'a>]) -> Option<Part> {
        let mut parts = args.iter().filter_map(|arg| self.part(&self.0.value(arg)));
        parts.find(Part::is_id)
    }
}

impl External {
    fn is_named(&self, path: &[&str]) -> bool {
        self.path == path
    }

    fn is_from_content(&self, names: &[&str]) -> bool {
        names.iter().any(|name| self.is(&["astro:content"], name))
    }
}

/// Finds collections for the pages that don't name theirs, because a package
/// reads it: the one that the page's folder is named after, or the only one
/// left.
fn name_collections(pages: &mut [DynamicPage], entries: &[Entry]) {
    let mut left: Vec<&str> = entries.iter().map(|entry| entry.collection).collect();
    left.sort();
    left.dedup();
    for page in pages.iter_mut().filter(|page| page.collections.is_empty()) {
        let mut folders = page.pattern.split('/').filter(|name| !name.contains('['));
        let folder = folders.next_back().unwrap_or_default();
        if left.contains(&folder) {
            page.collections.push(folder.to_string());
        }
    }
    left.retain(|name| {
        let mut named = pages.iter().flat_map(|page| &page.collections);
        !named.any(|known| known == name)
    });
    let mut unnamed: Vec<_> = pages
        .iter_mut()
        .filter(|page| page.collections.is_empty())
        .collect();
    if let ([page], [collection]) = (&mut unnamed[..], &left[..]) {
        page.collections.push(collection.to_string());
    }
}

impl DynamicPage {
    /// Where an entry's page is, if it can have one.
    fn path_of(&self, entry: &Entry) -> Option<String> {
        let mut folders = entry.id.split('/');
        let mut path = self.pattern.clone();
        let parameters = PARAMETER.captures_iter(&self.pattern);
        for (part, parameter) in self.parameters.iter().zip(parameters) {
            let rest = parameter.get(1).is_some();
            let text = match part {
                Part::IdFolders(_) if rest => folders.by_ref().collect::<Vec<_>>().join("/"),
                Part::IdFolders(_) => folders.next()?.to_string(),
                part => entry.text_of(part)?,
            };
            let text = text.trim_matches('/');
            if !rest && (text.is_empty() || text.contains('/')) {
                return None;
            }
            path = path.replacen(&parameter[0], text, 1);
        }
        let path = path.replace("//", "/");
        let path = path.trim_end_matches('/');
        Some(if path.is_empty() { "/" } else { path }.to_string())
    }
}

impl Entry<'_> {
    fn text_of(&self, part: &Part) -> Option<String> {
        match part {
            Part::Id(_) => Some(self.id.clone()),
            Part::FileId(_) => Some(self.file_id.as_ref().unwrap_or(&self.id).clone()),
            Part::Field(_, name) => self.file.frontmatter.as_ref()?.get(name).cloned(),
            Part::Text(text) => Some(text.clone()),
            Part::Joined(parts) => parts.iter().map(|part| self.text_of(part)).collect(),
            _ => None,
        }
    }
}
