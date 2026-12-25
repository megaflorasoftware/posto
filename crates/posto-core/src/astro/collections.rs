//! Builds a `SiteConfig` from Astro content collections. Astro generates a
//! JSON Schema per collection at `.astro/collections/<name>.schema.json`
//! (via `astro sync`, dev, or build — posto runs the dev server, which keeps
//! them fresh), so no zod/TypeScript parsing is needed. The loader
//! base/pattern only exists in `content.config.ts`, which is parsed with a
//! lightweight scanner; when that fails, the conventional
//! `src/content/<name>` is assumed.
//!
//! Known v1 degradations (all validation still applies; only editor UX hints
//! are lost, since zod has no notion of them): there are no labels, media
//! dirs, or select display labels. `image()` and `reference()` are recovered
//! from `content.config.ts`, since their generated schemas discard those
//! identities. `reference()` becomes a reference field when the target
//! collection can be recovered from `content.config.ts` (the generated schema
//! drops it), else a plain string.
//!
//! The scanner works on byte offsets where the TypeScript uses UTF-16
//! indexes. It only stops at ASCII delimiters, so the slices agree.

use crate::astro::schema_analysis::{schema_image_fields, SchemaImageField};
use crate::jsext::{
    is_js_whitespace, js_pattern, parse_json, skip_js_whitespace, word_at, word_before,
};
use crate::media::paths::default_media;
use crate::posto::annotations::{annotated_fields, field_default_annotation};
use crate::types::{
    Collection, CollectionSchema, DataFile, DataFormat, Diagnostic, EntryType, Field, ListOption,
    MediaEntry, MediaLibrary, MetadataExtension, Pattern, SiteConfig,
};
use fancy_regex::Regex as FancyRegex;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::sync::LazyLock;

type JsonSchema = Map<String, Value>;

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

/// True for the branch shapes zod-to-json-schema emits for `z.coerce.date()`:
/// string with a date format, or integer unix-time.
fn is_date_branch(schema: &JsonSchema) -> bool {
    let format = schema.get("format").and_then(Value::as_str);
    match schema.get("type").and_then(Value::as_str) {
        Some("string") => matches!(format, Some("date" | "date-time")),
        Some("integer") => format == Some("unix-time"),
        _ => false,
    }
}

/// JavaScript truthiness, for `!branch.format`.
fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Number(number)) => number
            .as_f64()
            .is_some_and(|number| number != 0.0 && !number.is_nan()),
        Some(_) => true,
    }
}

/// True for `reference()` output: anyOf of a plain string, object shapes
/// whose required keys include "collection", and (zod 4's toJSONSchema only)
/// a plain number for numeric ids.
fn is_reference_any_of(branches: &[&JsonSchema]) -> bool {
    let mut has_string = false;
    let mut has_collection_object = false;
    for branch in branches {
        let kind = branch.get("type").and_then(Value::as_str);
        let requires_collection = branch
            .get("required")
            .and_then(Value::as_array)
            .is_some_and(|required| required.iter().any(|key| key == "collection"));
        if kind == Some("string") && !truthy(branch.get("format")) && !truthy(branch.get("pattern"))
        {
            has_string = true;
        } else if kind == Some("object") && requires_collection {
            has_collection_object = true;
        } else if kind != Some("number") {
            return false;
        }
    }
    has_string && has_collection_object
}

fn field(name: &str, kind: &str) -> Field {
    Field {
        name: name.to_string(),
        kind: kind.to_string(),
        ..Field::default()
    }
}

/// Fallback for shapes with no useful conversion: edit as text, validate nothing.
fn text_field(name: &str) -> Field {
    field(name, "text")
}

/// Converts one schema property and records any `initial=schema.…` annotation
/// from its description.
fn convert_schema(name: &str, schema: &JsonSchema, required: bool) -> Field {
    let mut field = convert_schema_shape(name, schema, required);
    if let Some(fill) = field_default_annotation(schema.get("description")) {
        let options = field.options.get_or_insert_with(Map::new);
        options.insert(
            "defaultFrom".into(),
            serde_json::to_value(fill).unwrap_or(Value::Null),
        );
    }
    field
}

