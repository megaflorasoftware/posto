//! A Hugo site's content as collections: a section each, the pages in no
//! section, the pages of sections themselves, and those of terms. Hugo has no
//! schemas, so their fields are what archetypes and the pages have.

use super::archetype::{humanize, render, Archetype, Page, BUILT_IN};
use super::cascade::{inherited, SectionPage};
use super::config::{ContentFolder, HugoConfig};
use crate::frontmatter::FrontMatter;
use crate::project::adapter::DerivedConfig;
use crate::project::data_files::data_collections;
use crate::project::folders::is_within;
use crate::schema::matching::named_folders;
use crate::schema::usage::{sample, FieldUsage};
use crate::types::{
    Collection, EntryLayout, Field, InheritedValues, ListOption, ProjectIo, SiteConfig,
};
use regex::Regex;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// Hugo renders others too, but Posto can't edit them.
const EXTENSIONS: [&str; 4] = ["md", "markdown", "html", "htm"];

/// The collections that aren't a section. No folder can be called this and
/// have content, so `.posto` can name them.
pub(crate) const PAGES: &str = "_pages";
pub(crate) const SECTION_PAGES: &str = "_index";

/// A page's file.
struct Entry {
    /// Relative to the site.
    path: String,
    /// In all of the site's content, whichever folder that's from.
    inside: String,
}

/// The files that make a collection.
#[derive(Default)]
struct Group {
    entries: Vec<Entry>,
    /// How many of them are a folder.
    bundles: usize,
    /// Files that Hugo is told to leave alone, relative to the site.
    ignored: Vec<String>,
}

struct Content {
    folders: Vec<ContentFolder>,
    sections: BTreeMap<String, Group>,
    pages: Group,
    section_pages: Group,
    terms: BTreeMap<String, Group>,
}

fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn joined(folder: &str, inside: &str) -> String {
    match (folder, inside) {
        ("", inside) => inside.to_string(),
        (folder, "") => folder.to_string(),
        (folder, inside) => format!("{folder}/{inside}"),
    }
}

impl Content {
    fn read(root: &str, config: &HugoConfig, io: &dyn ProjectIo) -> Result<Self, String> {
        let taxonomies = config.taxonomies();
        let ignored = config.get(&["ignoreFiles"]).and_then(Value::as_array);
        let ignored: Vec<Regex> = ignored
            .into_iter()
            .flatten()
            .filter_map(|pattern| Regex::new(pattern.as_str()?).ok())
            .collect();
        let mut content = Self {
            folders: config.content_folders(),
            sections: BTreeMap::new(),
            pages: Group::default(),
            section_pages: Group::default(),
            terms: BTreeMap::new(),
        };
        for folder in &content.folders {
            let base = format!("{root}/{}", folder.path);
            let listed = io.list_dir_files_optional(&base, &EXTENSIONS)?;
            let mut files: Vec<String> = listed
                .into_iter()
                .flatten()
                .filter_map(|file| {
                    let inside = file.path.strip_prefix(&base)?.strip_prefix('/')?;
                    Some(inside.to_string())
                })
                .collect();
            files.sort();
            // What's beside an index file belongs to its page.
            let bundles: HashSet<&str> = files
                .iter()
                .filter(|path| name_of(path).starts_with("index."))
                .filter_map(|path| path.rsplit_once('/').map(|(folder, _)| folder))
                .collect();
            for file in &files {
                let entry = Entry {
                    path: format!("{}/{file}", folder.path),
                    inside: joined(&folder.section, file),
                };
                let name = name_of(file);
                let in_bundle = |path: &str| {
                    let mut above = path.match_indices('/').map(|(at, _)| &path[..at]);
                    above.any(|folder| bundles.contains(folder))
                };
                let own = file.rsplit_once('/').map_or("", |(folder, _)| folder);
                let is_bundle = name.starts_with("index.") && bundles.contains(own);
                let is_resource = match is_bundle {
                    true => in_bundle(own),
                    false => in_bundle(file),
                };
                let is_ignored = ignored.iter().any(|pattern| pattern.is_match(&entry.path));
                let section = entry.inside.split_once('/').map(|(section, _)| section);
                let top_bundle = is_bundle && entry.inside.matches('/').count() == 1;
                let section = section.filter(|_| !top_bundle);
                let is_index = name.starts_with("_index.");
                let is_term = is_index
                    && entry.inside.matches('/').count() > 1
                    && section.is_some_and(|name| taxonomies.iter().any(|known| known == name));
                let group = match section {
                    Some(name) if is_term => content.terms.entry(name.to_string()).or_default(),
                    _ if is_index => &mut content.section_pages,
                    // What's beside a page at the top is in no section.
                    Some(name) if !(is_resource && bundles.contains(name)) => {
                        content.sections.entry(name.to_string()).or_default()
                    }
                    _ => &mut content.pages,
                };
                if is_ignored {
                    group.ignored.push(entry.path);
                } else if !is_resource {
                    // Text beside a page can be edited like any other, but
                    // doesn't say what pages are like.
                    group.bundles += usize::from(is_bundle);
                    group.entries.push(entry);
                }
            }
        }
        content
            .sections
            .retain(|_, section| !section.entries.is_empty());
        Ok(content)
    }

