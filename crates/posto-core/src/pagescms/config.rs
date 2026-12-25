//! Types and helpers for the Pages CMS `.pages.yml` configuration format
//! (https://pagescms.org/docs/configuration). Only the subset posto uses is
//! modeled: media sources, content entries (collection/file/group), and field
//! definitions with component reuse. The shared types live in `crate::types`.

use crate::document::is_date_text;
use crate::jsext::{as_object, js_trim};
use crate::media::sources::is_remote_media_url;
use crate::types::{
    ContentEntry, EntryType, Field, Label, ListOption, MediaEntry, PagesConfig, Pattern,
};
use regex::{Captures, Regex};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

/// A scanner notice about an Astro collection, before it becomes a
/// [`crate::types::Diagnostic`] with `feature: "derived-config"`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaDiagnostic {
    /// Collection name, or `None` for a project-wide scanner notice.
    pub collection: Option<String>,
    /// `custom-loader`, `missing-collections-export` or `missing-collection-config`.
    pub code: String,
    pub message: String,
}

/// Conventional public asset directory when a project declares no media source.
pub fn default_media() -> Vec<MediaEntry> {
    vec![MediaEntry {
        name: "default".into(),
        label: None,
        input: "public".into(),
        output: "/".into(),
        relative: None,
    }]
}

/// Astro can optimize images anywhere under `src`, and its `image()` schema
/// stores the selected image as a path relative to the content document.
pub fn astro_media() -> Vec<MediaEntry> {
    let mut media = vec![MediaEntry {
        name: "src".into(),
        label: None,
        input: "src".into(),
        output: "src".into(),
        relative: Some(true),
    }];
    media.extend(default_media());
    media
}

/// Field types the form knows how to render; anything else falls back to a
/// plain multi-line text control.
const KNOWN_TYPES: [&str; 9] = [
    "string",
    "text",
    "number",
    "date",
    "boolean",
    "select",
    "image",
    "reference",
    "object",
];

fn trim_slashes(path: &str) -> &str {
    path.trim_matches('/')
}

/// Stringifies a scalar field value. Objects/arrays have no filename-safe
/// representation, so they're treated as empty rather than `[object Object]`.
fn scalar_string(value: Option<&Value>) -> String {
    value.map(crate::js::scalar_string).unwrap_or_default()
}

/// Default output path for a media input dir when the config doesn't set one.
/// A site's `public` folder is served from the site root, so a leading
/// `public` segment must not appear in stored content paths
/// (`public/images` → `/images`, `public` → `/`).
fn default_output(input: &str) -> String {
    let served = if input == "public" {
        ""
    } else {
        input.strip_prefix("public/").unwrap_or(input)
    };
    format!("/{served}")
}

fn media_entry(
    name: String,
    label: Option<String>,
    input: &str,
    output: Option<&Value>,
) -> MediaEntry {
    let input = trim_slashes(input).to_string();
    let output = output
        .and_then(Value::as_str)
        .map_or_else(|| default_output(&input), str::to_string);
    MediaEntry {
        name,
        label,
        input,
        output,
        relative: None,
    }
}

fn normalize_media(media: Option<&Value>) -> Vec<MediaEntry> {
    match media {
        Some(Value::String(input)) => {
            let input = trim_slashes(input);
            vec![MediaEntry {
                name: "default".into(),
                label: None,
                input: input.to_string(),
                output: default_output(input),
                relative: None,
            }]
        }
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_object)
            .filter(|item| item.get("input").is_some_and(Value::is_string))
            .enumerate()
            .map(|(index, item)| {
                let name = item
                    .get("name")
                    .and_then(Value::as_str)
                    .map_or_else(|| format!("media-{index}"), str::to_string);
                let label = item
                    .get("label")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let input = item
                    .get("input")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                media_entry(name, label, input, item.get("output"))
            })
            .collect(),
        Some(Value::Object(item)) => match item.get("input").and_then(Value::as_str) {
            Some(input) => vec![media_entry(
                "default".into(),
                None,
                input,
                item.get("output"),
            )],
            None => Vec::new(),
        },
        _ => Vec::new(),
    }
}

fn number(value: Option<&Value>) -> Option<f64> {
    value.and_then(Value::as_f64)
}

