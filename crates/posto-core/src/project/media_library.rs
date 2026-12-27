//! Image libraries: Astro glob collections whose entries pair an image with
//! a YAML or JSON metadata file.

use crate::jsext::{js_key_order, js_trim, parse_json, stringify_pretty};
use crate::media::sources::{is_remote_media_url, ImageDimensions};
use crate::posto::annotations::{fields_with_default, image_fields, AnnotatedField, FieldDefault};
use crate::project::entry_ids::path_entry_id;
use crate::schema::validate::validate_form;
use crate::types::{Field, MediaLibrary, MetadataExtension, ProjectIo};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

pub const IMAGE_LIBRARY_EXTENSIONS: [&str; 9] = [
    "avif", "gif", "jpeg", "jpg", "png", "svg", "tif", "tiff", "webp",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ImageLibraryHealth {
    Valid,
    MissingImage,
    MalformedImage,
    ExternalImage,
    DuplicateEntryId,
    SharedImage,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageLibraryAsset {
    pub library_id: String,
    pub entry_id: String,
    pub metadata_path: String,
    pub image_path: Option<String>,
    /// Public URL of an image already published to a CDN; `image_path` is `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_url: Option<String>,
    pub metadata: Map<String, Value>,
    pub metadata_source: String,
    pub health: Vec<ImageLibraryHealth>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageLibraryMetadataFile {
    pub path: String,
    pub content: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MediaPlanIssueCode {
    AmbiguousMetadataFormat,
    Collision,
    ExcludedByPattern,
    ExternalPath,
    InvalidFilename,
    UnsupportedImage,
    Validation,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaPlanIssue {
    pub code: MediaPlanIssueCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

impl MediaPlanIssue {
    fn new(code: MediaPlanIssueCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            path: None,
        }
    }
}

/// Why an import can't go ahead; the message lists every issue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaPlanError {
    pub issues: Vec<MediaPlanIssue>,
}

impl std::fmt::Display for MediaPlanError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let messages: Vec<&str> = self
            .issues
            .iter()
            .map(|issue| issue.message.as_str())
            .collect();
        formatter.write_str(&messages.join("\n"))
    }
}

impl std::error::Error for MediaPlanError {}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaImportPlan {
    pub library: MediaLibrary,
    pub library_root: String,
    pub repository_root: String,
    pub source_image_path: String,
    pub destination_image_path: String,
    pub destination_metadata_path: String,
    pub entry_id: String,
    pub metadata: Map<String, Value>,
    pub serialized_metadata: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlanMediaImportInput {
    pub library: MediaLibrary,
    pub repository_root: String,
    pub source_image_path: String,
    pub folder: Option<String>,
    pub filename: Option<String>,
    pub metadata: Option<Map<String, Value>>,
    pub metadata_extension: Option<MetadataExtension>,
    pub existing_paths: Vec<String>,
    pub existing_entry_ids: Vec<String>,
}

fn slash(path: &str) -> String {
    path.replace('\\', "/")
}

fn drive_prefix(source: &str) -> Option<&str> {
    let bytes = source.as_bytes();
    (bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'/')
        .then(|| &source[..3])
}

fn is_absolute(path: &str) -> bool {
    path.starts_with('/') || drive_prefix(&slash(path)).is_some()
}

fn normalize(path: &str) -> String {
    crate::media::paths::normalize_path(path)
}

fn join(parts: &[&str]) -> String {
    let mut result = String::new();
    for part in parts.iter().filter(|part| !part.is_empty()) {
        result = if is_absolute(part) || result.is_empty() {
            part.to_string()
        } else {
            format!("{result}/{part}")
        };
    }
    normalize(&result)
}

fn dirname(path: &str) -> String {
    crate::media::paths::path_dirname(path)
}

fn basename(path: &str) -> String {
    slash(path)
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_string()
}

fn extension(path: &str) -> String {
    let name = basename(path);
    match name.rfind('.') {
        Some(dot) if dot + 1 < name.len() => name[dot + 1..].to_lowercase(),
        _ => String::new(),
    }
}

fn relative(from: &str, to: &str) -> Option<String> {
    let normalized = normalize(from);
    let root = normalized.strip_suffix('/').unwrap_or(&normalized);
    let target = normalize(to);
    if target == root {
        return Some(String::new());
    }
    target.strip_prefix(&format!("{root}/")).map(str::to_string)
}

fn library_root(library: &MediaLibrary, repository_root: &str) -> String {
    join(&[repository_root, &library.base])
}

/// Applies Astro glob-loader include/exclude patterns to a base-relative path.
/// A managed import must create metadata that the collection will actually load.
pub fn matches_image_library_path(library: &MediaLibrary, relative_path: &str) -> bool {
    let slashed = slash(relative_path);
    let path = slashed.trim_start_matches('/');
    let (excludes, includes): (Vec<&String>, Vec<&String>) = library
        .patterns
        .iter()
        .partition(|pattern| pattern.starts_with('!'));
    includes
        .iter()
        .any(|pattern| crate::js::glob_match(pattern, path))
        && !excludes
            .iter()
            .any(|pattern| crate::js::glob_match(&pattern[1..], path))
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImageLibraryLocation<'a> {
    pub library: &'a MediaLibrary,
    /// Base-relative folder limiting the picker; empty means the whole library.
    pub subset: String,
}

fn normalized_relative_path(path: &str) -> String {
    let slashed = slash(path);
    let stripped = slashed.strip_prefix("./").unwrap_or(&slashed);
    stripped.trim_matches('/').to_string()
}

/// Resolves a configured media directory to a discovered library or one of
/// its included subfolders. Paths excluded by the Astro glob are rejected.
pub fn resolve_image_library_location<'a>(
    libraries: &'a [MediaLibrary],
    media_directory: &str,
) -> Option<ImageLibraryLocation<'a>> {
    let input = normalized_relative_path(media_directory);
    let mut candidates: Vec<(&MediaLibrary, String)> = libraries
        .iter()
        .map(|library| (library, normalized_relative_path(&library.base)))
        .filter(|(_, base)| input == *base || input.starts_with(&format!("{base}/")))
        .collect();
    candidates.sort_by_key(|candidate| std::cmp::Reverse(candidate.1.len()));
    static TOKEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{[^}]+\}").unwrap());
    for (library, base) in candidates {
        let subset = if input == base {
            String::new()
        } else {
            input[base.len() + 1..].to_string()
        };
        if subset.is_empty() {
            return Some(ImageLibraryLocation { library, subset });
        }
        let extension = library
            .metadata_extensions
            .first()
            .map_or("undefined", |extension| extension_str(*extension));
        let probe_folder = TOKEN.replace_all(&subset, "posto");
        if matches_image_library_path(library, &format!("{probe_folder}/__posto__.{extension}")) {
            return Some(ImageLibraryLocation { library, subset });
        }
    }
    None
}

