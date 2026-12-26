//! Posto's own `.posto/` directory: settings on top of the collections the
//! framework defines, and collections it doesn't describe. Files are sparse:
//! an absent key means "as the framework has it".
//!
//! Layout:
//!
//! ```text
//! .posto/index.json               settings of the site (version, project,
//!                                 static folders, address, languages,
//!                                 collection order, frontmatter, media)
//! .posto/collections/<name>.json  a collection, by its `name`
//! ```
//!
//! Parsing is tolerant: malformed JSON or wrong-shaped values are dropped, so
//! a typo doesn't break the app. `check` says what was dropped.
//!
//! The writers rewrite files in users' repos, so their output must match the
//! TypeScript byte for byte: objects keep JavaScript's key order and print
//! through `JSON.stringify(doc, null, 2)` rules (see `crate::jsext`).

use super::check::{check_posto_collection, check_posto_index, child, Report};
use super::definition::{
    key_of_field, media_folder, parse_definition, report_unknown_field, Definition, BLOCK,
};
use super::site::SiteSettings;
use crate::frontmatter::FrontmatterFormat;
use crate::jsext::{
    js_key_order, js_number, js_trim, parse_json, parse_json_whole, stringify_pretty,
};
use crate::media::sources::parse_cdn_sources;
use crate::project::folders::is_within;
use crate::schema::filename::{pattern_fields, template_fields};
use crate::schema::matching::named_folders;
use crate::schema::names::{field_key, field_named, names_in_key};
use crate::schema::route::{mistake_in, route_fields};
use crate::schema::validate::{is_choice, wrong_kind};
use crate::types::{
    CdnSource, Collection, CollectionSort, Diagnostic, EntryRoute, EntryType, Field,
    FieldTemplateSchema, MediaEntry, ProjectIo, SiteConfig, SortDirection, TemplateEditBehavior,
    UNRESOLVED_COLLECTION,
};
use regex::Regex;
use serde::Deserialize;
use serde_json::{Map, Value};
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::sync::LazyLock;

pub const POSTO_DIR: &str = ".posto";
pub const POSTO_INDEX_PATH: &str = ".posto/index.json";
pub const POSTO_COLLECTIONS_DIR: &str = ".posto/collections";

/// Version of the format in `.posto/`, written to `index.json`. A file with a
/// higher one is read as well as possible and never written. One with a lower
/// one or none is of version 1, which all files were before it had a number.
pub const POSTO_CONFIG_VERSION: u32 = 1;

/// The version a file says it has, if that's higher than this Posto knows.
pub(super) fn newer_version(doc: &Map<String, Value>) -> Option<String> {
    let version = doc.get("version")?.as_f64()?;
    (version > f64::from(POSTO_CONFIG_VERSION)).then(|| crate::js::number_string(version))
}

/// Frontmatter field the entries sort by (`fields.date` or plain `date`), or
/// [`LABEL_SORT`] for the composite entry label.
pub type PostoSort = CollectionSort;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PostoCollectionSettings {
    /// Sidebar label for the collection, replacing the derived one.
    pub display_name: Option<String>,
    /// Entry-label template over frontmatter, e.g. `{fields.title}`.
    pub entry_name: Option<String>,
    /// New-entry filename template.
    pub filename: Option<String>,
    pub sort: Option<PostoSort>,
    /// The page that each entry makes.
    pub route: Option<EntryRoute>,
    /// Entry filenames pinned to the top of the collection, in order.
    pub pinned: Option<Vec<String>>,
    /// Templates shown beside item fields, but shared by the collection.
    /// `None` values are explicit removals. In file order, by [`field_key`].
    pub fields: Option<Vec<(String, Option<FieldTemplateSchema>)>>,
    /// Where the entries are and which fields they have.
    pub definition: Definition,
    /// The file is of a version this Posto doesn't know, so what looks like a
    /// mistake in it may not be one.
    pub newer: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PostoConfig {
    /// Explicit project adapter selection from `.posto/index.json`.
    pub project: Option<String>,
    /// Sidebar order of collections by name; unlisted ones follow.
    pub collection_order: Option<Vec<String>>,
    /// Per-collection settings keyed by collection name.
    pub collections: BTreeMap<String, PostoCollectionSettings>,
    /// Connections for CDN sources named by the site's schemas.
    pub media_sources: Option<Vec<CdnSource>>,
    /// Folders images are picked from, besides the framework's.
    pub media_folders: Vec<MediaEntry>,
    /// Frontmatter format of new files.
    pub frontmatter: Option<FrontmatterFormat>,
    /// What the site is like, besides what its framework says.
    pub site: SiteSettings,
    /// What's wrong with the files.
    pub diagnostics: Vec<Diagnostic>,
    /// The index is of a version this Posto doesn't know, and so is all of
    /// `.posto/`.
    pub newer: bool,
}

impl PostoConfig {
    /// Whether Posto knows the format of a collection's file, so that it can say
    /// what's wrong with it.
    pub(super) fn knows_format_of(&self, collection: &PostoCollectionSettings) -> bool {
        !self.newer && !collection.newer
    }
}

/// The settings `.posto/index.json` holds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PostoIndex {
    pub collection_order: Option<Vec<String>>,
    pub project: Option<String>,
    /// Starts the site's dev server, on the port that `{port}` stands for.
    pub dev_command: Option<String>,
    pub media_sources: Option<Vec<CdnSource>>,
    pub media_folders: Vec<MediaEntry>,
    pub frontmatter: Option<FrontmatterFormat>,
    pub site: SiteSettings,
    /// It's of a version this Posto doesn't know.
    pub newer: bool,
}

