//! Types and helpers for posto's own `.posto/` config directory: user
//! preferences layered on top of the derived schema config (`.pages.yml` /
//! Astro collections). `.posto` never defines what content exists — only how
//! it's presented and how schema-declared CDN sources connect — so every file
//! is a sparse overlay: absent keys mean "use the derived default", and
//! settings for unknown collections or unreferenced sources are ignored.
//!
//! Layout:
//!
//! ```text
//! .posto/index.json               workspace-level settings (version,
//!                                 collection order, CDN media sources)
//! .posto/collections/<name>.json  per-collection settings, keyed by the
//!                                 collection's `name`
//! ```
//!
//! Parsing is tolerant in the same spirit as `pagescms/config`: malformed
//! JSON or wrong-shaped values are dropped rather than surfaced as errors, so
//! a hand-edited typo degrades to defaults instead of breaking the app.
//!
//! The writers rewrite files in users' repos, so their output must match the
//! TypeScript byte for byte: objects keep JavaScript's key order and print
//! through `JSON.stringify(doc, null, 2)` rules (see `crate::jsext`).

use crate::jsext::{js_key_order, js_number, js_trim, parse_json, stringify_pretty};
use crate::media::sources::parse_cdn_sources;
use crate::types::{
    CdnSource, CollectionSort, Diagnostic, Field, FieldTemplateSchema, PagesConfig, SortDirection,
    TemplateEditBehavior,
};
use serde_json::{Map, Value};
use std::cmp::Ordering;
use std::collections::BTreeMap;

pub const POSTO_DIR: &str = ".posto";
pub const POSTO_INDEX_PATH: &str = ".posto/index.json";
pub const POSTO_COLLECTIONS_DIR: &str = ".posto/collections";

/// Schema version written to `index.json`; readers stay tolerant of newer.
pub const POSTO_CONFIG_VERSION: u32 = 0;

/// Frontmatter field the entries sort by (`fields.date` or plain `date`), or
/// [`LABEL_SORT`] for the composite entry label.
pub type PostoSort = CollectionSort;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PostoCollectionSettings {
    /// Sidebar label for the collection, replacing the derived one.
    pub display_name: Option<String>,
    /// Entry-label template over frontmatter, e.g. `{fields.title}`.
    pub entry_name: Option<String>,
    /// New-entry filename template (Pages CMS token syntax).
    pub filename: Option<String>,
    pub sort: Option<PostoSort>,
    /// Entry filenames pinned to the top of the collection, in order.
    pub pinned: Option<Vec<String>>,
    /// Templates shown beside item fields, but shared by the collection.
    /// `None` values are explicit removals. In file order.
    pub fields: Option<Vec<(String, Option<FieldTemplateSchema>)>>,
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
}

/// The settings `.posto/index.json` holds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PostoIndex {
    pub collection_order: Option<Vec<String>>,
    pub project: Option<String>,
    /// Starts the site's dev server, on the port that `{port}` stands for.
    pub dev_command: Option<String>,
    pub media_sources: Option<Vec<CdnSource>>,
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
    }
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

type FieldSchemas = Vec<(String, Option<FieldTemplateSchema>)>;

fn parse_fields(value: Option<&Value>) -> Option<FieldSchemas> {
    let fields = value?.as_object()?;
    let mut parsed: FieldSchemas = Vec::new();
    for (name, value) in fields {
        if value.is_null() {
            parsed.push((name.clone(), None));
            continue;
        }
        let field = value.as_object();
        let template = field.and_then(|field| optional_string(field.get("template")));
        let rows = field
            .and_then(|field| field.get("rows"))
            .and_then(Value::as_f64)
            .filter(|rows| rows.is_finite() && *rows >= 1.0)
            .map(|rows| rows.floor().min(f64::from(u32::MAX)) as u32);
        // An empty filename object is an explicit override that removes a
        // filename template inherited from Pages CMS or Astro.
        if template.is_none() && rows.is_none() && name != "filename" {
            continue;
        }
        parsed.push((
            name.clone(),
            Some(FieldTemplateSchema {
                template,
                edit_behavior: template_behavior(
                    field.and_then(|field| field.get("editBehavior")),
                    name,
                ),
                rows,
            }),
        ));
    }
    (!parsed.is_empty()).then_some(parsed)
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
        pinned: string_array(doc.get("pinned")),
        fields: parse_fields(doc.get("fields")),
    };
    (settings != PostoCollectionSettings::default()).then_some(settings)
}

/// Overlays `.posto` settings onto the derived config. Entries are matched by
/// collection name; settings for names with no entry are ignored, and entries
/// without settings pass through unchanged (aside from `order`, which every
/// collection named in `collection_order` receives).
pub fn merge_posto_config(config: &PagesConfig, posto: Option<&PostoConfig>) -> PagesConfig {
    let merged = merge_collection_settings(config, posto);
    let sources = posto
        .and_then(|posto| posto.media_sources.as_deref())
        .unwrap_or_default();
    apply_cdn_sources(merged, sources)
}

/// CDN source names bound by a list of schema fields, including nested ones.
fn field_media_sources(fields: &[Field], out: &mut Vec<String>) {
    for field in fields {
        if let Some(source) = field
            .options
            .as_ref()
            .and_then(|options| options.get("mediaSource"))
            .and_then(Value::as_str)
        {
            out.push(source.to_string());
        }
        field_media_sources(field.fields.as_deref().unwrap_or_default(), out);
    }
}