fn resolve_field(
    raw: &Map<String, Value>,
    components: &Map<String, Value>,
    seen: &HashSet<String>,
) -> Field {
    let mut merged = raw.clone();
    let mut seen = seen.clone();
    if let Some(component_name) = raw.get("component").and_then(Value::as_str) {
        match components.get(component_name).and_then(Value::as_object) {
            Some(component) if !seen.contains(component_name) => {
                seen.insert(component_name.to_string());
                // The field's own keys override the component definition's.
                merged = component.clone();
                for (key, value) in raw {
                    if key != "component" {
                        merged.insert(key.clone(), value.clone());
                    }
                }
            }
            _ => {
                merged.insert("type".into(), Value::String("text".into()));
            }
        }
    }

    let kind = merged.get("type").and_then(Value::as_str).unwrap_or("text");
    let list = match merged.get("list") {
        Some(Value::Bool(true)) => Some(ListOption::Enabled(true)),
        Some(Value::Object(limits)) => Some(ListOption::Limits {
            min: number(limits.get("min")),
            max: number(limits.get("max")),
        }),
        Some(Value::Array(_)) => Some(ListOption::Limits {
            min: None,
            max: None,
        }),
        _ => None,
    };
    let pattern = match merged.get("pattern") {
        Some(Value::String(regex)) => Some(Pattern::Regex(regex.clone())),
        Some(Value::Object(pattern)) => Some(Pattern::WithMessage {
            // `new RegExp(undefined)` matches everything, as an empty pattern does.
            regex: pattern
                .get("regex")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            message: pattern
                .get("message")
                .and_then(Value::as_str)
                .map(str::to_string),
        }),
        _ => None,
    };
    let mut field = Field {
        name: merged
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        kind: if KNOWN_TYPES.contains(&kind) {
            kind
        } else {
            "text"
        }
        .to_string(),
        label: match merged.get("label") {
            Some(Value::Bool(false)) => Some(Label::Hidden(false)),
            Some(Value::String(label)) => Some(Label::Text(label.clone())),
            _ => None,
        },
        description: merged
            .get("description")
            .and_then(Value::as_str)
            .map(str::to_string),
        required: Some(merged.get("required") == Some(&Value::Bool(true))),
        hidden: Some(merged.get("hidden") == Some(&Value::Bool(true))),
        default: merged.get("default").cloned(),
        list,
        pattern,
        options: merged.get("options").and_then(Value::as_object).cloned(),
        fields: None,
    };
    if let Some(Value::Array(children)) = merged.get("fields") {
        field.fields = Some(
            children
                .iter()
                .filter_map(Value::as_object)
                .map(|child| resolve_field(child, components, &seen))
                .collect(),
        );
    }
    field
}

fn collect_entries(
    items: Option<&Value>,
    components: &Map<String, Value>,
    out: &mut Vec<ContentEntry>,
) {
    let Some(items) = items.and_then(Value::as_array) else {
        return;
    };
    for entry in items.iter().filter_map(Value::as_object) {
        let kind = entry.get("type").and_then(Value::as_str);
        if kind == Some("group") {
            collect_entries(entry.get("items"), components, out);
            continue;
        }
        let kind = match kind {
            Some("collection") => EntryType::Collection,
            Some("file") => EntryType::File,
            _ => continue,
        };
        let Some(path) = entry.get("path").and_then(Value::as_str) else {
            continue;
        };
        let fields = match entry.get("fields") {
            Some(Value::Array(fields)) => fields
                .iter()
                .filter_map(Value::as_object)
                .map(|field| resolve_field(field, components, &HashSet::new()))
                .collect(),
            _ => Vec::new(),
        };
        let view = as_object(entry.get("view"));
        let filename = match entry.get("filename") {
            Some(Value::String(filename)) => Some(filename.clone()),
            Some(Value::Object(filename)) => filename
                .get("template")
                .and_then(Value::as_str)
                .map(str::to_string),
            _ => None,
        };
        out.push(ContentEntry {
            name: entry
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            label: entry
                .get("label")
                .and_then(Value::as_str)
                .map(str::to_string),
            kind,
            path: trim_slashes(path).to_string(),
            subfolders: (entry.get("subfolders") == Some(&Value::Bool(false))).then_some(false),
            filename,
            extension: entry
                .get("extension")
                .and_then(Value::as_str)
                .map(|extension| {
                    extension
                        .strip_prefix('.')
                        .unwrap_or(extension)
                        .to_lowercase()
                }),
            view_primary: view
                .and_then(|view| view.get("primary"))
                .and_then(Value::as_str)
                .map(str::to_string),
            fields,
            ..ContentEntry::default()
        });
    }
}