fn optional_string(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .filter(|text| !js_trim(text).is_empty())
        .map(str::to_string)
}

fn string_array(value: Option<&Value>) -> Option<Vec<String>> {
    let items: Vec<String> = value?
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    (!items.is_empty()).then_some(items)
}

/// Parses `.posto/index.json`; malformed input yields no settings.
pub fn parse_posto_index(source: &str) -> PostoIndex {
    let Ok(parsed) = parse_json(source) else {
        return PostoIndex::default();
    };
    let Some(doc) = parsed.as_object() else {
        return PostoIndex::default();
    };
    let collections = doc.get("collections").and_then(Value::as_object);
    let dev = doc.get("dev").and_then(Value::as_object);
    let media = doc.get("media").and_then(Value::as_object);
    PostoIndex {
        collection_order: collections
            .and_then(|collections| string_array(collections.get("order"))),
        project: optional_string(doc.get("project")),
        dev_command: dev.and_then(|dev| optional_string(dev.get("command"))),
        media_sources: media.and_then(|media| parse_cdn_sources(media.get("sources"))),
        media_folders: media.map(parse_media_folders).unwrap_or_default(),
        frontmatter: doc
            .get("frontmatter")
            .and_then(|format| FrontmatterFormat::deserialize(format).ok()),
        site: SiteSettings::parse(doc),
        newer: newer_version(doc).is_some(),
    }
}

fn parse_media_folders(media: &Map<String, Value>) -> Vec<MediaEntry> {
    let mut folders: Vec<MediaEntry> = Vec::new();
    let given = media.get("folders").and_then(Value::as_array);
    for folder in given.into_iter().flatten().filter_map(media_folder) {
        if !folders.iter().any(|known| known.name == folder.name) {
            folders.push(folder);
        }
    }
    folders
}

fn parse_sort(value: Option<&Value>) -> Option<PostoSort> {
    let sort = value?.as_object()?;
    let by = optional_string(sort.get("by"))?;
    let direction = if sort.get("direction").and_then(Value::as_str) == Some("asc") {
        SortDirection::Asc
    } else {
        SortDirection::Desc
    };
    Some(PostoSort { by, direction })
}

fn template_behavior(value: Option<&Value>, field_name: &str) -> TemplateEditBehavior {
    match value.and_then(Value::as_str) {
        Some("manual") => TemplateEditBehavior::Manual,
        Some("controlled" | "disabled") => TemplateEditBehavior::Controlled,
        // The pre-mode filename behavior was controlled automatically. New
        // arbitrary field templates are manual unless explicitly opted in.
        _ if field_name == "filename" => TemplateEditBehavior::Controlled,
        _ => TemplateEditBehavior::Manual,
    }
}

fn parse_route(value: &Value) -> Option<EntryRoute> {
    match value {
        Value::Bool(false) => Some(EntryRoute::None(false)),
        Value::String(route) if mistake_in(route).is_none() => {
            Some(EntryRoute::Template(route.clone()))
        }
        _ => None,
    }
}

type FieldSchemas = Vec<(String, Option<FieldTemplateSchema>)>;

fn parse_fields(value: Option<&Value>) -> Option<FieldSchemas> {
    let mut parsed: FieldSchemas = Vec::new();
    collect_field_schemas(value?.as_object()?, &[], &mut parsed);
    (!parsed.is_empty()).then_some(parsed)
}

/// A field in an object is known by its path, and comes after those outside.
fn collect_field_schemas(fields: &Map<String, Value>, parents: &[&str], parsed: &mut FieldSchemas) {
    let mut nested = Vec::new();
    for (name, value) in fields {
        let path = [parents, &[name.as_str()]].concat();
        let key = field_key(&path);
        if value.is_null() {
            parsed.push((key, None));
            continue;
        }
        // A block has none. Its kinds have their own, without templates.
        let is_block = value.get("type").and_then(Value::as_str) == Some(BLOCK);
        let children = value.get("fields").and_then(Value::as_object);
        if let Some(children) = children.filter(|_| !is_block) {
            nested.push((children, path));
        }
        let field = value.as_object();
        let template = field.and_then(|field| optional_string(field.get("template")));
        let rows = field
            .and_then(|field| field.get("rows"))
            .and_then(Value::as_f64)
            .filter(|rows| rows.is_finite() && *rows >= 1.0)
            .map(|rows| rows.floor().min(f64::from(u32::MAX)) as u32);
        // An empty filename object is an explicit override that removes a
        // filename template inherited from the framework.
        if template.is_none() && rows.is_none() && key != "filename" {
            continue;
        }
        let behavior = field.and_then(|field| field.get("editBehavior"));
        let schema = FieldTemplateSchema {
            template,
            edit_behavior: template_behavior(behavior, &key),
            rows,
        };
        parsed.push((key, Some(schema)));
    }
    for (children, path) in nested {
        collect_field_schemas(children, &path, parsed);
    }
}

