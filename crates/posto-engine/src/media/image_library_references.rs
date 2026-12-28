//! Rewrites the references in a site's content when media moves, is renamed or
//! changes its alt text.
//!
//! Every write is planned before anything on disk changes. What mentions the
//! media in a way that can't be followed is part of the plan too, so the user
//! can be told before.

use super::addresses::{is_prose, Found, Moves, Rewritten, Syntax};
use super::mentions::has_value;
use super::ordered_map::OrderedMap;
use super::site_text::{list_site, SiteText};
use crate::current_file::FileChanges;
use crate::data_entries::replace_document;
use crate::editor_tabs::is_markdown;
use crate::redirects::{Follow, HostFile};
use posto_backend::save::{format_all, save_text_file, SaveOutcome};
use posto_core::frontmatter::{parse_file, serialize_file, SetOptions};
use posto_core::js::decode_uri_component;
use posto_core::media::paths::{composed, resolve_media_for_value, resolve_relative_media_path};
use posto_core::media::sources::is_remote_media_url;
use posto_core::project::data_document::{
    collection_entries, data_document_format, data_entry_values, parse_data_document,
    serialize_data_document, set_data_value, DocumentFormat,
};
use posto_core::project::entry_ids::{EntryFile, EntryIdSource};
use posto_core::project::layout::encode_path;
use posto_core::schema::matching::{can_have_fields, image_library_of, match_entry};
use posto_core::schema::{field_applies, misfits, misfits_one};
use posto_core::{DataFormat, Field, FileGroup, MediaEntry, MediaLibrary, PathSegment, SiteConfig};
use regex::{Captures, Regex};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::ops::Range;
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
#[serde(rename_all = "camelCase")]
pub struct ImageLibraryReferenceUpdatePlan {
    pub writes: Vec<PlannedWrite>,
    pub replacements: usize,
    /// Files, relative to the site, that seem to mention the media and stay as
    /// they are.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_behind: Vec<String>,
}

/// A file or folder that moved, as absolute paths.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaRelocation {
    pub from: String,
    pub to: String,
}

/// What to do about files that mention media and can't be updated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeftBehind {
    /// Change nothing, and say which they are.
    Ask,
    /// The user knows.
    Leave,
}

/// What became of a change to media.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MediaOutcome {
    Done {
        plan: ImageLibraryReferenceUpdatePlan,
        /// Files and folders, by their old and new paths.
        moved: Vec<(String, String)>,
    },
    /// Nothing changed yet: these files, relative to the site, seem to mention
    /// the media and would keep its old address.
    Asks(Vec<String>),
}

impl MediaOutcome {
    /// What an open file has to follow.
    pub fn changes(&self) -> FileChanges {
        FileChanges {
            moved: match self {
                Self::Done { moved, .. } => moved.clone(),
                Self::Asks(_) => Vec::new(),
            },
            removed: Vec::new(),
        }
    }
}

/// The question about files that would keep a file's old address.
pub fn left_behind_text(files: &[String]) -> String {
    match files.len() {
        1 => "This file seems to mention it in a way Posto can't update. Change it yourself afterwards, or it may point to a file that isn't there.",
        _ => "These files seem to mention it in a way Posto can't update. Change them yourself afterwards, or they may point to a file that isn't there.",
    }
    .to_string()
}

static IMAGE_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(src|image|img|imgsrc)$").expect("image name pattern"));

