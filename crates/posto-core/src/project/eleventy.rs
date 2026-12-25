//! The Eleventy adapter. A site's folders are its collections, with what
//! their data files give to each file in them. Eleventy itself goes by tags,
//! which those data files or the config mostly give to a whole folder.

mod shortcodes;

use crate::body_syntax::{BodySyntax, TemplateSyntax};
use crate::js::{glob_match, JsValue};
use crate::jsext::parse_json;
use crate::media::paths::normalize_path;
use crate::project::adapter::{
    Capabilities, DerivedConfig, IgnoreRule, InvalidationRule, InvalidationScope, NewEntry,
    PathMatcher, ProjectAdapter, SchemaSources, StartingContent,
};
use crate::project::conventions::{
    add_apart, capitalized, derived, described, field, like_siblings, link_references, list,
    merged, name_of, site_files, starting_with, suggesting, Entries,
};
use crate::project::data_files::data_collections;
use crate::project::detect::{marker_paths, ProjectEvidence, ProjectType};
use crate::project::dev_server::FrameworkServer;
use crate::project::folders::is_within;
use crate::project::generic::project_type_rules;
use crate::project::jekyll::escaped;
use crate::project::js_config::{exported_data, text, JsConfig, Query};
use crate::project::layout::{eleventy_layout, SiteLayout};
use crate::project::routes::eleventy::{eleventy_page_list, eleventy_routes};
use crate::project::routes::{FileRoute, PageList, SiteFiles};
use crate::project::serving::{eleventy_config, eleventy_input, eleventy_output, eleventy_server};
use crate::shortcodes::Shortcodes;
use crate::types::{Collection, EntryLayout, Field, InheritedValues, Label, ProjectIo, SiteConfig};
use serde_json::{Map, Value};
use shortcodes::ELEVENTY_SHORTCODES;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

pub(crate) const TEMPLATES: [&str; 4] = ["md", "njk", "html", "liquid"];
const DATA: [&str; 4] = ["json", "mjs", "cjs", "js"];

/// What the config says about where things are. Folders are relative to the
/// site.
pub(crate) struct EleventySite {
    pub input: String,
    includes: String,
    layouts: String,
    data: String,
    config: JsConfig,
    config_file: &'static str,
    /// What a folder's data file is called, instead of after the folder.
    data_name: Option<String>,
    ignores: Vec<String>,
}

/// `path` from `folder`, both relative to the site.
fn below<'p>(folder: &str, path: &'p str) -> Option<&'p str> {
    match folder {
        "" => Some(path),
        folder => path.strip_prefix(folder)?.strip_prefix('/'),
    }
}

fn joined(folder: &str, path: &str) -> String {
    let path = normalize_path(&format!("{folder}/{path}"));
    path.trim_matches('/').to_string()
}

fn folder_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