    /// The folders in the site that make up a part of its content.
    fn places(&self, section: &str) -> Vec<String> {
        let folders = self.folders.iter().filter_map(|folder| {
            let inner = match folder.section.as_str() {
                "" => section,
                // Mounted there, or in there.
                mounted => match mounted.strip_prefix(section)? {
                    "" => "",
                    _ if section.is_empty() || mounted[section.len()..].starts_with('/') => "",
                    _ => return None,
                },
            };
            Some(joined(&folder.path, inner))
        });
        folders.collect()
    }
}

/// The innermost folder that all of these are in.
fn common_folder(folders: &[String]) -> String {
    let mut common: Vec<&str> = folders
        .first()
        .map_or_else(Vec::new, |folder| folder.split('/').collect());
    for folder in folders {
        let shared = common.iter().zip(folder.split('/'));
        let shared = shared.take_while(|(a, b)| *a == b).count();
        common.truncate(shared);
    }
    common.join("/")
}

/// As a glob that only matches itself.
fn literal(path: &str) -> String {
    let mut glob = String::with_capacity(path.len());
    for char in path.chars() {
        if "\\*?[]{}()!+@|".contains(char) {
            glob.push('\\');
        }
        glob.push(char);
    }
    glob
}

/// A collection in some folders, holding what's in them by `globs`; all of it
/// when there are none.
fn collection(name: &str, label: String, folders: &[String], globs: &[&str]) -> Collection {
    let path = common_folder(folders);
    let mut include = Vec::new();
    for folder in folders {
        let folder = folder.strip_prefix(&path).unwrap_or(folder);
        let folder = literal(folder.trim_start_matches('/'));
        if globs.is_empty() && !folder.is_empty() {
            include.push(format!("{folder}/**"));
        }
        include.extend(globs.iter().map(|glob| joined(&folder, glob)));
    }
    Collection {
        name: name.to_string(),
        label: Some(label),
        path,
        include: (!include.is_empty()).then_some(include),
        ..Collection::default()
    }
}

