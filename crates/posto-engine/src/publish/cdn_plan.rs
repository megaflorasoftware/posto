//! What publishing CDN-bound media would do (`packages/editor/src/cdnPublish/plan.ts`).
//!
//! Local images stay in the working tree until Publish, so planning reads them,
//! computes their object keys and URLs, and prepares every content rewrite
//! without changing anything. Files and git are read through `posto-backend`;
//! images through [`MediaIo`].

use crate::media::image_library_references::{
    data_format, default_library_media, entry_for_path, group_paths, is_image_value_field,
    object_values, rewrite_markdown_media_destinations, value_at, visit_string_values,
};
use crate::media::media_io::{CdnUpload, DerivedSizes, MediaInspection, MediaIo};
use crate::media::ordered_map::OrderedMap;
use crate::media::paths::normalize_file_path;
use posto_core::js::{decode_uri_component, encode_uri_component, locale_compare};
use posto_core::media::sources::{
    cdn_object_key, cdn_object_url, derived_image_sizes, is_remote_media_url, srcset_for,
};
use posto_core::pagescms::config::{
    expand_media_entry, media_input_path, media_output_path, resolve_media,
    resolve_media_for_value, resolve_relative_media_path,
};
use posto_core::pagescms::frontmatter::{
    parse_file, serialize_file, set_value, ParsedFile, SetOptions,
};
use posto_core::project::data_document::{
    data_document_entries, data_document_format, data_entry_values, parse_data_document,
    serialize_data_document, set_data_value, ParsedDataDocument,
};
use posto_core::project::media_library::{
    discover_image_library_assets, image_detail_updates, image_dimension_fields, uses_placeholder,
    ImageDetails, ImageLibraryAsset, ImageLibraryHealth, ImageLibraryMetadataFile, InitialFill,
};
use posto_core::{
    CdnSource, ContentEntry, Field, FileGroup, MediaEntry, MediaLibrary, MetadataExtension,
    PagesConfig, PathSegment,
};
use posto_richtext::markdown::media::{
    media_kind, media_output_path as markdown_media_output_path, MediaKind,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};

/// Text formats that can reference an image outside the fields Posto rewrites.
const REFERENCE_EXTENSIONS: [&str; 22] = [
    "astro", "cjs", "css", "html", "js", "json", "jsx", "less", "markdown", "md", "mdx", "mjs",
    "njk", "sass", "scss", "svelte", "toml", "ts", "tsx", "vue", "yaml", "yml",
];
const CONTENT_CONFIG_PATHS: [&str; 8] = [
    "src/content.config.ts",
    "src/content.config.mts",
    "src/content.config.js",
    "src/content.config.mjs",
    "src/content/config.ts",
    "src/content/config.mts",
    "src/content/config.js",
    "src/content/config.mjs",
];

/// A CDN object whose library entry was deleted, removed after Publish lands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CdnDelete {
    pub source_name: String,
    pub key: String,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CdnPlanWrite {
    pub path: String,
    pub previous: String,
    pub content: String,
}

/// An image that won't be fully moved to the CDN. A `referenced` or
/// `outside-library` image still uploads, but its local copy stays; an
/// `unreadable` one doesn't upload at all.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "kebab-case")]
pub enum CdnPlanWarning {
    Referenced {
        path: String,
        /// Repository-relative file naming it.
        by: String,
    },
    OutsideLibrary {
        path: String,
    },
    Unreadable {
        path: String,
        error: String,
    },
}

/// Everything Publish would change. Building a plan changes nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CdnPublishPlan {
    pub uploads: Vec<CdnUpload>,
    pub writes: Vec<CdnPlanWrite>,
    /// Local images that are safe to remove once their uploads are committed.
    pub removals: Vec<String>,
    pub deletes: Vec<CdnDelete>,
    pub warnings: Vec<CdnPlanWarning>,
    /// Problems that must be fixed before Publish can continue.
    pub blockers: Vec<String>,
}

#[derive(Clone, Debug)]
struct PendingImage {
    path: String,
    source: CdnSource,
    folder: String,
    /// Whether the file lives in the location owned by the CDN source.
    managed: bool,
}