/// Parses `.pages.yml`. Fails on invalid YAML or a non-object document.
pub fn parse_pages_config(source: &str) -> Result<PagesConfig, String> {
    let parsed = crate::yaml::parse_value(source)?;
    let empty = Map::new();
    let raw = match &parsed {
        Value::Object(raw) => raw,
        // Arrays are objects to JavaScript, with none of the keys read here.
        Value::Array(_) => &empty,
        _ => return Err("config is not a YAML mapping".to_string()),
    };
    let components = as_object(raw.get("components"))
        .cloned()
        .unwrap_or_default();
    let mut content = Vec::new();
    collect_entries(raw.get("content"), &components, &mut content);
    Ok(PagesConfig {
        media: normalize_media(raw.get("media")),
        content,
        ..PagesConfig::default()
    })
}

/// Fields that render in the form: everything except the special `body` key.
pub fn frontmatter_fields(entry: &ContentEntry) -> Vec<&Field> {
    entry
        .fields
        .iter()
        .filter(|field| field.name != "body")
        .collect()
}

fn with_slash(root: &str) -> String {
    if root.ends_with('/') {
        root.to_string()
    } else {
        format!("{root}/")
    }
}

/// Matches an absolute file path to a content entry. `file` entries match
/// exactly; `collection` entries match files under their folder (direct
/// children only when `subfolders: false`). First match wins. Entries with no
/// frontmatter fields never match — there is nothing to show in a form.
pub fn match_entry<'a>(
    config: &'a PagesConfig,
    root: &str,
    file_path: &str,
) -> Option<&'a ContentEntry> {
    let rel = file_path.strip_prefix(&with_slash(root))?;
    for entry in &config.content {
        if frontmatter_fields(entry).is_empty() {
            continue;
        }
        if let Some(data_file) = &entry.data_file {
            if rel == data_file.path {
                return Some(entry);
            }
            continue;
        }
        match entry.kind {
            EntryType::File => {
                if rel == entry.path {
                    return Some(entry);
                }
            }
            EntryType::Collection => {
                let Some(remainder) = rel.strip_prefix(&format!("{}/", entry.path)) else {
                    continue;
                };
                if entry.subfolders == Some(false) && remainder.contains('/') {
                    continue;
                }
                return Some(entry);
            }
        }
    }
    None
}

/// Collection entry whose folder contains `dir_path` (an absolute directory),
/// honoring `subfolders: false`. Used by "new file" to pick the schema for a
/// sidebar directory. Unlike [`match_entry`], entries without frontmatter
/// fields still match — the filename pattern is useful regardless.
pub fn match_collection_for_dir<'a>(
    config: &'a PagesConfig,
    root: &str,
    dir_path: &str,
) -> Option<&'a ContentEntry> {
    let rel = if dir_path == root {
        ""
    } else {
        dir_path.strip_prefix(&with_slash(root))?
    };
    config.content.iter().find(|entry| {
        entry.kind == EntryType::Collection
            && (rel == entry.path
                || (rel.starts_with(&format!("{}/", entry.path))
                    && entry.subfolders != Some(false)))
    })
}

/// File extension the collection's entries use: the explicit `extension`
/// setting, else the extension of its `filename` template. `None` when
/// neither names one — callers should then accept any extension.
pub fn collection_extension(entry: &ContentEntry) -> Option<String> {
    if let Some(extension) = entry
        .extension
        .as_ref()
        .filter(|extension| !extension.is_empty())
    {
        return Some(extension.clone());
    }
    static EXTENSION: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\.([a-z0-9]+)$").unwrap());
    let filename = entry.filename.as_deref()?;
    EXTENSION
        .captures(filename)
        .map(|captures| captures[1].to_lowercase())
}

