//! Rewrites the references in a site's content when media moves, is renamed or
//! changes its alt text (`packages/editor/src/imageLibraryReferences.ts`).
//!
//! Every write is planned before anything on disk changes, so a file that
//! can't be parsed stops the operation instead of leaving a broken reference.

use super::mentions::decoded;
use super::ordered_map::OrderedMap;
use crate::editor_tabs::is_markdown;
use posto_core::frontmatter::{can_have_frontmatter, parse_file, serialize_file, SetOptions};
use posto_core::js::encode_uri_component;
use posto_core::media::sources::is_remote_media_url;
use posto_core::pagescms::config::{
    expand_media_entry, media_input_path, media_output_path, relative_media_path,
    resolve_media_for_value, resolve_relative_media_path,
};
use posto_core::project::data_document::{
    data_document_entries, data_entry_values, parse_data_document, serialize_data_document,
    set_data_value, DocumentFormat,
};
use posto_core::project::entry_ids::path_entry_id;
use posto_core::{
    ContentEntry, DataFormat, EntryType, Field, FileGroup, MediaEntry, MediaLibrary, PagesConfig,
    PathSegment,
};
use posto_richtext::markdown::media::media_output_path as markdown_media_output_path;
use regex::{Captures, Regex};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::sync::LazyLock;

/// JavaScript's `\s`, which differs from Rust's Unicode `\s` at U+0085 and
/// U+FEFF.
pub(crate) const JS_SPACE: &str = r"\t\n\x0B\x0C\r \u{A0}\u{1680}\u{2000}-\u{200A}\u{2028}\u{2029}\u{202F}\u{205F}\u{3000}\u{FEFF}";

/// An image-library entry that moves, is renamed or gets new alt text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageLibraryRelocation {
    pub old_entry_id: String,
    pub new_entry_id: String,
    pub old_image_path: String,
    pub new_image_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_alt: Option<String>,
}

/// One planned file write, with what it replaces so a failure can restore it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedWrite {
    pub path: String,
    pub previous: String,
    pub content: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageLibraryReferenceUpdatePlan {
    pub writes: Vec<PlannedWrite>,
    pub replacements: usize,
}

/// A file or folder that moved, as absolute paths.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaRelocation {
    pub from: String,
    pub to: String,
}

static IMAGE_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(src|image|img|imgsrc)$").expect("image name pattern"));

/// Whether a schema field can hold a media path that references should follow.
pub fn is_image_value_field(field: &Field) -> bool {
    field.kind == "image" || IMAGE_NAME.is_match(&field.name)
}

/// The content entry a file belongs to, by its path below `root`.
pub fn entry_for_path<'a>(
    config: &'a PagesConfig,
    root: &str,
    file_path: &str,
) -> Option<&'a ContentEntry> {
    let prefix = if root.ends_with('/') {
        root.to_string()
    } else {
        format!("{root}/")
    };
    let relative = file_path.strip_prefix(&prefix)?;
    config.content.iter().find(|entry| {
        if let Some(data_file) = &entry.data_file {
            relative == data_file.path
        } else if entry.kind == EntryType::File {
            relative == entry.path
        } else if let Some(remainder) = relative.strip_prefix(&format!("{}/", entry.path)) {
            entry.subfolders != Some(false) || !remainder.contains('/')
        } else {
            false
        }
    })
}

pub(crate) fn data_format(format: DataFormat) -> DocumentFormat {
    match format {
        DataFormat::Json => DocumentFormat::Json,
        DataFormat::Yaml => DocumentFormat::Yaml,
        DataFormat::Toml => DocumentFormat::Toml,
    }
}

/// The media source a library's own folder implies when nothing else claims
/// a stored path.
pub(crate) fn default_library_media(library: &MediaLibrary) -> MediaEntry {
    let base = library.base.strip_prefix("./").unwrap_or(&library.base);
    let input = base.trim_matches('/').to_string();
    MediaEntry {
        name: format!("library:{}", library.collection),
        output: format!("/{input}"),
        input,
        ..MediaEntry::default()
    }
}

/// `valueAt`: follows object keys and array indexes; anything else is absent.
pub(crate) fn value_at<'a>(
    values: &'a Map<String, Value>,
    path: &[PathSegment],
) -> Option<&'a Value> {
    let (first, rest) = path.split_first()?;
    let mut value = match first {
        PathSegment::Key(key) => values.get(key)?,
        PathSegment::Index(_) => return None,
    };
    for segment in rest {
        value = match (segment, value) {
            (PathSegment::Key(key), Value::Object(map)) => map.get(key)?,
            (PathSegment::Index(index), Value::Array(items)) => items.get(*index)?,
            // JavaScript reads `array["0"]` and `object[0]` too.
            (PathSegment::Key(key), Value::Array(items)) => {
                items.get(key.parse::<usize>().ok()?)?
            }
            (PathSegment::Index(index), Value::Object(map)) => map.get(&index.to_string())?,
            _ => return None,
        };
    }
    Some(value)
}

