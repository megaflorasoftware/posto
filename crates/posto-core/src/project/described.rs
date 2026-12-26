//! What `.posto/` says of a site, held against the site itself: which of its
//! output folders can be followed, and which page each entry makes.

use crate::frontmatter::can_have_frontmatter;
use crate::posto::config::{load_posto_config, merge_posto_config, POSTO_DIR};
use crate::posto::site::SiteSettings;
use crate::project::folders::is_within;
use crate::project::layout::SiteLayout;
use crate::project::routes::{mark_shared, readable_route, routes_equal, FileRoute, SiteFiles};
use crate::project::Project;
use crate::schema::languages::{language_of, path_of_entry};
use crate::schema::matching::{match_entry, named_folders};
use crate::schema::route::{has_token, route_fields, route_of, PLACE_TOKENS};
use crate::types::{Collection, EntryRoute, EntryType, FileEntry, PathKind, ProjectIo, SiteConfig};
use std::collections::{BTreeMap, HashSet};

/// The folders that `.posto/` says the build writes.
#[derive(Default)]
pub(crate) struct Output {
    pub followed: Vec<String>,
    /// Those that have something in them that isn't written by a build, and what
    /// that is.
    pub refused: Vec<(String, String)>,
}

/// What people keep in a folder of the site, if anything. To take it for output
/// would hide that, and leave it unpublished.
fn kept_in(folder: &str, layout: Option<&SiteLayout>, config: &SiteConfig) -> Option<String> {
    let is_in = |path: &str| is_within(path, folder);
    if folder.is_empty() {
        return Some("is the site itself".into());
    }
    if is_in(POSTO_DIR) {
        return Some("has Posto's settings in it".into());
    }
    if let Some(layout) = layout {
        let folders = layout.static_folders.iter().map(|folder| &folder.path);
        let files = layout.files.iter().map(|file| &file.path);
        let sources = layout.source_folders.iter().map(|folder| &folder.path);
        let mut kept = folders.chain(files).chain(sources);
        if let Some(path) = kept.find(|path| is_in(path)) {
            return Some(format!("has static files in it, in {path}"));
        }
    }
    let of_collection = |name: &str| Some(format!("has the collection \"{name}\" in it"));
    for collection in &config.content {
        if collection.unresolved == Some(true) {
            continue;
        }
        let mut folders = named_folders(collection);
        if folders.is_empty() {
            folders.push(collection.path.clone());
        }
        if folders.iter().any(|path| is_in(path)) {
            return of_collection(&collection.name);
        }
    }
    let schemas = config.collection_schemas.iter().flatten();
    let schemas = schemas.filter_map(|schema| Some((&schema.name, &schema.files.as_ref()?.path)));
    let libraries = config.media_libraries.iter().flatten();
    let libraries = libraries.map(|library| (&library.collection, &library.base));
    if let Some((name, _)) = schemas.chain(libraries).find(|(_, path)| is_in(path)) {
        return of_collection(name);
    }
    let mut languages = config.languages.iter();
    let language = languages.find(|language| language.folder.as_deref().is_some_and(is_in));
    language.map(|language| format!("has the content in \"{}\" in it", language.code))
}

impl Project {
    /// Which of the folders that `.posto/` names are output. `layout` is the
    /// site's, unless nobody knows it.
    pub(crate) fn described_output(
        &self,
        settings: &SiteSettings,
        layout: Option<&SiteLayout>,
        root: &str,
        io: &dyn ProjectIo,
    ) -> Output {
        let mut output = Output::default();
        if settings.output.is_empty() {
            return output;
        }
        let derived = self.derive(root, io, None, &mut Vec::new());
        // Without it, nothing is known of the collections that it places.
        let Ok(posto) = load_posto_config(root, io) else {
            return output;
        };
        let config = merge_posto_config(&derived.config.unwrap_or_default(), posto.as_ref());
        let own_media = posto.iter().flat_map(|posto| &posto.media_folders);
        let own_media: Vec<_> = own_media.map(|folder| &folder.input).collect();
        // A source can know its config and not yet its collections.
        let definitions = self.schema_sources(root, io).into_iter();
        let definitions: Vec<_> = definitions.flat_map(|source| source.definitions).collect();
        for folder in &settings.output {
            let is_in = |path: &&String| is_within(path, folder);
            let kept = kept_in(folder, layout, &config)
                .or_else(|| {
                    let media = own_media.iter().copied().find(is_in)?;
                    Some(format!("has media in it, in {media}"))
                })
                .or_else(|| {
                    let mut found = definitions.iter().filter(is_in);
                    let is_there = |path: &&String| {
                        let path = format!("{root}/{path}");
                        io.path_exists(&path, Some(PathKind::File)) != Ok(false)
                    };
                    let path = found.find(is_there)?;
                    Some(format!("has the site's schemas in it, in {path}"))
                });
            match kept {
                Some(reason) => output.refused.push((folder.clone(), reason)),
                None if !output.followed.contains(folder) => output.followed.push(folder.clone()),
                None => {}
            }
        }
        output
    }