/// Whether a schema field can hold a media path that references should follow.
pub fn is_image_value_field(field: &Field) -> bool {
    field.kind == "image" || IMAGE_NAME.is_match(&field.name)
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
        value: &Value,
        path: &[PathSegment],
        list_item: bool,
        visitor: &mut dyn FnMut(&Field, &[PathSegment], &str),
    ) {
        let children = field.fields.as_ref();
        let children = children.filter(|children| !children.is_empty());
        match (value, children) {
            (Value::Array(items), _) if field.is_list() && !list_item => {
                for (index, item) in items.iter().enumerate() {
                    let path = with(path, PathSegment::Index(index));
                    visit(field, item, &path, true, visitor);
                }
            }
            // One value in place of a list. Of words, none is all of it.
            _ if field.is_list() && !list_item => {
                if !misfits(field, value) && field.options.words != Some(true) {
                    visit(field, value, path, true, visitor);
                }
            }
            // Whatever is in there, it isn't known to be these fields.
            _ if misfits_one(field, value) => {}
            (Value::Object(values), Some(children)) => {
                visit_all(&children.iter().collect::<Vec<_>>(), values, path, visitor);
            }
            (Value::String(text), None) => visitor(field, path, text),
            _ => {}
        }
    }
    fn visit_all(
        fields: &[&Field],
        values: &Map<String, Value>,
        base_path: &[PathSegment],
        visitor: &mut dyn FnMut(&Field, &[PathSegment], &str),
    ) {
        // Of a name that branches of a union share, the one that's meant.
        let is_other = |field: &Field| {
            let mut same = fields.iter().filter(|other| other.name == field.name);
            !field_applies(field, values) && same.any(|other| field_applies(other, values))
        };
        for field in fields.iter().filter(|field| !is_other(field)) {
            if let Some(value) = values.get(&field.name) {
                let path = with(base_path, key(&field.name));
                visit(field, value, &path, false, visitor);
            }
        }
        // What YAML merges in from an anchor elsewhere, or from several.
        let path = with(base_path, key("<<"));
        match values.get("<<") {
            Some(Value::Object(merged)) => visit_all(fields, merged, &path, visitor),
            Some(Value::Array(all)) => {
                for (index, merged) in all.iter().enumerate() {
                    if let Value::Object(merged) = merged {
                        let path = with(&path, PathSegment::Index(index));
                        visit_all(fields, merged, &path, visitor);
                    }
                }
            }
            _ => {}
        }
    }
    let fields = fields.iter().filter(|field| field.name != "body");
    visit_all(&fields.collect::<Vec<_>>(), values, base_path, visitor);
}

struct FieldUpdate {
    path: Vec<PathSegment>,
    value: String,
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

/// The lines of a body, with whether they're of a fenced code block.
fn lines_with_fences(body: &str) -> impl Iterator<Item = (&str, bool)> {
    let mut fenced_by: Option<char> = None;
    body.split_inclusive('\n').map(move |line| {
        let Some(fence) = FENCE.captures(line) else {
            return (line, fenced_by.is_some());
        };
        let marker = fence[1].chars().next().unwrap_or('`');
        if fenced_by == Some(marker) {
            fenced_by = None;
        } else if fenced_by.is_none() {
            fenced_by = Some(marker);
        }
        (line, true)
    })
}

/// Runs `rewrite` over every line outside fenced code, keeping line endings.
fn outside_fences(body: &str, mut rewrite: impl FnMut(&str) -> String) -> String {
    let mut content = String::with_capacity(body.len());
    for (line, fenced) in lines_with_fences(body) {
        match fenced {
            true => content.push_str(line),
            false => content.push_str(&rewrite(line)),
        }
    }
    content
}

fn group<'a>(captures: &'a Captures, name: &str) -> &'a str {
    captures.name(name).map_or("", |found| found.as_str())
}

struct ImageReplacement {
    destination: String,
    alt: Option<String>,
}