/// A file's name without its extension.
fn stem(path: &str) -> &str {
    let name = name_of(path);
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

impl EleventySite {
    pub fn read(root: &str, io: &dyn ProjectIo) -> Self {
        let config = eleventy_config(root, io);
        let input = eleventy_input(root, io);
        let folder = |key: &str, method: &str, default: &str| {
            let configured = config.text(&["dir", key]).or_else(|| config.given(method));
            joined(&input, configured.as_deref().unwrap_or(default))
        };
        let includes = folder("includes", "setIncludesDirectory", "_includes");
        let layouts = match config.text(&["dir", "layouts"]).is_some()
            || config.given("setLayoutsDirectory").is_some()
        {
            true => folder("layouts", "setLayoutsDirectory", ""),
            false => includes.clone(),
        };
        let files = marker_paths(ProjectEvidence::EleventyConfig);
        let is_there = |path: &&str| io.path_exists(&format!("{root}/{path}"), None) == Ok(true);
        let mut ignores = Vec::new();
        let git = (!config.given_false("setUseGitIgnore")).then_some(("", ".gitignore"));
        let own = [("", ".eleventyignore"), (&*input, ".eleventyignore")];
        for (folder, file) in git.into_iter().chain(own) {
            let source = io.read_text_file_optional(&format!("{root}/{}", joined(folder, file)));
            let source = source.ok().flatten().unwrap_or_default();
            let lines = source.lines().map(str::trim);
            let lines = lines.filter(|line| !line.is_empty() && !line.starts_with(['#', '!']));
            ignores.extend(lines.map(|line| joined(folder, line)));
        }
        ignores.extend(config.ignores().iter().map(|path| joined("", path)));
        Self {
            data: folder("data", "setDataDirectory", "_data"),
            config_file: files.iter().copied().find(is_there).unwrap_or(files[0]),
            data_name: config.given("setDataFileBaseName"),
            includes,
            layouts,
            ignores,
            input,
            config,
        }
    }

    /// Whether a template makes a page, as others are only used by those.
    pub fn is_page(&self, path: &str) -> bool {
        let Some(inside) = below(&self.input, path) else {
            return false;
        };
        let extension = path.rsplit_once('.').map_or("", |(_, extension)| extension);
        let used = [&self.includes, &self.layouts, &self.data];
        TEMPLATES.contains(&extension)
            // Posto lists no hidden files, though Eleventy has pages of them.
            && !inside.split('/').any(|name| name.starts_with('.'))
            && !used
                .iter()
                .any(|folder| !folder.is_empty() && is_within(path, folder))
            && !self.ignores.iter().any(|pattern| {
                // Unlike in git, a name is only one beside the file that has it.
                is_within(path, pattern)
                    || (pattern.contains('*')
                        && (glob_match(pattern, path)
                            || glob_match(&format!("{pattern}/**"), path)))
            })
    }

    /// The data files that can be there for a folder or a template, the ones
    /// that count most last. `base` is without their extension.
    fn data_paths(base: &str, plain: bool) -> impl Iterator<Item = String> + '_ {
        let plain = plain.then(|| format!("{base}.json"));
        let others = DATA
            .iter()
            .map(move |extension| format!("{base}.11tydata.{extension}"));
        plain.into_iter().chain(others)
    }

    /// What `folder` gives to the files in it, by data file.
    pub fn folder_data(
        &self,
        root: &str,
        folder: &str,
        io: &dyn ProjectIo,
    ) -> Vec<InheritedValues> {
        // The site's own folder has no name.
        if folder.is_empty() && self.data_name.is_none() {
            return Vec::new();
        }
        let name = self.data_name.as_deref().unwrap_or(name_of(folder));
        let base = joined(folder, name);
        let paths = Self::data_paths(&base, self.data_name.is_none());
        paths
            .filter_map(|path| self.data(root, &path, folder, io))
            .collect()
    }

    fn data(
        &self,
        root: &str,
        source: &str,
        applies_to: &str,
        io: &dyn ProjectIo,
    ) -> Option<InheritedValues> {
        let path = format!("{root}/{source}");
        let values = if source.ends_with(".json") {
            let text = io.read_text_file_optional(&path).ok()??;
            parse_json(&text).ok()?.as_object()?.clone()
        } else {
            values_of(&exported_data(&path, io)?)
        };
        Some(self.given(applies_to, source, values))
    }

    fn given(&self, path: &str, source: &str, values: Map<String, Value>) -> InheritedValues {
        let merges = self.config.given_false("setDataDeepMerge");
        let is_joined = |(name, value): &(&String, &Value)| *name == "tags" || value.is_array();
        let joined = values.iter().filter(is_joined);
        InheritedValues {
            path: path.to_string(),
            source: source.to_string(),
            joined: match merges {
                true => Vec::new(),
                false => joined.map(|(name, _)| name.clone()).collect(),
            },
            values,
        }
    }

    /// What all of the site's files get from the config.
    fn global_data(&self) -> Option<InheritedValues> {
        let values = self.config.calls_of("addGlobalData").filter_map(|given| {
            let name = text(given.first()?)?;
            // Others are for templates to use.
            known_field(name, &Known::default())?;
            Some((
                name.to_string(),
                given.get(1)?.to_json().unwrap_or(Value::Null),
            ))
        });
        let values: Map<_, _> = values.collect();
        (!values.is_empty()).then(|| self.given("", self.config_file, values))
    }
}

/// `null` for what isn't known.
fn values_of(exported: &JsValue) -> Map<String, Value> {
    let JsValue::Object(entries) = exported else {
        return Map::new();
    };
    let values = entries.iter();
    values
        .map(|(name, value)| (name.clone(), value.to_json().unwrap_or(Value::Null)))
        .collect()
}

/// The values the site has already, to offer for others.
#[derive(Default)]
struct Known {
    layouts: Vec<String>,
    tags: Vec<String>,
    pages: Vec<String>,
}