fn convert_schema_shape(name: &str, schema: &JsonSchema, required: bool) -> Field {
    let base = Field {
        required: required.then_some(true),
        default: schema.get("default").cloned(),
        ..text_field(name)
    };
    // Keeps `required` and `default` from the property, as
    // `{ ...textField(name), required: base.required, default: base.default }`.
    let fallback = || Field {
        required: base.required,
        default: base.default.clone(),
        ..text_field(name)
    };

    // Nullable: `type: ["string", "null"]`. zod allows null, but the form's
    // required check treats null as empty — so nullable drops required.
    if let Some(Value::Array(types)) = schema.get("type") {
        let non_null: Vec<&Value> = types.iter().filter(|kind| *kind != "null").collect();
        if non_null.len() == 1 && types.len() == 2 {
            let mut unwrapped = schema.clone();
            unwrapped.insert("type".into(), non_null[0].clone());
            return convert_schema(name, &unwrapped, false);
        }
        // Unions like string|number.
        return Field {
            default: base.default,
            ..text_field(name)
        };
    }

    if let Some(Value::Array(any_of)) = schema.get("anyOf") {
        let branches: Option<Vec<&JsonSchema>> = any_of.iter().map(Value::as_object).collect();
        if let Some(branches) = branches.filter(|branches| !branches.is_empty()) {
            if branches.iter().all(|branch| is_date_branch(branch)) {
                return Field {
                    kind: "date".into(),
                    ..base
                };
            }
            // Marker only: the schema drops the target collection, so
            // `build_astro_config` fills it in from the `content.config.ts`
            // scan or downgrades to string.
            if is_reference_any_of(&branches) {
                return Field {
                    kind: "reference".into(),
                    ..base
                };
            }
            let null_index = branches
                .iter()
                .position(|branch| branch.get("type") == Some(&Value::from("null")));
            if let (Some(null_index), 2) = (null_index, branches.len()) {
                let mut inner = branches[1 - null_index].clone();
                match schema.get("default") {
                    Some(default) => inner.insert("default".into(), default.clone()),
                    None => inner.shift_remove("default"),
                };
                return convert_schema(name, &inner, false);
            }
            return Field {
                default: base.default,
                ..text_field(name)
            };
        }
    }

    if let Some(Value::Array(values)) = schema.get("enum") {
        if values.iter().all(Value::is_string) {
            return select(base, Value::Array(values.clone()));
        }
    }
    if let Some(Value::String(constant)) = schema.get("const") {
        return select(base, Value::Array(vec![Value::String(constant.clone())]));
    }

    match schema.get("type").and_then(Value::as_str) {
        Some("string") => {
            let format = schema.get("format").and_then(Value::as_str);
            if matches!(format, Some("date" | "date-time")) {
                // Real dates (`z.date()`, `z.coerce.date()`) only reach here
                // through Astro's toJSONSchema override, which emits a bare
                // `date-time` with no pattern. String schemas
                // (`z.string().date()`, `z.iso.date()`, `z.iso.datetime()`)
                // keep their ISO validation pattern, and Astro 5's
                // zod-to-json-schema emits `format: "date"` for them. Those
                // must stay quoted in frontmatter or YAML resolves them to
                // timestamps that the string schema then rejects.
                let date_backed = format == Some("date-time") && !schema.contains_key("pattern");
                let mut field = Field {
                    kind: "date".into(),
                    ..base
                };
                if !date_backed {
                    field.options =
                        Some(Map::from_iter([("quoted".to_string(), Value::Bool(true))]));
                }
                return field;
            }
            let mut field = Field {
                kind: "string".into(),
                ..base
            };
            if let Some(Value::String(pattern)) = schema.get("pattern") {
                field.pattern = Some(Pattern::Regex(pattern.clone()));
            }
            let mut options = Map::new();
            for (from, to) in [("minLength", "minlength"), ("maxLength", "maxlength")] {
                if let Some(value) = schema.get(from).filter(|value| value.is_number()) {
                    options.insert(to.into(), value.clone());
                }
            }
            if !options.is_empty() {
                field.options = Some(options);
            }
            field
        }
        Some("number" | "integer") => {
            let mut field = Field {
                kind: "number".into(),
                ..base
            };
            let mut options = Map::new();
            let bound = |first: &str, second: &str| match schema.get(first) {
                None | Some(Value::Null) => schema.get(second),
                value => value,
            };
            if let Some(min) =
                bound("minimum", "exclusiveMinimum").filter(|value| value.is_number())
            {
                options.insert("min".into(), min.clone());
            }
            if let Some(max) =
                bound("maximum", "exclusiveMaximum").filter(|value| value.is_number())
            {
                options.insert("max".into(), max.clone());
            }
            if !options.is_empty() {
                field.options = Some(options);
            }
            field
        }
        Some("boolean") => Field {
            kind: "boolean".into(),
            ..base
        },
        Some("array") => {
            let item = schema
                .get("items")
                .and_then(Value::as_object)
                .map(|items| convert_schema(name, items, false));
            // Nested arrays have no editable item shape; degrade like infer_field.
            let mut field = match item {
                Some(item) if !item.is_list() => Field {
                    required: base.required,
                    default: base.default.clone(),
                    ..item
                },
                _ => fallback(),
            };
            let min = schema.get("minItems").and_then(Value::as_f64);
            let max = schema.get("maxItems").and_then(Value::as_f64);
            field.list = Some(if min.is_some() || max.is_some() {
                ListOption::Limits { min, max }
            } else {
                ListOption::Enabled(true)
            });
            field
        }
        Some("object") => {
            let Some(properties) = schema.get("properties").and_then(Value::as_object) else {
                return fallback();
            };
            let child_required = schema.get("required").and_then(Value::as_array);
            let fields = properties
                .iter()
                .map(|(key, child)| match child.as_object() {
                    Some(child) => {
                        let required = child_required
                            .is_some_and(|required| required.iter().any(|name| name == key));
                        convert_schema(key, child, required)
                    }
                    None => text_field(key),
                })
                .collect();
            Field {
                kind: "object".into(),
                fields: Some(fields),
                ..base
            }
        }
        // Empty schema `{}` (zod .custom()/.any()), allOf, opaque $ref, …
        _ => fallback(),
    }
}