struct LibraryImage {
    library: MediaLibrary,
    asset: ImageLibraryAsset,
    previous: String,
}

struct ContentDocument {
    path: String,
    entry: ContentEntry,
    previous: String,
}

struct DocumentRecord {
    values: Map<String, Value>,
    base_path: Vec<PathSegment>,
}

/// One parsed content file, whether Markdown frontmatter or a data document.
enum OpenDocument {
    Markdown {
        parsed: Box<ParsedFile>,
        records: Vec<DocumentRecord>,
    },
    Data {
        parsed: Box<ParsedDataDocument>,
        records: Vec<DocumentRecord>,
    },
}

impl OpenDocument {
    fn records(&self) -> &[DocumentRecord] {
        match self {
            Self::Markdown { records, .. } | Self::Data { records, .. } => records,
        }
    }

    fn set(&mut self, path: &[PathSegment], value: &str) {
        let value = Value::String(value.to_string());
        match self {
            Self::Markdown { parsed, .. } => {
                set_value(&mut parsed.doc, path, &value, SetOptions::default())
            }
            Self::Data { parsed, .. } => {
                set_data_value(parsed.as_mut(), path, &value, SetOptions::default())
            }
        }
    }

    fn serialize(&self) -> String {
        match self {
            Self::Markdown { parsed, .. } => serialize_file(parsed),
            Self::Data { parsed, .. } => serialize_data_document(parsed),
        }
    }
}

struct PlanContext<'a> {
    root: &'a str,
    config: &'a PagesConfig,
    sources: HashMap<String, CdnSource>,
    /// CDN URLs still used by a library entry, which must never be deleted.
    live_urls: HashSet<String>,
}

fn inside(root: &str, path: &str) -> Option<String> {
    let base = normalize_file_path(root).trim_end_matches('/').to_string();
    let target = normalize_file_path(path);
    target.strip_prefix(&format!("{base}/")).map(str::to_string)
}

fn directory_of(path: &str) -> String {
    path.rfind('/')
        .map_or(String::new(), |index| path[..index].to_string())
}

fn basename(path: &str) -> String {
    normalize_file_path(path)
        .rsplit('/')
        .next()
        .unwrap_or(path)
        .to_string()
}

fn add_pending(pending: &mut OrderedMap<PendingImage>, image: PendingImage) {
    if !pending.contains_key(&image.path) {
        pending.set(image.path.clone(), image);
    }
}

fn option_str<'a>(field: &'a Field, name: &str) -> Option<&'a str> {
    field
        .options
        .as_ref()
        .and_then(|options| options.get(name))
        .and_then(Value::as_str)
}

fn uses_cdn_binding(fields: &[Field]) -> bool {
    fields.iter().any(|field| {
        option_str(field, "mediaSource").is_some()
            || uses_cdn_binding(field.fields.as_deref().unwrap_or_default())
    })
}