/// `doc.toJS() ?? {}` for a frontmatter document: anything but a mapping
/// reads as no values.
pub(crate) fn object_values(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

fn key(name: &str) -> PathSegment {
    PathSegment::Key(name.to_string())
}

fn with(path: &[PathSegment], segment: PathSegment) -> Vec<PathSegment> {
    let mut next = path.to_vec();
    next.push(segment);
    next
}

/// Calls back for each string a field tree holds, with the field and its path
/// from the document root. `body` is the Markdown body, not a value.
pub(crate) fn visit_string_values(
    fields: &[Field],
    values: &Map<String, Value>,
    base_path: &[PathSegment],
    visitor: &mut dyn FnMut(&Field, &[PathSegment], &str),
) {
    fn visit(
        field: &Field,
        path: Vec<PathSegment>,
        list_item: bool,
        values: &Map<String, Value>,
        base_len: usize,
        visitor: &mut dyn FnMut(&Field, &[PathSegment], &str),
    ) {
        let value = value_at(values, &path[base_len..]);
        if field.is_list() && !list_item {
            if let Some(Value::Array(items)) = value {
                for index in 0..items.len() {
                    visit(
                        field,
                        with(&path, PathSegment::Index(index)),
                        true,
                        values,
                        base_len,
                        visitor,
                    );
                }
            }
            return;
        }
        if let Some(children) = field
            .fields
            .as_ref()
            .filter(|children| !children.is_empty())
        {
            for child in children {
                visit(
                    child,
                    with(&path, key(&child.name)),
                    false,
                    values,
                    base_len,
                    visitor,
                );
            }
            return;
        }
        if let Some(Value::String(text)) = value {
            visitor(field, &path, text);
        }
    }
    for field in fields.iter().filter(|field| field.name != "body") {
        visit(
            field,
            with(base_path, key(&field.name)),
            false,
            values,
            base_path.len(),
            visitor,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn output_replacement(
    current: &str,
    field: &Field,
    entry: &ContentEntry,
    values: &Map<String, Value>,
    root: &str,
    config: &PagesConfig,
    library: &MediaLibrary,
    relocations: &[ImageLibraryRelocation],
    document_path: &str,
) -> Option<String> {
    let media = resolve_media_for_value(config, field, current, Some(entry), values)
        .unwrap_or_else(|| default_library_media(library));
    let by_source = || {
        let old_absolute = media_input_path(root, &media, current, None)?;
        let relocation = relocations
            .iter()
            .find(|candidate| candidate.old_image_path == old_absolute)?;
        media_output_path(root, &media, &relocation.new_image_path, None)
    };
    // As Astro's own `image()` has it, by a path from the document.
    by_source().or_else(|| relocated_address(document_path, current, image_moves(relocations)))
}

/// The images that have another path now, by the old one and the new.
fn image_moves(relocations: &[ImageLibraryRelocation]) -> impl Iterator<Item = (&str, &str)> {
    relocations
        .iter()
        .map(|moved| (&*moved.old_image_path, &*moved.new_image_path))
        .filter(|(from, to)| from != to)
}

/// Adds the changes to values no image field has that are a path, from the
/// document or an alias, to an image that moved.
fn add_path_updates(
    document_path: &str,
    values: &Value,
    relocations: &[ImageLibraryRelocation],
    updates: &mut Vec<FieldUpdate>,
) {
    let by_field = updates.len();
    visit_strings(values, &mut Vec::new(), &mut |path, text| {
        let known = updates[..by_field].iter().any(|update| update.path == path);
        if known || !text.starts_with(['.', '@', '~', '#']) {
            return;
        }
        if let Some(value) = relocated_address(document_path, text, image_moves(relocations)) {
            updates.push(FieldUpdate {
                path: path.to_vec(),
                value,
            });
        }
    });
}

struct FieldUpdate {
    path: Vec<PathSegment>,
    value: String,
}

#[allow(clippy::too_many_arguments)]
fn field_updates(
    fields: &[Field],
    values: &Map<String, Value>,
    base_path: &[PathSegment],
    entry: &ContentEntry,
    root: &str,
    config: &PagesConfig,
    library: &MediaLibrary,
    relocations: &[ImageLibraryRelocation],
    document_path: &str,
) -> Vec<FieldUpdate> {
    // Later relocations of one entry ID win, as in `new Map(pairs)`.
    let entry_ids: OrderedMap<&str> = relocations
        .iter()
        .map(|item| (item.old_entry_id.clone(), item.new_entry_id.as_str()))
        .collect();
    let mut updates = Vec::new();
    visit_string_values(fields, values, base_path, &mut |field, path, value| {
        let references_library = field.kind == "reference"
            && field
                .options
                .as_ref()
                .and_then(|options| options.get("collection"))
                .and_then(Value::as_str)
                == Some(library.collection.as_str());
        if references_library {
            if let Some(replacement) = entry_ids.get(value).filter(|next| **next != value) {
                updates.push(FieldUpdate {
                    path: path.to_vec(),
                    value: replacement.to_string(),
                });
            }
            return;
        }
        if is_image_value_field(field) {
            let replacement = output_replacement(
                value,
                field,
                entry,
                values,
                root,
                config,
                library,
                relocations,
                document_path,
            );
            if let Some(replacement) = replacement.filter(|next| next != value) {
                updates.push(FieldUpdate {
                    path: path.to_vec(),
                    value: replacement,
                });
            }
        }
    });
    updates
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ImageReplacement {
    destination: String,
    alt: Option<String>,
}

#[allow(clippy::too_many_arguments)]
fn markdown_output_map(
    document_path: &str,
    entry: &ContentEntry,
    values: &Map<String, Value>,
    root: &str,
    config: &PagesConfig,
    library: &MediaLibrary,
    relocations: &[ImageLibraryRelocation],
    include_alt: bool,
) -> OrderedMap<ImageReplacement> {
    let library_media = default_library_media(library);
    let candidates: Vec<MediaEntry> = entry
        .media
        .iter()
        .chain(&config.media)
        .chain(std::iter::once(&library_media))
        .filter_map(|media| expand_media_entry(media, values))
        .collect();
    let mut result = OrderedMap::new();
    for relocation in relocations {
        let alt = relocation.new_alt.clone().filter(|_| include_alt);
        // A published image is referenced by its URL in every document.
        if is_remote_media_url(&relocation.old_image_path) {
            if alt.is_some() {
                result.set(
                    relocation.old_image_path.clone(),
                    ImageReplacement {
                        destination: relocation.new_image_path.clone(),
                        alt,
                    },
                );
            }
            continue;
        }
        let old_output =
            markdown_media_output_path(root, document_path, &relocation.old_image_path);
        let new_output =
            markdown_media_output_path(root, document_path, &relocation.new_image_path);
        if old_output != new_output || alt.is_some() {
            result.set(
                old_output,
                ImageReplacement {
                    destination: new_output,
                    alt,
                },
            );
        }
    }
    for media in &candidates {
        for relocation in relocations {
            let old_output = media_output_path(root, media, &relocation.old_image_path, None);
            let new_output = media_output_path(root, media, &relocation.new_image_path, None);
            let alt = relocation.new_alt.clone().filter(|_| include_alt);
            let (Some(old_output), Some(new_output)) = (old_output, new_output) else {
                continue;
            };
            if old_output.is_empty() || new_output.is_empty() {
                continue;
            }
            if old_output == new_output && alt.is_none() {
                continue;
            }
            result.set(
                old_output.clone(),
                ImageReplacement {
                    destination: new_output.clone(),
                    alt: alt.clone(),
                },
            );
            result.set(
                old_output
                    .strip_prefix('/')
                    .unwrap_or(&old_output)
                    .to_string(),
                ImageReplacement {
                    destination: new_output
                        .strip_prefix('/')
                        .unwrap_or(&new_output)
                        .to_string(),
                    alt,
                },
            );
        }
    }
    result
}

fn replacement_for_destination<'a, T>(
    destination: &str,
    replacements: &'a OrderedMap<T>,
) -> Option<(&'a T, String)> {
    for (old_path, replacement) in replacements.iter() {
        if destination == old_path {
            return Some((replacement, String::new()));
        }
        if let Some(rest) = destination.strip_prefix(old_path) {
            if rest.starts_with('?') || rest.starts_with('#') {
                return Some((replacement, rest.to_string()));
            }
        }
    }
    None
}

fn escape_markdown_image_alt(alt: &str) -> String {
    let flattened = alt.replace("\r\n", " ").replace('\n', " ");
    let mut escaped = String::with_capacity(flattened.len());
    for character in flattened.chars() {
        if matches!(character, '\\' | '[' | ']') {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}

/// Whether a line opens or closes a fenced code block, and with which marker.
static FENCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"^[{JS_SPACE}]*(`{{3,}}|~{{3,}})")).expect("fence pattern")
});

/// The tail of `![alt](` or `[label](` through the destination. `\\.` is any
/// character but a line terminator, as JavaScript's `.` is.
const DESTINATION: &str =
    r"\]\((?P<prefix_space>[SPACE]*)(?P<open><)?(?P<destination>[^SPACE)>]+)(?P<close>>)?";
const LABEL: &str = r"(?P<label>(?:\\[^\n\r\u{2028}\u{2029}]|[^\]\\\n])*)";

static IMAGE: LazyLock<Regex> = LazyLock::new(|| {
    let pattern = format!(r"!\[{LABEL}{}", DESTINATION.replace("SPACE", JS_SPACE));
    Regex::new(&pattern).expect("image pattern")
});

static LINK: LazyLock<Regex> = LazyLock::new(|| {
    let pattern = format!(r"\[{LABEL}{}", DESTINATION.replace("SPACE", JS_SPACE));
    Regex::new(&pattern).expect("link pattern")
});

/// `src="…"`/`href='…'` in HTML and MDX, and any other quoted text that starts
/// as an address does: a component's prop, or what an MDX file imports.
/// JavaScript matches the closing quote with a backreference, which the regex
/// crate lacks, so each quote has its own branch.
static QUOTED_ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r#"(?i)(?P<prefix>(?-u:\b)(?:src|href)[{JS_SPACE}]*=[{JS_SPACE}]*)(?:"(?P<double>[^"'\n]+)"|'(?P<single>[^"'\n]+)')|"(?P<other_double>[./@~#][^"'\n]*)"|'(?P<other_single>[./@~#][^"'\n]*)'"#
    ))
    .expect("quoted address pattern")
});