fn select(base: Field, values: Value) -> Field {
    Field {
        kind: "select".into(),
        options: Some(Map::from_iter([("values".to_string(), values)])),
        ..base
    }
}

/// Converts one generated `.astro/collections/<name>.schema.json` into form
/// fields. Two shapes exist: Astro 5 (zod 3 via zod-to-json-schema) wraps the
/// root in `{ "$ref": "#/definitions/<name>", "definitions": {...} }`, while
/// Astro 6 (zod 4's native toJSONSchema) emits the root object directly.
/// Both inject a `$schema` property that must not become a field. Returns
/// `None` when neither shape yields a root object with properties.
pub fn parse_collection_schema(name: &str, source: &str) -> Option<Vec<Field>> {
    let parsed = parse_json(source).ok()?;
    let doc = parsed.as_object();
    let definition = doc
        .and_then(|doc| doc.get("definitions"))
        .and_then(Value::as_object)
        .and_then(|definitions| definitions.get(name))
        .and_then(Value::as_object);
    let root = definition.or(doc)?;
    let properties = root.get("properties")?.as_object()?;
    let required = root.get("required").and_then(Value::as_array);
    Some(
        properties
            .iter()
            .filter(|(key, _)| *key != "$schema")
            .map(|(key, child)| match child.as_object() {
                Some(child) => {
                    let required =
                        required.is_some_and(|required| required.iter().any(|name| name == key));
                    convert_schema(key, child, required)
                }
                None => text_field(key),
            })
            .collect(),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LoaderKind {
    Glob,
    File,
    Legacy,
    Custom,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoaderInfo {
    pub kind: LoaderKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// glob() accepts a single pattern or an array of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patterns: Option<Vec<String>>,
    /// `reference()` fields found in the schema, field name → collection, in
    /// source order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub references: Option<Vec<(String, String)>>,
    /// Image fields recovered from the schema source. Only scalar fields
    /// nested through non-list objects can back a managed image library.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub images: Option<Vec<SchemaImageField>>,
    /// A glob-loader `generateId` callback cannot be executed by the editor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_ids: Option<bool>,
    /// Repo-root-relative source passed to Astro's file() loader.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
    /// file() uses a custom parser; standard-format editing is best-effort.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_parser: Option<bool>,
}

impl LoaderInfo {
    fn new(kind: LoaderKind) -> Self {
        Self {
            kind,
            base: None,
            patterns: None,
            references: None,
            images: None,
            custom_ids: None,
            file_path: None,
            custom_parser: None,
        }
    }

    fn reference(&self, field: &str) -> Option<&str> {
        let references = self.references.as_ref()?;
        references
            .iter()
            .find(|(name, _)| name == field)
            .map(|(_, collection)| collection.as_str())
    }
}

/// Loaders by exported collection name.
pub type Loaders = BTreeMap<String, LoaderInfo>;

/// Slice out the balanced `(...)` argument list starting at `open_index`.
fn balanced_slice(source: &str, open_index: usize) -> Option<&str> {
    let mut depth = 0;
    for (index, char) in source.bytes().enumerate().skip(open_index) {
        if char == b'(' {
            depth += 1;
        } else if char == b')' {
            depth -= 1;
            if depth == 0 {
                return Some(&source[open_index + 1..index]);
            }
        }
    }
    None
}

/// A JavaScript `\b` before `key`, as in `\bkey`. Keys are word characters.
fn word_boundary_pattern(key: &str) -> String {
    format!(r"(?:^|[^A-Za-z0-9_]){}", regex::escape(key))
}

/// `\b${key}\s*:\s*(["'`])([^"'`]*)\1`, with the backreference spelled out
/// as one alternative per quote.
fn string_prop(block: &str, key: &str) -> Option<String> {
    let pattern = js_pattern(&format!(
        r#"{}{{s}}*:{{s}}*(?:"([^"'`]*)"|'([^"'`]*)'|`([^"'`]*)`)"#,
        word_boundary_pattern(key)
    ));
    let captures = Regex::new(&pattern).ok()?.captures(block)?;
    (1..=3)
        .find_map(|group| captures.get(group))
        .map(|value| value.as_str().to_string())
}

/// Every string literal in `text`: `(["'`])([^"'`]*)\1` applied globally.
fn string_literals(text: &str) -> Vec<String> {
    static LITERAL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#""([^"'`]*)"|'([^"'`]*)'|`([^"'`]*)`"#).unwrap());
    LITERAL
        .captures_iter(text)
        .filter_map(|captures| (1..=3).find_map(|group| captures.get(group)))
        .map(|value| value.as_str().to_string())
        .collect()
}

/// Value of `key` when it's a string literal or an array of them.
fn strings_prop(block: &str, key: &str) -> Option<Vec<String>> {
    if let Some(single) = string_prop(block, key) {
        return Some(vec![single]);
    }
    let pattern = js_pattern(&format!(
        r"{}{{s}}*:{{s}}*\[([^\]]*)\]",
        word_boundary_pattern(key)
    ));
    let captures = Regex::new(&pattern).ok()?.captures(block)?;
    let items = string_literals(captures.get(1)?.as_str());
    (!items.is_empty()).then_some(items)
}

/// Source of a top-level object property in a defineCollection argument.
/// Returns the identifier itself for object shorthand (`{ loader }`).
fn top_level_object_prop<'a>(block: &'a str, key: &'a str) -> Option<&'a str> {
    let bytes = block.as_bytes();
    let (mut braces, mut parens, mut brackets) = (0i32, 0i32, 0i32);
    let mut quote: Option<u8> = None;
    let mut i = 0;
    while i < bytes.len() {
        let ch = bytes[i];
        if let Some(open) = quote {
            if ch == b'\\' {
                i += 1;
            } else if ch == open {
                quote = None;
            }
            i += 1;
            continue;
        }
        if matches!(ch, b'"' | b'\'' | b'`') {
            quote = Some(ch);
            i += 1;
            continue;
        }
        match ch {
            b'{' => braces += 1,
            b'}' => braces -= 1,
            b'(' => parens += 1,
            b')' => parens -= 1,
            b'[' => brackets += 1,
            b']' => brackets -= 1,
            _ => {}
        }
        let at_key = braces == 1
            && parens == 0
            && brackets == 0
            && block.get(i..).is_some_and(|rest| rest.starts_with(key))
            && !word_before(block, i)
            && !word_at(block, i + key.len());
        if !at_key {
            i += 1;
            continue;
        }
        let mut value_start = skip_js_whitespace(block, i + key.len());
        match bytes.get(value_start) {
            Some(b':') => {}
            Some(b',' | b'}') => return Some(key),
            _ => {
                i += 1;
                continue;
            }
        }
        value_start = skip_js_whitespace(block, value_start + 1);
        let initial = (braces, parens, brackets);
        quote = None;
        let mut end = value_start;
        while end < bytes.len() {
            let value_ch = bytes[end];
            if let Some(open) = quote {
                if value_ch == b'\\' {
                    end += 1;
                } else if value_ch == open {
                    quote = None;
                }
                end += 1;
                continue;
            }
            match value_ch {
                b'"' | b'\'' | b'`' => quote = Some(value_ch),
                b'{' => braces += 1,
                b'}' => braces -= 1,
                b'(' => parens += 1,
                b')' => parens -= 1,
                b'[' => brackets += 1,
                b']' => brackets -= 1,
                _ => {}
            }
            if matches!(value_ch, b',' | b'}') && (braces, parens, brackets) == initial {
                return Some(block[value_start..end].trim_matches(is_js_whitespace));
            }
            end += 1;
        }
        return Some(
            block
                .get(value_start..)
                .unwrap_or_default()
                .trim_matches(is_js_whitespace),
        );
    }
    None
}

fn regex(pattern: &str) -> Regex {
    // Every pattern here is a constant, checked by the tests.
    Regex::new(&js_pattern(pattern))
        .unwrap_or_else(|error| panic!("invalid pattern {pattern}: {error}"))
}

static DEFINE_COLLECTION: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?:const|let|var){s}+({w}+){s}*={s}*defineCollection{s}*\("));
static GLOB_CALL: LazyLock<Regex> = LazyLock::new(|| regex(r"(?:^|[^A-Za-z0-9_])(glob){s}*\("));
static FILE_CALL: LazyLock<Regex> = LazyLock::new(|| regex(r"(?:^|[^A-Za-z0-9_])(file){s}*\("));
static GENERATE_ID: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?:^|[^A-Za-z0-9_])generateId(?:$|[^A-Za-z0-9_])"));
static FILE_NAME: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"^{s}*(?:"([^"'`]+)"|'([^"'`]+)'|`([^"'`]+)`)"#));
static PARSER_KEY: LazyLock<Regex> = LazyLock::new(|| regex(r"(?:^|[^A-Za-z0-9_])parser{s}*:"));
static REFERENCE_FIELD: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r#"({w}+){s}*:{s}*(?:z{s}*\.{s}*array{s}*\({s}*)?reference{s}*\({s}*(?:"([^"'`]+)"|'([^"'`]+)'|`([^"'`]+)`)"#,
    )
});
static COLLECTIONS_EXPORT: LazyLock<Regex> =
    LazyLock::new(|| regex(r"export{s}+const{s}+collections{s}*={s}*\{((?s:.)*?)\}"));
/// Entries are either shorthand (`blog`) or `"my-posts": blogVar`. The
/// lookahead needs `fancy_regex`.
static EXPORT_ENTRY: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(&js_pattern(
        r#"(?:"([^"']+)"|'([^"']+)'|({w}+)){s}*(?::{s}*({w}+))?{s}*(?=,|$|\n|\})"#,
    ))
    .unwrap_or_else(|error| panic!("invalid export entry pattern: {error}"))
});

/// The position of a call like `glob(` in `text`, as `text.search(...)`.
fn call_index(pattern: &Regex, text: &str) -> Option<usize> {
    pattern
        .captures(text)
        .and_then(|captures| captures.get(1))
        .map(|name| name.start())
}

fn custom_loader_message(collection: &str) -> String {
    format!("Collection {collection} uses a loader Posto cannot classify, so it is not shown in the sidebar.")
}

/// Loader info by exported collection name, with scanner notices.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LoaderConfig {
    pub loaders: Loaders,
    pub diagnostics: Vec<SchemaDiagnostic>,
}

