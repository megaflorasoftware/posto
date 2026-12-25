//! A Jekyll site's content as collections: the folders that Jekyll itself gives
//! a meaning. Those are posts, drafts, the ones in `_config.yml`, and the pages
//! around them.

use super::config::{jekyll_output, JekyllSite, Part};
use crate::paths::{capitalized, joined, literal, name_of};
use crate::project::adapter::DerivedConfig;
use crate::project::conventions::{
    add_apart, date_of, derived, described, field, link_references, list, merged, site_files,
    suggesting, Entries,
};
use crate::project::data_files::{data_collections, settings_file};
use crate::project::detect::{marker_paths, ProjectEvidence};
use crate::schema::matching::is_content_extension;
use crate::types::{Collection, Diagnostic, Field, InheritedValues, ProjectIo};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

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
pub(super) fn layouts(root: &str, folder: &str, io: &dyn ProjectIo) -> Result<Vec<String>, String> {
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
                    format!("{}/**", literal(inside))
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
            include.push(format!("{}/**/{pages}", literal(folder)));
        }
        // Posts and other folders that aren't pages can be inside.
        let hidden = plain
            .iter()
            .map(|folder| format!("{}/**/_*/**", literal(folder)));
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