/// Runs `rewrite` over every line outside fenced code, keeping line endings.
fn outside_fences(body: &str, mut rewrite: impl FnMut(&str) -> String) -> String {
    let mut fenced_by: Option<char> = None;
    let mut content = String::with_capacity(body.len());
    for line in body.split_inclusive('\n') {
        if let Some(fence) = FENCE.captures(line) {
            let marker = fence[1].chars().next().unwrap_or('`');
            if fenced_by == Some(marker) {
                fenced_by = None;
            } else if fenced_by.is_none() {
                fenced_by = Some(marker);
            }
            content.push_str(line);
            continue;
        }
        if fenced_by.is_some() {
            content.push_str(line);
        } else {
            content.push_str(&rewrite(line));
        }
    }
    content
}

fn group<'a>(captures: &'a Captures, name: &str) -> &'a str {
    captures.name(name).map_or("", |found| found.as_str())
}

fn rewrite_markdown_images(
    body: &str,
    replacements: &OrderedMap<ImageReplacement>,
) -> (String, usize) {
    let mut count = 0;
    let content = outside_fences(body, |line| {
        IMAGE
            .replace_all(line, |captures: &Captures| {
                let whole = &captures[0];
                let current_alt = group(captures, "label");
                let destination = group(captures, "destination");
                let Some((replacement, suffix)) =
                    replacement_for_destination(destination, replacements)
                else {
                    return whole.to_string();
                };
                let next_destination = format!("{}{suffix}", replacement.destination);
                let next_alt = match &replacement.alt {
                    None => current_alt.to_string(),
                    Some(alt) => escape_markdown_image_alt(alt),
                };
                if next_destination == destination && next_alt == current_alt {
                    return whole.to_string();
                }
                count += 1;
                format!(
                    "![{next_alt}]({}{}{next_destination}{}",
                    group(captures, "prefix_space"),
                    group(captures, "open"),
                    group(captures, "close"),
                )
            })
            .into_owned()
    });
    (content, count)
}