pub fn image_library_contains_asset(
    library: &MediaLibrary,
    repository_root: &str,
    asset: &ImageLibraryAsset,
    subset: &str,
) -> bool {
    if subset.is_empty() {
        return true;
    }
    let root = library_root(library, repository_root);
    let folder = normalized_relative_path(subset);
    relative(&root, &asset.metadata_path)
        .is_some_and(|metadata| metadata == folder || metadata.starts_with(&format!("{folder}/")))
}

fn value_at<'a>(value: &'a Map<String, Value>, path: &[String]) -> Option<&'a Value> {
    let (first, rest) = path.split_first()?;
    let mut current = value.get(first)?;
    for segment in rest {
        current = current.as_object()?.get(segment)?;
    }
    Some(current)
}

fn set_at(target: &mut Map<String, Value>, path: &[String], value: Value) {
    let Some((last, parents)) = path.split_last() else {
        return;
    };
    let mut current = target;
    for segment in parents {
        if !current.get(segment).is_some_and(Value::is_object) {
            current.insert(segment.clone(), Value::Object(Map::new()));
        }
        let Some(Value::Object(next)) = current.get_mut(segment) else {
            return;
        };
        current = next;
    }
    current.insert(last.clone(), value);
}

pub fn extension_str(extension: MetadataExtension) -> &'static str {
    match extension {
        MetadataExtension::Yaml => "yaml",
        MetadataExtension::Yml => "yml",
        MetadataExtension::Json => "json",
    }
}

fn metadata_format(path: &str) -> Option<MetadataExtension> {
    match extension(path).as_str() {
        "json" => Some(MetadataExtension::Json),
        "yaml" => Some(MetadataExtension::Yaml),
        "yml" => Some(MetadataExtension::Yml),
        _ => None,
    }
}

pub fn parse_image_library_metadata(
    content: &str,
    format: MetadataExtension,
) -> Option<Map<String, Value>> {
    let mut value = match format {
        MetadataExtension::Json => parse_json(content).ok()?,
        MetadataExtension::Yaml | MetadataExtension::Yml => {
            crate::yaml::parse_value(content).ok()?
        }
    };
    js_key_order(&mut value);
    match value {
        Value::Object(metadata) => Some(metadata),
        _ => None,
    }
}