/// The field new-entry filenames derive from, per Pages CMS: `view.primary`,
/// else a field named `title`, else the first non-object field.
pub fn primary_field(entry: &ContentEntry) -> Option<&Field> {
    if let Some(primary) = entry
        .view_primary
        .as_deref()
        .filter(|primary| !primary.is_empty())
    {
        if let Some(named) = entry.fields.iter().find(|field| field.name == primary) {
            return Some(named);
        }
    }
    entry
        .fields
        .iter()
        .find(|field| field.name == "title")
        .or_else(|| entry.fields.iter().find(|field| field.kind != "object"))
}

/// Pages CMS slugification: lowercase, non-alphanumerics collapsed to `-`.
pub fn slugify(value: &str) -> String {
    let decomposed: String = value
        .to_lowercase()
        .nfkd()
        .filter(|c| !('\u{300}'..='\u{36F}').contains(c))
        .collect();
    let mut slug = String::new();
    let mut gap = false;
    for c in decomposed.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if gap && !slug.is_empty() {
                slug.push('-');
            }
            gap = false;
            slug.push(c);
        } else {
            gap = true;
        }
    }
    slug
}

/// Default filename pattern for collections without a `filename` setting.
pub const DEFAULT_FILENAME_PATTERN: &str = "{year}-{month}-{day}-{primary}.md";

const DATE_TOKENS: [&str; 6] = ["year", "month", "day", "hour", "minute", "second"];

fn current_date_tokens() -> BTreeMap<String, String> {
    use chrono::{Datelike, Timelike};
    let now = chrono::Local::now();
    BTreeMap::from([
        ("year".to_string(), now.year().to_string()),
        ("month".to_string(), format!("{:02}", now.month())),
        ("day".to_string(), format!("{:02}", now.day())),
        ("hour".to_string(), format!("{:02}", now.hour())),
        ("minute".to_string(), format!("{:02}", now.minute())),
        ("second".to_string(), format!("{:02}", now.second())),
    ])
}

/// Filename template for the entry's new files: the entry's `filename`
/// setting, else an adapter-provided fallback, else the Pages CMS
/// date-prefixed default.
pub fn entry_filename_pattern(entry: &ContentEntry) -> &str {
    entry
        .filename
        .as_deref()
        .or(entry.filename_fallback.as_deref())
        .unwrap_or(DEFAULT_FILENAME_PATTERN)
}

/// Frontmatter field a filename token reads. `{primary}` and its historical
/// `{slug}` alias resolve to the entry's primary field. `None` when either
/// alias can't resolve because the entry has no primary field.
fn filename_field_name(entry: &ContentEntry, token: &str, explicit_field: bool) -> Option<String> {
    if !explicit_field && (token == "primary" || token == "slug") {
        return primary_field(entry).map(|field| field.name.clone());
    }
    Some(token.to_string())
}

static FIELD_TEMPLATE_TOKEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{(?:fields\.)?([^}|]+)(\|slug)?\}").unwrap());

/// Expands field tokens shared by filename and media-folder templates.
/// `{fields.x}` (or `{x}`) inserts the trimmed scalar; `|slug` slugifies it.
/// Returns `None` while any referenced field is missing or empty.
pub fn expand_field_template(template: &str, values: &Map<String, Value>) -> Option<String> {
    let mut missing = false;
    let expanded = FIELD_TEMPLATE_TOKEN.replace_all(template, |captures: &Captures| {
        let name = &captures[1];
        let mut value = values.get(name);
        if value.is_none() && name.contains('.') {
            let mut current: Option<&Value> = None;
            let mut container = Some(values);
            for part in name.split('.') {
                let Some(object) = container else {
                    current = None;
                    break;
                };
                current = object.get(part);
                container = current.and_then(Value::as_object);
            }
            value = current;
        }
        let text = scalar_string(value);
        if js_trim(&text).is_empty() {
            missing = true;
            return String::new();
        }
        if captures.get(2).is_some() {
            slugify(&text)
        } else {
            js_trim(&text).to_string()
        }
    });
    (!missing).then(|| expanded.into_owned())
}

struct FilenameFieldToken {
    name: String,
    slugged: bool,
}