/// Parses one `.posto/collections/<name>.json`; malformed input yields `None`.
pub fn parse_posto_collection(source: &str) -> Option<PostoCollectionSettings> {
    let parsed = parse_json(source).ok()?;
    let doc = parsed.as_object()?;
    let settings = PostoCollectionSettings {
        display_name: optional_string(doc.get("displayName")),
        entry_name: optional_string(doc.get("entryName")),
        filename: optional_string(doc.get("filename")),
        sort: parse_sort(doc.get("sort")),
        route: doc.get("route").and_then(parse_route),
        pinned: string_array(doc.get("pinned")),
        fields: parse_fields(doc.get("fields")),
        definition: parse_definition(doc),
        newer: newer_version(doc).is_some(),
    };
    (settings != PostoCollectionSettings::default()).then_some(settings)
}

/// Preferences in `.posto/`: `index.json` for the site and
/// `collections/<name>.json` for each collection. Malformed files count as
/// missing, with a diagnostic; unreadable ones are errors.
pub fn load_posto_config(root: &str, io: &dyn ProjectIo) -> Result<Option<PostoConfig>, String> {
    let mut config = PostoConfig::default();
    if let Some(source) = io.read_text_file_optional(&format!("{root}/{POSTO_INDEX_PATH}"))? {
        let index = parse_posto_index(&source);
        config.collection_order = index.collection_order;
        config.media_sources = index.media_sources;
        config.media_folders = index.media_folders;
        config.frontmatter = index.frontmatter;
        config.site = index.site;
        config.diagnostics = check_posto_index(&source);
        config.newer = index.newer;
    }
    let directory = format!("{root}/{POSTO_COLLECTIONS_DIR}");
    for file in io
        .list_dir_files_optional(&directory, &["json"])?
        .unwrap_or_default()
    {
        let Some(name) = file.name.strip_suffix(".json") else {
            continue;
        };
        let Some(source) = io.read_text_file_optional(&file.path)? else {
            continue;
        };
        // Whatever a newer version changed isn't a mistake.
        if !config.newer {
            let found = check_posto_collection(name, &source);
            config.diagnostics.extend(found);
        }
        if let Some(settings) = parse_posto_collection(&source) {
            config.collections.insert(name.to_string(), settings);
        }
    }
    Ok((config != PostoConfig::default()).then_some(config))
}

/// Overlays `.posto` settings onto the derived config, matching collections by
/// name, and adds the ones only `.posto` defines. Collections without settings
/// pass through unchanged (aside from `order`, which every collection named in
/// `collection_order` receives).
pub fn merge_posto_config(config: &SiteConfig, posto: Option<&PostoConfig>) -> SiteConfig {
    let mut merged = merge_collection_settings(config, posto);
    for folder in posto.iter().flat_map(|posto| &posto.media_folders) {
        match merged
            .media
            .iter_mut()
            .find(|known| known.name == folder.name)
        {
            Some(known) => known.clone_from(folder),
            None => merged.media.push(folder.clone()),
        }
    }
    if let Some(format) = posto.and_then(|posto| posto.frontmatter) {
        merged.frontmatter = Some(format);
    }
    if let Some(languages) = posto.and_then(|posto| posto.site.languages.as_ref()) {
        merged.languages.clone_from(languages);
        let codes = languages
            .iter()
            .map(|language| language.code.to_lowercase());
        merged.name_languages = codes.collect();
    }
    let sources = posto
        .and_then(|posto| posto.media_sources.as_deref())
        .unwrap_or_default();
    apply_cdn_sources(merged, sources)
}

/// CDN source names bound by a list of schema fields, including nested ones.
fn field_media_sources(fields: &[Field], out: &mut Vec<String>) {
    for field in fields {
        out.extend(field.options.media_source.clone());
        field_media_sources(field.fields.as_deref().unwrap_or_default(), out);
    }
}

/// Attaches connection details and reports schema bindings that have none.
/// Media bound to an undefined source simply stays local.
fn apply_cdn_sources(mut config: SiteConfig, sources: &[CdnSource]) -> SiteConfig {
    let known = |name: &str| sources.iter().any(|source| source.name == name);
    let mut bindings: Vec<(String, String)> = Vec::new();
    let mut bind = |collection: &str, source: &str| {
        let binding = (collection.to_string(), source.to_string());
        if !known(source) && !bindings.contains(&binding) {
            bindings.push(binding);
        }
    };
    for library in config.media_libraries.iter().flatten() {
        if let Some(source) = library
            .media_source
            .as_deref()
            .filter(|source| !source.is_empty())
        {
            bind(&library.collection, source);
        }
    }
    let schemas = config
        .content
        .iter()
        .map(|entry| (&entry.name, &entry.fields))
        .chain(
            config
                .collection_schemas
                .iter()
                .flatten()
                .map(|schema| (&schema.name, &schema.fields)),
        );
    for (name, fields) in schemas {
        let mut names = Vec::new();
        field_media_sources(fields, &mut names);
        for source in names {
            bind(name, &source);
        }
    }
    if sources.is_empty() && bindings.is_empty() {
        return config;
    }
    if !sources.is_empty() {
        config.cdn_sources = Some(sources.to_vec());
    }
    if !bindings.is_empty() {
        let diagnostics = config.diagnostics.get_or_insert_with(Vec::new);
        diagnostics.extend(bindings.into_iter().map(|(collection, source)| Diagnostic {
            feature: "cdn-media".into(),
            message: format!(
                "Collection {collection} uses CDN source \"{source}\", but {POSTO_INDEX_PATH} does not define it. Its images stay local until the source is configured."
            ),
            collection: Some(collection),
            code: "unknown-media-source".into(),
        }));
    }
    config
}