/// What Eleventy and its usual plugins take from front matter.
fn known_field(name: &str, known: &Known) -> Option<Field> {
    let text = |description| described(field(name, "string"), description);
    let labeled = |field: Field, label: &str| Field {
        label: Some(Label::Text(label.into())),
        ..field
    };
    Some(match name {
        "title" | "author" => field(name, "string"),
        "description" | "excerpt" => field(name, "text"),
        "authors" => list(field(name, "string")),
        "layout" => suggesting(
            text("The template that the page is shown with."),
            known.layouts.clone(),
        ),
        "permalink" => text("Where the page is on the site, such as /about/."),
        "tags" => suggesting(
            described(
                list(field(name, "string")),
                "The collections in Eleventy that the page is in.",
            ),
            known.tags.clone(),
        ),
        "date" => described(
            field(name, "date"),
            "Without one, it's the date in the file's name, or the day the file was made.",
        ),
        "draft" => field(name, "boolean"),
        "eleventyExcludeFromCollections" => labeled(
            described(
                field(name, "boolean"),
                "Leaves the page out of lists, such as the sitemap.",
            ),
            "Exclude from collections",
        ),
        "eleventyNavigation" => {
            let mut navigation = labeled(field(name, "object"), "Navigation");
            navigation.fields = Some(vec![
                described(field("key", "string"), "What the menu calls the page."),
                suggesting(
                    described(field("parent", "string"), "The key of the page it's under."),
                    known.pages.clone(),
                ),
                field("order", "number"),
            ]);
            navigation
        }
        _ => return None,
    })
}

/// The template formats to list the pages of, for a site with templates in
/// JavaScript: Eleventy 3 fails when it has to list those too.
pub(crate) fn listed_formats(root: &str, io: &dyn ProjectIo) -> Option<String> {
    let input = format!("{root}/{}", eleventy_input(root, io));
    let scripts = ["js", "cjs", "mjs", "ts", "cts", "mts"];
    let scripts = site_files(input.trim_end_matches('/'), &[], &scripts, io).ok()?;
    if !scripts.iter().any(|path| path.contains(".11ty.")) {
        return None;
    }
    let config = eleventy_config(root, io);
    let set = config.all_given("setTemplateFormats").next();
    let set = set.unwrap_or_else(|| config.get(&["templateFormats"]));
    let mut formats: Vec<&str> = match set {
        JsValue::String(formats) => formats.split(',').map(str::trim).collect(),
        JsValue::Array(formats) => formats.iter().filter_map(text).collect(),
        _ => TEMPLATES.to_vec(),
    };
    formats.retain(|format| !format.starts_with("11ty"));
    (!formats.is_empty()).then(|| formats.join(","))
}

/// The layouts in the site's folder for them, and other names for them.
fn layouts(root: &str, site: &EleventySite, io: &dyn ProjectIo) -> Result<Vec<String>, String> {
    let aliases = site.config.calls_of("addLayoutAlias");
    let aliases = aliases.filter_map(|given| Some(text(given.first()?)?.to_string()));
    let mut names: Vec<String> = aliases.collect();
    let folder = format!("{root}/{}", site.layouts);
    let listed = io.list_dir_files_optional(&folder, &["njk", "liquid", "html", "webc"])?;
    let mut files: Vec<String> = listed
        .into_iter()
        .flatten()
        .filter_map(|file| {
            let inside = file.path.strip_prefix(&folder)?.strip_prefix('/')?;
            Some(inside.to_string())
        })
        .collect();
    // Includes are in the same folder, unless the layouts have one there.
    if site.layouts == site.includes && files.iter().any(|path| path.starts_with("layouts/")) {
        files.retain(|path| path.starts_with("layouts/"));
    }
    files.sort();
    names.extend(files);
    Ok(merged([names]))
}

/// Which folders are collections: the outermost that have entries themselves.
/// `content` with only `blog` and `notes` in it isn't one.
struct Folders<'a> {
    files: &'a [String],
    /// Those that a data file gives something to.
    with_data: &'a HashSet<String>,
}