fn rewrite_markdown_images(
    body: &str,
    replace: &dyn Fn(&str) -> Option<ImageReplacement>,
) -> (String, usize) {
    let mut count = 0;
    let content = outside_fences(body, |line| {
        IMAGE
            .replace_all(line, |captures: &Captures| {
                let whole = &captures[0];
                let current_alt = group(captures, "label");
                let destination = group(captures, "destination");
                let Some(replacement) = replace(destination) else {
                    return whole.to_string();
                };
                let next_destination = replacement.destination;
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

/// Rewrites public-media destinations in Markdown images, ordinary Markdown
/// links, and quoted addresses as in HTML/MDX `src`/`href` attributes, while
/// leaving fenced examples untouched.
pub fn rewrite_markdown_media_destinations(
    body: &str,
    replacements: &OrderedMap<String>,
) -> (String, usize) {
    let moved = |destination: &str| {
        let (replacement, suffix) = replacement_for_destination(destination, replacements)?;
        Some(format!("{replacement}{suffix}"))
    };
    let (images, count) = rewrite_markdown_images(body, &|destination| {
        Some(ImageReplacement {
            destination: moved(destination)?,
            alt: None,
        })
    });
    let (content, others) = rewrite_links_and_addresses(&images, &moved);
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

/// What happens to a library's entries.
pub struct LibraryChange<'a> {
    pub library: &'a MediaLibrary,
    /// How the framework names them.
    pub entry_ids: &'a dyn EntryIdSource,
    pub relocations: &'a [ImageLibraryRelocation],
}

/// What becomes of something that refers to a file that moves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mention {
    Renamed(String),
    /// It may be about another file, so it stays, and the user is told.
    Unsure,
}

impl Mention {
    pub fn known(self) -> Option<String> {
        match self {
            Mention::Renamed(next) => Some(next),
            Mention::Unsure => None,
        }
    }
}

/// What else in a site is about the files that move.
pub trait Mentions {
    /// Whether a text could have a value that [`Mentions::reference`] knows, so
    /// that it's worth parsing.
    fn concerns(&self, text: &str) -> bool;
    /// A document, by its path, with what its text says changed.
    fn rewrite(&self, path: &str, text: &str) -> Rewritten;
    /// What a reference field has instead of a value.
    fn reference(&self, field: &Field, value: &str) -> Option<Mention>;
}

/// A change to a site's media that hasn't been made yet.
pub struct MediaChange<'a> {
    pub root: &'a str,
    pub config: &'a SiteConfig,
    /// The site's content, which may be in folders that aren't searched
    /// otherwise.
    pub groups: &'a [FileGroup],
    /// The files that move.
    pub moved: Vec<MediaRelocation>,
    /// The folders that move, with any document in them.
    pub folders: Vec<MediaRelocation>,
    pub library: Option<LibraryChange<'a>>,
    pub mentions: Option<&'a dyn Mentions>,
}

/// A document after a change, if anything in it changes.
#[derive(Default)]
struct Updated {
    content: Option<String>,
    count: usize,
    unsure: bool,
}

impl From<Rewritten> for Updated {
    fn from(rewritten: Rewritten) -> Self {
        Self {
            content: (rewritten.count > 0).then_some(rewritten.text),
            count: rewritten.count,
            unsure: rewritten.unsure,
        }
    }
}

/// Plans the rewrites that keep the site's text in step with a change to its
/// media: everything on the site that can refer to it is read. Blocks.
pub fn plan_reference_updates(change: &MediaChange) -> ImageLibraryReferenceUpdatePlan {
    let listed = list_site(change.root, change.groups);
    let pairs = |moved: &[MediaRelocation]| -> Vec<(String, String)> {
        let pairs = moved.iter();
        pairs
            .map(|moved| (moved.from.clone(), moved.to.clone()))
            .collect()
    };
    let of_library = change
        .library
        .iter()
        .flat_map(|library| library.relocations);
    let of_library = of_library
        .filter(|moved| !is_remote_media_url(&moved.old_image_path))
        .map(|moved| (moved.old_image_path.clone(), moved.new_image_path.clone()));
    let planner = Planner {
        change,
        moves: Moves::new(
            change.root,
            change.config,
            pairs(&change.moved).into_iter().chain(of_library),
            pairs(&change.folders),
            listed.files.iter().map(String::as_str),
        ),
    };
    let mut plan = ImageLibraryReferenceUpdatePlan::default();
    for text in &listed.text {
        planner.plan(text, &mut plan);
    }
    plan.left_behind.sort();
    plan
}

struct Planner<'a> {
    change: &'a MediaChange<'a>,
    moves: Moves<'a>,
}

impl Planner<'_> {
    fn relocations(&self) -> &[ImageLibraryRelocation] {
        let library = self.change.library.as_ref();
        library.map_or(&[], |library| library.relocations)
    }

    /// Whether the document is one of the library's entries that change, which
    /// are written on their own. An entry that moves takes its image along, so
    /// what it says of that stays true.
    fn changes_itself(&self, path: &str) -> bool {
        let Some(change) = &self.change.library else {
            return false;
        };
        let folder = format!("{}/{}/", self.change.root, change.library.base);
        let Some(entry) = path.strip_prefix(&folder) else {
            return false;
        };
        let id = change.entry_ids.derive(&EntryFile::at(entry));
        change
            .relocations
            .iter()
            .any(|moved| moved.old_entry_id == id && moved.old_image_path != moved.new_image_path)
    }

    /// Whether the text could need a change, so that it's worth parsing.
    fn concerns(&self, text: &str) -> bool {
        let text = &composed(text);
        self.moves.named_in(text)
            || self.change.mentions.is_some_and(|m| m.concerns(text))
            || self.relocations().iter().any(|moved| {
                let name = &composed(moved.old_image_path.rsplit('/').next().unwrap_or_default());
                let id = composed(&moved.old_entry_id);
                (moved.old_entry_id != moved.new_entry_id && text.contains(id.as_ref()))
                    || (moved.new_alt.is_some()
                        && (text.contains(name.as_ref()) || text.contains(&encode_path(name))))
            })
    }

    fn plan(&self, text: &SiteText, plan: &mut ImageLibraryReferenceUpdatePlan) {
        let path = &text.path;
        if self.changes_itself(path) {
            return;
        }
        // One that's gone or locked can't say what it mentions, and is no
        // reason to stop.
        let Ok(bytes) = std::fs::read(path) else {
            return;
        };
        let previous = String::from_utf8_lossy(&bytes);
        let writable = !text.separate && matches!(previous, std::borrow::Cow::Borrowed(_));
        let previous = previous.into_owned();
        let links = self
            .change
            .mentions
            .map(|links| links.rewrite(path, &previous));
        let links = links.filter(|links| links.count > 0 || links.unsure);
        let current = links.as_ref().map_or(&previous, |links| &links.text);
        let concerned = self.concerns(current);
        if !concerned && links.is_none() {
            return;
        }
        let mut updated = match concerned {
            true => self.update(path, current),
            false => Updated::default(),
        };
        if let Some(links) = links {
            updated.unsure |= links.unsure;
            updated.count += links.count;
            if links.count > 0 {
                updated.content.get_or_insert(links.text);
            }
        }
        if updated.unsure || (!writable && updated.content.is_some()) {
            let root = format!("{}/", self.change.root);
            let shown = path.strip_prefix(&root).unwrap_or(path);
            plan.left_behind.push(shown.to_string());
        }
        if let Some(content) = updated.content.filter(|_| writable) {
            plan.replacements += updated.count;
            plan.writes.push(PlannedWrite {
                path: self.moves.document_after(path),
                previous,
                content,
            });
        }
    }

    fn update(&self, path: &str, previous: &str) -> Updated {
        if let Some(file) = HostFile::of(path) {
            let rewritten = file.rewrite(previous, |address| self.follow(path, address));
            return Updated::from(rewritten);
        }
        let mut updated = match data_document_format(path) {
            Some(format) => self.update_data(path, previous, format),
            None if can_have_fields(self.change.config, self.change.root, path) => {
                self.update_document(path, previous)
            }
            None => self.update_text(path, previous, Syntax::Code),
        };
        // Nothing but a schema tells that a value is an entry's.
        let content = updated.content.as_deref().unwrap_or(previous);
        updated.unsure |= self.relocations().iter().any(|moved| {
            moved.old_entry_id != moved.new_entry_id
                && has_value(path, content, &moved.old_entry_id)
        });
        updated
    }

    fn update_text(&self, path: &str, text: &str, syntax: Syntax) -> Updated {
        Updated::from(self.moves.rewrite(path, text, syntax, &Map::new()))
    }

    /// Where a file is that had this address in a list of redirects.
    fn follow(&self, path: &str, address: &str) -> Option<Follow> {
        match self.moved_value(path, address, None, &Map::new()) {
            // A space would end it.
            Found::Moved(next) => Some(Follow::Moved(next.replace(' ', "%20"))),
            Found::Unsure => Some(Follow::Unsure),
            Found::Unknown if self.moves.may_be(address) => Some(Follow::Unsure),
            _ => None,
        }
    }

    /// A file that can't be parsed is only a problem if it's about the media.
    fn unparsed(&self, path: &str, text: &str) -> Updated {
        let found = self.update_text(path, text, Syntax::Code);
        Updated {
            unsure: found.unsure || found.count > 0,
            ..Updated::default()
        }
    }

    fn update_data(&self, path: &str, previous: &str, format: DocumentFormat) -> Updated {
        let inside = path.strip_prefix(self.change.root).unwrap_or(path);
        let inside = inside.trim_start_matches('/');
        // Without fields, a collection says no more of it than its text does.
        let entries = self.change.config.content.iter().filter(|entry| {
            let file = entry.data_file.as_ref();
            file.is_some_and(|file| file.path == inside) && !entry.fields.is_empty()
        });
        let entries: Vec<_> = entries.collect();
        // The file can be an entry as a whole, or the metadata of an image.
        let whole = match_entry(self.change.config, self.change.root, path);
        let whole = whole.filter(|entry| entry.data_file.is_none());
        let library = || image_library_of(self.change.config, inside);
        let fields = whole
            .map(|entry| &entry.fields)
            .or_else(|| library().map(|library| &library.fields))
            .filter(|fields| !fields.is_empty());
        let mut parsed = parse_data_document(previous, format);
        if parsed.error.is_some() {
            return self.unparsed(path, previous);
        }
        // As text, so that keys that are addresses follow too.
        if entries.is_empty() && fields.is_none() && format == DocumentFormat::Json {
            return self.update_text(path, previous, Syntax::Code);
        }
        let mut updates = Vec::new();
        let mut unsure = false;
        for entry in entries {
            for locator in collection_entries(entry, &parsed) {
                if let Some(values) = data_entry_values(&parsed, &locator) {
                    let (fields, at) = (&entry.fields, &locator.path);
                    unsure |= self.field_updates(fields, &values, at, path, &mut updates);
                }
            }
        }
        if let (Some(fields), Some(Value::Object(values))) = (fields, parsed.current_value()) {
            unsure |= self.field_updates(fields, &values, &[], path, &mut updates);
        }
        if let Some(values) = parsed.current_value() {
            unsure |= self.add_text_updates(path, &values, &mut updates);
        }
        for update in &updates {
            let value = Value::String(update.value.clone());
            set_data_value(&mut parsed, &update.path, &value, SetOptions::default());
        }
        Updated {
            content: (!updates.is_empty()).then(|| serialize_data_document(&parsed)),
            count: updates.len(),
            unsure,
        }
    }

    fn update_document(&self, path: &str, previous: &str) -> Updated {
        let syntax = match is_markdown(path) {
            true => Syntax::Markdown,
            false => Syntax::Code,
        };
        let mut parsed = parse_file(previous);
        if let Some(error) = &parsed.error {
            // Code as frontmatter is changed as code is.
            let front = previous.strip_suffix(parsed.body.as_str());
            let Some(front) = front.filter(|_| !error.is_broken()) else {
                return self.unparsed(path, previous);
            };
            let front_updated = self.update_text(path, front, Syntax::Code);
            let (body, count, unsure) = self.update_body(path, &parsed.body, syntax, &Map::new());
            let count = count + front_updated.count;
            let front = front_updated.content.unwrap_or_else(|| front.to_string());
            return Updated {
                content: (count > 0).then(|| format!("{front}{body}")),
                count,
                unsure: unsure || front_updated.unsure,
            };
        }
        let values = object_values(parsed.doc.to_value());
        let entry = match_entry(self.change.config, self.change.root, path);
        let mut updates = Vec::new();
        let mut unsure = entry.is_some_and(|entry| {
            self.field_updates(&entry.fields, &values, &[], path, &mut updates)
        });
        let all = Value::Object(values);
        unsure |= self.add_text_updates(path, &all, &mut updates);
        for update in &updates {
            let value = Value::String(update.value.clone());
            parsed.doc.set(&update.path, &value, SetOptions::default());
        }
        let values = object_values(all);
        let (body, count, unsure_body) = self.update_body(path, &parsed.body, syntax, &values);
        parsed.body = body;
        let count = count + updates.len();
        Updated {
            content: (count > 0).then(|| serialize_file(&parsed)),
            count,
            unsure: unsure || unsure_body,
        }
    }

    fn update_body(
        &self,
        path: &str,
        body: &str,
        syntax: Syntax,
        values: &Map<String, Value>,
    ) -> (String, usize, bool) {
        let lower = path.to_lowercase();
        let takes_alt = lower.ends_with(".md") || lower.ends_with(".mdx");
        let (body, images) = match takes_alt {
            true => rewrite_markdown_images(body, &|address| self.described(path, address, values)),
            false => (body.to_string(), 0),
        };
        let rewritten = self.moves.rewrite(path, &body, syntax, values);
        (rewritten.text, images + rewritten.count, rewritten.unsure)
    }

    /// A Markdown image of a library entry that has new alt text.
    fn described(
        &self,
        document: &str,
        destination: &str,
        values: &Map<String, Value>,
    ) -> Option<ImageReplacement> {
        let path = &destination[..destination.find(['?', '#']).unwrap_or(destination.len())];
        let suffix = &destination[path.len()..];
        let relocation = self.relocations().iter().find(|moved| {
            moved.new_alt.is_some() && self.is_at(document, path, &moved.old_image_path, values)
        })?;
        let moved = match self.moves.find(document, path, None, values) {
            Found::Moved(next) => encode_path(&next),
            _ => path.to_string(),
        };
        Some(ImageReplacement {
            destination: format!("{moved}{suffix}"),
            alt: relocation.new_alt.clone(),
        })
    }

    fn is_at(
        &self,
        document: &str,
        address: &str,
        image: &str,
        values: &Map<String, Value>,
    ) -> bool {
        if is_remote_media_url(image) {
            return address == image;
        }
        let decoded = decode_uri_component(address).unwrap_or_else(|| address.to_string());
        let is_image = |file: &str| composed(file) == composed(image);
        resolve_relative_media_path(document, address).is_some_and(|file| is_image(&file))
            || self
                .moves
                .files_at(&decoded, values)
                .any(|file| is_image(&file))
    }

    /// Adds the changes to an entry's image fields and to its references.
    /// Whether one was left that may be to another entry.
    fn field_updates(
        &self,
        fields: &[Field],
        values: &Map<String, Value>,
        base_path: &[PathSegment],
        document_path: &str,
        updates: &mut Vec<FieldUpdate>,
    ) -> bool {
        let library = self.change.library.as_ref();
        let mut unsure = false;
        visit_string_values(fields, values, base_path, &mut |field, path, value| {
            let references_library = field.kind == "reference"
                && library.is_some_and(|change| {
                    field.options.collection.as_ref() == Some(&change.library.collection)
                });
            let next = if references_library {
                // Later relocations of one entry win.
                let mut relocations = self.relocations().iter().rev();
                relocations
                    .find(|moved| composed(&moved.old_entry_id) == composed(value))
                    .map(|moved| moved.new_entry_id.clone())
            } else if field.kind == "reference" {
                let mentions = self.change.mentions;
                let mention = mentions.and_then(|mentions| mentions.reference(field, value));
                unsure |= mention == Some(Mention::Unsure);
                mention.and_then(Mention::known)
            } else if is_image_value_field(field) && self.moves.named_in(value) {
                let media = resolve_media_for_value(self.change.config, field, value, values);
                match self.moved_value(document_path, value, media.as_ref(), values) {
                    Found::Moved(next) => Some(next),
                    _ => None,
                }
            } else {
                None
            };
            if let Some(value) = next.filter(|next| next != value) {
                updates.push(FieldUpdate {
                    path: path.to_vec(),
                    value,
                });
            }
        });
        unsure
    }

    /// A value that is an address as a whole, with what may follow its path.
    fn moved_value(
        &self,
        document: &str,
        value: &str,
        media: Option<&MediaEntry>,
        values: &Map<String, Value>,
    ) -> Found {
        let mut ends = vec![value.len()];
        // An alias can start with a `#`.
        ends.extend(
            value
                .char_indices()
                .skip(1)
                .find(|(_, c)| "?#".contains(*c))
                .map(|(at, _)| at),
        );
        let mut result = Found::Unknown;
        for end in ends {
            let (path, suffix) = value.split_at(end);
            match self.moves.find(document, path, media, values) {
                Found::Moved(next) => {
                    let escaped = decode_uri_component(path).is_some_and(|plain| plain != path);
                    let next = if escaped { encode_path(&next) } else { next };
                    return Found::Moved(format!("{next}{suffix}"));
                }
                Found::Unknown => {}
                found => result = found,
            }
        }
        result
    }

    /// Adds the changes wherever else in a document's values a moved file's
    /// address is, by itself or in Markdown. Whether one was left that may be.
    fn add_text_updates(
        &self,
        document: &str,
        values: &Value,
        updates: &mut Vec<FieldUpdate>,
    ) -> bool {
        let by_field = updates.len();
        let top = values.as_object().cloned().unwrap_or_default();
        let mut unsure = false;
        visit_strings(values, &mut Vec::new(), &mut |path, text| {
            let known = updates[..by_field].iter().any(|update| update.path == path);
            if known || !self.moves.named_in(text) {
                return;
            }
            let name = path.iter().rev().find_map(|segment| match segment {
                PathSegment::Key(key) => Some(key.as_str()),
                PathSegment::Index(_) => None,
            });
            if !name.is_some_and(is_prose) {
                match self.moved_value(document, text, None, &top) {
                    Found::Moved(value) => {
                        if value != text {
                            updates.push(FieldUpdate {
                                path: path.to_vec(),
                                value,
                            });
                        }
                        return;
                    }
                    Found::Unsure => {
                        unsure = true;
                        return;
                    }
                    Found::Unknown if self.moves.may_be(text) => {
                        unsure = true;
                        return;
                    }
                    _ => {}
                }
            }
            let rewritten = self.moves.rewrite(document, text, Syntax::Markdown, &top);
            unsure |= rewritten.unsure;
            if rewritten.count > 0 {
                updates.push(FieldUpdate {
                    path: path.to_vec(),
                    value: rewritten.text,
                });
            }
        });
        unsure
    }
}

/// The parts of a Markdown body that show code as it is.
pub(crate) fn protected_ranges(body: &str) -> Vec<Range<usize>> {
    static SPAN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"``[^\n]+?``|`[^`\n]+`").expect("code pattern"));
    let mut ranges = Vec::new();
    let mut at = 0;
    for (line, fenced) in lines_with_fences(body) {
        if fenced {
            ranges.push(at..at + line.len());
        } else {
            let code = SPAN.find_iter(line).filter(|code| {
                // In a tag it's a value: `src={`/a.png`}`.
                !line[..code.start()].ends_with(['{', '=', '('])
            });
            ranges.extend(code.map(|code| at + code.start()..at + code.end()));
        }
        at += line.len();
    }
    ranges
}