fn merge_collection_settings(config: &SiteConfig, posto: Option<&PostoConfig>) -> SiteConfig {
    let Some(posto) = posto else {
        return config.clone();
    };
    let order = posto.collection_order.as_deref().unwrap_or_default();
    if order.is_empty() && posto.collections.is_empty() {
        return config.clone();
    }
    let derived = config.content.as_slice();
    let mut config = config.clone();
    let mut diagnostics = config.diagnostics.take().unwrap_or_default();
    let count = diagnostics.len();
    for (name, settings) in &posto.collections {
        let definition = &settings.definition;
        let mut report = Report::collection(name);
        let entry = config.content.iter_mut().find(|entry| entry.name == *name);
        if let Some(entry) = entry {
            definition.adjust(entry, derived, &mut report);
            if definition.place.is_some() {
                diagnostics.retain(|known| {
                    known.code != UNRESOLVED_COLLECTION || known.collection.as_ref() != Some(name)
                });
            }
            report_unknown_templates(entry, settings, &mut report);
        } else if let Some(defined) = definition.define(name, derived, &mut report) {
            report_unknown_templates(&defined, settings, &mut report);
            config.content.push(defined);
        }
        if posto.knows_format_of(settings) {
            diagnostics.append(&mut report.found);
        }
    }
    let described: Vec<_> = config
        .content
        .iter()
        .filter(|entry| {
            let settings = posto.collections.get(&entry.name);
            settings.is_some_and(|settings| settings.definition.place.is_some())
        })
        .cloned()
        .collect();
    config.content.retain(|entry| {
        let guessed = entry.guessed == Some(true) && !posto.collections.contains_key(&entry.name);
        !guessed || !described.iter().any(|other| holds(other, entry))
    });
    if count > 0 || !diagnostics.is_empty() {
        config.diagnostics = Some(diagnostics);
    }
    for entry in &mut config.content {
        let settings = posto.collections.get(&entry.name);
        // A repeated name takes its last position, as `new Map(pairs)` does.
        if let Some(index) = order.iter().rposition(|name| *name == entry.name) {
            entry.order = Some(index as f64);
        }
        let Some(settings) = settings else { continue };
        if let Some(display_name) = settings
            .display_name
            .as_ref()
            .filter(|name| !name.is_empty())
        {
            entry.label = Some(display_name.clone());
        }
        if let Some(filename) = settings.filename.as_ref().filter(|name| !name.is_empty()) {
            entry.filename = Some(filename.clone());
        }
        if let Some(entry_name) = settings.entry_name.as_ref().filter(|name| !name.is_empty()) {
            entry.entry_name = Some(entry_name.clone());
        }
        if let Some(sort) = &settings.sort {
            entry.sort = Some(sort.clone());
        }
        if let Some(route) = &settings.route {
            entry.route = Some(route.clone());
        }
        if let Some(pinned) = &settings.pinned {
            entry.pinned = Some(pinned.clone());
        }
        if let Some(fields) = &settings.fields {
            let active: Vec<(String, FieldTemplateSchema)> = fields
                .iter()
                .filter_map(|(name, schema)| schema.clone().map(|schema| (name.clone(), schema)))
                .collect();
            if !active.is_empty() {
                entry.field_schemas = Some(active);
            }
            // Filename participates in the same arbitrary field-schema map while
            // the existing creation/rename pipeline continues to consume the
            // effective Collection filename template.
            if let Some((_, schema)) = fields.iter().find(|(name, _)| name == "filename") {
                entry.filename = schema
                    .as_ref()
                    .and_then(|schema| schema.template.clone())
                    .filter(|t| !t.is_empty());
            }
        }
    }
    config
}

/// Whether a collection that `.posto` places takes all that a guessed one has.
/// Beside one that only takes some folders of its own, the guesses for the
/// others stand.
fn holds(described: &Collection, guessed: &Collection) -> bool {
    if described.data_file.is_some() || guessed.data_file.is_some() {
        return described.path == guessed.path;
    }
    if described.kind != EntryType::Collection {
        return false;
    }
    let folders = |collection: &Collection| match named_folders(collection) {
        folders if folders.is_empty() => vec![collection.path.clone()],
        folders => folders,
    };
    let taken = folders(described);
    folders(guessed).iter().all(|folder| {
        let mut taken = taken.iter();
        taken.any(|path| folder == path || (!path.is_empty() && is_within(folder, path)))
    })
}