/// `encodeURI`: escapes everything but letters, digits and `;,/?:@&=+$-_.!~*'()#`.
fn encode_uri(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        if character.is_ascii_alphanumeric() || ";,/?:@&=+$-_.!~*'()#".contains(character) {
            out.push(character);
        } else {
            let mut buffer = [0; 4];
            for byte in character.encode_utf8(&mut buffer).bytes() {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    out
}

/// A schema can name a CDN source that this device can't read, such as on iOS
/// when generated schemas aren't committed. Publishing then would skip uploads.
fn unreadable_binding_blockers(context: &PlanContext) -> Result<Vec<String>, String> {
    let resolved = context
        .config
        .media_libraries
        .iter()
        .flatten()
        .any(|library| library.media_source.is_some())
        || context
            .config
            .content
            .iter()
            .any(|entry| uses_cdn_binding(&entry.fields));
    if resolved {
        return Ok(Vec::new());
    }
    for path in CONTENT_CONFIG_PATHS {
        let source =
            posto_backend::fs::read_text_file_optional(format!("{}/{path}", context.root))?;
        if source.is_some_and(|source| source.contains("value=posto.media.")) {
            return Ok(vec![format!(
                "{path} assigns images to a CDN source, but Posto can't read this site's generated schemas. Run the site once and commit .astro/collections, then publish again."
            )]);
        }
    }
    Ok(Vec::new())
}

fn metadata_extension_str(extension: MetadataExtension) -> &'static str {
    match extension {
        MetadataExtension::Json => "json",
        MetadataExtension::Yaml => "yaml",
        MetadataExtension::Yml => "yml",
    }
}

fn collect_library_images(
    context: &mut PlanContext,
    pending: &mut OrderedMap<PendingImage>,
) -> Result<Vec<LibraryImage>, String> {
    let mut images = Vec::new();
    let config = context.config;
    for library in config.media_libraries.iter().flatten() {
        let Some(source) = library
            .media_source
            .as_ref()
            .and_then(|name| context.sources.get(name))
            .cloned()
        else {
            continue;
        };
        let library_root = format!("{}/{}", context.root, library.base);
        let Some(files) =
            posto_backend::fs::list_dir_files_optional(library_root.clone(), Vec::new())?
        else {
            continue;
        };
        let mut documents = Vec::new();
        for file in &files {
            let extension = file.name.rsplit('.').next().unwrap_or("").to_lowercase();
            let wanted = library
                .metadata_extensions
                .iter()
                .any(|candidate| metadata_extension_str(*candidate) == extension);
            if wanted {
                documents.push(ImageLibraryMetadataFile {
                    path: file.path.clone(),
                    content: posto_backend::fs::read_text_file(file.path.clone())?,
                });
            }
        }
        let paths: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
        let assets = discover_image_library_assets(library, context.root, &documents, &paths);
        for asset in assets {
            if let Some(url) = &asset.image_url {
                context.live_urls.insert(url.clone());
            }
            let Some(image_path) = asset.image_path.clone() else {
                continue;
            };
            if asset.health.contains(&ImageLibraryHealth::MissingImage) {
                continue;
            }
            let relative = inside(&library_root, &image_path);
            add_pending(
                pending,
                PendingImage {
                    path: image_path,
                    source: source.clone(),
                    folder: directory_of(relative.as_deref().unwrap_or("")),
                    managed: relative.is_some(),
                },
            );
            images.push(LibraryImage {
                library: library.clone(),
                previous: asset.metadata_source.clone(),
                asset,
            });
        }
    }
    Ok(images)
}

/// A Pages CMS media entry named after a CDN source hands that whole folder to
/// the CDN, matching how its picker offers every file inside.
fn collect_media_source_images(
    context: &PlanContext,
    pending: &mut OrderedMap<PendingImage>,
) -> Result<(), String> {
    for media in &context.config.media {
        let Some(source) = context.sources.get(&media.name) else {
            continue;
        };
        if media.relative == Some(true) {
            continue;
        }
        let input = format!("{}/{}", context.root, media.input);
        let files = posto_backend::fs::list_dir_files_optional(input.clone(), Vec::new())?;
        for file in files.into_iter().flatten() {
            if media_kind(&file.path) != MediaKind::Image {
                continue;
            }
            let relative = inside(&input, &file.path).unwrap_or_else(|| file.name.clone());
            add_pending(
                pending,
                PendingImage {
                    path: normalize_file_path(&file.path),
                    source: source.clone(),
                    folder: directory_of(&relative),
                    managed: true,
                },
            );
        }
    }
    Ok(())
}

/// Recorded deletes whose object no remaining library entry uses. A delete for
/// a source this device can't see stays recorded for later.
fn collect_deletes(context: &PlanContext) -> Result<Vec<CdnDelete>, String> {
    let intents = posto_backend::media::media_pending_deletes(context.root.to_string())?;
    Ok(intents
        .into_iter()
        .filter(|intent| context.sources.contains_key(&intent.source_name))
        .filter(|intent| !context.live_urls.contains(&intent.url))
        .map(|intent| CdnDelete {
            source_name: intent.source_name,
            key: intent.key,
            url: intent.url,
        })
        .collect())
}

fn is_markdown_path(path: &str) -> bool {
    let lower = path.to_lowercase();
    lower.ends_with(".md") || lower.ends_with(".mdx") || lower.ends_with(".markdown")
}

fn read_documents(
    context: &PlanContext,
    groups: &[FileGroup],
) -> Result<Vec<ContentDocument>, String> {
    let mut documents = Vec::new();
    for path in group_paths(groups) {
        let Some(entry) = entry_for_path(context.config, context.root, &path) else {
            continue;
        };
        if entry.data_file.is_none() && !is_markdown_path(&path) {
            continue;
        }
        documents.push(ContentDocument {
            previous: posto_backend::fs::read_text_file(path.clone())?,
            entry: entry.clone(),
            path,
        });
    }
    Ok(documents)
}

fn open_document(document: &ContentDocument) -> Result<OpenDocument, String> {
    let ContentDocument {
        entry,
        path,
        previous,
    } = document;
    if let Some(data_file) = &entry.data_file {
        let parsed = parse_data_document(previous, data_format(data_file.format));
        if let Some(error) = &parsed.error {
            return Err(format!("{path}: {error}"));
        }
        let records = data_document_entries(&parsed)
            .into_iter()
            .filter_map(|locator| {
                data_entry_values(&parsed, &locator).map(|values| DocumentRecord {
                    values,
                    base_path: locator.path,
                })
            })
            .collect();
        return Ok(OpenDocument::Data {
            parsed: Box::new(parsed),
            records,
        });
    }
    let parsed = parse_file(previous);
    if let Some(error) = &parsed.error {
        return Err(format!("{path}: {error}"));
    }
    let records = vec![DocumentRecord {
        values: object_values(parsed.doc.to_value()),
        base_path: Vec::new(),
    }];
    Ok(OpenDocument::Markdown {
        parsed: Box::new(parsed),
        records,
    })
}

/// Calls back for each non-empty string held by a media-capable field.
fn visit_image_values(
    fields: &[Field],
    record: &DocumentRecord,
    visitor: &mut dyn FnMut(&Field, &[PathSegment], &str),
) {
    visit_string_values(
        fields,
        &record.values,
        &record.base_path,
        &mut |field, path, value| {
            if !value.is_empty() && is_image_value_field(field) {
                visitor(field, path, value);
            }
        },
    );
}

fn library_media(context: &PlanContext) -> Vec<MediaEntry> {
    context
        .config
        .media_libraries
        .iter()
        .flatten()
        .map(default_library_media)
        .collect()
}

/// Local files a stored value could mean, most specific location first.
fn local_candidates(
    context: &PlanContext,
    document: &ContentDocument,
    field: &Field,
    values: &Map<String, Value>,
    value: &str,
) -> Vec<String> {
    if is_remote_media_url(value) {
        return Vec::new();
    }
    let (config, root) = (context.config, context.root);
    // Malformed escapes remain literal filenames.
    let decoded = decode_uri_component(value).unwrap_or_else(|| value.to_string());
    let media: Vec<MediaEntry> = [
        resolve_media_for_value(config, field, value, Some(&document.entry), values),
        resolve_media(config, field, Some(&document.entry), Some(values)),
    ]
    .into_iter()
    .flatten()
    .chain(config.media.iter().cloned())
    .chain(library_media(context))
    .collect();
    let mut candidates: Vec<String> = media
        .iter()
        .filter_map(|candidate| media_input_path(root, candidate, &decoded, Some(&document.path)))
        .collect();
    let fallback = if decoded.starts_with('/') {
        Some(format!("{root}/public{decoded}"))
    } else {
        resolve_relative_media_path(&document.path, value)
    };
    candidates.extend(fallback);
    let mut seen = HashSet::new();
    candidates
        .into_iter()
        .map(|path| normalize_file_path(&path))
        .filter(|path| seen.insert(path.clone()))
        .collect()
}

fn bound_source(
    context: &PlanContext,
    field: &Field,
    entry: &ContentEntry,
    values: &Map<String, Value>,
) -> Option<CdnSource> {
    if field.kind != "image" {
        return None;
    }
    let name = match option_str(field, "mediaSource") {
        Some(name) => Some(name.to_string()),
        None => {
            resolve_media(context.config, field, Some(entry), Some(values)).map(|media| media.name)
        }
    }?;
    context.sources.get(&name).cloned()
}

/// Image fields bound to a CDN source upload whichever local file they use.
fn collect_field_images(
    context: &PlanContext,
    documents: &[ContentDocument],
    pending: &mut OrderedMap<PendingImage>,
) -> Result<(), String> {
    let mut found: Vec<(CdnSource, Vec<String>)> = Vec::new();
    for document in documents {
        let Ok(open) = open_document(document) else {
            continue;
        };
        for record in open.records() {
            visit_image_values(
                &document.entry.fields,
                record,
                &mut |field, _path, value| {
                    let Some(source) =
                        bound_source(context, field, &document.entry, &record.values)
                    else {
                        return;
                    };
                    let candidates =
                        local_candidates(context, document, field, &record.values, value);
                    if !candidates.is_empty() {
                        found.push((source, candidates));
                    }
                },
            );
        }
    }
    for (source, candidates) in found {
        for path in candidates {
            if !posto_backend::fs::path_exists(path.clone(), None)? {
                continue;
            }
            let relative = inside(context.root, &path).unwrap_or_else(|| basename(&path));
            let trimmed = relative
                .strip_prefix("src/")
                .or_else(|| relative.strip_prefix("public/"))
                .unwrap_or(&relative);
            add_pending(
                pending,
                PendingImage {
                    folder: directory_of(trimmed),
                    managed: inside(context.root, &path).is_some(),
                    path,
                    source: source.clone(),
                },
            );
            break;
        }
    }
    Ok(())
}

/// Every spelling a document might use for one local image.
fn body_replacements(
    context: &PlanContext,
    document: &ContentDocument,
    values: &Map<String, Value>,
    uploads: &OrderedMap<CdnUpload>,
) -> OrderedMap<String> {
    let media: Vec<MediaEntry> = document
        .entry
        .media
        .iter()
        .cloned()
        .chain(context.config.media.iter().cloned())
        .chain(library_media(context))
        .filter_map(|candidate| expand_media_entry(&candidate, values))
        .collect();
    let mut replacements = OrderedMap::new();
    let mut add = |destination: Option<String>, url: &str| {
        let Some(destination) = destination else {
            return;
        };
        let encoded = encode_uri(&destination);
        for spelling in [destination, encoded] {
            replacements.set(spelling.clone(), url.to_string());
            if let Some(rest) = spelling.strip_prefix('/') {
                replacements.set(rest.to_string(), url.to_string());
            } else if !spelling.starts_with('.') {
                replacements.set(format!("./{spelling}"), url.to_string());
            }
        }
    };
    for (path, upload) in uploads.iter() {
        add(
            Some(markdown_media_output_path(
                context.root,
                &document.path,
                path,
            )),
            &upload.url,
        );
        for candidate in &media {
            add(
                media_output_path(context.root, candidate, path, Some(&document.path)),
                &upload.url,
            );
        }
    }
    replacements
}

/// Returns the rewritten file, or `None` when nothing in it refers to an
/// upload. Untouched files are never reserialized, which could reformat them.
fn rewrite_document(
    context: &PlanContext,
    document: &ContentDocument,
    open: &mut OpenDocument,
    uploads: &OrderedMap<CdnUpload>,
) -> Option<String> {
    let mut changed = false;
    let mut updates: Vec<(Vec<PathSegment>, String)> = Vec::new();
    for record in open.records() {
        visit_image_values(&document.entry.fields, record, &mut |field, path, value| {
            let candidates = local_candidates(context, document, field, &record.values, value);
            if let Some(upload) = candidates
                .iter()
                .find_map(|candidate| uploads.get(candidate))
            {
                updates.push((path.to_vec(), upload.url.clone()));
            }
        });
    }
    for (path, url) in &updates {
        open.set(path, url);
    }
    changed |= !updates.is_empty();
    if let OpenDocument::Markdown { parsed, records } = open {
        let values = records
            .first()
            .map(|record| record.values.clone())
            .unwrap_or_default();
        let replacements = body_replacements(context, document, &values, uploads);
        let (body, count) = rewrite_markdown_media_destinations(&parsed.body, &replacements);
        if count > 0 {
            parsed.body = body;
            changed = true;
        }
    }
    changed.then(|| open.serialize())
}

fn field_at_path<'a>(fields: &'a [Field], path: &[String]) -> Option<&'a Field> {
    let mut current = fields;
    let mut found = None;
    for segment in path {
        found = current.iter().find(|field| field.name == *segment);
        current = found
            .and_then(|field| field.fields.as_deref())
            .unwrap_or_default();
    }
    found
}