/// Replaces a file's text, unless it isn't what was planned for any more.
fn replace(path: &str, before: &str, after: &str) -> Result<(), String> {
    if data_document_format(path).is_some() {
        return replace_document(path, before, after);
    }
    match save_text_file(path, before, after)? {
        SaveOutcome::Conflict { .. } => Err(format!("{path} changed in the meantime. Try again.")),
        _ => Ok(()),
    }
}

/// Applies preplanned writes and restores earlier files if a later write fails.
pub fn apply_image_library_reference_updates(
    plan: &ImageLibraryReferenceUpdatePlan,
) -> Result<(), String> {
    let texts = plan.writes.iter();
    let texts = texts.map(|write| (write.path.clone(), write.content.clone()));
    let texts = format_all(texts.collect());
    for (index, (write, text)) in plan.writes.iter().zip(&texts).enumerate() {
        if let Err(error) = replace(&write.path, &write.previous, text) {
            for (done, text) in plan.writes[..index].iter().zip(&texts) {
                let _ = replace(&done.path, text, &done.previous);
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

    /// A block's image is one in its own kind, and nobody knows what's in a block
    /// of a kind that isn't listed.
    #[test]
    fn the_values_of_a_block_are_those_of_its_kind() {
        let when =
            |kind: &str| serde_json::json!({ "when": { "field": "type", "values": [kind] } });
        let fields: Vec<Field> = serde_json::from_value(serde_json::json!([{
            "name": "sections", "type": "object", "list": true, "options": { "blockKey": "type" },
            "fields": [
                { "name": "type", "type": "select", "options": { "values": ["photo", "note"] } },
                { "name": "cover", "type": "image", "options": when("photo") },
                { "name": "cover", "type": "string", "options": when("note") }
            ]
        }]))
        .expect("fields");
        let values = serde_json::json!({ "sections": [
            { "type": "photo", "cover": "/a.png" },
            { "type": "note", "cover": "/b.png" },
            { "type": "video", "cover": "/c.png" }
        ] });
        let mut found = Vec::new();
        let values = values.as_object().expect("values");
        visit_string_values(&fields, values, &[], &mut |field, _, value| {
            if field.name == "cover" {
                found.push((field.kind.clone(), value.to_string()));
            }
        });
        let found: Vec<_> = found
            .iter()
            .map(|(kind, value)| (&**kind, &**value))
            .collect();
        assert_eq!(found, [("image", "/a.png"), ("string", "/b.png")]);
    }

    /// Planned for one entry, the text could end up in another.
    #[test]
    fn a_file_that_changed_since_it_was_read_is_left_alone() {
        let dir = tempfile::tempdir().expect("temp dir");
        let write = |name: &str, on_disk: &str| {
            let path = dir.path().join(name).to_string_lossy().into_owned();
            std::fs::write(&path, on_disk).expect("written");
            PlannedWrite {
                path,
                previous: "- src: /a.png\n- src: /b.png\n".into(),
                content: "- src: /a.png\n- src: /c.png\n".into(),
            }
        };
        let same = write("same.yml", "- src: /a.png\n- src: /b.png\n");
        let changed = write("nav.yml", "- src: /b.png\n");
        let plan = ImageLibraryReferenceUpdatePlan {
            writes: vec![same.clone(), changed.clone()],
            ..Default::default()
        };
        assert_eq!(
            apply_image_library_reference_updates(&plan),
            Err(format!(
                "{} changed in the meantime. Try again.",
                changed.path
            ))
        );
        let read = |write: &PlannedWrite| std::fs::read_to_string(&write.path).expect("read");
        assert_eq!(read(&changed), "- src: /b.png\n");
        assert_eq!(read(&same), same.previous);
    }

    #[test]
    fn does_not_rewrite_markdown_examples_in_fenced_code() {
        let (content, count) = rewrite_markdown_media_destinations(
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
}