/// Field dependencies in a filename pattern. Primary/slug aliases retain
/// their legacy slugified behavior; explicit fields are raw unless `|slug`
/// is present.
fn filename_field_tokens(pattern: &str, entry: &ContentEntry) -> Vec<FilenameFieldToken> {
    let mut tokens = Vec::new();
    for captures in FIELD_TEMPLATE_TOKEN.captures_iter(pattern) {
        let token = &captures[1];
        let explicit_field = captures[0].starts_with("{fields.");
        if !explicit_field && DATE_TOKENS.contains(&token) {
            continue;
        }
        let Some(name) = filename_field_name(entry, token, explicit_field) else {
            continue;
        };
        tokens.push(FilenameFieldToken {
            name,
            slugged: captures.get(2).is_some() || token == "primary" || token == "slug",
        });
    }
    tokens
}

/// Expands a Pages CMS filename pattern: `{year}`/`{month}`/`{day}`/`{hour}`/
/// `{minute}`/`{second}` from the current time (or `dates` overrides), and
/// `{primary}`/`{slug}`/`{fields.x}`/`{x}` from `values` (resolved via
/// `filename_field_name`). Explicit fields are inserted raw; adding
/// `|slug` slugifies them. The primary/slug aliases remain slugified for
/// backwards compatibility.
pub fn generate_filename(
    pattern: &str,
    entry: &ContentEntry,
    values: &Map<String, Value>,
    dates: Option<&BTreeMap<String, String>>,
) -> String {
    let mut date_tokens = current_date_tokens();
    if let Some(dates) = dates {
        date_tokens.extend(
            dates
                .iter()
                .map(|(key, value)| (key.clone(), value.clone())),
        );
    }
    static DATE_TOKEN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\{(year|month|day|hour|minute|second)\}").unwrap());
    let dated = DATE_TOKEN.replace_all(pattern, |captures: &Captures| {
        date_tokens
            .get(&captures[1])
            .cloned()
            .unwrap_or_else(|| "undefined".to_string())
    });
    FIELD_TEMPLATE_TOKEN
        .replace_all(&dated, |captures: &Captures| {
            let token = &captures[1];
            let explicit_field = captures[0].starts_with("{fields.");
            let Some(name) = filename_field_name(entry, token, explicit_field) else {
                return "untitled".to_string(); // `{primary}` with no primary field
            };
            let text = scalar_string(values.get(&name));
            if text.is_empty() {
                return String::new();
            }
            let slugged = captures.get(2).is_some()
                || (!explicit_field && (token == "primary" || token == "slug"));
            if slugged {
                slugify(&text)
            } else {
                js_trim(&text).to_string()
            }
        })
        .into_owned()
}

/// Frontmatter field names a filename pattern derives from (resolved via
/// `filename_field_name`). Date tokens are excluded — they come from the
/// clock, not from content.
pub fn pattern_fields(pattern: &str, entry: &ContentEntry) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for token in filename_field_tokens(pattern, entry) {
        if !names.contains(&token.name) {
            names.push(token.name);
        }
    }
    names
}

/// Initial frontmatter values for a new entry: field `default`s (from
/// `.pages.yml` or the collection's zod schema), today's date for date fields
/// the filename pattern needs, and "Untitled" for the primary field — so a
/// new file always has enough to derive a filename from.
pub fn new_entry_values(pattern: &str, entry: &ContentEntry) -> Map<String, Value> {
    let mut values = Map::new();
    for field in &entry.fields {
        if field.name == "body" {
            continue;
        }
        if let Some(default) = &field.default {
            values.insert(field.name.clone(), default.clone());
        }
    }
    // `toISOString` is UTC.
    let today = Value::String(chrono::Utc::now().format("%Y-%m-%d").to_string());
    for name in pattern_fields(pattern, entry) {
        if values.contains_key(&name) {
            continue;
        }
        if entry
            .fields
            .iter()
            .find(|field| field.name == name)
            .is_some_and(|field| field.kind == "date")
        {
            values.insert(name, today.clone());
        }
    }
    if let Some(primary) = primary_field(entry) {
        if !values.contains_key(&primary.name) {
            let value = if primary.kind == "date" {
                today
            } else {
                Value::String("Untitled".into())
            };
            values.insert(primary.name.clone(), value);
        }
    }
    // JavaScript lists index-like keys first, and the form iterates in order.
    let mut values = Value::Object(values);
    crate::jsext::js_key_order(&mut values);
    match values {
        Value::Object(values) => values,
        _ => Map::new(),
    }
}