impl Folders<'_> {
    fn inside<'s>(&'s self, folder: &'s str) -> impl Iterator<Item = &'s str> {
        self.files
            .iter()
            .filter_map(move |path| below(folder, path))
    }

    fn folders_in(&self, folder: &str) -> BTreeSet<String> {
        let names = self.inside(folder).filter_map(|path| path.split_once('/'));
        names.map(|(name, _)| joined(folder, name)).collect()
    }

    /// Whether a folder holds the page of one entry: `trip/index.md`, or
    /// `trip/trip.md`.
    fn is_entry(&self, folder: &str) -> bool {
        let mut inside = self.inside(folder);
        let page = |path: &str| {
            !path.contains('/') && (stem(path) == "index" || stem(path) == name_of(folder))
        };
        inside.next().is_some_and(page) && inside.next().is_none()
    }

    fn collections(&self, folder: &str, found: &mut Vec<String>) {
        let own_page = |path: &str| stem(path) == "index" || stem(path) == name_of(folder);
        let mut direct = self.inside(folder).filter(|path| !path.contains('/'));
        let has_entries = direct.any(|path| !own_page(path));
        let inner = self.folders_in(folder);
        let is_year = |path: &String| {
            let name = name_of(path);
            name.len() == 4 && name.bytes().all(|byte| byte.is_ascii_digit())
        };
        let mut all = inner.iter();
        let of_entries = !inner.is_empty() && all.all(|path| is_year(path) || self.is_entry(path));
        if has_entries || of_entries || inner.is_empty() || self.with_data.contains(folder) {
            found.push(folder.to_string());
            return;
        }
        for folder in inner {
            self.collections(&folder, found);
        }
    }
}

/// The folder that a glob in the config takes everything from.
fn whole_folder(glob: &str) -> Option<String> {
    let glob = normalize_path(glob);
    let glob = glob.trim_start_matches('/');
    let (folders, name) = glob.rsplit_once('/')?;
    let folders = folders.strip_suffix("/**").unwrap_or(folders);
    (name.starts_with('*') && !folders.contains('*')).then(|| folders.to_string())
}

/// Works out a site's collections.
struct Derive<'a> {
    root: &'a str,
    io: &'a dyn ProjectIo,
    site: &'a EleventySite,
    known: Known,
    /// The data of each folder with files, and of each template.
    data: BTreeMap<String, Vec<InheritedValues>>,
}

impl Derive<'_> {
    /// What a collection's files get, from the site's top down to each.
    fn inherited(&self, folder: &str, files: &[String]) -> Vec<InheritedValues> {
        let mut given: Vec<InheritedValues> = self.site.global_data().into_iter().collect();
        let mut sources: Vec<(&String, &Vec<InheritedValues>)> = self
            .data
            .iter()
            .filter(|(path, _)| {
                is_within(folder, path)
                    || path.is_empty()
                    || files.iter().any(|file| is_within(file, path))
            })
            .collect();
        sources.sort_by_key(|(path, _)| (files.contains(path), path.matches('/').count()));
        given.extend(sources.into_iter().flat_map(|(_, given)| given.clone()));
        given
    }

    fn collection(
        &self,
        name: &str,
        folder: &str,
        files: Vec<String>,
        offered: &[&str],
        also: &[&str],
    ) -> Collection {
        let inherited = self.inherited(folder, &files);
        let mut entries = Entries::read(self.root, files, self.io);
        let mut known = Known {
            layouts: merged([
                self.known.layouts.clone(),
                entries.usage.used_values("layout"),
            ]),
            tags: self.known.tags.clone(),
            pages: self.known.pages.clone(),
        };
        // Those the whole folder has aren't for an entry to add.
        let shared = inherited
            .iter()
            .filter_map(|given| given.values.get("tags"));
        let shared: Vec<&str> = shared.flat_map(texts).collect();
        known.tags.retain(|tag| !shared.contains(&tag.as_str()));
        let people = ["author", "authors"].map(|name| (name, entries.usage.used_values(name)));
        let known = |name: &str| {
            let field = known_field(name, &known)?;
            let used = people.iter().find(|(known, _)| *known == name);
            Some(match used {
                Some((_, used)) => suggesting(field, used.clone()),
                None => field,
            })
        };
        let mut fields = entries.fields(offered, also, &inherited, &known);
        complete_navigation(&mut fields, &known);
        Collection {
            name: name.to_string(),
            label: Some(capitalized(name)),
            path: folder.to_string(),
            fields,
            filename_fallback: Some(entries.filename(false)),
            inherited: (!inherited.is_empty()).then_some(inherited),
            ..Collection::default()
        }
    }
}