/// Templates for fields the collection doesn't have. Without a schema, any
/// field may be there.
fn report_unknown_templates(
    entry: &Collection,
    settings: &PostoCollectionSettings,
    report: &mut Report,
) {
    if entry.fields.is_empty() || entry.guessed == Some(true) {
        return;
    }
    let given = settings.fields.iter().flatten();
    for (key, _) in given.filter(|(key, schema)| key != "filename" && schema.is_some()) {
        let names = names_in_key(key);
        let mut fields = entry.fields.as_slice();
        for name in &names {
            let Some(field) = fields.iter().find(|field| field.name == *name) else {
                let key = child("fields", &names.join("."));
                report_unknown_field(fields, name, &key, report);
                break;
            };
            fields = field.fields.as_deref().unwrap_or_default();
        }
    }
}

/// What `.posto` names that the merged site doesn't have.
pub fn check_posto_names(config: &SiteConfig, posto: &PostoConfig) -> Vec<Diagnostic> {
    let has_entries = |name: &str| config.content.iter().any(|entry| entry.name == name);
    let is_read = |name: &str| {
        let mut schemas = config.collection_schemas.iter().flatten();
        schemas.any(|schema| schema.name == name)
    };
    let mut index = Report::index();
    let order = posto.collection_order.iter().flatten();
    for name in order.filter(|_| !posto.newer) {
        if !has_entries(name) && !is_read(name) {
            let reason = format!("names \"{name}\", which isn't a collection of this site");
            index.add("unknown-collection", "collections.order", reason);
        }
    }
    let mut found = index.found;
    for (name, settings) in &posto.collections {
        let mut report = Report::collection(name);
        if !posto.knows_format_of(settings) {
            continue;
        }
        if !has_entries(name) {
            let reason = if is_read(name) {
                "has no effect: this collection has images with metadata, which the media \
                 library is for"
            } else {
                "has no effect: the site has no collection of that name. Give it a \"path\" to \
                 define one"
            };
            report.add("unknown-collection", "", reason);
        }
        check_field_names(config, &settings.definition.fields, "fields", &mut report);
        let entry = config.content.iter().find(|entry| entry.name == *name);
        if let Some(entry) = entry {
            let fields = &settings.definition.fields;
            check_defaults(&entry.fields, fields, "fields", &mut report);
            check_templates(entry, settings, &mut report);
        }
        found.append(&mut report.found);
    }
    found
}

fn check_field_names(config: &SiteConfig, fields: &[Field], key: &str, report: &mut Report) {
    for field in fields {
        let key = key_of_field(key, field);
        if let Some(name) = &field.options.collection {
            let mut libraries = config.media_libraries.iter().flatten();
            let is_library = libraries.any(|library| library.collection == *name);
            if !is_library && !config.content.iter().any(|entry| entry.name == *name) {
                let reason = format!("names \"{name}\", which isn't a collection of this site");
                report.add(
                    "unknown-collection",
                    &child(&key, "options.collection"),
                    reason,
                );
            }
        }
        if let Some(name) = &field.options.media {
            if !config.media.iter().any(|media| media.name == *name) {
                let reason =
                    format!("names \"{name}\", which isn't in media.folders of {POSTO_INDEX_PATH}");
                report.add(
                    "unknown-media-folder",
                    &child(&key, "options.media"),
                    reason,
                );
            }
        }
        let children = field.fields.as_deref().unwrap_or_default();
        check_field_names(config, children, &key, report);
    }
}

/// Defaults that new entries can't start with. One that the site's own schema
/// decides was reported already.
fn check_defaults(fields: &[Field], given: &[Field], key: &str, report: &mut Report) {
    for given in given {
        let key = key_of_field(key, given);
        let when = &given.options.when;
        let mut known = fields.iter().filter(|field| field.name == given.name);
        let known = known.find(|field| when.is_none() || field.options.when == *when);
        let Some(field) = known else {
            continue;
        };
        let used = given.default.as_ref();
        if let Some(value) = used.filter(|_| given.default == field.default) {
            if let Some(expected) = other_than_a_default(field, value) {
                report.add("bad-default", &child(&key, "default"), expected);
            }
        }
        let (children, given) = (field.fields.as_deref(), given.fields.as_deref());
        check_defaults(
            children.unwrap_or_default(),
            given.unwrap_or_default(),
            &key,
            report,
        );
    }
}

/// What a default has to be, if it isn't. `null` is none at all.
fn other_than_a_default(field: &Field, value: &Value) -> Option<String> {
    let one = |value: &Value| -> Option<String> {
        let kind = field.kind.as_str();
        // A file can have a number where text goes, but here it's a mistake.
        let text =
            matches!(kind, "string" | "text" | "date" | "image") && field.options.types.is_none();
        if text && !value.is_string() {
            return Some("must be text".into());
        }
        if kind == "reference" && !value.is_string() && !value.is_number() {
            return Some("must be text".into());
        }
        let choices = field.options.values.as_deref().unwrap_or_default();
        if kind == "select" && !is_choice(choices, value) {
            return Some("must be one of options.values".into());
        }
        let wrong = wrong_kind(field, value)?;
        Some(wrong.replacen("Must", "must", 1))
    };
    match value {
        Value::Null => None,
        Value::Array(items) if field.is_list() => {
            let wrong = items.iter().find_map(one)?;
            Some(format!("has an item that {wrong}"))
        }
        _ if field.is_list() => Some("must be a list, as the field is one".into()),
        value => one(value),
    }
}