/// Best-effort scan of `content.config.ts` for each collection's loader.
/// Returns loader info keyed by *exported* collection name (the name the
/// schema file uses). Anything unparseable simply isn't in the map — callers
/// fall back to the `src/content/<name>` convention.
pub fn parse_loader_config(source: &str) -> LoaderConfig {
    let mut by_variable = Loaders::new();
    // In insertion order; a repeated variable keeps its first position.
    let mut diagnostics_by_variable: Vec<(String, SchemaDiagnostic)> = Vec::new();
    for captures in DEFINE_COLLECTION.captures_iter(source) {
        let (Some(whole), Some(variable)) = (captures.get(0), captures.get(1)) else {
            continue;
        };
        let variable = variable.as_str();
        let Some(body) = balanced_slice(source, whole.end() - 1) else {
            continue;
        };
        let mut info = LoaderInfo::new(LoaderKind::Legacy);
        let loader_source = top_level_object_prop(body, "loader");
        let glob_index = loader_source.and_then(|loader| call_index(&GLOB_CALL, loader));
        let file_index = loader_source.and_then(|loader| call_index(&FILE_CALL, loader));
        let args_at = |loader: &'_ str, index: usize| -> Option<String> {
            let open = index + loader[index..].find('(')?;
            balanced_slice(loader, open).map(str::to_string)
        };
        if let (Some(loader), Some(index)) = (loader_source, glob_index) {
            info = match args_at(loader, index) {
                Some(args) => LoaderInfo {
                    base: string_prop(&args, "base"),
                    patterns: strings_prop(&args, "pattern"),
                    custom_ids: Some(GENERATE_ID.is_match(&args)),
                    ..LoaderInfo::new(LoaderKind::Glob)
                },
                None => LoaderInfo::new(LoaderKind::Glob),
            };
        } else if let (Some(loader), Some(index)) = (loader_source, file_index) {
            let args = args_at(loader, index);
            let file_name = args
                .as_deref()
                .and_then(|args| FILE_NAME.captures(args))
                .and_then(|captures| {
                    (1..=3)
                        .find_map(|group| captures.get(group))
                        .map(|name| name.as_str().to_string())
                });
            info = LoaderInfo {
                file_path: file_name,
                custom_parser: Some(
                    args.as_deref()
                        .is_some_and(|args| PARSER_KEY.is_match(args)),
                ),
                ..LoaderInfo::new(LoaderKind::File)
            };
        } else if loader_source.is_some() {
            info = LoaderInfo::new(LoaderKind::Custom);
            let diagnostic = SchemaDiagnostic {
                collection: Some(variable.to_string()),
                code: "custom-loader".into(),
                message: custom_loader_message(variable),
            };
            match diagnostics_by_variable
                .iter_mut()
                .find(|(name, _)| name == variable)
            {
                Some(existing) => existing.1 = diagnostic,
                None => diagnostics_by_variable.push((variable.to_string(), diagnostic)),
            }
        }
        // Schema fields declared as `reference("x")`, possibly wrapped in
        // `z.array(...)`. Keyed by field name across all nesting levels — the
        // generated JSON Schema keeps the shape but drops the collection, so
        // this scan is the only source for it.
        for reference in REFERENCE_FIELD.captures_iter(body) {
            let name = reference[1].to_string();
            let Some(target) = (2..=4).find_map(|group| reference.get(group)) else {
                continue;
            };
            let references = info.references.get_or_insert_with(Vec::new);
            match references
                .iter_mut()
                .find(|(existing, _)| *existing == name)
            {
                Some(existing) => existing.1 = target.as_str().to_string(),
                None => references.push((name, target.as_str().to_string())),
            }
        }
        // `image()` becomes an indistinguishable string in Astro's generated
        // JSON Schema. Preserve the hint here for scalar fields, image arrays,
        // nested objects, and arrays of objects. As with references, names
        // are resolved recursively against the generated shape below.
        let images = schema_image_fields(source, body, top_level_object_prop(body, "schema"));
        info.images = (!images.is_empty()).then_some(images);
        by_variable.insert(variable.to_string(), info);
    }

    let Some(exports) = COLLECTIONS_EXPORT
        .captures(source)
        .and_then(|captures| captures.get(1))
    else {
        let mut diagnostics: Vec<SchemaDiagnostic> = diagnostics_by_variable
            .into_iter()
            .map(|(_, diagnostic)| diagnostic)
            .collect();
        diagnostics.push(SchemaDiagnostic {
            collection: None,
            code: "missing-collections-export".into(),
            message: "Posto could not find the exported collections map and is matching schemas by variable name."
                .into(),
        });
        return LoaderConfig {
            loaders: by_variable,
            diagnostics,
        };
    };
    let mut loaders = Loaders::new();
    let mut diagnostics = Vec::new();
    // A pathological map could exhaust the backtracking limit; the entries
    // read before that still count.
    for captures in EXPORT_ENTRY
        .captures_iter(exports.as_str())
        .map_while(Result::ok)
    {
        let quoted = captures
            .get(1)
            .or_else(|| captures.get(2))
            .map(|name| name.as_str());
        let bare = captures.get(3).map(|name| name.as_str());
        let exported = quoted.or(bare);
        let variable = captures.get(4).map(|name| name.as_str()).or(bare);
        let (Some(exported), Some(variable)) = (exported, variable) else {
            continue;
        };
        let Some(info) = by_variable.get(variable) else {
            continue;
        };
        loaders.insert(exported.to_string(), info.clone());
        if let Some((_, diagnostic)) = diagnostics_by_variable
            .iter()
            .find(|(name, _)| name == variable)
        {
            diagnostics.push(SchemaDiagnostic {
                collection: Some(exported.to_string()),
                message: custom_loader_message(exported),
                ..diagnostic.clone()
            });
        }
    }
    LoaderConfig {
        loaders,
        diagnostics,
    }
}