fn segments(path: &[String]) -> Vec<PathSegment> {
    path.iter()
        .map(|key| PathSegment::Key(key.clone()))
        .collect()
}

/// Points a library entry at its uploaded image. Empty dimension fields are
/// filled too, since the original file leaves the device with this publish.
fn rewrite_metadata(
    image: &LibraryImage,
    upload: &CdnUpload,
    inspection: &MediaInspection,
    source: &CdnSource,
    placeholder: Option<String>,
) -> Result<String, String> {
    let LibraryImage { asset, library, .. } = image;
    let format = data_document_format(&asset.metadata_path)
        .ok_or_else(|| format!("{}: unsupported metadata format.", asset.metadata_path))?;
    let mut parsed = parse_data_document(&image.previous, format);
    if let Some(error) = &parsed.error {
        return Err(format!("{}: {error}", asset.metadata_path));
    }
    set_data_value(
        &mut parsed,
        &segments(&library.image_field_path),
        &Value::String(upload.url.clone()),
        SetOptions::default(),
    );
    // Capture dates are only taken at import. Publishing fills what uploading
    // decides: the size, and the copies made for the CDN.
    let details = ImageDetails {
        capture_date: None,
        dimensions: inspection.dimensions,
        srcset: upload
            .derived
            .as_ref()
            .map(|derived| srcset_for(&source.public_url, &derived.sizes)),
        placeholder,
    };
    for update in image_detail_updates(library, &asset.metadata, &details, InitialFill::WhenEmpty) {
        set_data_value(
            &mut parsed,
            &segments(&update.path),
            &update.value,
            SetOptions::default(),
        );
    }
    if inspection.dimensions.is_none() {
        let fields = image_dimension_fields(library);
        let required = fields
            .iter()
            .flat_map(|fields| fields.width.iter().chain(&fields.height))
            .filter(|path| match value_at(&asset.metadata, &segments(path)) {
                None | Some(Value::Null) => true,
                Some(Value::String(text)) => text.is_empty(),
                Some(_) => false,
            })
            .any(|path| {
                field_at_path(&library.fields, path).and_then(|field| field.required) == Some(true)
            });
        if required {
            return Err(format!(
                "Posto couldn't read the dimensions of {}, which {} requires. Add its width and height, then publish again.",
                basename(&upload.path),
                library.collection
            ));
        }
    }
    Ok(serialize_data_document(&parsed))
}

