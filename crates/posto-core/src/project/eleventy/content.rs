//! An Eleventy site's content as collections: its folders, with what their data
//! files give to each file in them. Eleventy itself goes by tags, which those
//! data files or the config mostly give to a whole folder.

use super::config::eleventy_output;
use super::site::{resolved, EleventySite, DATA, TEMPLATES};
use crate::media::paths::normalize_path;
use crate::paths::{below, capitalized, folder_of, literal, name_of, stem};
use crate::project::adapter::DerivedConfig;
use crate::project::conventions::{
    add_apart, derived, described, field, link_references, list, merged, site_files, suggesting,
    Entries,
};
use crate::project::data_files::data_collections;
use crate::project::folders::is_within;
use crate::project::js_config::{text, Query};
use crate::types::{Collection, EntryLayout, Field, InheritedValues, Label, ProjectIo};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// The values the site has already, to offer for others.
#[derive(Default)]
pub(super) struct Known {
    layouts: Vec<String>,
    tags: Vec<String>,
    pages: Vec<String>,
}

/// What Eleventy and its usual plugins take from front matter.
pub(super) fn known_field(name: &str, known: &Known) -> Option<Field> {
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
        names.map(|(name, _)| resolved(folder, name)).collect()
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
    let at_site = |path: String| resolved(&site.input, &path);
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
        .map(|path| (resolved(folder_of(path), stem(path)), path))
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
        let include = tagged.iter().map(|path| literal(name_of(path))).collect();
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
        if of_files.inside(&resolved(folder, parent)).count() > 1 {
            return None;
        }
        bundles += 1;
    }
    (bundles > 0).then_some(bundles * 2 > all)
}