/// How many entries say enough about all of them.
const ENTRIES_TO_ASK: usize = 24;

/// Whether most data files in `folder` have no image of their own: one beside
/// them by the same name, or one that was published to a CDN. Without any
/// files, there's nothing that says so.
pub fn has_images_elsewhere(
    folder: &str,
    image_field: &[String],
    is_entry: impl Fn(&str) -> bool,
    io: &dyn ProjectIo,
) -> bool {
    let listed = io.list_dir_files_optional(folder, &["yml", "yaml", "json"]);
    let listed = listed.ok().flatten().unwrap_or_default().into_iter();
    let paths = listed.map(|file| file.path).filter(|path| {
        let inside = path.strip_prefix(folder);
        inside.is_some_and(|inside| is_entry(inside.trim_start_matches('/')))
    });
    let paths: Vec<String> = paths.collect();
    let step = paths.len().div_ceil(ENTRIES_TO_ASK).max(1);
    let (mut entries, mut own) = (0, 0);
    for path in paths.iter().step_by(step) {
        let source = io.read_text_file_optional(path).ok().flatten();
        let read = source.zip(metadata_format(path));
        let Some(entry) =
            read.and_then(|(source, format)| parse_image_library_metadata(&source, format))
        else {
            continue;
        };
        entries += 1;
        let image = value_at(&entry, image_field).and_then(Value::as_str);
        own += usize::from(image.is_some_and(|image| is_own_image(path, js_trim(image))));
    }
    own * 2 < entries
}

fn is_own_image(entry: &str, image: &str) -> bool {
    let stem = |path: &str| path.rsplit_once('.').map(|(stem, _)| stem.to_string());
    is_remote_media_url(image) || stem(&join(&[&dirname(entry), image])) == stem(&normalize(entry))
}

/// `JSON.stringify(metadata, null, 2)` or `YAML.stringify(metadata, { lineWidth: 0 })`.
pub fn serialize_image_library_metadata(
    metadata: &Map<String, Value>,
    format: MetadataExtension,
) -> String {
    let mut value = Value::Object(metadata.clone());
    js_key_order(&mut value);
    match format {
        MetadataExtension::Json => stringify_pretty(&value) + "\n",
        MetadataExtension::Yaml | MetadataExtension::Yml => {
            let Value::Object(metadata) = value else {
                return String::new();
            };
            if metadata.is_empty() {
                return "{}\n".to_string();
            }
            let mut doc = crate::yaml::YamlDoc::empty_map();
            for (key, item) in &metadata {
                doc.set(
                    &[key.as_str().into()],
                    item,
                    crate::yaml::StringStyle::Plain,
                );
            }
            doc.to_yaml()
        }
    }
}

fn asset(library: &MediaLibrary, entry_id: &str, path: &str, content: &str) -> ImageLibraryAsset {
    ImageLibraryAsset {
        library_id: library.collection.clone(),
        entry_id: entry_id.to_string(),
        metadata_path: path.to_string(),
        image_path: None,
        image_url: None,
        metadata: Map::new(),
        metadata_source: content.to_string(),
        health: vec![ImageLibraryHealth::MalformedImage],
    }
}