/// Templates that name fields the collection doesn't have. Without a schema, any
/// field may be there, and so may an ID that the schema doesn't have.
fn check_templates(entry: &Collection, settings: &PostoCollectionSettings, report: &mut Report) {
    if entry.fields.is_empty() || entry.guessed == Some(true) {
        return;
    }
    let mut check = |key: &str, names: Vec<String>| {
        for name in names {
            let is_id = name == "id" || name == "slug";
            if !is_id && field_named(&entry.fields, &name).is_none() {
                let reason = format!("names \"{name}\", which isn't a field of this collection");
                report.add("unknown-field", key, reason);
            }
        }
    };
    if let Some(template) = &settings.entry_name {
        check("entryName", entry_name_fields(template));
    }
    if let Some(EntryRoute::Template(route)) = &settings.route {
        check("route", route_fields(route).collect());
    }
    if let Some(template) = &settings.filename {
        check("filename", pattern_fields(template, entry));
    }
    for (name, schema) in settings.fields.iter().flatten() {
        let Some(template) = schema.as_ref().and_then(|schema| schema.template.as_ref()) else {
            continue;
        };
        let names = match name.as_str() {
            "filename" => pattern_fields(template, entry),
            _ => template_fields(template).collect(),
        };
        let key = child("fields", &names_in_key(name).join("."));
        check(&child(&key, "template"), names);
    }
}

// Write-back: the UI reads a file, changes the keys it owns, and rewrites.
// Unknown keys are preserved verbatim, and so is a value with a mistake in it
// that isn't what's edited; keys the form cleared are removed, keeping every file
// a sparse overlay. A file that can't be given back whole isn't written at all.

/// A file in `.posto/` that's about to be rewritten, as it is on disk. Its
/// writers take nothing less, so none of them can skip the version, which the
/// index has for all of the files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PostoFile<'a> {
    /// Relative to the site.
    path: String,
    source: Option<&'a str>,
    index: Option<&'a str>,
}

impl<'a> PostoFile<'a> {
    /// `.posto/index.json`. Without a source it's a new file.
    pub fn index(source: Option<&'a str>) -> Self {
        Self {
            path: POSTO_INDEX_PATH.to_string(),
            source,
            index: None,
        }
    }

    /// A collection's file, and the site's index.
    pub fn collection(name: &str, source: Option<&'a str>, index: Option<&'a str>) -> Self {
        Self {
            path: posto_collection_path(name),
            source,
            index,
        }
    }

    /// What's in the file, to change some of it.
    fn to_change(&self) -> Result<Map<String, Value>, String> {
        if let Some(index) = self.index {
            readable(POSTO_INDEX_PATH, index)?;
        }
        self.source
            .map_or_else(|| Ok(Map::new()), |source| readable(&self.path, source))
    }

    fn mistake(&self, reason: impl AsRef<str>) -> String {
        mistake(&self.path, reason.as_ref())
    }
}

/// Where the settings of a collection are, relative to the site.
pub fn posto_collection_path(name: &str) -> String {
    format!("{POSTO_COLLECTIONS_DIR}/{name}.json")
}

fn mistake(path: &str, reason: &str) -> String {
    format!("{path} has a mistake in it, so nothing was changed: {reason}. Fix it first.")
}

/// A file's content, if Posto knows all of what it says.
fn readable(path: &str, source: &str) -> Result<Map<String, Value>, String> {
    if source.trim().is_empty() {
        return Ok(Map::new());
    }
    let doc = match parse_json_whole(source) {
        Ok(Value::Object(doc)) => doc,
        Ok(_) => return Err(mistake(path, "it must be an object")),
        Err(error) => return Err(mistake(path, &error)),
    };
    if let Some(version) = newer_version(&doc) {
        return Err(format!(
            "{path} has version {version} of Posto's settings, and this Posto only knows up to \
             {POSTO_CONFIG_VERSION}. Nothing was changed. Update Posto to change the settings of \
             this site."
        ));
    }
    match doc.get("version") {
        None | Some(Value::Null | Value::Number(_)) => Ok(doc),
        Some(_) => Err(mistake(path, "version must be a number")),
    }
}

/// An object to change in a file, new if there's none. Whatever else is there
/// would be lost.
fn object_in(
    doc: &Map<String, Value>,
    key: &str,
    name: &str,
) -> Result<Map<String, Value>, String> {
    match doc.get(key) {
        None | Some(Value::Null) => Ok(Map::new()),
        Some(Value::Object(object)) => Ok(object.clone()),
        Some(_) => Err(format!("{name} must be an object")),
    }
}

fn serialize(doc: Map<String, Value>) -> String {
    let mut doc = Value::Object(doc);
    js_key_order(&mut doc);
    stringify_pretty(&doc) + "\n"
}