/// True when a `date` field's well-formed timestamps should be written as
/// plain YAML scalars so date-typed schemas receive real dates. Fields with
/// `options.quoted` are string-backed (Astro's `z.string().date()`) and keep
/// their quotes, since a bare `2026-08-06` would parse as a timestamp.
pub fn plain_date_field(field: Option<&Field>) -> bool {
    field.is_some_and(|field| {
        field.kind == "date"
            && field
                .options
                .as_ref()
                .and_then(|options| options.get("quoted"))
                != Some(&Value::Bool(true))
    })
}

/// Filename a file should have after its frontmatter changed, per the
/// pattern. Date/time tokens keep the values baked into the current filename
/// when it still matches the pattern (a title edit must not move an old
/// post's date prefix to today); only when it doesn't do they fall back to
/// now. Returns `None` when the pattern derives from no fields, a needed
/// field is empty (mid-edit states shouldn't produce broken names), or the
/// name is already correct.
pub fn renamed_filename(
    pattern: &str,
    entry: &ContentEntry,
    values: &Map<String, Value>,
    current_name: &str,
) -> Option<String> {
    if pattern_fields(pattern, entry).is_empty() {
        return None;
    }
    for token in filename_field_tokens(pattern, entry) {
        let text = scalar_string(values.get(&token.name));
        if js_trim(&text).is_empty() || (token.slugged && slugify(&text).is_empty()) {
            return None;
        }
    }
    static TOKEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{([^}]+)\}").unwrap());
    let mut captured: Vec<&str> = Vec::new();
    let mut source = String::from("^");
    let mut last = 0;
    for captures in TOKEN.captures_iter(pattern) {
        let whole = captures.get(0).map_or(0..0, |whole| whole.range());
        source.push_str(&regex::escape(&pattern[last..whole.start]));
        let token = captures.get(1).map_or("", |token| token.as_str());
        if token == "year" {
            source.push_str("([0-9]{4})");
            captured.push(token);
        } else if DATE_TOKENS.contains(&token) {
            source.push_str("([0-9]{2})");
            captured.push(token);
        } else {
            source.push_str("(?:[^/]*?)");
        }
        last = whole.end;
    }
    source.push_str(&regex::escape(&pattern[last..]));
    source.push('$');
    let mut dates = BTreeMap::new();
    if let Some(found) = Regex::new(&source)
        .ok()
        .and_then(|regex| regex.captures(current_name))
    {
        for (index, token) in captured.iter().enumerate() {
            if let Some(value) = found.get(index + 1) {
                dates.insert(token.to_string(), value.as_str().to_string());
            }
        }
    }
    let next = generate_filename(pattern, entry, values, Some(&dates));
    if next == current_name || next.is_empty() || next.contains('/') || next.starts_with('.') {
        return None;
    }
    Some(next)
}

fn field(name: &str, kind: &str) -> Field {
    Field {
        name: name.to_string(),
        kind: kind.to_string(),
        ..Field::default()
    }
}

fn infer_field(name: &str, value: Option<&Value>) -> Field {
    match value {
        Some(Value::Array(array)) => {
            let items: Vec<&Value> = array
                .iter()
                .filter(|item| !item.is_null() && !item.is_array())
                .collect();
            if !array.is_empty() && items.is_empty() {
                // Arrays of arrays (or all-null) have no editable item shape.
                return Field {
                    list: Some(ListOption::Enabled(true)),
                    ..field(name, "text")
                };
            }
            let objects: Vec<&Map<String, Value>> =
                items.iter().filter_map(|item| item.as_object()).collect();
            if let Some(first) = objects.first() {
                // Union of keys across items, so sparse objects stay fully editable.
                let mut keys: Vec<&String> = Vec::new();
                for item in &objects {
                    for key in item.keys() {
                        if !keys.contains(&key) {
                            keys.push(key);
                        }
                    }
                }
                return Field {
                    list: Some(ListOption::Enabled(true)),
                    fields: Some(
                        keys.into_iter()
                            .map(|key| infer_field(key, first.get(key)))
                            .collect(),
                    ),
                    ..field(name, "object")
                };
            }
            Field {
                list: Some(ListOption::Enabled(true)),
                ..infer_field(name, items.first().copied())
            }
        }
        Some(Value::Object(object)) => Field {
            fields: Some(
                object
                    .iter()
                    .map(|(key, child)| infer_field(key, Some(child)))
                    .collect(),
            ),
            ..field(name, "object")
        },
        Some(Value::Bool(_)) => field(name, "boolean"),
        Some(Value::Number(_)) => field(name, "number"),
        Some(Value::String(text)) if text.contains('\n') => field(name, "text"),
        Some(Value::String(text)) if is_date_text(text) => field(name, "date"),
        _ => field(name, "string"),
    }
}