/// Finds images something other than Posto's rewrites still refers to.
/// `ignored` are the listed files git ignores; when git can't say, pass none,
/// which only keeps more local copies.
fn still_referenced(
    listed: &[String],
    ignored: &HashSet<String>,
    uploads: &[CdnUpload],
    rewritten: &OrderedMap<String>,
) -> HashMap<String, String> {
    let contents: Vec<(&String, String)> = listed
        .iter()
        .filter(|path| !ignored.contains(*path))
        .map(|path| {
            let content = match rewritten.get(path) {
                Some(content) => content.clone(),
                None => posto_backend::fs::read_text_file(path.clone()).unwrap_or_default(),
            };
            (path, content)
        })
        .collect();
    let mut references = HashMap::new();
    for upload in uploads {
        let name = basename(&upload.path);
        let names = [name.clone(), encode_uri_component(&name)];
        if let Some((path, _)) = contents
            .iter()
            .find(|(_, content)| names.iter().any(|name| content.contains(name.as_str())))
        {
            references.insert(upload.path.clone(), (*path).clone());
        }
    }
    references
}

fn plan_context<'a>(root: &'a str, config: &'a PagesConfig) -> PlanContext<'a> {
    PlanContext {
        root,
        config,
        sources: config
            .cdn_sources
            .iter()
            .flatten()
            .map(|source| (source.name.clone(), source.clone()))
            .collect(),
        live_urls: HashSet::new(),
    }
}