/// Whether the parser takes nothing from this value of a setting, so a form
/// that shows none hasn't cleared it.
fn is_unread(key: &str, value: &Value) -> bool {
    match key {
        "displayName" | "entryName" | "template" | "editBehavior" => !value.is_string(),
        "sort" => parse_sort(Some(value)).is_none(),
        "pinned" => string_array(Some(value)).is_none() && value.as_array() != Some(&Vec::new()),
        "rows" => !value.is_number(),
        _ => false,
    }
}

fn set_or_remove(doc: &mut Map<String, Value>, key: &str, value: Option<Value>) {
    match value {
        Some(value) => {
            doc.insert(key.to_string(), value);
        }
        None if doc
            .get(key)
            .is_some_and(|value| !value.is_null() && is_unread(key, value)) => {}
        // `shift_remove` keeps the other keys in place, as `delete` does.
        None => {
            doc.shift_remove(key);
        }
    }
}

fn direction_str(direction: SortDirection) -> &'static str {
    match direction {
        SortDirection::Asc => "asc",
        SortDirection::Desc => "desc",
    }
}

/// Rewrites a `.posto/collections/<name>.json` with `settings`; unset settings
/// keys are removed from the file.
pub fn update_posto_collection_source(
    file: &PostoFile,
    settings: &PostoCollectionSettings,
) -> Result<String, String> {
    let mut doc = file.to_change()?;
    // Templates are edited by `update_posto_field_template_source`; this
    // sidebar settings writer deliberately leaves both new and legacy
    // template keys untouched.
    let text = |value: &Option<String>| value.clone().map(Value::String);
    set_or_remove(&mut doc, "displayName", text(&settings.display_name));
    set_or_remove(&mut doc, "entryName", text(&settings.entry_name));
    // Removed before release: do not retain settings written by intermediate
    // builds of these features.
    doc.shift_remove("slug");
    doc.shift_remove("mediaDir");
    let sort = settings.sort.as_ref().map(|sort| {
        let known = doc.get("sort").and_then(Value::as_object);
        let mut object = known.cloned().unwrap_or_default();
        object.insert("by".into(), Value::String(sort.by.clone()));
        object.insert(
            "direction".into(),
            Value::String(direction_str(sort.direction).into()),
        );
        Value::Object(object)
    });
    set_or_remove(&mut doc, "sort", sort);
    let pinned = settings
        .pinned
        .as_ref()
        .filter(|pinned| !pinned.is_empty())
        .map(|pinned| Value::Array(pinned.iter().cloned().map(Value::String).collect()));
    set_or_remove(&mut doc, "pinned", pinned);
    Ok(serialize(doc))
}

/// Changes the field that `names` lead to, from the outermost object to its own
/// name, and makes the objects around it where the file has none.
fn change_field(
    fields: &mut Map<String, Value>,
    names: &[&str],
    key: &str,
    change: impl FnOnce(Map<String, Value>) -> Value,
) -> Result<(), String> {
    let Some((name, inner)) = names.split_first() else {
        return Ok(());
    };
    let key = child(key, name);
    let mut field = object_in(fields, name, &key)?;
    let changed = if inner.is_empty() {
        change(field)
    } else {
        let mut children = object_in(&field, "fields", &child(&key, "fields"))?;
        change_field(&mut children, inner, &key, change)?;
        field.insert("fields".into(), Value::Object(children));
        Value::Object(field)
    };
    fields.insert(name.to_string(), changed);
    Ok(())
}

/// The field for blocks that another one is in, by its path.
fn block_around(doc: &Map<String, Value>, names: &[&str]) -> Option<String> {
    let mut fields = doc.get("fields")?;
    let parents = names.iter().enumerate().take(names.len().saturating_sub(1));
    for (depth, name) in parents {
        let field = fields.get(*name)?;
        if field.get("type").and_then(Value::as_str) == Some(BLOCK) {
            return Some(names[..=depth].join("."));
        }
        fields = field.get("fields")?;
    }
    None
}

/// Updates one item-visible field template without disturbing collection
/// settings or templates owned by other fields. `names` are those of the objects
/// the field is in, and its own. Passing `None` removes the template.
pub fn update_posto_field_template_source<S: AsRef<str>>(
    file: &PostoFile,
    names: &[S],
    schema: Option<&FieldTemplateSchema>,
) -> Result<String, String> {
    let names: Vec<&str> = names.iter().map(AsRef::as_ref).collect();
    let mut doc = file.to_change()?;
    if let Some(block) = block_around(&doc, &names) {
        return Err(format!(
            "fields.{block} in {} is for blocks, and what's in those can't have a template. \
             Nothing was changed.",
            file.path
        ));
    }
    let mut fields = object_in(&doc, "fields", "fields").map_err(|error| file.mistake(error))?;
    let change = |mut object: Map<String, Value>| {
        // The rest of the field's definition stays.
        for key in ["template", "editBehavior", "rows"] {
            set_or_remove(&mut object, key, None);
        }
        let Some(schema) = schema else {
            return match object.is_empty() {
                true => Value::Null,
                false => Value::Object(object),
            };
        };
        let template = schema.template.as_ref();
        if let Some(template) = template.filter(|template| !template.is_empty()) {
            object.insert("template".into(), Value::String(template.clone()));
        }
        object.insert(
            "editBehavior".into(),
            serde_json::to_value(schema.edit_behavior).unwrap_or(Value::Null),
        );
        if let Some(rows) = schema.rows {
            object.insert("rows".into(), Value::from(rows));
        }
        Value::Object(object)
    };
    change_field(&mut fields, &names, "fields", change).map_err(|error| file.mistake(error))?;
    doc.insert("fields".into(), Value::Object(fields));
    // Migrate the old filename-template location when the new filename schema
    // is touched. Entry-name remains readable for older hand-authored config,
    // but is no longer exposed by the collection dialog.
    if names == ["filename"] {
        doc.shift_remove("filename");
    }
    Ok(serialize(doc))
}