fn normalize_path(base: &str) -> String {
    base.strip_prefix("./")
        .unwrap_or(base)
        .trim_matches('/')
        .to_string()
}

/// Extension implied by a glob pattern, when unambiguous (`*.md` → `md`).
fn pattern_extension(pattern: &str) -> Option<String> {
    static EXTENSION: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\*\.([a-z0-9]+)$").unwrap());
    EXTENSION
        .captures(pattern)
        .map(|captures| captures[1].to_lowercase())
}

/// Fills reference markers from the config scan; a reference whose target
/// collection couldn't be recovered edits as a plain string.
fn resolve_references(
    fields: &[Field],
    loader: Option<&LoaderInfo>,
    loaders: &Loaders,
) -> Vec<Field> {
    fields
        .iter()
        .map(|field| {
            if field.kind == "reference" {
                return match loader.and_then(|loader| loader.reference(&field.name)) {
                    Some(collection)
                        if loaders.get(collection).and_then(|target| target.custom_ids)
                            != Some(true) =>
                    {
                        Field {
                            options: Some(Map::from_iter([
                                (
                                    "collection".to_string(),
                                    Value::String(collection.to_string()),
                                ),
                                ("idScheme".to_string(), Value::String("framework".into())),
                            ])),
                            ..field.clone()
                        }
                    }
                    _ => Field {
                        kind: "string".into(),
                        ..field.clone()
                    },
                };
            }
            match &field.fields {
                Some(children) => Field {
                    fields: Some(resolve_references(children, loader, loaders)),
                    ..field.clone()
                },
                None => field.clone(),
            }
        })
        .collect()
}