/// Discovers pairs from metadata contents. `existing_paths` should contain the
/// repository's image files; matching basenames are never assumed.
pub fn discover_image_library_assets<S: AsRef<str>>(
    library: &MediaLibrary,
    repository_root: &str,
    metadata_files: &[ImageLibraryMetadataFile],
    existing_paths: &[S],
) -> Vec<ImageLibraryAsset> {
    let root = library_root(library, repository_root);
    let existing: HashSet<String> = existing_paths
        .iter()
        .map(|path| normalize(path.as_ref()))
        .collect();
    let mut assets: Vec<ImageLibraryAsset> = Vec::new();
    for file in metadata_files {
        let path = normalize(&file.path);
        let Some(rel) = relative(&root, &path) else {
            continue;
        };
        let Some(format) =
            metadata_format(&path).filter(|format| library.metadata_extensions.contains(format))
        else {
            continue;
        };
        if !matches_image_library_path(library, &rel) {
            continue;
        }
        let id = path_entry_id(&rel, None);
        let Some(metadata) = parse_image_library_metadata(&file.content, format) else {
            assets.push(asset(library, &id, &path, &file.content));
            continue;
        };
        let image_value = value_at(&metadata, &library.image_field_path).and_then(Value::as_str);
        let Some(image_value) = image_value.filter(|value| !js_trim(value).is_empty()) else {
            assets.push(ImageLibraryAsset {
                metadata,
                ..asset(library, &id, &path, &file.content)
            });
            continue;
        };
        if is_remote_media_url(image_value) {
            assets.push(ImageLibraryAsset {
                image_url: Some(js_trim(image_value).to_string()),
                health: vec![ImageLibraryHealth::Valid],
                metadata,
                ..asset(library, &id, &path, &file.content)
            });
            continue;
        }
        let image_path = if is_absolute(image_value) {
            normalize(image_value)
        } else {
            join(&[&dirname(&path), image_value])
        };
        let health = if relative(&root, &image_path).is_none() {
            ImageLibraryHealth::ExternalImage
        } else if !existing.contains(&image_path) {
            ImageLibraryHealth::MissingImage
        } else {
            ImageLibraryHealth::Valid
        };
        assets.push(ImageLibraryAsset {
            image_path: Some(image_path),
            health: vec![health],
            metadata,
            ..asset(library, &id, &path, &file.content)
        });
    }

    let mut ids: HashMap<String, usize> = HashMap::new();
    let mut images: HashMap<String, usize> = HashMap::new();
    for asset in &assets {
        *ids.entry(asset.entry_id.clone()).or_default() += 1;
        if let Some(image_path) = &asset.image_path {
            *images.entry(image_path.clone()).or_default() += 1;
        }
    }
    let flag = |asset: &mut ImageLibraryAsset, state: ImageLibraryHealth| {
        asset
            .health
            .retain(|health| *health != ImageLibraryHealth::Valid);
        asset.health.push(state);
    };
    for asset in &mut assets {
        if ids.get(&asset.entry_id).copied().unwrap_or_default() > 1 {
            flag(asset, ImageLibraryHealth::DuplicateEntryId);
        }
    }
    for asset in &mut assets {
        let shared = asset
            .image_path
            .as_ref()
            .is_some_and(|path| images.get(path).copied().unwrap_or_default() > 1);
        if shared {
            flag(asset, ImageLibraryHealth::SharedImage);
        }
    }
    assets
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageDimensionFields {
    pub width: Vec<Vec<String>>,
    pub height: Vec<Vec<String>>,
}

/// Fields annotated `initial=schema.<image field>.width` or `….height`. Astro
/// can't size remote images itself, so CDN images rely on them.
pub fn image_dimension_fields(library: &MediaLibrary) -> Option<ImageDimensionFields> {
    let width = fields_with_default(
        &library.fields,
        FieldDefault::Width,
        &library.image_field_path,
    );
    let height = fields_with_default(
        &library.fields,
        FieldDefault::Height,
        &library.image_field_path,
    );
    (!width.is_empty() || !height.is_empty()).then_some(ImageDimensionFields { width, height })
}

/// The sizes of an entry's published image, as Publish recorded them.
pub fn image_srcset<'a>(
    library: &MediaLibrary,
    metadata: &'a Map<String, Value>,
) -> Option<&'a str> {
    let fields = fields_with_default(
        &library.fields,
        FieldDefault::Srcset,
        &library.image_field_path,
    );
    let mut values = fields.iter().filter_map(|path| value_at(metadata, path));
    values.find_map(|value| value.as_str().filter(|sizes| !sizes.is_empty()))
}

fn empty_value(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => true,
        Some(Value::String(text)) => text.is_empty(),
        _ => false,
    }
}

/// Facts read from an image file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageDetails {
    pub capture_date: Option<String>,
    pub dimensions: Option<ImageDimensions>,
    /// Its sizes on a CDN, as a `srcset` value. Known once it's uploaded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub srcset: Option<String>,
    /// A tiny copy as a `data:` URI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
}

fn detail_value(value: FieldDefault, details: &ImageDetails) -> Option<Value> {
    match value {
        FieldDefault::CaptureDate => details.capture_date.clone().map(Value::String),
        FieldDefault::Width => details
            .dimensions
            .map(|dimensions| Value::from(dimensions.width)),
        FieldDefault::Height => details
            .dimensions
            .map(|dimensions| Value::from(dimensions.height)),
        FieldDefault::Srcset => details.srcset.clone().map(Value::String),
        FieldDefault::Placeholder => details.placeholder.clone().map(Value::String),
    }
}