/// Rewrites ordinary inline Markdown image destinations while deliberately
/// leaving fenced examples untouched. The document's surrounding formatting is
/// preserved because only the destination token is replaced.
pub fn rewrite_markdown_image_destinations(
    body: &str,
    replacements: &OrderedMap<String>,
) -> (String, usize) {
    let replacements: OrderedMap<ImageReplacement> = replacements
        .iter()
        .map(|(old, destination)| {
            (
                old.to_string(),
                ImageReplacement {
                    destination: destination.clone(),
                    alt: None,
                },
            )
        })
        .collect();
    rewrite_markdown_images(body, &replacements)
}

/// Rewrites public-media destinations in Markdown images, ordinary Markdown
/// links, and quoted addresses as in HTML/MDX `src`/`href` attributes, while
/// leaving fenced examples untouched.
pub fn rewrite_markdown_media_destinations(
    body: &str,
    replacements: &OrderedMap<String>,
) -> (String, usize) {
    let (images, count) = rewrite_markdown_image_destinations(body, replacements);
    let (content, others) = rewrite_links_and_addresses(&images, &|destination| {
        let (replacement, suffix) = replacement_for_destination(destination, replacements)?;
        Some(format!("{replacement}{suffix}"))
    });
    (content, count + others)
}

/// Rewrites what isn't a Markdown image: links and quoted addresses, to what
/// `moved` has for them.
fn rewrite_links_and_addresses(
    body: &str,
    moved: &dyn Fn(&str) -> Option<String>,
) -> (String, usize) {
    let mut count = 0;
    let content = outside_fences(body, |line| {
        let links = LINK.replace_all(line, |captures: &Captures| {
            let whole = captures.get(0).expect("whole match");
            // Images are rewritten by themselves.
            if whole.start() > 0 && line.as_bytes()[whole.start() - 1] == b'!' {
                return whole.as_str().to_string();
            }
            let Some(next) = moved(group(captures, "destination")) else {
                return whole.as_str().to_string();
            };
            count += 1;
            format!(
                "[{}]({}{}{next}{}",
                group(captures, "label"),
                group(captures, "prefix_space"),
                group(captures, "open"),
                group(captures, "close"),
            )
        });
        QUOTED_ADDRESS
            .replace_all(&links, |captures: &Captures| {
                let double = captures
                    .name("double")
                    .or_else(|| captures.name("other_double"));
                let single = captures
                    .name("single")
                    .or_else(|| captures.name("other_single"));
                let quote = if double.is_some() { '"' } else { '\'' };
                let destination = double.or(single).map_or("", |found| found.as_str());
                let Some(next) = moved(destination) else {
                    return captures[0].to_string();
                };
                count += 1;
                format!("{}{quote}{next}{quote}", group(captures, "prefix"))
            })
            .into_owned()
    });
    (content, count)
}