    /// Has the entries of collections with a `route` make the pages that it says,
    /// and no others.
    pub(super) fn describe_routes(&self, site: &SiteFiles, routes: &mut Vec<FileRoute>) {
        if !site
            .config
            .content
            .iter()
            .any(|known| known.route.is_some())
        {
            return;
        }
        let mut described = Vec::new();
        let mut decided = HashSet::new();
        for (file, _) in site.entries() {
            let Some(collection) = collection_of(site.config, site.root, file) else {
                continue;
            };
            let Some(route) = &collection.route else {
                continue;
            };
            decided.insert(file.key());
            if let EntryRoute::Template(template) = route {
                let route = self.described_route(site, collection, file, template);
                described.extend(route.map(|route| FileRoute::new(file.key(), &route, false)));
            }
        }
        routes.retain(|route| !decided.contains(route.file.as_str()));
        mark_shared(&mut described);
        routes.append(&mut described);
    }

    fn described_route(
        &self,
        site: &SiteFiles,
        collection: &Collection,
        file: &FileEntry,
        template: &str,
    ) -> Option<String> {
        let path = file.path.strip_prefix(site.root)?.strip_prefix('/')?;
        let is_file = file.data_entry.is_none();
        let reads_fields = route_fields(template).next().is_some() || has_token(template, "id");
        // What's in the file by now, which can be more recent than the listing.
        let mut fields: Option<BTreeMap<String, String>> = file.frontmatter.clone();
        if reads_fields && is_file && can_have_frontmatter(path) {
            let found = site.io.front_matter(&file.path);
            if found.as_ref().is_some_and(|found| found.unread) {
                return None;
            }
            fields = found.map(|found| found.scalars.iter().cloned().collect());
        }
        let languages = &site.config.languages;
        // Entries that share a file have no place of their own.
        let has_place = is_file || collection.kind == EntryType::File;
        let place = || has_place.then(|| path_of_entry(site.config, collection, path));
        route_of(template, |token| {
            if token.is_field {
                return fields.as_ref()?.get(token.name).cloned();
            }
            match token.name {
                "path" => place(),
                "name" => Some(place()?.rsplit('/').next()?.to_string()),
                "folder" => {
                    let place = place()?;
                    let folder = place.rsplit_once('/').map_or("", |(folder, _)| folder);
                    Some(folder.to_string())
                }
                "id" => {
                    let id = match &file.data_entry {
                        Some(entry) => has_data_ids(collection).then(|| entry.id.clone()),
                        None => self.file_id(site, collection, file, fields.as_ref()),
                    };
                    id.filter(|id| !id.is_empty())
                }
                "lang" => {
                    let language = language_of(path, languages);
                    // The default one has no part in addresses.
                    let named = language.filter(|language| Some(*language) != languages.first());
                    Some(named.map_or(String::new(), |language| language.code.clone()))
                }
                _ => None,
            }
        })
    }

    fn file_id(
        &self,
        site: &SiteFiles,
        collection: &Collection,
        file: &FileEntry,
        fields: Option<&BTreeMap<String, String>>,
    ) -> Option<String> {
        let known = collection.opaque_entry_ids != Some(true);
        let ids = self.entry_ids(site.root, site.config, collection);
        Some(ids.filter(|_| known)?.of(&file.path, fields))
    }