/// Builds a field list from the shape of existing frontmatter, for markdown
/// files with no schema in `.pages.yml`. Every key becomes editable; no
/// validation attributes are inferred.
pub fn infer_fields(values: &Map<String, Value>) -> Vec<Field> {
    values
        .iter()
        .map(|(name, value)| infer_field(name, Some(value)))
        .collect()
}

/// Media source for an image field: `options.media` by name, else the entry's
/// collection-scoped source (from Pages CMS configuration), else the first global.
pub fn resolve_media(
    config: &PagesConfig,
    field: &Field,
    entry: Option<&ContentEntry>,
    values: Option<&Map<String, Value>>,
) -> Option<MediaEntry> {
    let name = field
        .options
        .as_ref()
        .and_then(|options| options.get("media"))
        .and_then(Value::as_str);
    let media = match name {
        Some(name) => config.media.iter().find(|media| media.name == name),
        None => entry
            .and_then(|entry| entry.media.as_ref())
            .or(config.media.first()),
    }?;
    match values {
        Some(values) => expand_media_entry(media, values),
        None => Some(media.clone()),
    }
}

/// Media source that owns an existing stored output path. Explicit
/// `options.media` remains authoritative; otherwise the most specific output
/// prefix wins (`/projects` before `/`). Collection-scoped media participates
/// alongside globals and wins an equal-prefix tie.
pub fn resolve_media_for_value(
    config: &PagesConfig,
    field: &Field,
    output_path: &str,
    entry: Option<&ContentEntry>,
    values: &Map<String, Value>,
) -> Option<MediaEntry> {
    if field
        .options
        .as_ref()
        .and_then(|options| options.get("media"))
        .is_some_and(Value::is_string)
    {
        return resolve_media(config, field, entry, Some(values));
    }
    let value = if output_path.starts_with('/') {
        output_path.to_string()
    } else {
        format!("/{output_path}")
    };
    let mut matches: Vec<(usize, MediaEntry, String)> = entry
        .and_then(|entry| entry.media.as_ref())
        .into_iter()
        .chain(&config.media)
        .filter_map(|media| expand_media_entry(media, values))
        .enumerate()
        .map(|(index, media)| {
            let output = normalized_output(&media);
            (index, media, output)
        })
        .filter(|(_, _, output)| value.starts_with(&format!("{output}/")))
        .collect();
    matches.sort_by(|a, b| b.2.len().cmp(&a.2.len()).then(a.0.cmp(&b.0)));
    match matches.into_iter().next() {
        Some((_, media, _)) => Some(media),
        None => resolve_media(config, field, entry, Some(values)),
    }
}

/// Resolves a media source's input and public output paths for one entry.
/// `None` means a field referenced by either template is not populated yet.
pub fn expand_media_entry(media: &MediaEntry, values: &Map<String, Value>) -> Option<MediaEntry> {
    let input = expand_field_template(&media.input, values)?;
    let output = expand_field_template(&media.output, values)?;
    Some(MediaEntry {
        input,
        output,
        ..media.clone()
    })
}

/// Output prefixes are compared with a leading slash and no trailing slash
/// ("src/media" ≡ "/src/media"; "/" ≡ ""), matching how Pages CMS writes
/// values regardless of how the config spells the output path.
fn normalized_output(media: &MediaEntry) -> String {
    let trimmed = media.output.trim_end_matches('/');
    if trimmed.is_empty() {
        String::new()
    } else if trimmed.starts_with('/') {
        trimmed.to_string()
    } else {
        format!("/{trimmed}")
    }
}

fn drive_prefix(source: &str) -> Option<&str> {
    let bytes = source.as_bytes();
    (bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'/')
        .then(|| &source[..3])
}