/// Rewrites `.posto/index.json` with the collection order, stamping the config
/// version on files that have none or a lower one.
pub fn update_posto_index_source(
    file: &PostoFile,
    collection_order: &[String],
) -> Result<String, String> {
    let mut doc = file.to_change()?;
    let version = doc.get("version").and_then(Value::as_f64);
    if version.is_none_or(|version| version < f64::from(POSTO_CONFIG_VERSION)) {
        doc.insert("version".into(), Value::from(POSTO_CONFIG_VERSION));
    }
    let mut collections =
        object_in(&doc, "collections", "collections").map_err(|error| file.mistake(error))?;
    let order = (!collection_order.is_empty()).then(|| {
        Value::Array(
            collection_order
                .iter()
                .cloned()
                .map(Value::String)
                .collect(),
        )
    });
    set_or_remove(&mut collections, "order", order);
    let collections = (!collections.is_empty()).then_some(Value::Object(collections));
    set_or_remove(&mut doc, "collections", collections);
    Ok(serialize(doc))
}

/// Field name a sort/template token refers to (`fields.date` → `date`).
fn field_name(token: &str) -> &str {
    token.strip_prefix("fields.").unwrap_or(token)
}

static ENTRY_NAME_TOKEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{([^}]+)\}").unwrap());

/// The names of the fields in an entry-name template.
fn entry_name_fields(template: &str) -> Vec<String> {
    let tokens = ENTRY_NAME_TOKEN.captures_iter(template);
    tokens
        .map(|captures| field_name(&captures[1]).to_string())
        .collect()
}

/// Expands an entry-name template over a file's frontmatter scalars:
/// `{fields.x}` (or `{x}`) inserts the raw value, missing fields insert
/// nothing. Returns `None` when the result is effectively empty, so callers
/// fall back to the frontmatter title / filename.
pub fn expand_entry_name(
    template: &str,
    frontmatter: Option<&BTreeMap<String, String>>,
) -> Option<String> {
    let expanded = ENTRY_NAME_TOKEN.replace_all(template, |captures: &regex::Captures| {
        frontmatter
            .and_then(|frontmatter| frontmatter.get(field_name(&captures[1])))
            .cloned()
            .unwrap_or_default()
    });
    let trimmed = js_trim(&expanded);
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// Sort token for the composite entry label (the expanded `entryName`
/// template, else the frontmatter title / filename) instead of a single
/// frontmatter field. Bare on purpose — field tokens are written
/// `fields.<name>`, so the two can't collide.
pub const LABEL_SORT: &str = "label";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortComparisonMode {
    Numeric,
    Lexical,
}

/// Chooses one comparison mode for a complete list, avoiding pairwise mode changes.
pub fn sort_comparison_mode<S: AsRef<str>>(values: &[S]) -> SortComparisonMode {
    let mut populated = values
        .iter()
        .map(AsRef::as_ref)
        .filter(|value| !value.is_empty())
        .peekable();
    if populated.peek().is_some() && populated.all(|value| js_number(value).is_finite()) {
        SortComparisonMode::Numeric
    } else {
        SortComparisonMode::Lexical
    }
}

/// Ordered comparison of two sort values using the mode selected for the full
/// list. Lexical mode keeps natural collation for embedded numbers. Missing or
/// empty values are always smallest, so direction alone determines which end
/// they occupy.
pub fn compare_sort_values(
    va: &str,
    vb: &str,
    direction: SortDirection,
    mode: Option<SortComparisonMode>,
) -> Ordering {
    let mode = mode.unwrap_or_else(|| sort_comparison_mode(&[va, vb]));
    let cmp = if va == vb {
        Ordering::Equal
    } else if va.is_empty() {
        Ordering::Less
    } else if vb.is_empty() {
        Ordering::Greater
    } else if mode == SortComparisonMode::Numeric {
        // A NaN difference counts as equal, as it does in `Array.sort`.
        js_number(va)
            .partial_cmp(&js_number(vb))
            .unwrap_or(Ordering::Equal)
    } else {
        let options = crate::js::CompareOptions {
            sensitivity: crate::js::Sensitivity::Base,
            numeric: true,
        };
        crate::js::locale_compare_with(va, vb, options)
    };
    match direction {
        SortDirection::Desc => cmp.reverse(),
        SortDirection::Asc => cmp,
    }
}

pub fn sort_value(frontmatter: Option<&BTreeMap<String, String>>, sort: &PostoSort) -> String {
    frontmatter
        .and_then(|frontmatter| frontmatter.get(field_name(&sort.by)))
        .cloned()
        .unwrap_or_default()
}