/// Works out what publishing CDN-bound media would do. Reads images, content
/// and git state; changes nothing.
pub fn plan_cdn_publish(
    root: &str,
    config: &PagesConfig,
    groups: &[FileGroup],
    media: &dyn MediaIo,
) -> Result<CdnPublishPlan, String> {
    let mut context = plan_context(root, config);
    let mut plan = CdnPublishPlan::default();
    // Without a defined source, annotated images simply stay local.
    if context.sources.is_empty() {
        return Ok(plan);
    }
    plan.blockers = unreadable_binding_blockers(&context)?;

    let mut pending = OrderedMap::new();
    let library_images = collect_library_images(&mut context, &mut pending)?;
    plan.deletes = collect_deletes(&context)?;
    collect_media_source_images(&context, &mut pending)?;
    let documents = read_documents(&context, groups)?;
    collect_field_images(&context, &documents, &mut pending)?;

    let mut uploads: OrderedMap<CdnUpload> = OrderedMap::new();
    let mut inspections: HashMap<String, MediaInspection> = HashMap::new();
    for (_, image) in pending.iter() {
        let inspection = match media.inspect(&image.path) {
            Ok(inspection) => inspection,
            Err(error) => {
                plan.warnings.push(CdnPlanWarning::Unreadable {
                    path: image.path.clone(),
                    error,
                });
                continue;
            }
        };
        let source = &image.source;
        let key = cdn_object_key(
            source.prefix.as_deref(),
            &image.folder,
            &basename(&image.path),
            &inspection.sha256,
        );
        let sizes = derived_image_sizes(
            source.images.as_ref(),
            &key,
            &inspection.content_type,
            inspection.dimensions,
        );
        let derived = source
            .images
            .as_ref()
            .filter(|_| !sizes.is_empty())
            .map(|images| DerivedSizes {
                format: images.format,
                quality: images.quality,
                sizes,
            });
        uploads.set(
            image.path.clone(),
            CdnUpload {
                source_name: source.name.clone(),
                path: image.path.clone(),
                url: cdn_object_url(&source.public_url, &key),
                key,
                sha256: inspection.sha256.clone(),
                size: inspection.size,
                content_type: inspection.content_type.clone(),
                derived,
            },
        );
        inspections.insert(image.path.clone(), inspection);
    }
    if uploads.is_empty() {
        return Ok(plan);
    }

    // Placeholders are small but need each photo decoded, so they're made only
    // for libraries with a placeholder field. An unreadable image just has none.
    let mut placeholders: HashMap<String, Option<String>> = HashMap::new();
    for image in &library_images {
        let Some(path) = &image.asset.image_path else {
            continue;
        };
        if uses_placeholder(&image.library) && uploads.contains_key(path) {
            placeholders.insert(path.clone(), media.placeholder(path).ok());
        }
    }

    let mut rewritten: OrderedMap<String> = OrderedMap::new();
    let mut previous: HashMap<String, String> = HashMap::new();
    for image in &library_images {
        let Some(path) = &image.asset.image_path else {
            continue;
        };
        let (Some(upload), Some(inspection)) = (uploads.get(path), inspections.get(path)) else {
            continue;
        };
        let Some(source) = context.sources.get(&upload.source_name) else {
            continue;
        };
        let placeholder = placeholders.get(&upload.path).cloned().flatten();
        match rewrite_metadata(image, upload, inspection, source, placeholder) {
            Ok(content) => {
                rewritten.set(image.asset.metadata_path.clone(), content);
                previous.insert(image.asset.metadata_path.clone(), image.previous.clone());
            }
            Err(blocker) => plan.blockers.push(blocker),
        }
    }
    for document in &documents {
        let mut open = match open_document(document) {
            Ok(open) => open,
            Err(error) => {
                plan.blockers.push(format!("Could not read {error}"));
                continue;
            }
        };
        if let Some(content) = rewrite_document(&context, document, &mut open, &uploads) {
            rewritten.set(document.path.clone(), content);
            previous.insert(document.path.clone(), document.previous.clone());
        }
    }

    let mut upload_list: Vec<CdnUpload> = uploads.into_iter().map(|(_, upload)| upload).collect();
    upload_list.sort_by(|a, b| locale_compare(&a.key, &b.key));
    let listed: Vec<String> = posto_backend::fs::list_dir_files_optional(
        root.to_string(),
        REFERENCE_EXTENSIONS
            .iter()
            .map(|extension| extension.to_string())
            .collect(),
    )?
    .unwrap_or_default()
    .into_iter()
    .map(|file| file.path)
    .collect();
    // Ignored files, such as build caches, never reach the site.
    let ignored: HashSet<String> =
        posto_backend::git::ignored_paths(root.to_string(), listed.clone())
            .unwrap_or_default()
            .into_iter()
            .collect();
    let references = still_referenced(&listed, &ignored, &upload_list, &rewritten);
    for upload in &upload_list {
        if let Some(reference) = references.get(&upload.path) {
            plan.warnings.push(CdnPlanWarning::Referenced {
                path: upload.path.clone(),
                by: inside(root, reference).unwrap_or_else(|| reference.clone()),
            });
        } else if pending.get(&upload.path).is_some_and(|image| image.managed) {
            plan.removals.push(upload.path.clone());
        } else {
            plan.warnings.push(CdnPlanWarning::OutsideLibrary {
                path: upload.path.clone(),
            });
        }
    }
    plan.uploads = upload_list;
    plan.writes = rewritten
        .into_iter()
        .map(|(path, content)| CdnPlanWrite {
            previous: previous.get(&path).cloned().unwrap_or_default(),
            path,
            content,
        })
        .collect();
    Ok(plan)
}