/// Splits what follows a path in an address from it: a query or fragment.
fn split_suffix(address: &str) -> (&str, &str) {
    address.split_at(address.find(['?', '#']).unwrap_or(address.len()))
}

/// The new address of a moved file that a document refers to by a path from
/// itself, or through an alias of a folder (`@/media/a.png`), spelled alike.
fn relocated_address<'a>(
    document_path: &str,
    address: &str,
    mut relocations: impl Iterator<Item = (&'a str, &'a str)>,
) -> Option<String> {
    let (path, suffix) = match address.strip_prefix('#') {
        Some(rest) => {
            let (_, suffix) = split_suffix(rest);
            address.split_at(address.len() - suffix.len())
        }
        None => split_suffix(address),
    };
    if path.starts_with(['@', '~', '#']) {
        let (alias, rest) = path.split_once('/')?;
        // A bare name could be any folder's.
        if !rest.contains('/') {
            return None;
        }
        return relocations.find_map(|(from, to)| {
            let folder = from.strip_suffix(rest).filter(|root| root.ends_with('/'))?;
            let inside = to.strip_prefix(folder)?;
            Some(format!("{alias}/{inside}{suffix}"))
        });
    }
    let absolute = resolve_relative_media_path(document_path, path)?;
    let (_, to) = relocations.find(|(from, _)| *from == absolute)?;
    let mut next = relative_media_path(document_path, to);
    if path.contains('%') {
        let parts: Vec<_> = next.split('/').map(encode_uri_component).collect();
        next = parts.join("/");
    }
    if path.starts_with("./") && !next.starts_with("../") {
        next.insert_str(0, "./");
    }
    Some(format!("{next}{suffix}"))
}

/// The strings anywhere in a value, with their paths.
fn visit_strings(
    value: &Value,
    path: &mut Vec<PathSegment>,
    visitor: &mut dyn FnMut(&[PathSegment], &str),
) {
    match value {
        Value::String(text) => visitor(path, text),
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                path.push(PathSegment::Index(index));
                visit_strings(item, path, visitor);
                path.pop();
            }
        }
        Value::Object(map) => {
            for (name, item) in map {
                path.push(key(name));
                visit_strings(item, path, visitor);
                path.pop();
            }
        }
        _ => {}
    }
}

/// What a moved file is called in a site's content.
struct FileMoves<'a> {
    root: &'a str,
    config: &'a PagesConfig,
    /// Old addresses and their new ones, as Markdown has them.
    replacements: OrderedMap<String>,
    relocations: &'a [MediaRelocation],
}

impl FileMoves<'_> {
    fn moved_to(&self, path: &str) -> Option<&str> {
        let moved = self.relocations.iter().find(|moved| moved.from == path)?;
        Some(&moved.to)
    }

    /// An image field's value, by the media source it's from.
    fn image_value(
        &self,
        field: &Field,
        value: &str,
        entry: &ContentEntry,
        values: &Map<String, Value>,
        document_path: &str,
    ) -> Option<String> {
        let media = resolve_media_for_value(self.config, field, value, Some(entry), values)?;
        let document = Some(document_path);
        let from = media_input_path(self.root, &media, value, document)?;
        let next = media_output_path(self.root, &media, self.moved_to(&from)?, document)?;
        // Written without the slash, it stays so.
        Some(match value.starts_with('/') {
            true => next,
            false => next.strip_prefix('/').unwrap_or(&next).to_string(),
        })
    }

    /// The changes to an entry's image fields.
    fn field_updates(
        &self,
        entry: &ContentEntry,
        values: &Map<String, Value>,
        base_path: &[PathSegment],
        document_path: &str,
    ) -> Vec<FieldUpdate> {
        let mut updates = Vec::new();
        visit_string_values(
            &entry.fields,
            values,
            base_path,
            &mut |field, path, value| {
                let next = is_image_value_field(field)
                    .then(|| self.image_value(field, value, entry, values, document_path))
                    .flatten();
                if let Some(value) = next.filter(|next| next != value) {
                    updates.push(FieldUpdate {
                        path: path.to_vec(),
                        value,
                    });
                }
            },
        );
        updates
    }

    /// Adds the changes wherever else in a document's values a moved file's
    /// address is, by itself or in Markdown.
    fn add_text_updates(&self, values: &Value, updates: &mut Vec<FieldUpdate>) {
        let by_field = updates.len();
        visit_strings(values, &mut Vec::new(), &mut |path, text| {
            if updates[..by_field].iter().any(|update| update.path == path) {
                return;
            }
            let whole = text
                .starts_with('/')
                .then(|| replacement_for_destination(text, &self.replacements))
                .flatten()
                .map(|(next, suffix)| format!("{next}{suffix}"));
            let next = whole.or_else(|| {
                let (next, count) = rewrite_markdown_media_destinations(text, &self.replacements);
                (count > 0).then_some(next)
            });
            if let Some(value) = next {
                updates.push(FieldUpdate {
                    path: path.to_vec(),
                    value,
                });
            }
        });
    }
}