impl Group {
    fn front_matter<'a>(
        &'a self,
        root: &'a str,
        io: &'a dyn ProjectIo,
    ) -> impl Iterator<Item = std::sync::Arc<FrontMatter>> + 'a {
        sample(&self.entries)
            .filter_map(move |entry| io.front_matter(&format!("{root}/{}", entry.path)))
    }

    /// New entries are named as most of these are.
    fn filename(&self, config: &HugoConfig, folder_archetype: bool) -> String {
        let count = |test: &dyn Fn(&str) -> bool| {
            let names = self.entries.iter().map(|entry| name_of(&entry.path));
            names.filter(|name| test(name)).count()
        };
        let all = self.entries.len();
        let extension = |name: &str| count(&|other| other.ends_with(&format!(".{name}"))) * 2 > all;
        let extension = ["markdown", "html"]
            .into_iter()
            .find(|name| extension(name))
            .unwrap_or("md");
        let language = format!(".{}", config.default_language());
        let named = count(&|name| {
            let base = name.rsplit_once('.').map_or(name, |(base, _)| base);
            base.ends_with(&language)
        });
        // Where it's in the name of the default language's own files too.
        let has_folder = |folder: &ContentFolder| folder.language.is_some();
        let languages = config.languages().len();
        let is_named = named * languages.max(1) * 2 > all
            && named > 0
            && !config.content_folders().iter().any(has_folder);
        let language = if is_named { language.as_str() } else { "" };
        match self.bundles * 2 > all || (all == 0 && folder_archetype) {
            true => format!("{{primary}}/index{language}.{extension}"),
            false => format!("{{primary}}{language}.{extension}"),
        }
    }
}

/// What Hugo itself does with a key, if anything.
fn known_field(name: &str) -> Option<Field> {
    let name = name.to_lowercase();
    let (kind, list, description) = match name.as_str() {
        "title" => ("string", false, ""),
        "linktitle" => ("string", false, "A shorter title, for menus and links."),
        "description" => ("text", false, "For search engines and previews."),
        "summary" => ("text", false, "Shown in lists instead of the text's start."),
        "date" => ("date", false, ""),
        "publishdate" | "pubdate" | "published" => {
            ("date", false, "The page isn't built before this.")
        }
        "expirydate" | "unpublishdate" => ("date", false, "The page isn't built after this."),
        "lastmod" | "modified" => ("date", false, "When it was last changed."),
        "draft" => ("boolean", false, "Drafts aren't on the published site."),
        "weight" => ("number", false, "Pages with a lower one come first."),
        "slug" => ("string", false, "The last part of the page's address."),
        "url" => ("string", false, "The page's whole address."),
        "aliases" => ("string", true, "Older addresses that lead here."),
        "keywords" => ("string", true, ""),
        "images" => ("image", true, "For previews on social networks."),
        "layout" => ("string", false, "The template that shows the page."),
        "type" => (
            "string",
            false,
            "The kind of page, which picks its templates.",
        ),
        "translationkey" => ("string", false, "The same for a page in every language."),
        "outputs" => ("string", true, ""),
        "markup" => ("string", false, ""),
        "headless" | "iscjklanguage" => ("boolean", false, ""),
        _ => return None,
    };
    Some(Field {
        kind: kind.into(),
        list: list.then_some(ListOption::Enabled(true)),
        description: (!description.is_empty()).then(|| description.to_string()),
        ..Field::default()
    })
}

struct Fields<'a> {
    root: &'a str,
    config: &'a HugoConfig,
    io: &'a dyn ProjectIo,
    now: chrono::DateTime<chrono::FixedOffset>,
    /// The terms in use, by the field that has them.
    terms: BTreeMap<String, Vec<String>>,
}