    /// Why a route can't have an address for any entry, if that's because of
    /// what the collection is.
    pub(crate) fn mistake_in_route(
        &self,
        config: &SiteConfig,
        collection: &Collection,
        template: &str,
    ) -> Option<String> {
        let is_one = collection.kind == EntryType::File;
        if let Some(data) = collection.data_file.as_ref().filter(|_| !is_one) {
            let mut places = PLACE_TOKENS.iter();
            if let Some(name) = places.find(|name| has_token(template, name)) {
                return Some(format!(
                    "has {{{name}}}, and the entries are all in {}. Use {{id}} or a field",
                    data.path
                ));
            }
        }
        if !has_token(template, "id") {
            return None;
        }
        let has_ids = match &collection.data_file {
            Some(_) => has_data_ids(collection),
            None => {
                collection.opaque_entry_ids != Some(true)
                    && self.names_entries(config, &collection.name)
            }
        };
        let reason = "has {id}, and Posto knows no IDs of these entries. Use {path} or a field";
        (!has_ids).then(|| reason.to_string())
    }
}

/// Whether the entries of a data file have IDs, and not only a place.
fn has_data_ids(collection: &Collection) -> bool {
    let data = collection.data_file.as_ref();
    let is_one = collection.kind == EntryType::File;
    !is_one && data.is_some_and(|data| data.positional != Some(true))
}

fn collection_of<'a>(
    config: &'a SiteConfig,
    root: &str,
    file: &FileEntry,
) -> Option<&'a Collection> {
    match &file.data_entry {
        Some(entry) => {
            let mut content = config.content.iter();
            content.find(|collection| collection.name == entry.collection)
        }
        None => match_entry(config, root, &file.path),
    }
}

/// Whether `.posto/` says which page the file at `path` makes, or that it makes
/// none.
pub fn has_described_route(config: &SiteConfig, root: &str, path: &str) -> bool {
    match_entry(config, root, path).is_some_and(|collection| collection.route.is_some())
}

/// What a framework lists itself, without the entries whose pages `.posto/`
/// describes: that goes over what the framework says.
pub fn without_described(
    config: &SiteConfig,
    root: &str,
    mut listed: Vec<FileRoute>,
) -> Vec<FileRoute> {
    if config.content.iter().any(|known| known.route.is_some()) {
        listed.retain(|page| !has_described_route(config, root, &page.file));
    }
    listed
}

/// Entries that a route gives one address, once for each collection.
pub fn shared_routes<'a>(
    config: &'a SiteConfig,
    root: &str,
    routes: &[FileRoute],
) -> Vec<(&'a str, String)> {
    let mut found: Vec<(&str, String)> = Vec::new();
    // A key is a path, with the entry's name and place in a data file.
    let collection_of = |key: &str| {
        let mut data = config
            .content
            .iter()
            .filter(|known| known.data_file.is_some());
        let of_data = data.find(|known| {
            let file = format!("{root}/{}", known.path);
            let rest = key
                .strip_prefix(&file)
                .and_then(|rest| rest.strip_prefix('#'));
            rest.is_some_and(|rest| rest.starts_with(&format!("{}:", known.name)))
        });
        of_data.or_else(|| match_entry(config, root, key))
    };
    let name = |key: &str| {
        let path = key.strip_prefix(root).unwrap_or(key);
        path.trim_start_matches('/').to_string()
    };
    for page in routes.iter().filter(|page| page.shared) {
        let Some(collection) = collection_of(&page.file) else {
            continue;
        };
        if found.iter().any(|(known, _)| *known == collection.name) {
            continue;
        }
        let mut others = routes.iter().filter(|other| other.shared);
        let same =
            |other: &&FileRoute| other.file != page.file && routes_equal(&other.route, &page.route);
        let Some(other) = others.find(same) else {
            continue;
        };
        let reason = format!(
            "gives {} and {} the same address, {}. Posto can't tell which of them is there. Add \
             what sets them apart, such as {{folder}} or {{lang}}",
            name(&page.file),
            name(&other.file),
            readable_route(&page.route)
        );
        found.push((&collection.name, reason));
    }
    found
}