/// The parts of a page's navigation that no page has yet.
fn complete_navigation(fields: &mut [Field], known: &dyn Fn(&str) -> Option<Field>) {
    let name = "eleventyNavigation";
    let Some(navigation) = fields.iter_mut().find(|field| field.name == name) else {
        return;
    };
    let children = known(name)
        .and_then(|field| field.fields)
        .unwrap_or_default();
    if navigation.kind != "object" {
        return;
    }
    let found = navigation.fields.get_or_insert_default();
    for child in children {
        match found.iter_mut().find(|field| field.name == child.name) {
            Some(field) if field.kind == child.kind => *field = child,
            Some(_) => {}
            None => found.push(child),
        }
    }
}

fn texts(value: &Value) -> Vec<&str> {
    match value {
        Value::Array(items) => items.iter().filter_map(Value::as_str).collect(),
        value => value.as_str().into_iter().collect(),
    }
}

pub(crate) fn load_eleventy_config(
    root: &str,
    io: &dyn ProjectIo,
) -> Result<Option<DerivedConfig>, String> {
    let site = EleventySite::read(root, io);
    let output = eleventy_output(root, io);
    let base = format!("{root}/{}", site.input);
    let base = base.trim_end_matches('/');
    let at_site = |path: String| joined(&site.input, &path);
    let written: Vec<String> = output
        .iter()
        .filter_map(|path| Some(below(&site.input, path)?.to_string()))
        .collect();
    let mut files: Vec<String> = site_files(base, &written, &TEMPLATES, io)?
        .into_iter()
        .map(at_site)
        .filter(|path| site.is_page(path))
        .collect();
    files.sort();
    let front = |path: &str| io.front_matter(&format!("{root}/{path}"));
    // It's for whoever works on the site.
    files.retain(|path| !name_of(path).eq_ignore_ascii_case("README.md") || front(path).is_some());

    let mut data = BTreeMap::new();
    let mut folders: BTreeSet<&str> = BTreeSet::new();
    for path in &files {
        let mut folder = folder_of(path);
        while folders.insert(folder) && folder != site.input && !folder.is_empty() {
            folder = folder_of(folder);
        }
    }
    folders.insert(&site.input);
    for folder in folders {
        let given = site.folder_data(root, folder, io);
        if !given.is_empty() {
            data.insert(folder.to_string(), given);
        }
    }
    // A template's own data files, found by their names.
    let templates: HashMap<String, &String> = files
        .iter()
        .map(|path| (joined(folder_of(path), stem(path)), path))
        .collect();
    for path in site_files(base, &written, &DATA, io)?
        .into_iter()
        .map(at_site)
    {
        let base = path.split_once(".11tydata.").map(|(base, _)| base);
        let base = base.or_else(|| path.strip_suffix(".json"));
        let Some(template) = base.and_then(|base| templates.get(base)) else {
            continue;
        };
        // `posts/posts.json` is for the folder, also with a page of that name.
        if !data.contains_key(folder_of(&path)) || stem(template) != name_of(folder_of(&path)) {
            let given = site.data(root, &path, template, io);
            data.entry(template.to_string()).or_default().extend(given);
        }
    }

    let mut tags: BTreeMap<String, usize> = BTreeMap::new();
    let mut pages = Vec::new();
    for found in files.iter().filter_map(|path| front(path)) {
        for tag in found.values.get("tags").map(texts).unwrap_or_default() {
            *tags.entry(tag.to_string()).or_default() += 1;
        }
        let navigation = found.values.get("eleventyNavigation");
        let key = navigation.and_then(|navigation| navigation.get("key")?.as_str());
        pages.extend(key.map(str::to_string));
    }
    let mut tags: Vec<_> = tags.into_iter().collect();
    tags.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    let derive = Derive {
        root,
        io,
        known: Known {
            layouts: layouts(root, &site, io)?,
            tags: tags.into_iter().map(|(tag, _)| tag).collect(),
            pages: merged([pages]),
        },
        data,
        site: &site,
    };

    let with_data = derive.data.iter().filter(|(path, given)| {
        let mut names = given.iter().flat_map(|given| given.values.keys());
        !files.contains(path)
            && names.any(|name| ["tags", "layout", "permalink"].contains(&&**name))
    });
    let with_data = with_data.map(|(path, _)| path.clone()).collect();
    let of_files = Folders {
        files: &files,
        with_data: &with_data,
    };
    let mut found = Vec::new();
    for folder in of_files.folders_in(&site.input) {
        of_files.collections(&folder, &mut found);
    }
    // The config can have collections for folders inside of others.
    let mut names: HashMap<String, &str> = HashMap::new();
    for (name, query) in site.config.collections() {
        let Query::Globs(globs) = query else { continue };
        if let [glob] = globs.as_slice() {
            let folder = whole_folder(glob).filter(|folder| {
                below(&site.input, folder).is_some_and(|inside| !inside.is_empty())
                    && of_files.inside(folder).next().is_some()
            });
            if let Some(folder) = folder {
                let has_it = found.iter().any(|known| is_within(&folder, known));
                if has_it && !found.contains(&folder) {
                    found.push(folder.clone());
                }
                names.entry(folder).or_insert(name);
            }
        }
    }
    // By the tag that a folder's data gives to all in it, which is what
    // Eleventy calls the collection.
    let tag_of = |folder: &str| -> Option<&str> {
        let given = derive.data.get(folder)?.iter().rev();
        let mut tags = given
            .filter_map(|given| given.values.get("tags"))
            .map(texts);
        let tags = tags.next()?;
        (tags.len() == 1).then(|| tags[0])
    };
    let mut content: Vec<Collection> = Vec::new();
    for folder in &found {
        let tag = tag_of(folder).filter(|tag| {
            let mut others = found.iter().filter(|other| *other != folder);
            !others.any(|other| tag_of(other) == Some(tag))
        });
        let name = tag.or_else(|| names.get(folder).copied());
        let name = name.unwrap_or(name_of(folder));
        let inside: Vec<String> = files
            .iter()
            .filter(|path| {
                let mut nested = found.iter().filter(|other| below(folder, other).is_some());
                is_within(path, folder) && !nested.any(|other| is_within(path, other))
            })
            .cloned()
            .collect();
        let bundles = bundles_in(&of_files, folder);
        let collection = derive.collection(
            name,
            folder,
            inside,
            &["title", "date", "tags"],
            &["layout", "permalink"],
        );
        let fallback = match bundles {
            Some(true) => Some("{primary}/index.md".to_string()),
            _ => collection.filename_fallback.clone(),
        };
        let collection = Collection {
            layout: bundles.map(|_| EntryLayout::Mixed),
            filename_fallback: fallback,
            ..collection
        };
        add_apart(&mut content, vec![collection], name_of(folder_of(folder)));
    }

    // What's left is at the top of the input folder.
    let top = |path: &&String| folder_of(path) == site.input;
    let mut single: Vec<String> = files.iter().filter(top).cloned().collect();
    for (name, query) in site.config.collections() {
        let Query::Tag(tag) = query else { continue };
        let tagged = |path: &&String| {
            let found = front(path);
            let tags = found.as_ref().and_then(|found| found.values.get("tags"));
            tags.is_some_and(|tags| texts(tags).contains(&tag.as_str()))
        };
        let tagged: Vec<String> = single.iter().filter(tagged).cloned().collect();
        if tagged.len() < 2 {
            continue;
        }
        single.retain(|path| !tagged.contains(path));
        let include = tagged.iter().map(|path| escaped(name_of(path))).collect();
        let offered = ["title", "date", "tags"];
        let collection = derive.collection(
            name,
            &site.input,
            tagged,
            &offered,
            &["layout", "permalink"],
        );
        let collection = Collection {
            include: Some(include),
            ..collection
        };
        add_apart(&mut content, vec![collection], "tagged");
    }
    if !single.is_empty() {
        let mut also = vec!["layout", "permalink"];
        if site.config.imports("@11ty/eleventy-navigation") {
            also.push("eleventyNavigation");
        }
        also.push("eleventyExcludeFromCollections");
        let collection = derive.collection("pages", &site.input, single, &["title"], &also);
        let collection = Collection {
            subfolders: Some(false),
            ..collection
        };
        add_apart(&mut content, vec![collection], "top");
    }
    let mut data = data_collections(root, &site.data, io)?;
    // Eleventy has no other formats without the site's help, so those that are
    // there have it.
    data.retain(|entry| !entry.path.ends_with("eleventyComputed.json"));
    add_apart(&mut content, data, "data");
    link_references(root, &mut content, &files, &[], io);
    Ok(derived(content, Vec::new()))
}