/// Attaches connection details and reports schema bindings that have none.
/// Media bound to an undefined source simply stays local.
fn apply_cdn_sources(mut config: PagesConfig, sources: &[CdnSource]) -> PagesConfig {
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

fn merge_collection_settings(config: &PagesConfig, posto: Option<&PostoConfig>) -> PagesConfig {
    let Some(posto) = posto else {
        return config.clone();
    };
    let order = posto.collection_order.as_deref().unwrap_or_default();
    if order.is_empty() && posto.collections.is_empty() {
        return config.clone();
    }
    let mut config = config.clone();
    for entry in &mut config.content {
        if entry.kind != crate::types::EntryType::Collection {
            continue;
        }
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
            // effective ContentEntry filename template.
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

// Write-back: the UI reads a file, changes the keys it owns, and rewrites.
// Unknown keys are preserved verbatim so settings written by a newer posto
// (or by hand) survive a round-trip through an older build's UI; keys the
// form cleared are removed, keeping every file a sparse overlay.

fn parse_source_object(source: Option<&str>) -> Map<String, Value> {
    source
        .and_then(|source| parse_json(source).ok())
        .and_then(|value| match value {
            Value::Object(doc) => Some(doc),
            _ => None,
        })
        .unwrap_or_default()
}

fn serialize(doc: Map<String, Value>) -> String {
    let mut doc = Value::Object(doc);
    js_key_order(&mut doc);
    stringify_pretty(&doc) + "\n"
}

fn set_or_remove(doc: &mut Map<String, Value>, key: &str, value: Option<Value>) {
    match value {
        Some(value) => {
            doc.insert(key.to_string(), value);
        }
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

/// Rewrites a `.posto/collections/<name>.json` source with `settings`;
/// unset settings keys are removed from the file.
pub fn update_posto_collection_source(
    source: Option<&str>,
    settings: &PostoCollectionSettings,
) -> String {
    let mut doc = parse_source_object(source);
    // Templates are edited by `update_posto_field_template_source`; this
    // sidebar settings writer deliberately leaves both new and legacy
    // template keys untouched.
    set_or_remove(
        &mut doc,
        "displayName",
        settings.display_name.clone().map(Value::String),
    );
    set_or_remove(
        &mut doc,
        "entryName",
        settings.entry_name.clone().map(Value::String),
    );
    // Removed before release: do not retain settings written by intermediate
    // builds of these features.
    doc.shift_remove("slug");
    doc.shift_remove("mediaDir");
    let sort = settings.sort.as_ref().map(|sort| {
        let mut object = Map::new();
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
    serialize(doc)
}

/// Updates one item-visible field template without disturbing collection
/// settings or templates owned by other fields. Passing `None` removes it.
pub fn update_posto_field_template_source(
    source: Option<&str>,
    field_name: &str,
    schema: Option<&FieldTemplateSchema>,
) -> String {
    let mut doc = parse_source_object(source);
    let mut fields = doc
        .get("fields")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let value = match schema {
        Some(schema) => {
            let mut object = Map::new();
            if let Some(template) = schema
                .template
                .as_ref()
                .filter(|template| !template.is_empty())
            {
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
        }
        None => Value::Null,
    };
    fields.insert(field_name.to_string(), value);
    doc.insert("fields".into(), Value::Object(fields));
    // Migrate the old filename-template location when the new filename schema
    // is touched. Entry-name remains readable for older hand-authored config,
    // but is no longer exposed by the collection dialog.
    if field_name == "filename" {
        doc.shift_remove("filename");
    }
    serialize(doc)
}

/// Rewrites a `.posto/index.json` source with the collection order, stamping
/// the config version on files that don't have one.
pub fn update_posto_index_source(source: Option<&str>, collection_order: &[String]) -> String {
    let mut doc = parse_source_object(source);
    if !doc.get("version").is_some_and(Value::is_number) {
        doc.insert("version".into(), Value::from(POSTO_CONFIG_VERSION));
    }
    let mut collections = doc
        .get("collections")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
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
    serialize(doc)
}

/// Field name a sort/template token refers to (`fields.date` → `date`).
fn field_name(token: &str) -> &str {
    token.strip_prefix("fields.").unwrap_or(token)
}

/// Expands an entry-name template over a file's frontmatter scalars:
/// `{fields.x}` (or `{x}`) inserts the raw value, missing fields insert
/// nothing. Returns `None` when the result is effectively empty, so callers
/// fall back to the frontmatter title / filename.
pub fn expand_entry_name(
    template: &str,
    frontmatter: Option<&BTreeMap<String, String>>,
) -> Option<String> {
    static TOKEN: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"\{([^}]+)\}").unwrap());
    let expanded = TOKEN.replace_all(template, |captures: &regex::Captures| {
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

/// Comparator over frontmatter scalars for a collection's sort spec.
pub fn compare_by_sort(
    a: Option<&BTreeMap<String, String>>,
    b: Option<&BTreeMap<String, String>>,
    sort: &PostoSort,
    mode: Option<SortComparisonMode>,
) -> Ordering {
    compare_sort_values(
        &sort_value(a, sort),
        &sort_value(b, sort),
        sort.direction,
        mode,
    )
}

pub fn sort_value(frontmatter: Option<&BTreeMap<String, String>>, sort: &PostoSort) -> String {
    frontmatter
        .and_then(|frontmatter| frontmatter.get(field_name(&sort.by)))
        .cloned()
        .unwrap_or_default()
}