/// Every file the groups list, once each, in order.
pub(crate) fn group_paths(groups: &[FileGroup]) -> Vec<String> {
    let mut seen = HashSet::new();
    groups
        .iter()
        .flat_map(|group| &group.files)
        .filter(|file| seen.insert(file.path.clone()))
        .map(|file| file.path.clone())
        .collect()
}

fn has_extension(path: &str, extensions: &[&str]) -> bool {
    let lower = path.to_lowercase();
    extensions
        .iter()
        .any(|extension| lower.ends_with(&format!(".{extension}")))
}

/// Plans path-only media rewrites in the Markdown of `.md` and `.mdx` files.
/// Filesystem relocations are resolved per document so non-public relative
/// paths remain correct at every nesting depth. `root` is needed only with
/// `relocations`.
pub fn plan_markdown_media_reference_updates(
    groups: &[FileGroup],
    replacements: &OrderedMap<String>,
    root: Option<&str>,
    relocations: &[MediaRelocation],
) -> Result<ImageLibraryReferenceUpdatePlan, String> {
    plan_media_updates(groups, replacements, root, relocations, None)
}

/// Plans the same, and the rewrites in frontmatter and data files.
pub fn plan_file_media_reference_updates(
    root: &str,
    config: &PagesConfig,
    groups: &[FileGroup],
    replacements: &OrderedMap<String>,
    relocations: &[MediaRelocation],
) -> Result<ImageLibraryReferenceUpdatePlan, String> {
    plan_media_updates(groups, replacements, Some(root), relocations, Some(config))
}

/// Whether text names one of the files, wherever it says they are. A file
/// that can't be parsed only stands in the way of a move then.
fn mentions_file<'a>(text: &str, mut paths: impl Iterator<Item = &'a str>) -> bool {
    let text = decoded(text);
    paths.any(|path| {
        let path = decoded(path);
        text.contains(path.rsplit('/').next().unwrap_or(&path))
    })
}

fn plan_media_updates(
    groups: &[FileGroup],
    replacements: &OrderedMap<String>,
    root: Option<&str>,
    relocations: &[MediaRelocation],
    config: Option<&PagesConfig>,
) -> Result<ImageLibraryReferenceUpdatePlan, String> {
    let root = root.filter(|root| !root.is_empty());
    let values = config.zip(root).map(|(config, root)| FileMoves {
        root,
        config,
        replacements: replacements.clone(),
        relocations,
    });
    let mut plan = ImageLibraryReferenceUpdatePlan::default();
    for path in group_paths(groups) {
        let entry = values
            .as_ref()
            .and_then(|moves| entry_for_path(moves.config, moves.root, &path));
        let data_file = entry.and_then(|entry| entry.data_file.as_ref());
        let markdown = has_extension(&path, &["md", "mdx"]);
        // Other text files are rewritten only where a schema names their fields.
        if data_file.is_none() && !markdown && !(entry.is_some() && can_have_frontmatter(&path)) {
            continue;
        }
        let previous = posto_backend::fs::read_text_file(path.clone())?;
        let failed = |error: &str| format!("Could not update media references in {path}: {error}");
        if let Some((data_file, moves)) = data_file.zip(values.as_ref()) {
            let mut parsed = parse_data_document(&previous, data_format(data_file.format));
            if let Some(error) = &parsed.error {
                return Err(failed(error));
            }
            let mut updates = Vec::new();
            for locator in data_document_entries(&parsed) {
                let values = data_entry_values(&parsed, &locator);
                if let Some((entry, values)) = entry.zip(values) {
                    updates.extend(moves.field_updates(entry, &values, &locator.path, &path));
                }
            }
            if let Some(values) = parsed.current_value() {
                moves.add_text_updates(&values, &mut updates);
            }
            let count = updates.len();
            for update in updates {
                let value = Value::String(update.value);
                set_data_value(&mut parsed, &update.path, &value, SetOptions::default());
            }
            if count > 0 {
                plan.writes.push(PlannedWrite {
                    content: serialize_data_document(&parsed),
                    path,
                    previous,
                });
                plan.replacements += count;
            }
            continue;
        }
        let mut parsed = parse_file(&previous);
        if let Some(error) = parsed.error.as_ref().filter(|error| error.is_broken()) {
            let moved = relocations.iter().map(|moved| moved.from.as_str());
            if mentions_file(
                &previous,
                replacements.iter().map(|(from, _)| from).chain(moved),
            ) {
                return Err(failed(&error.to_string()));
            }
            continue;
        }
        let mut path_replacements = replacements.clone();
        if let Some(root) = root {
            for relocation in relocations {
                let from = markdown_media_output_path(root, &path, &relocation.from);
                let to = markdown_media_output_path(root, &path, &relocation.to);
                if from != to {
                    path_replacements.set(from, to);
                }
            }
        }
        let (body, mut count) = if markdown {
            rewrite_markdown_media_destinations(&parsed.body, &path_replacements)
        } else {
            (parsed.body.clone(), 0)
        };
        if let Some(moves) = &values {
            let values = object_values(parsed.doc.to_value());
            let mut updates = entry.map_or_else(Vec::new, |entry| {
                moves.field_updates(entry, &values, &[], &path)
            });
            moves.add_text_updates(&Value::Object(values), &mut updates);
            count += updates.len();
            for update in updates {
                let value = Value::String(update.value);
                parsed.doc.set(&update.path, &value, SetOptions::default());
            }
        }
        if count == 0 {
            continue;
        }
        parsed.body = body;
        plan.writes.push(PlannedWrite {
            content: serialize_file(&parsed),
            path,
            previous,
        });
        plan.replacements += count;
    }
    Ok(plan)
}