/// Restores Astro `image()` fields, which are plain strings in generated JSON
/// Schema. Traversing child fields also covers objects and object-list items.
fn resolve_images(fields: &[Field], images: &[SchemaImageField], prefix: &[String]) -> Vec<Field> {
    fields
        .iter()
        .map(|field| {
            let mut path = prefix.to_vec();
            path.push(field.name.clone());
            let image = images.iter().find(|candidate| candidate.path == path);
            let mut resolved = field.clone();
            if let Some(image) = image.filter(|_| field.kind == "string" || field.kind == "text") {
                resolved.kind = "image".into();
                if let Some(source) = image
                    .media_source
                    .as_ref()
                    .filter(|source| !source.is_empty())
                {
                    resolved
                        .options
                        .get_or_insert_with(Map::new)
                        .insert("mediaSource".into(), Value::String(source.clone()));
                }
            }
            if let Some(children) = &resolved.fields {
                resolved.fields = Some(resolve_images(children, images, &path));
            }
            resolved
        })
        .collect()
}

fn metadata_extensions(patterns: &[String]) -> Vec<MetadataExtension> {
    static BRACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.\{([^}]+)\}").unwrap());
    static SINGLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.([a-z0-9]+)$").unwrap());
    let mut found = Vec::new();
    for pattern in patterns {
        let extensions: Vec<String> = match SINGLE.captures(pattern) {
            Some(single) => vec![single[1].to_string()],
            None => BRACES
                .captures(pattern)
                .map(|braces| braces[1].split(',').map(str::to_string).collect())
                .unwrap_or_default(),
        };
        for extension in extensions {
            let extension = match extension.to_lowercase().as_str() {
                "yaml" => MetadataExtension::Yaml,
                "yml" => MetadataExtension::Yml,
                "json" => MetadataExtension::Json,
                _ => continue,
            };
            if !found.contains(&extension) {
                found.push(extension);
            }
        }
    }
    found
}