impl Fields<'_> {
    /// What an archetype gives new pages. Its values aren't used, only keys.
    fn archetype(&self, section: &str, folder: bool) -> Option<Map<String, Value>> {
        let found = Archetype::find(self.root, self.config, section, folder, self.io)?;
        self.keys_of(&found.source, section)
    }

    fn keys_of(&self, archetype: &str, section: &str) -> Option<Map<String, Value>> {
        let path = joined(section, "untitled.md");
        let page = Page {
            config: self.config,
            path: &path,
            now: self.now,
        };
        Some(FrontMatter::read(&render(archetype, &page).content)?.values)
    }

    fn known(&self, name: &str, usage: &FieldUsage) -> Option<Field> {
        if let Some(terms) = self.terms.get(&name.to_lowercase()) {
            let mut field = Field {
                kind: "string".into(),
                list: Some(ListOption::Enabled(true)),
                ..Field::default()
            };
            field.options.suggestions = (!terms.is_empty()).then(|| terms.clone());
            return Some(field);
        }
        let mut field = known_field(name)?;
        if matches!(name.to_lowercase().as_str(), "layout" | "type") {
            let used = usage.used_values(name);
            field.options.suggestions = (!used.is_empty()).then_some(used);
        }
        Some(field)
    }

    /// What pages only get from the sections above them can be set in one too.
    fn add_inherited(&self, fields: &mut Vec<Field>, inherited: &[InheritedValues]) {
        let mut usage = FieldUsage::ignoring_case();
        for given in inherited {
            usage.add_template(&given.values);
        }
        for field in usage.fields(&|name| self.known(name, &usage)) {
            let mut known = fields.iter();
            let is_known = known.any(|known| known.name.eq_ignore_ascii_case(&field.name));
            let useful = field.kind == "boolean" || known_field(&field.name).is_some();
            if !is_known && useful {
                fields.push(field);
            }
        }
    }

    /// `section` has archetypes; the pages of sections and terms don't get
    /// theirs from any in particular.
    fn of(&self, group: &Group, section: Option<&str>) -> Vec<Field> {
        let mut usage = FieldUsage::ignoring_case();
        if let Some(section) = section {
            let bundles = group.bundles * 2 > group.entries.len();
            let own = self.archetype(section, bundles);
            let built_in = || {
                let empty = group.entries.is_empty();
                empty.then(|| self.keys_of(BUILT_IN, section)).flatten()
            };
            if let Some(values) = own.or_else(built_in) {
                usage.add_template(&values);
            }
        }
        for entry in group.front_matter(self.root, self.io) {
            usage.add(&entry.values);
        }
        let mut fields = usage.fields(&|name| self.known(name, &usage));
        // Every page can have these.
        for (name, place) in [("title", 0), ("draft", usize::MAX)] {
            let mut known = fields.iter();
            if !known.any(|field| field.name.eq_ignore_ascii_case(name)) {
                let mut field = known_field(name).unwrap_or_default();
                field.name = name.to_string();
                field.options.inferred = Some(true);
                fields.insert(place.min(fields.len()), field);
            }
        }
        fields
    }
}

/// Whether any of a collection's files can get these values.
fn can_reach(collection: &Collection, given: &InheritedValues) -> bool {
    let folder = given.path.split("/**").next().unwrap_or(&given.path);
    let mut named = named_folders(collection);
    if named.is_empty() {
        named.push(collection.path.clone());
    }
    named
        .iter()
        .any(|named| is_within(named, folder) || is_within(folder, named))
}