/// Resolves `.` and `..` segments and turns backslashes into slashes.
pub(crate) fn normalize_path(path: &str) -> String {
    let source = path.replace('\\', "/");
    let prefix = if source.starts_with('/') {
        "/"
    } else {
        drive_prefix(&source).unwrap_or("")
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in source[prefix.len()..].split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    format!("{prefix}{}", parts.join("/"))
}

pub(crate) fn path_dirname(path: &str) -> String {
    let normalized = normalize_path(path);
    match normalized.rfind('/') {
        Some(index) if index > 0 => normalized[..index].to_string(),
        _ if normalized.starts_with('/') => "/".to_string(),
        _ => String::new(),
    }
}

/// Converts an absolute repository image path to the value stored by an
/// Astro `image()` field for one content document.
pub fn relative_media_path(document_path: &str, absolute_path: &str) -> String {
    let from = path_dirname(document_path);
    let from_parts: Vec<&str> = from.trim_end_matches('/').split('/').collect();
    let to = normalize_path(absolute_path);
    let to_parts: Vec<&str> = to.split('/').collect();
    let first = from_parts.first().copied().unwrap_or_default();
    let windows = first.len() == 2
        && first.as_bytes()[0].is_ascii_alphabetic()
        && first.as_bytes()[1] == b':';
    let equal = |left: &str, right: &str| {
        if windows {
            left.eq_ignore_ascii_case(right)
        } else {
            left == right
        }
    };
    let mut shared = 0;
    while shared < from_parts.len()
        && shared < to_parts.len()
        && equal(from_parts[shared], to_parts[shared])
    {
        shared += 1;
    }
    std::iter::repeat_n("..", from_parts.len() - shared)
        .chain(to_parts[shared..].iter().copied())
        .collect::<Vec<_>>()
        .join("/")
}

/// Resolves a document-relative media value to an absolute filesystem path.
pub fn resolve_relative_media_path(document_path: &str, value: &str) -> Option<String> {
    static DRIVE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z]:[\\/]").unwrap());
    static SCHEME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^[a-z][a-z0-9+.-]*:").unwrap());
    if value.is_empty() || value.starts_with('/') || DRIVE.is_match(value) || SCHEME.is_match(value)
    {
        return None;
    }
    // Keep malformed percent escapes resolvable as their literal filename.
    let decoded = crate::js::decode_uri_component(value).unwrap_or_else(|| value.to_string());
    Some(normalize_path(&format!(
        "{}/{decoded}",
        path_dirname(document_path)
    )))
}

/// Maps an absolute file path inside a media source's input dir to the public
/// output path stored in content (e.g. input `public`, output `/`,
/// `<root>/public/og.png` → `/og.png`).
pub fn media_output_path(
    root: &str,
    media: &MediaEntry,
    absolute_path: &str,
    document_path: Option<&str>,
) -> Option<String> {
    let input_dir = normalize_path(&format!("{root}/{}", media.input))
        .trim_end_matches('/')
        .to_string();
    let path = normalize_path(absolute_path);
    let rel = path.strip_prefix(&format!("{input_dir}/"))?;
    if media.relative == Some(true) {
        return document_path
            .filter(|document| !document.is_empty())
            .map(|document| relative_media_path(document, &path));
    }
    Some(format!("{}/{rel}", normalized_output(media)))
}

/// Inverse of [`media_output_path`]: public output path → absolute file path.
pub fn media_input_path(
    root: &str,
    media: &MediaEntry,
    output_path: &str,
    document_path: Option<&str>,
) -> Option<String> {
    if is_remote_media_url(output_path) {
        return None;
    }
    let input = normalize_path(&format!("{root}/{}", media.input))
        .trim_end_matches('/')
        .to_string();
    let inside = |path: String| path.starts_with(&format!("{input}/")).then_some(path);
    if media.relative == Some(true) {
        let document = document_path.filter(|document| !document.is_empty())?;
        return resolve_relative_media_path(document, output_path).and_then(inside);
    }
    let output = normalized_output(media);
    let value = if output_path.starts_with('/') {
        output_path.to_string()
    } else {
        format!("/{output_path}")
    };
    let rest = value.strip_prefix(&format!("{output}/"))?;
    inside(normalize_path(&format!("{input}/{rest}")))
}