/// Whether a collection has entries that are a folder with an `index` file,
/// and if so, whether most are. A folder with more pages in it is a section.
fn bundles_in(of_files: &Folders, folder: &str) -> Option<bool> {
    let (mut bundles, mut all) = (0, 0);
    for path in of_files.inside(folder) {
        all += 1;
        let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
        if parent.is_empty() || stem(name) != "index" {
            continue;
        }
        if of_files.inside(&joined(folder, parent)).count() > 1 {
            return None;
        }
        bundles += 1;
    }
    (bundles > 0).then_some(bundles * 2 > all)
}

pub struct EleventyAdapter;

pub static ELEVENTY_ADAPTER: EleventyAdapter = EleventyAdapter;

impl ProjectAdapter for EleventyAdapter {
    fn kind(&self) -> ProjectType {
        ProjectType::Eleventy
    }

    fn layout(&self, root: &str, io: &dyn ProjectIo) -> SiteLayout {
        eleventy_layout(root, io, &eleventy_output(root, io))
    }

    fn load_derived_config(
        &self,
        root: &str,
        io: &dyn ProjectIo,
    ) -> Result<Option<DerivedConfig>, String> {
        load_eleventy_config(root, io)
    }

    fn body_syntax(&self, path: &str, shortcodes: &Arc<Shortcodes>) -> BodySyntax {
        BodySyntax::for_markdown(path, TemplateSyntax::ELEVENTY, Some(shortcodes))
    }