pub(crate) fn derived_config(
    root: &str,
    config: &HugoConfig,
    io: &dyn ProjectIo,
) -> Result<DerivedConfig, String> {
    let content = Content::read(root, config, io)?;
    let groups = || {
        let sections = content.sections.values();
        let named = sections.chain(content.terms.values());
        named.chain([&content.pages, &content.section_pages])
    };
    let entries = groups().flat_map(|group| &group.entries);
    let paths: Vec<_> = entries
        .map(|entry| format!("{root}/{}", entry.path))
        .collect();
    io.prepare_front_matter(&paths);
    let taxonomies = config.taxonomies();
    let mut used: BTreeMap<String, FieldUsage> = BTreeMap::new();
    if !taxonomies.is_empty() {
        for entry in groups().flat_map(|group| &group.entries) {
            let Some(front) = io.front_matter(&format!("{root}/{}", entry.path)) else {
                continue;
            };
            for (name, value) in &front.values {
                let name = name.to_lowercase();
                if taxonomies.contains(&name) {
                    let one = Map::from_iter([(name.clone(), value.clone())]);
                    used.entry(name).or_default().add(&one);
                }
            }
        }
    }
    let fields = Fields {
        root,
        config,
        io,
        now: chrono::Local::now().fixed_offset(),
        terms: taxonomies
            .iter()
            .map(|name| {
                let used = used.get(name).map(|usage| usage.used_values(name));
                (name.clone(), used.unwrap_or_default())
            })
            .collect(),
    };

    let section_pages = [&content.section_pages]
        .into_iter()
        .chain(content.terms.values())
        .flat_map(|group| &group.entries);
    let fronts: Vec<_> = section_pages
        .filter_map(|entry| Some((entry, io.front_matter(&format!("{root}/{}", entry.path))?)))
        .collect();
    let pages: Vec<_> = fronts
        .iter()
        .map(|(entry, front)| SectionPage {
            path: &entry.path,
            values: &front.values,
        })
        .collect();
    let inherited = inherited(config, &pages);

    let mut collections = Vec::new();
    let excluding = |mut found: Collection, group: &Group, section_pages: bool| {
        let base = found.path.clone();
        let inside = group.ignored.iter().filter_map(|path| {
            let inside = match base.as_str() {
                "" => path,
                base => path.strip_prefix(base)?.strip_prefix('/')?,
            };
            Some(literal(inside))
        });
        let index = (!section_pages).then(|| "**/_index.*".to_string());
        let exclude: Vec<_> = index.into_iter().chain(inside).collect();
        found.exclude = (!exclude.is_empty()).then_some(exclude);
        found
    };
    for (name, group) in &content.sections {
        // Only in the languages that have the section, so that it's a folder
        // of its own when one does.
        let mut folders = content.places(name);
        let has_any = |folder: &String| {
            let folder = format!("{folder}/");
            let mut entries = group.entries.iter();
            entries.any(|entry| entry.path.starts_with(&folder))
        };
        folders.retain(has_any);
        let folder_archetype = Archetype::is_folder(root, config, name, io);
        let found = Collection {
            layout: Some(EntryLayout::Mixed),
            filename_fallback: Some(group.filename(config, folder_archetype)),
            fields: fields.of(group, Some(name)),
            ..collection(name, humanize(name), &folders, &[])
        };
        collections.push(excluding(found, group, false));
    }

    let top = content.places("");
    let pages = &content.pages;
    let label = match content.sections.contains_key("pages") {
        true => "Other pages",
        false => "Pages",
    };
    let found = Collection {
        layout: Some(EntryLayout::Mixed),
        filename_fallback: Some(pages.filename(config, false)),
        fields: fields.of(pages, Some("")),
        ..collection(PAGES, label.into(), &top, &["*.*", "*/index.*"])
    };
    collections.push(excluding(found, pages, false));

    if !content.section_pages.entries.is_empty() {
        let group = &content.section_pages;
        let found = Collection {
            fields: fields.of(group, None),
            ..collection(
                SECTION_PAGES,
                "Section pages".into(),
                &top,
                &["**/_index.*"],
            )
        };
        collections.push(excluding(found, group, true));
    }
    for (name, group) in &content.terms {
        if content.sections.contains_key(name) {
            continue;
        }
        let folders: BTreeSet<_> = content.places(name).into_iter().collect();
        let folders: Vec<_> = folders.into_iter().collect();
        let found = Collection {
            fields: fields.of(group, None),
            ..collection(name, humanize(name), &folders, &["*/**/_index.*"])
        };
        collections.push(excluding(found, group, true));
    }

    let data = config.text("dataDir").unwrap_or_else(|| "data".into());
    for mut found in data_collections(root, data.trim_matches('/'), io)? {
        if collections.iter().any(|known| known.name == found.name) {
            found.name = format!("data-{}", found.name);
        }
        collections.push(found);
    }
    for collection in &mut collections {
        collection.guessed = Some(true);
        if collection.data_file.is_none() {
            let given = inherited
                .iter()
                .filter(|given| can_reach(collection, given));
            let given: Vec<_> = given.cloned().collect();
            fields.add_inherited(&mut collection.fields, &given);
            collection.inherited = (!given.is_empty()).then_some(given);
        }
    }
    Ok(DerivedConfig {
        config: SiteConfig {
            content: collections,
            languages: config.languages(),
            ..SiteConfig::default()
        },
        diagnostics: Vec::new(),
    })
}