fn library_diagnostic(collection: &str, code: &str, message: String) -> Diagnostic {
    Diagnostic {
        feature: "media-library".into(),
        collection: Some(collection.to_string()),
        code: code.into(),
        message,
    }
}

fn discover_image_libraries(
    collections: &[CollectionSchema],
    loaders: &Loaders,
) -> (Vec<MediaLibrary>, Vec<Diagnostic>) {
    let mut libraries = Vec::new();
    let mut diagnostics = Vec::new();
    for collection in collections {
        let name = &collection.name;
        let Some(loader) = loaders.get(name) else {
            continue;
        };
        let images = loader.images.as_deref().unwrap_or_default();
        if images.is_empty() || loader.kind != LoaderKind::Glob {
            continue;
        }
        if images.len() > 1 {
            diagnostics.push(library_diagnostic(
                name,
                "multiple-image-fields",
                format!("Collection {name} has multiple image fields and cannot be managed as an image library."),
            ));
            continue;
        }
        let Some(base) = loader.base.as_deref().filter(|base| !base.is_empty()) else {
            diagnostics.push(library_diagnostic(
                name,
                "missing-loader-base",
                format!("Collection {name} has no static glob loader base."),
            ));
            continue;
        };
        if loader.custom_ids == Some(true) {
            diagnostics.push(library_diagnostic(
                name,
                "custom-entry-ids",
                format!("Collection {name} uses a custom generateId function, so Posto cannot manage its image entry IDs."),
            ));
            continue;
        }
        if images.iter().any(|image| !image.writable) {
            diagnostics.push(library_diagnostic(
                name,
                "unsupported-image-shape",
                format!("Collection {name} has an image field inside a list. Posto image libraries require one scalar image field nested only through objects."),
            ));
            continue;
        }
        let patterns = loader.patterns.clone().unwrap_or_default();
        let extensions = metadata_extensions(&patterns);
        if extensions.is_empty() {
            diagnostics.push(library_diagnostic(
                name,
                "unsupported-metadata-format",
                format!("Collection {name} does not use YAML or JSON metadata."),
            ));
            continue;
        }
        let fields = resolve_images(&collection.fields, images, &[]);
        let image_field = images[0].path.join(".");
        for annotated in annotated_fields(&fields, &[]) {
            let source = annotated.source.field.join(".");
            if source == image_field {
                continue;
            }
            diagnostics.push(library_diagnostic(
                name,
                "unmatched-default-source",
                format!(
                    "{name} field {} takes its initial value from \"{source}\", but the image field is \"{image_field}\", so Posto won't fill it.",
                    annotated.path.join(".")
                ),
            ));
        }
        libraries.push(MediaLibrary {
            collection: name.clone(),
            base: normalize_path(base),
            patterns,
            metadata_extensions: extensions,
            image_field_path: images[0].path.clone(),
            fields,
            media_source: images[0]
                .media_source
                .clone()
                .filter(|source| !source.is_empty()),
        });
    }
    (libraries, diagnostics)
}