/// Whether a field stores a placeholder made from the library's image.
pub fn uses_placeholder(library: &MediaLibrary) -> bool {
    !fields_with_default(
        &library.fields,
        FieldDefault::Placeholder,
        &library.image_field_path,
    )
    .is_empty()
}

/// Whether any field takes its value from the library's image.
pub fn uses_image_details(library: &MediaLibrary) -> bool {
    !image_fields(&library.fields, &library.image_field_path).is_empty()
}

fn has_key(value: &Map<String, Value>, path: &[String]) -> bool {
    let Some((last, parents)) = path.split_last() else {
        return false;
    };
    if parents.is_empty() {
        return value.contains_key(last);
    }
    value_at(value, parents)
        .and_then(Value::as_object)
        .is_some_and(|parent| parent.contains_key(last))
}

/// When an `initial=` field takes the image's value: at import whenever it's
/// empty, and when validating only if the entry lacks the key, so a value
/// someone cleared on purpose stays cleared.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum InitialFill {
    #[default]
    WhenEmpty,
    WhenMissing,
}

/// Fields of an entry that should take a value from its image. Locked
/// (`value=`) fields always do.
pub fn image_detail_targets(
    library: &MediaLibrary,
    metadata: &Map<String, Value>,
    initial: InitialFill,
) -> Vec<AnnotatedField> {
    image_fields(&library.fields, &library.image_field_path)
        .into_iter()
        .filter(|annotated| {
            annotated.source.locked
                || match initial {
                    InitialFill::WhenEmpty => empty_value(value_at(metadata, &annotated.path)),
                    InitialFill::WhenMissing => !has_key(metadata, &annotated.path),
                }
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DetailUpdate {
    pub path: Vec<String>,
    /// A string or a number.
    pub value: Value,
}

/// The writes that bring a library entry in line with its image. Locked
/// (`value=`) fields always take the image's value; editable defaults
/// (`initial=`) only fill an empty field.
pub fn image_detail_updates(
    library: &MediaLibrary,
    metadata: &Map<String, Value>,
    details: &ImageDetails,
    initial: InitialFill,
) -> Vec<DetailUpdate> {
    image_detail_targets(library, metadata, initial)
        .into_iter()
        .filter_map(|annotated| {
            let value = detail_value(annotated.source.value, details)?;
            (value != Value::String(String::new())).then_some(DetailUpdate {
                path: annotated.path,
                value,
            })
        })
        .collect()
}

/// Returns metadata updated from the image, without changing the original.
pub fn with_image_details(
    library: &MediaLibrary,
    metadata: &Map<String, Value>,
    details: &ImageDetails,
) -> Map<String, Value> {
    let mut next = metadata.clone();
    for update in image_detail_updates(library, metadata, details, InitialFill::WhenEmpty) {
        set_at(&mut next, &update.path, update.value);
    }
    next
}

/// `supplied` with the defaults of the keys it doesn't have. `None` is an
/// object that isn't there, which only a default of its own creates.
fn defaults(fields: &[Field], supplied: Option<&Map<String, Value>>) -> Map<String, Value> {
    let mut result = supplied.cloned().unwrap_or_default();
    for field in fields {
        if !result.contains_key(&field.name) {
            if let Some(default) = &field.default {
                result.insert(field.name.clone(), default.clone());
            } else if field.options.empty_as_null == Some(true) && supplied.is_some() {
                result.insert(field.name.clone(), Value::Null);
            }
        }
        if field.kind == "object" {
            let child = result.get(&field.name).and_then(Value::as_object);
            let with_defaults = defaults(field.fields.as_deref().unwrap_or_default(), child);
            if !with_defaults.is_empty() {
                result.insert(field.name.clone(), Value::Object(with_defaults));
            }
        }
    }
    result
}

fn normalized_filename(requested: &str) -> Option<String> {
    static SPACE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&crate::jsext::js_pattern("{s}+")).unwrap());
    static UNSAFE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^A-Za-z0-9._-]").unwrap());
    static DASHES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"-+").unwrap());
    let name = basename(requested);
    let spaced = SPACE.replace_all(js_trim(&name), "-");
    let safe = UNSAFE.replace_all(&spaced, "-");
    let name = DASHES.replace_all(&safe, "-").into_owned();
    (!name.is_empty() && name != "." && name != ".." && !name.starts_with('.')).then_some(name)
}

/// What the entry of an image imported as `filename` says.
pub fn imported_metadata(
    library: &MediaLibrary,
    supplied: &Map<String, Value>,
    filename: &str,
) -> Map<String, Value> {
    let mut metadata = defaults(&library.fields, Some(supplied));
    let image = Value::String(format!("./{filename}"));
    set_at(&mut metadata, &library.image_field_path, image);
    metadata
}