/// Builds all content writes before the filesystem move starts. Parse errors
/// abort the operation rather than allowing an untracked broken reference.
pub fn plan_image_library_reference_updates(
    root: &str,
    config: &PagesConfig,
    groups: &[FileGroup],
    library: &MediaLibrary,
    relocations: &[ImageLibraryRelocation],
) -> Result<ImageLibraryReferenceUpdatePlan, String> {
    let mut plan = ImageLibraryReferenceUpdatePlan::default();
    let library_root = format!("{root}/{}/", library.base);
    // An entry that moves takes its image along, so what it says of that stays
    // true. Writing it here would bring it back where it was.
    let moves_itself = |path: &str| {
        let id = path
            .strip_prefix(&library_root)
            .map(|path| path_entry_id(path, None));
        id.is_some_and(|id| {
            relocations.iter().any(|moved| {
                moved.old_entry_id == id && moved.old_image_path != moved.new_image_path
            })
        })
    };
    for path in group_paths(groups) {
        let Some(entry) = entry_for_path(config, root, &path).filter(|_| !moves_itself(&path))
        else {
            continue;
        };
        // Read before the extension check, as the TypeScript does, so an
        // unreadable file stops the plan either way.
        let previous = posto_backend::fs::read_text_file(path.clone())?;
        if entry.data_file.is_none() && !can_have_frontmatter(&path) {
            continue;
        }
        let (content, replacements) =
            rewrite_entry_references(root, config, library, relocations, entry, &path, &previous)?;
        plan.replacements += replacements;
        if content != previous {
            plan.writes.push(PlannedWrite {
                path,
                previous,
                content,
            });
        }
    }
    Ok(plan)
}

fn rewrite_entry_references(
    root: &str,
    config: &PagesConfig,
    library: &MediaLibrary,
    relocations: &[ImageLibraryRelocation],
    entry: &ContentEntry,
    path: &str,
    previous: &str,
) -> Result<(String, usize), String> {
    let mut replacements = 0;
    if let Some(data_file) = &entry.data_file {
        let mut parsed = parse_data_document(previous, data_format(data_file.format));
        if let Some(error) = &parsed.error {
            return Err(format!("Could not update references in {path}: {error}"));
        }
        let mut updates = Vec::new();
        for locator in data_document_entries(&parsed) {
            let Some(values) = data_entry_values(&parsed, &locator) else {
                continue;
            };
            updates.extend(field_updates(
                &entry.fields,
                &values,
                &locator.path,
                entry,
                root,
                config,
                library,
                relocations,
                path,
            ));
        }
        if let Some(values) = parsed.current_value() {
            add_path_updates(path, &values, relocations, &mut updates);
        }
        for update in &updates {
            set_data_value(
                &mut parsed,
                &update.path,
                &Value::String(update.value.clone()),
                SetOptions::default(),
            );
        }
        replacements += updates.len();
        return Ok((serialize_data_document(&parsed), replacements));
    }
    let mut parsed = parse_file(previous);
    if let Some(error) = parsed.error.as_ref().filter(|error| error.is_broken()) {
        return Err(format!("Could not update references in {path}: {error}"));
    }
    let values = object_values(parsed.doc.to_value());
    let mut updates = field_updates(
        &entry.fields,
        &values,
        &[],
        entry,
        root,
        config,
        library,
        relocations,
        path,
    );
    add_path_updates(
        path,
        &Value::Object(values.clone()),
        relocations,
        &mut updates,
    );
    for update in &updates {
        parsed.doc.set(
            &update.path,
            &Value::String(update.value.clone()),
            SetOptions::default(),
        );
    }
    replacements += updates.len();
    if !is_markdown(path) {
        return Ok((serialize_file(&parsed), replacements));
    }
    let output_map = markdown_output_map(
        path,
        entry,
        &values,
        root,
        config,
        library,
        relocations,
        has_extension(path, &["md", "mdx"]),
    );
    let (body, images) = rewrite_markdown_images(&parsed.body, &output_map);
    let (body, others) = rewrite_links_and_addresses(&body, &|address| {
        if let Some((next, suffix)) = replacement_for_destination(address, &output_map) {
            let next = format!("{}{suffix}", next.destination);
            return (next != address).then_some(next);
        }
        relocated_address(path, address, image_moves(relocations))
    });
    parsed.body = body;
    replacements += images + others;
    Ok((serialize_file(&parsed), replacements))
}