/// `name.charAt(0).toUpperCase() + name.slice(1)`.
fn capitalized(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Assembles the config from parsed schemas + loader info.
/// Collections loaded via `file()` become data-document entries; custom
/// loaders stay out of the sidebar.
pub fn build_astro_config(
    collections: &[CollectionSchema],
    loaders: &Loaders,
    scanner_diagnostics: &[SchemaDiagnostic],
) -> SiteConfig {
    let mut content = Vec::new();
    let (libraries, library_diagnostics) = discover_image_libraries(collections, loaders);
    let mut schema_diagnostics = scanner_diagnostics.to_vec();
    let resolved_fields = |name: &str, fields: &[Field]| {
        let loader = loaders.get(name);
        let images = loader
            .and_then(|loader| loader.images.as_deref())
            .unwrap_or_default();
        resolve_references(&resolve_images(fields, images, &[]), loader, loaders)
    };
    let collection_schemas = collections
        .iter()
        .map(|collection| CollectionSchema {
            name: collection.name.clone(),
            fields: resolved_fields(&collection.name, &collection.fields),
        })
        .collect();
    static DATA_FORMAT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\.(json|ya?ml|toml)$").unwrap());
    for CollectionSchema { name, fields } in collections {
        let loader = loaders.get(name);
        if loader.is_none() {
            schema_diagnostics.push(SchemaDiagnostic {
                collection: Some(name.clone()),
                code: "missing-collection-config".into(),
                message: format!(
                    "Collection {name} has a generated schema but no matching content config entry; Posto is assuming src/content/{name}."
                ),
            });
        }
        let kind = loader.map(|loader| loader.kind);
        if kind == Some(LoaderKind::File) {
            let file_path = loader
                .and_then(|loader| loader.file_path.as_deref())
                .map(|path| {
                    let path = path.strip_prefix("./").unwrap_or(path);
                    path.trim_start_matches('/').to_string()
                });
            let format = file_path
                .as_deref()
                .and_then(|path| DATA_FORMAT.captures(path))
                .map(|captures| captures[1].to_lowercase());
            if let (Some(file_path), Some(format)) =
                (file_path.filter(|path| !path.is_empty()), format)
            {
                let format = match format.as_str() {
                    "json" => DataFormat::Json,
                    "toml" => DataFormat::Toml,
                    _ => DataFormat::Yaml,
                };
                content.push(Collection {
                    name: name.clone(),
                    label: Some(capitalized(name)),
                    kind: EntryType::Collection,
                    path: file_path.clone(),
                    fields: resolved_fields(name, fields),
                    data_file: Some(DataFile {
                        format,
                        path: file_path,
                    }),
                    ..Collection::default()
                });
            }
            continue;
        }
        if kind == Some(LoaderKind::Custom) {
            continue;
        }
        let patterns: &[String] = match loader {
            Some(loader) if loader.kind == LoaderKind::Glob => {
                loader.patterns.as_deref().unwrap_or_default()
            }
            _ => &[],
        };
        // A single unambiguous extension across all patterns; mixes (md +
        // mdx) leave it open so any extension is accepted.
        let mut extensions: Vec<Option<String>> = Vec::new();
        for extension in patterns.iter().map(|pattern| pattern_extension(pattern)) {
            if !extensions.contains(&extension) {
                extensions.push(extension);
            }
        }
        let extension = if extensions.len() == 1 {
            extensions[0].clone()
        } else {
            None
        };
        // The current file/form pipeline reads Markdown frontmatter. Keep data
        // and Markdoc collections in the type registry above without exposing
        // a sidebar collection that Posto cannot parse or write safely.
        if extension
            .as_deref()
            .is_some_and(|extension| !["md", "mdx", "markdown"].contains(&extension))
        {
            continue;
        }
        let base = loader
            .filter(|loader| loader.kind == LoaderKind::Glob)
            .and_then(|loader| loader.base.as_deref())
            .filter(|base| !base.is_empty());
        content.push(Collection {
            name: name.clone(),
            label: Some(capitalized(name)),
            kind: EntryType::Collection,
            path: base.map_or_else(|| format!("src/content/{name}"), normalize_path),
            subfolders: (!patterns.is_empty()
                && patterns.iter().all(|pattern| !pattern.contains('/')))
            .then_some(false),
            filename_fallback: Some(format!(
                "{{primary}}.{}",
                extension.as_deref().unwrap_or("md")
            )),
            extension,
            fields: resolved_fields(name, fields),
            opaque_entry_ids: (loader.and_then(|loader| loader.custom_ids) == Some(true))
                .then_some(true),
            ..Collection::default()
        });
    }
    let mut diagnostics: Vec<Diagnostic> = schema_diagnostics
        .into_iter()
        .map(|diagnostic| Diagnostic {
            feature: "derived-config".into(),
            collection: diagnostic.collection,
            code: diagnostic.code,
            message: diagnostic.message,
        })
        .collect();
    diagnostics.extend(library_diagnostics);
    SiteConfig {
        media: astro_media(),
        content,
        collection_schemas: Some(collection_schemas),
        media_libraries: Some(libraries),
        cdn_sources: None,
        diagnostics: Some(diagnostics),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_compile() {
        for pattern in [
            &*DEFINE_COLLECTION,
            &*GLOB_CALL,
            &*FILE_CALL,
            &*GENERATE_ID,
            &*FILE_NAME,
            &*PARSER_KEY,
            &*REFERENCE_FIELD,
            &*COLLECTIONS_EXPORT,
        ] {
            assert!(!pattern.as_str().is_empty());
        }
        assert!(EXPORT_ENTRY.is_match("posts").unwrap());
    }

    #[test]
    fn top_level_props() {
        let block = "{ loader, schema: z.object({ a: 1 }), other: 'x,}' }";
        assert_eq!(top_level_object_prop(block, "loader"), Some("loader"));
        assert_eq!(
            top_level_object_prop(block, "schema"),
            Some("z.object({ a: 1 })")
        );
        // As in the TypeScript, the last property keeps the closing brace:
        // it ends the value at a different depth than the value started.
        assert_eq!(top_level_object_prop(block, "other"), Some("'x,}' }"));
        assert_eq!(top_level_object_prop(block, "missing"), None);
    }
}