/// Counts CDN work waiting for Publish without reading or hashing images, so
/// Publish can be offered when only a migration or a retried delete is pending.
/// Images used only by CDN-bound content fields are found when that content is
/// next published.
pub fn count_pending_cdn_media(root: &str, config: &PagesConfig) -> Result<usize, String> {
    let mut context = plan_context(root, config);
    if context.sources.is_empty() {
        return Ok(0);
    }
    let mut pending = OrderedMap::new();
    collect_library_images(&mut context, &mut pending)?;
    collect_media_source_images(&context, &mut pending)?;
    Ok(pending.len() + collect_deletes(&context)?.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_like_encode_uri() {
        assert_eq!(encode_uri("/a b/ü?x=1#y"), "/a%20b/%C3%BC?x=1#y");
        assert_eq!(encode_uri("[x]%"), "%5Bx%5D%25");
    }

    #[test]
    fn if_git_cant_say_whats_ignored_every_file_counts() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cache = dir.path().join("data-store.json");
        std::fs::write(&cache, r#"{"src":"./harbor.jpg"}"#).expect("write");
        let cache = cache.to_string_lossy().to_string();
        let upload = CdnUpload {
            source_name: "cdn".to_string(),
            path: "/site/src/data/photos/trips/harbor.jpg".to_string(),
            key: "images/trips/harbor-a1b2c3d4.jpg".to_string(),
            url: String::new(),
            sha256: String::new(),
            size: 0,
            content_type: String::new(),
            derived: None,
        };
        let listed = vec![cache.clone()];
        let found = still_referenced(
            &listed,
            &HashSet::new(),
            std::slice::from_ref(&upload),
            &OrderedMap::new(),
        );
        assert_eq!(found.get(&upload.path), Some(&cache));
        let ignored: HashSet<String> = listed.iter().cloned().collect();
        assert!(still_referenced(&listed, &ignored, &[upload], &OrderedMap::new()).is_empty());
    }
}