    fn schema_sources(&self, _root: &str, _io: &dyn ProjectIo) -> Option<SchemaSources> {
        None
    }

    fn invalidations(&self, root: &str, _config: Option<&SiteConfig>) -> Vec<InvalidationRule> {
        let settings = marker_paths(ProjectEvidence::EleventyConfig);
        let settings: Vec<_> = settings
            .into_iter()
            .map(|path| PathMatcher::exact(format!("{root}/{path}")))
            .collect();
        let with = |globs: &[&str]| -> Vec<PathMatcher> {
            let globs = globs.iter();
            let globs = globs.map(|glob| PathMatcher::glob(format!("{root}/{glob}")));
            settings.iter().cloned().chain(globs).collect()
        };
        // The config and data files can be made of other scripts.
        let data = [
            "**.js", "**.cjs", "**.mjs", "**.json", "**.yml", "**.yaml", "**.toml",
        ];
        let mut rules: Vec<_> = project_type_rules(root).collect();
        rules.push(InvalidationRule {
            paths: with(&["package.json", "**CNAME"]),
            refresh: InvalidationScope::SiteUrl,
        });
        rules.push(InvalidationRule {
            paths: with(&[&data[..], &["**.njk", "**.liquid", "**.html"]].concat()),
            refresh: InvalidationScope::Routes,
        });
        rules.push(InvalidationRule {
            paths: with(&[&data[..], &["**ignore", "**_includes/**", "**_layouts/**"]].concat()),
            refresh: InvalidationScope::DerivedConfig,
        });
        rules.push(InvalidationRule {
            paths: with(&["**.js", "**.cjs", "**.mjs", "**.ts"]),
            refresh: InvalidationScope::ComponentSchemas,
        });
        rules
    }

    fn file_routes(&self, site: &SiteFiles) -> Vec<FileRoute> {
        eleventy_routes(site)
    }

    fn page_list(&self, root: &str, io: &dyn ProjectIo) -> Option<PageList> {
        Some(eleventy_page_list(root, io))
    }

    fn site_address(&self, _root: &str, _io: &dyn ProjectIo) -> Option<String> {
        None
    }

    fn dev_server(&self, root: &str, io: &dyn ProjectIo) -> Result<FrameworkServer, String> {
        Ok(eleventy_server(root, io))
    }

    fn output_paths(&self, root: &str, io: &dyn ProjectIo) -> Vec<String> {
        eleventy_output(root, io)
    }

    fn watch_ignores(&self) -> Vec<IgnoreRule> {
        Vec::new()
    }

    /// The layout and tags that the others have themselves. Without its tag, a
    /// post isn't in the site's list of posts.
    fn starting_content(
        &self,
        entry: &NewEntry,
        io: &dyn ProjectIo,
    ) -> Result<Option<StartingContent>, String> {
        if entry.collection.is_none() {
            return Ok(None);
        }
        let more = like_siblings(entry, &["layout", "tags"], io)?;
        Ok(Some(starting_with(entry, &more)))
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            derives_collections: true,
            component_blocks: Some(&ELEVENTY_SHORTCODES),
            entry_ids: None,
        }
    }
}