/// Applies preplanned writes and restores earlier files if a later write fails.
pub fn apply_image_library_reference_updates(
    plan: &ImageLibraryReferenceUpdatePlan,
) -> Result<(), String> {
    for (index, write) in plan.writes.iter().enumerate() {
        if let Err(error) =
            posto_backend::fs::write_text_file(write.path.clone(), write.content.clone())
        {
            for done in &plan.writes[..index] {
                let _ =
                    posto_backend::fs::write_text_file(done.path.clone(), done.previous.clone());
            }
            return Err(error);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&str, &str)]) -> OrderedMap<String> {
        pairs
            .iter()
            .map(|(old, new)| (old.to_string(), new.to_string()))
            .collect()
    }

    #[test]
    fn does_not_rewrite_markdown_examples_in_fenced_code() {
        let (content, count) = rewrite_markdown_image_destinations(
            "![live](/old.jpg)\n```md\n![example](/old.jpg)\n```\n",
            &map(&[("/old.jpg", "/new.jpg")]),
        );
        assert_eq!(count, 1);
        assert_eq!(
            content,
            "![live](/new.jpg)\n```md\n![example](/old.jpg)\n```\n"
        );
    }

    #[test]
    fn rewrites_links_and_source_attributes_without_touching_fenced_examples() {
        let (content, count) = rewrite_markdown_media_destinations(
            "[file](/old.pdf)\n<video src=\"/old.pdf\"></video>\n```md\n[file](/old.pdf)\n```\n",
            &map(&[("/old.pdf", "/new.pdf")]),
        );
        assert_eq!(count, 2);
        assert_eq!(
            content,
            "[file](/new.pdf)\n<video src=\"/new.pdf\"></video>\n```md\n[file](/old.pdf)\n```\n"
        );
    }

    #[test]
    fn keeps_query_strings_angle_brackets_and_single_quotes() {
        let (content, count) = rewrite_markdown_media_destinations(
            "![a](  </old.jpg?w=2>)\n<img SRC='/old.jpg#x'>\n",
            &map(&[("/old.jpg", "/new.jpg")]),
        );
        assert_eq!(count, 2);
        assert_eq!(content, "![a](  </new.jpg?w=2>)\n<img SRC='/new.jpg#x'>\n");
    }

    #[test]
    fn escapes_alt_text() {
        assert_eq!(escape_markdown_image_alt("a [b]\r\nc\\"), "a \\[b\\] c\\\\");
    }

    #[test]
    fn finds_the_entry_that_owns_a_path() {
        let config: PagesConfig = serde_json::from_value(serde_json::json!({
            "media": [],
            "content": [
                { "name": "data", "type": "collection", "path": "src/data/team.json",
                  "dataFile": { "path": "src/data/team.json", "format": "json" }, "fields": [] },
                { "name": "about", "type": "file", "path": "src/about.md", "fields": [] },
                { "name": "flat", "type": "collection", "path": "flat", "subfolders": false, "fields": [] },
                { "name": "posts", "type": "collection", "path": "posts", "fields": [] }
            ]
        }))
        .expect("config");
        let name =
            |path: &str| entry_for_path(&config, "/site", path).map(|entry| entry.name.clone());
        assert_eq!(name("/site/src/data/team.json").as_deref(), Some("data"));
        assert_eq!(name("/site/src/about.md").as_deref(), Some("about"));
        assert_eq!(name("/site/flat/a.md").as_deref(), Some("flat"));
        assert_eq!(name("/site/flat/nested/a.md"), None);
        assert_eq!(name("/site/posts/nested/a.md").as_deref(), Some("posts"));
        assert_eq!(name("/other/posts/a.md"), None);
    }
}