/// Produces a deterministic, validated import plan without touching disk.
pub fn plan_media_import(input: &PlanMediaImportInput) -> Result<MediaImportPlan, MediaPlanError> {
    use MediaPlanIssueCode::*;
    let library = &input.library;
    let mut issues = Vec::new();
    let root = library_root(library, &input.repository_root);
    let source_extension = extension(&input.source_image_path);
    if !IMAGE_LIBRARY_EXTENSIONS.contains(&source_extension.as_str()) {
        let shown = if source_extension.is_empty() {
            "none"
        } else {
            &source_extension
        };
        issues.push(MediaPlanIssue::new(
            UnsupportedImage,
            format!("Unsupported image extension: {shown}"),
        ));
    }
    let requested = input
        .filename
        .clone()
        .unwrap_or_else(|| basename(&input.source_image_path));
    let filename = normalized_filename(&requested);
    if filename
        .as_deref()
        .is_none_or(|filename| extension(filename) != source_extension)
    {
        issues.push(MediaPlanIssue::new(
            InvalidFilename,
            "The destination filename must retain the source image extension.",
        ));
    }
    let raw_folder = input.folder.as_deref().unwrap_or_default();
    let folder = normalize(raw_folder);
    if is_absolute(raw_folder) || raw_folder.split(['\\', '/']).any(|part| part == "..") {
        issues.push(MediaPlanIssue::new(
            ExternalPath,
            "The destination folder must stay inside the image library.",
        ));
    }
    let only = match library.metadata_extensions.as_slice() {
        [only] => Some(*only),
        _ => None,
    };
    let format = input.metadata_extension.or(only);
    let format = format.filter(|format| library.metadata_extensions.contains(format));
    if format.is_none() {
        issues.push(MediaPlanIssue::new(
            AmbiguousMetadataFormat,
            "Choose one of the library's supported metadata formats.",
        ));
    }
    let (Some(filename), Some(format), true) = (filename, format, issues.is_empty()) else {
        return Err(MediaPlanError { issues });
    };

    let stem = &filename[..filename.len() - (source_extension.len() + 1)];
    let image_path = join(&[&root, &folder, &filename]);
    let metadata_path = join(&[&root, &folder, &format!("{stem}.{}", extension_str(format))]);
    let (Some(_), Some(relative_metadata_path)) = (
        relative(&root, &image_path),
        relative(&root, &metadata_path),
    ) else {
        return Err(MediaPlanError {
            issues: vec![MediaPlanIssue::new(
                ExternalPath,
                "Planned files must stay inside the image library.",
            )],
        });
    };
    if !matches_image_library_path(library, &relative_metadata_path) {
        issues.push(MediaPlanIssue {
            code: ExcludedByPattern,
            message: format!(
                "The destination is not included by the {} collection's glob patterns.",
                library.collection
            ),
            path: Some(relative_metadata_path.clone()),
        });
    }
    let existing_paths: HashSet<String> = input
        .existing_paths
        .iter()
        .map(|path| normalize(path))
        .collect();
    for path in [&image_path, &metadata_path] {
        if existing_paths.contains(path) {
            issues.push(MediaPlanIssue {
                code: Collision,
                message: format!("File already exists: {path}"),
                path: Some(path.clone()),
            });
        }
    }
    let entry_id = path_entry_id(&relative_metadata_path, None);
    if input.existing_entry_ids.contains(&entry_id) {
        issues.push(MediaPlanIssue::new(
            Collision,
            format!("Astro entry ID already exists: {entry_id}"),
        ));
    }
    let supplied = input.metadata.clone().unwrap_or_default();
    let metadata = imported_metadata(library, &supplied, &filename);
    for (path, message) in validate_form(&library.fields, &metadata) {
        issues.push(MediaPlanIssue {
            code: Validation,
            message,
            path: Some(path),
        });
    }
    if !issues.is_empty() {
        return Err(MediaPlanError { issues });
    }
    let serialized_metadata = serialize_image_library_metadata(&metadata, format);
    Ok(MediaImportPlan {
        library: library.clone(),
        library_root: root,
        repository_root: normalize(&input.repository_root),
        source_image_path: normalize(&input.source_image_path),
        destination_image_path: image_path,
        destination_metadata_path: metadata_path,
        entry_id,
        metadata,
        serialized_metadata,
    })
}
