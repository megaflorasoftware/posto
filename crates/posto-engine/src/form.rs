//! The form beside the body editor: a parsed document the user edits field
//! by field, and the rows the UI draws for it. Ported from `FormEditor.tsx`
//! (frontmatter), `DataFormEditor.tsx` (an entry of a data document) and the
//! logic inside `FieldEditor.tsx`.
//!
//! Edits go through the retained YAML (or data) document, so comments, key
//! order and quoting survive. Each edit returns the whole file's new text; hand
//! it to [`CurrentFile::on_form_edit`](crate::current_file::CurrentFile::on_form_edit).
//! Values the schema rejects aren't in it: see [`Form::unsaved`].
//!
//! ```ignore
//! let mut form = Form::frontmatter(path, file.content(), entry);
//! let rows = form.rows(&context);
//! if let Some(change) = form.set_text(&["title".into()], "Hello") {
//!     file.on_form_edit(change);
//! }
//! // When the file's content changes from elsewhere (Raw, a reload):
//! form.sync(file.content());
//! ```

use crate::data_entries::{document_format, entry_title, write_fields};
use crate::date_values::{
    date_control_value, date_time_control_value, date_time_value_from_control,
    date_value_from_control, has_time_of_day,
};
use crate::field_templates::field_schema;
use crate::form_model::{
    apply_controlled_templates, as_string, field_for, new_item_value, select_value, select_values,
    write_nulls, SelectValue,
};
use crate::media::files::Reference;
use crate::select_options::suggestions;
use posto_core::document::{DocumentFormat, EditableDoc, SetOptions};
use posto_core::frontmatter::{parse_entry, serialize_file, FrontmatterError, ParsedFile};
use posto_core::js::scalar_string;
use posto_core::media::paths::{resolve_media, resolve_media_for_value};
use posto_core::media::sources::is_remote_media_url;
use posto_core::posto::annotations::is_locked_field;
use posto_core::project::data_document::{
    append_data_list_item, delete_data_value, is_positional, move_data_list_item,
    parse_data_document, remove_data_list_item, serialize_data_document, set_data_value,
    ParsedDataDocument,
};
use posto_core::project::entry_identity::{entry_at, find_entry, follow_entry, EntryProblem};
use posto_core::project::Project;
use posto_core::schema::filename::expand_field_template;
use posto_core::schema::infer::infer_fields;
use posto_core::schema::matching::{new_entry_extension, new_entry_folder, takes_entries};
use posto_core::schema::usage::{fields_in, has_guesses};
use posto_core::schema::validate::{hint, validate_form, Errors};
use posto_core::schema::values::{number_value, value_of_text};
use posto_core::schema::{
    field_applies, frontmatter_fields, list_items, misfits, misfits_one, plain_date_field,
};
use posto_core::yaml::{StringStyle, YamlDoc};
use posto_core::{
    CdnSource, Collection, DataEntryRef, DataFormat, Field, FileGroup, IdScheme, Inherited, Label,
    ListOption, MediaEntry, MediaLibrary, PathSegment, Scalar, SiteConfig, TemplateEditBehavior,
    UNSUPPORTED,
};
use regex::Regex;
use serde_json::{Map, Number, Value};
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, LazyLock};

mod choices;
mod held;
mod left;

use choices::reference_choices;
pub use choices::ReferenceChoices;
use held::Held;
pub use held::{named_error, Unsaved};
pub use left::{unsaved_in, LeftForms};

/// What an edit produced: the file's new text, which can always be saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormChange {
    pub content: String,
    /// The edited entry of a data document, as it is in `content`.
    pub entry: Option<DataEntryRef>,
}

/// Why the form can't be shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormNotice {
    /// The frontmatter can't be edited as fields; the user edits it in Raw.
    FrontmatterError(FrontmatterError),
    /// The data document doesn't parse.
    DataError(String),
    /// The entry can't be found in its data document any more.
    MissingEntry {
        name: String,
        path: String,
        problem: EntryProblem,
    },
}

impl FormNotice {
    /// The text the TypeScript shows.
    pub fn message(&self) -> String {
        match self {
            Self::FrontmatterError(error) => {
                let fix = match error {
                    FrontmatterError::Unsupported { .. } => "Edit",
                    _ => "Fix",
                };
                format!(
                    "Form editing is unavailable: {} {fix} it in the raw file view.",
                    error.summary()
                )
            }
            Self::DataError(error) => format!("Form editing is unavailable: {error}"),
            Self::MissingEntry {
                name,
                path,
                problem,
            } => {
                let what = problem.message(name, path);
                let next = match problem {
                    EntryProblem::Gone => {
                        "It was removed or changed outside of this form, so it can't be edited here."
                    }
                    EntryProblem::Ambiguous => "Open the one you mean from the sidebar.",
                };
                format!("{what} {next}")
            }
        }
    }
}

/// What the rows need from the rest of the app.
#[derive(Clone, Copy)]
pub struct FormContext<'a> {
    pub config: &'a SiteConfig,
    pub root: &'a str,
    pub groups: &'a [FileGroup],
    pub project: &'a Project,
    /// Shows the controls that write `.posto` settings.
    pub developer_mode: bool,
    /// Those worked out before for the same site. `None` starts anew.
    pub choices: Option<&'a ReferenceChoices>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateGranularity {
    /// A date picker; its value is `YYYY-MM-DD`.
    Date,
    /// A date-and-time picker; its value is `YYYY-MM-DDTHH:MM[:SS]`.
    DateTime,
    /// A spelling the picker can't read, edited as text.
    Text,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Control {
    /// A string field: one line, or `rows` lines when configured.
    Text {
        value: String,
        rows: u32,
        disabled: bool,
        /// A manual template the user can regenerate the value from.
        regenerate: Option<String>,
        /// Values other entries have that go with what's typed.
        suggestions: Vec<String>,
    },
    /// `text` fields, and types the form doesn't know.
    LongText {
        value: String,
    },
    Number {
        value: Option<f64>,
        /// The value as written, for one that isn't a number.
        text: String,
        min: Option<f64>,
        max: Option<f64>,
        disabled: bool,
    },
    Date {
        /// What the picker shows: see [`DateGranularity`].
        value: String,
        granularity: DateGranularity,
        disabled: bool,
    },
    Boolean {
        checked: bool,
    },
    Select {
        value: Option<String>,
        options: Arc<Vec<SelectValue>>,
        clearable: bool,
    },
    Image(ImageControl),
    Reference {
        value: Option<String>,
        /// A stored value no file matches comes first, labeled `(missing)`.
        options: Arc<Vec<SelectValue>>,
        clearable: bool,
        placeholder: Option<String>,
    },
    /// A reference into an image library, which the media views edit.
    ImageLibraryReference {
        value: Option<Value>,
        library: MediaLibrary,
    },
    Object {
        children: Vec<FieldRow>,
    },
    List(ListControl),
    /// A value whose shape the form can't edit, as YAML; empty when there is
    /// none. Only the raw file changes it.
    Unsupported {
        value: String,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImageControl {
    pub value: String,
    /// Where picked images go; `None` disables picking.
    pub media: Option<MediaEntry>,
    /// The file (or remote URL) to preview.
    pub preview_path: Option<String>,
    pub cdn_source: Option<CdnSource>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ListControl {
    pub items: Vec<ListItem>,
    /// Items are objects, shown collapsed to a summary until expanded.
    pub objects: bool,
    /// Items show a thumbnail of their first image.
    pub thumbnails: bool,
    pub can_add: bool,
    /// The list is above its minimum length.
    pub can_remove: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ListItem {
    /// Stable across moves and removals, for element identity.
    pub id: u64,
    pub index: usize,
    pub expanded: bool,
    /// For a collapsed object item.
    pub summary: String,
    pub thumbnail: Option<String>,
    /// The item's control: always for scalar lists, while expanded for
    /// object lists.
    pub row: Option<Box<FieldRow>>,
}

/// Buttons beside a field's label.
#[derive(Clone, Debug, PartialEq)]
// Rows hold a few actions at most; boxing the media entry buys nothing.
#[allow(clippy::large_enum_variant)]
pub enum FieldAction {
    /// "Choose image" for a string field named like an image.
    PickImage {
        media: MediaEntry,
        cdn_source: Option<CdnSource>,
    },
    /// The collection template for this field (developer mode), which is known
    /// by the names of the objects it's in and its own.
    Template {
        names: Vec<String>,
        has_template: bool,
    },
    /// Rows for this string input (developer mode).
    Rows {
        names: Vec<String>,
        customized: bool,
    },
    /// Creates an entry in the referenced collection. `None` when the
    /// collection doesn't exist, so the button is disabled.
    CreateReference {
        collection: Option<String>,
        title: String,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct FieldRow {
    pub path: Vec<PathSegment>,
    /// The dotted path, as errors are keyed.
    pub key: String,
    pub name: String,
    pub kind: String,
    /// `None` when the field hides its label (list items do), which also
    /// hides the actions.
    pub label: Option<String>,
    pub required: bool,
    pub description: Option<String>,
    /// What the file gets here from elsewhere in the site, if it's in use.
    pub inherited: Option<String>,
    pub error: Option<String>,
    /// The error keeps this value from being saved. Otherwise it's about what
    /// the file has.
    pub unsaved: bool,
    /// Something that may be a mistake, but doesn't have to be.
    pub hint: Option<String>,
    /// What the site's build uses while there's no value.
    pub placeholder: Option<String>,
    /// Posto sets this field itself (`value=` annotation).
    pub locked: bool,
    pub actions: Vec<FieldAction>,
    pub control: Control,
}

impl FieldRow {
    /// This row or the first one in it for which `is` holds, as they're drawn.
    fn find(&self, is: &impl Fn(&FieldRow) -> bool) -> Option<&FieldRow> {
        if is(self) {
            return Some(self);
        }
        match &self.control {
            Control::Object { children } => children.iter().find_map(|row| row.find(is)),
            Control::List(list) => {
                let mut rows = list.items.iter().filter_map(|item| item.row.as_ref());
                rows.find_map(|row| row.find(is))
            }
            _ => None,
        }
    }
}

/// The first field whose value isn't in the file, by its key.
pub fn first_unsaved(rows: &[FieldRow]) -> Option<&str> {
    let found = rows.iter().find_map(|row| row.find(&|row| row.unsaved))?;
    Some(&found.key)
}

/// Whether the form shows any of these fields as they are, for want of a control
/// that fits what `record` has. It goes by the values, as a list doesn't have
/// rows for what's in items that are closed.
fn only_shows(fields: &[Field], record: &Map<String, Value>) -> bool {
    let one = |field: &Field, value: &Value| {
        let children = field.fields.as_deref().unwrap_or_default();
        misfits_one(field, value) || only_shows(children, value.as_object().unwrap_or(&Map::new()))
    };
    let mut shown = fields
        .iter()
        .filter(|field| field.hidden != Some(true) && field_applies(field, record));
    shown.any(|field| {
        let value = record.get(&field.name).unwrap_or(&Value::Null);
        match field.is_list() {
            _ if field.kind == UNSUPPORTED => true,
            true => list_items(field, value)
                .is_none_or(|items| items.iter().any(|item| one(field, item))),
            false => one(field, value),
        }
    })
}

#[derive(Clone, Debug)]
// A form holds one document; boxing its biggest variant buys nothing.
#[allow(clippy::large_enum_variant)]
enum Document {
    Frontmatter {
        parsed: ParsedFile,
        /// The blank line between frontmatter and body, kept out of the body
        /// editor and restored on save.
        body_prefix: String,
        body: String,
    },
    Data {
        /// While there's a problem, the last version that had the entry.
        parsed: ParsedDataDocument,
        /// Where the entry is in `parsed`.
        entry: DataEntryRef,
        problem: Option<DataProblem>,
    },
    /// Values held in memory: an entry being created from a reference field,
    /// or with their own `fields`, an image library entry's.
    Draft {
        doc: EditableDoc,
        fields: Option<Vec<Field>>,
    },
    /// An MDX component's props: plain values with their own field list.
    Props { fields: Vec<Field> },
}

/// Why an entry can't be edited, and the file's text as it is.
#[derive(Clone, Debug)]
struct DataProblem {
    notice: FormNotice,
    content: String,
}

/// Row identity and expansion for one list.
#[derive(Clone, Debug, Default)]
struct ListRows {
    ids: Vec<u64>,
    next: u64,
    expanded: BTreeSet<usize>,
}

impl ListRows {
    fn new(len: usize) -> Self {
        Self {
            ids: (0..len as u64).collect(),
            next: len as u64,
            expanded: BTreeSet::new(),
        }
    }

    fn fit(&mut self, len: usize) {
        self.ids.truncate(len);
        while self.ids.len() < len {
            self.ids.push(self.next);
            self.next += 1;
        }
    }
}

#[derive(Clone, Debug)]
pub struct Form {
    /// The document's path; relative media resolves against it.
    path: String,
    entry: Option<Collection>,
    document: Document,
    last_emitted: Option<String>,
    processed: String,
    /// Opening a file never changes it: the `null`s its schema requires are
    /// written with the first edit of a field.
    nulls_written: bool,
    /// Fields read from the frontmatter's shape when there's no schema.
    /// Recomputed only for outside content, so fields don't shift while the
    /// user types.
    inferred: Vec<Field>,
    values: Map<String, Value>,
    errors: Errors,
    lists: HashMap<String, ListRows>,
    /// What isn't in the document, in the order it's in the form.
    held: Vec<Held>,
    /// The field that text is typed in, and the kind its value was before.
    typing: Option<(Vec<PathSegment>, Option<Scalar>)>,
    /// Values templates and media folders expand over, when they aren't the
    /// form's own (component props use the file's frontmatter).
    outside_values: Option<Map<String, Value>>,
    /// See [`Form::needs_raw`].
    needs_raw: bool,
}

fn key_of(path: &[PathSegment]) -> String {
    path.iter()
        .map(|segment| match segment {
            PathSegment::Key(key) => key.clone(),
            PathSegment::Index(index) => index.to_string(),
        })
        .collect::<Vec<_>>()
        .join(".")
}

fn joined(path: &[PathSegment], segment: impl Into<PathSegment>) -> Vec<PathSegment> {
    let mut path = path.to_vec();
    path.push(segment.into());
    path
}

/// The value at `path` in plain values, as the form's `ctx.value` reads it.
fn value_in<'a>(values: &'a Map<String, Value>, path: &[PathSegment]) -> Option<&'a Value> {
    let mut segments = path.iter();
    let first = match segments.next()? {
        PathSegment::Key(key) => values.get(key)?,
        PathSegment::Index(index) => values.get(&index.to_string())?,
    };
    segments.try_fold(first, |value, segment| match (value, segment) {
        (Value::Object(map), PathSegment::Key(key)) => map.get(key),
        (Value::Object(map), PathSegment::Index(index)) => map.get(&index.to_string()),
        (Value::Array(items), PathSegment::Index(index)) => items.get(*index),
        (Value::Array(items), PathSegment::Key(key)) => {
            key.parse::<usize>().ok().and_then(|index| items.get(index))
        }
        _ => None,
    })
}

fn label_text(field: &Field) -> Option<String> {
    match &field.label {
        Some(Label::Hidden(false)) => None,
        Some(Label::Text(text)) => Some(text.clone()),
        _ => Some(field.name.clone()),
    }
}

fn list_limits(field: &Field) -> (Option<f64>, Option<f64>) {
    match &field.list {
        Some(ListOption::Limits { min, max }) => (*min, *max),
        _ => (None, None),
    }
}

/// The fields for a file's own values, where the collection has none or only
/// guesses.
fn own_fields(entry: Option<&Collection>, values: &Map<String, Value>) -> Vec<Field> {
    match entry.filter(|entry| has_guesses(&entry.fields)) {
        Some(entry) => {
            let fields = frontmatter_fields(entry).into_iter().cloned();
            fields_in(&fields.collect::<Vec<_>>(), values)
        }
        None => infer_fields(values),
    }
}

/// How a date field is edited, and what the picker shows.
pub fn date_control(field: &Field, raw: &str) -> (DateGranularity, String) {
    let time = field.options.time == Some(true);
    if !time && !has_time_of_day(raw) {
        let control = date_control_value(raw);
        if raw.is_empty() || !control.is_empty() {
            return (DateGranularity::Date, control);
        }
        return (DateGranularity::Text, raw.to_string());
    }
    (DateGranularity::DateTime, date_time_control_value(raw))
}

/// The document value a date control's input becomes, in the document's
/// own spelling.
pub fn date_input_value(field: &Field, raw: &str, input: &str) -> String {
    match date_control(field, raw).0 {
        DateGranularity::Date => date_value_from_control(input, raw),
        DateGranularity::Text => input.to_string(),
        DateGranularity::DateTime => {
            let value = date_time_value_from_control(input, raw);
            // Schemas for a time as text want a time zone, and every one of
            // them takes UTC. A time already in the file knows its own.
            let new = field.options.quoted == Some(true) && !has_time_of_day(raw);
            if new && has_time_of_day(&value) {
                format!("{value}Z")
            } else {
                value
            }
        }
    }
}

/// TOML has no null, so a key that may be null but has to be there takes a
/// value like any other required one.
pub(crate) fn require_value(field: &mut Field) {
    if field.options.empty_as_null.take() == Some(true) {
        field.required = Some(true);
    }
    field.fields.iter_mut().flatten().for_each(require_value);
}

/// A value as the raw file would show it.
fn yaml_text(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(value @ (Value::Array(_) | Value::Object(_))) => {
            let doc = YamlDoc::from_value(value, StringStyle::Plain);
            doc.to_yaml().trim_end().to_string()
        }
        scalar => as_string(scalar),
    }
}

/// Says what a file inherits. A control shows a single value itself.
fn inherited_text(inherited: &Inherited) -> String {
    let source = &inherited.source;
    let text = match &inherited.value {
        None => return format!("Set in {source}"),
        Some(Value::Array(items))
            if !items.iter().any(|item| item.is_array() || item.is_object()) =>
        {
            let items: Vec<String> = items.iter().map(scalar_string).collect();
            items.join(", ")
        }
        Some(Value::Array(_) | Value::Object(_)) => return format!("Set in {source}"),
        Some(value) if inherited.joined => scalar_string(value),
        Some(_) => return format!("From {source}"),
    };
    match inherited.joined {
        true => format!("Added by {source}: {text}"),
        false => format!("From {source}: {text}"),
    }
}

/// String fields named like an image get a "Choose image" button even
/// though their type isn't `image` (Astro props and inferred frontmatter
/// declare image paths as plain strings).
fn image_pickable(field: &Field) -> bool {
    static IMAGE_NAME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^(src|image|img|imgsrc)$").expect("image name"));
    !field.is_list()
        && (field.kind == "string" || field.kind == "text")
        && IMAGE_NAME.is_match(&field.name)
}

/// The CDN source an image field's picks belong to, from its schema
/// annotation or a media source of the same name.
fn field_cdn_source(config: &SiteConfig, field: &Field, media: &MediaEntry) -> Option<CdnSource> {
    let name = field.options.media_source.as_ref().unwrap_or(&media.name);
    config
        .cdn_sources
        .iter()
        .flatten()
        .find(|source| source.name == *name)
        .cloned()
}

/// The first visible image anywhere in an object item, or in the kind of block
/// that `item` is. Astro schemas often wrap the preview image in a nested object.
fn image_descendant<'a>(
    field: &'a Field,
    item: Option<&Value>,
) -> Option<(&'a Field, Vec<String>)> {
    let block = item.filter(|_| field.options.block_key.is_some());
    let block = block.map(|item| item.as_object().cloned().unwrap_or_default());
    for child in field.fields.iter().flatten() {
        let applies = block
            .as_ref()
            .is_none_or(|block| field_applies(child, block));
        if child.hidden == Some(true) || !applies {
            continue;
        }
        if child.kind == "image" {
            return Some((child, vec![child.name.clone()]));
        }
        if let Some((found, mut path)) = image_descendant(child, None) {
            path.insert(0, child.name.clone());
            return Some((found, path));
        }
    }
    None
}

/// The first usable string at a descendant path. Arrays use their first
/// item that has one.
fn descendant_string(value: &Value, path: &[String]) -> Option<String> {
    if let Value::Array(items) = value {
        return items.iter().find_map(|item| descendant_string(item, path));
    }
    match path.split_first() {
        None => value
            .as_str()
            .filter(|text| !text.is_empty())
            .map(str::to_string),
        Some((head, tail)) => descendant_string(value.as_object()?.get(head)?, tail),
    }
}

/// A stored reference's label, or the stored value when no entry matches.
fn reference_label(context: &FormContext, field: &Field, value: &str) -> String {
    reference_choices(field, context)
        .iter()
        .find(|option| option.value == value)
        .map_or_else(|| value.to_string(), |option| option.label.clone())
}

fn reference_collection<'a>(config: &'a SiteConfig, field: &Field) -> Option<&'a Collection> {
    let name = field.options.collection.as_ref()?;
    config
        .content
        .iter()
        .find(|entry| entry.kind == posto_core::EntryType::Collection && entry.name == *name)
}

fn image_library<'a>(
    config: &'a SiteConfig,
    field: &Field,
    context: &FormContext,
) -> Option<&'a MediaLibrary> {
    let collection = field.options.collection.as_ref()?;
    if field.options.id_scheme != Some(IdScheme::Framework)
        || !context.project.names_entries(config, collection)
    {
        return None;
    }
    config
        .media_libraries
        .iter()
        .flatten()
        .find(|library| library.collection == *collection)
}

impl Form {
    /// A Markdown (or other) file's frontmatter, or all of a data file. Without an `entry`, or with
    /// one whose collection lists no fields, they are inferred from the frontmatter's shape and nothing is validated.
    pub fn frontmatter(path: &str, content: &str, entry: Option<Collection>) -> Self {
        let parsed = parse_entry(path, content);
        let body_prefix = body_prefix(&parsed.body);
        let body = parsed.body[body_prefix.len()..].to_string();
        let values = parsed.doc.plain_values();
        let mut form = Self {
            path: path.to_string(),
            document: Document::Frontmatter {
                parsed,
                body_prefix,
                body,
            },
            last_emitted: None,
            processed: content.to_string(),
            nulls_written: false,
            inferred: own_fields(entry.as_ref(), &values),
            entry,
            values,
            errors: Errors::default(),
            lists: HashMap::new(),
            held: Vec::new(),
            typing: None,
            outside_values: None,
            needs_raw: false,
        };
        form.refresh();
        form
    }

    /// One entry of a data document.
    pub fn data(path: &str, content: &str, entry: Collection, data_entry: DataEntryRef) -> Self {
        let parsed = parse_data_document(content, document_format(data_entry.format));
        let mut form = Self {
            path: path.to_string(),
            document: Document::Data {
                parsed: parse_data_document("", document_format(data_entry.format)),
                entry: data_entry.clone(),
                problem: None,
            },
            last_emitted: None,
            processed: content.to_string(),
            nulls_written: false,
            inferred: Vec::new(),
            entry: Some(entry),
            values: Map::new(),
            errors: Errors::default(),
            lists: HashMap::new(),
            held: Vec::new(),
            typing: None,
            outside_values: None,
            needs_raw: false,
        };
        let found = find_entry(&parsed, &data_entry);
        form.show_entry(parsed, content, found);
        form.inferred = own_fields(form.entry.as_ref(), &form.file_values());
        form.refresh();
        form
    }

    /// A new entry for `collection`, started from its defaults, as the
    /// "Create" button beside a reference field makes it. Save it with
    /// [`crate::reference_entry::create_reference_entry`].
    pub fn reference_draft(collection: Collection, root: &str) -> Self {
        let pattern = posto_core::schema::filename::entry_filename_pattern(&collection).to_string();
        let values = posto_core::schema::filename::new_entry_values(&pattern, &collection);
        let path = match &collection.data_file {
            Some(data_file) => format!("{root}/{}", data_file.path),
            None => {
                let folder = new_entry_folder(&collection).unwrap_or_default();
                let extension = new_entry_extension(&collection, &folder);
                let extension = extension.as_deref().unwrap_or("md");
                format!("{root}/{folder}/untitled.{extension}")
            }
        };
        let mut doc = EditableDoc::empty(DocumentFormat::Yaml);
        for (name, value) in &values {
            doc.set(&[name.as_str().into()], value, SetOptions::default());
        }
        Self::draft(
            path,
            Some(collection),
            Document::Draft { doc, fields: None },
        )
    }

    /// An image library entry's values, with their own `fields`. Edits change
    /// the values only; read what can be saved with [`Form::draft_values`].
    pub fn record(path: &str, fields: Vec<Field>, values: &Map<String, Value>) -> Self {
        let document = Document::Draft {
            doc: record_doc(values),
            fields: Some(fields),
        };
        Self::draft(path.to_string(), None, document)
    }

    fn draft(path: String, entry: Option<Collection>, document: Document) -> Self {
        let mut form = Self {
            path,
            entry,
            document,
            last_emitted: None,
            processed: String::new(),
            nulls_written: true,
            inferred: Vec::new(),
            values: Map::new(),
            errors: Errors::default(),
            lists: HashMap::new(),
            held: Vec::new(),
            typing: None,
            outside_values: None,
            needs_raw: false,
        };
        form.inferred = own_fields(form.entry.as_ref(), &form.file_values());
        form.refresh();
        form
    }

    /// An MDX component's props, as its card in the body shows them:
    /// `fields` are the props the form edits, `values` every prop's value
    /// (their key order is kept). Edits change the values only; read them
    /// back with [`Form::values`] (each [`FormChange::content`] is empty).
    /// Clearing a prop removes its key, and schema defaults are never
    /// written, as in `PropsForm` (`MdxNodes.tsx`). Image props resolve
    /// relative paths against `document_path`; for the collection's media
    /// folder, also give the file's entry with [`Form::set_entry`] and its
    /// frontmatter with [`Form::set_template_values`].
    pub fn props(document_path: &str, fields: Vec<Field>, values: Map<String, Value>) -> Self {
        let mut form = Self {
            path: document_path.to_string(),
            entry: None,
            document: Document::Props { fields },
            last_emitted: None,
            processed: String::new(),
            nulls_written: true,
            inferred: Vec::new(),
            values,
            errors: Errors::default(),
            lists: HashMap::new(),
            held: Vec::new(),
            typing: None,
            outside_values: None,
            needs_raw: false,
        };
        form.errors = validate_form(&form.fields(), &form.values);
        form
    }

    /// Replaces a props or record form's values from outside (the card's props
    /// changed), keeping list row ids and expansion. Nothing happens when
    /// they are the same, in the same order. Other forms re-read their
    /// file with [`Form::sync`] instead, so this ignores them.
    pub fn set_values(&mut self, values: Map<String, Value>) {
        let before = self.file_values();
        if let Document::Draft {
            doc,
            fields: Some(_),
        } = &mut self.document
        {
            if !before.iter().eq(values.iter()) {
                *doc = record_doc(&values);
                self.keep_held(&before);
                self.refresh();
                self.fit_lists();
            }
            return;
        }
        if !matches!(self.document, Document::Props { .. }) || self.values.iter().eq(values.iter())
        {
            return;
        }
        self.values = values;
        self.errors = validate_form(&self.fields(), &self.values);
        self.fit_lists();
    }

    /// The values templates and media folders expand over, when they aren't
    /// the form's own: component props use the file's frontmatter.
    pub fn set_template_values(&mut self, values: Option<Map<String, Value>>) {
        self.outside_values = values;
    }

    /// The document's path.
    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn entry(&self) -> Option<&Collection> {
        self.entry.as_ref()
    }

    /// The file was renamed.
    pub fn set_path(&mut self, path: &str) {
        self.path = path.to_string();
    }

    /// The fields of a record are others now.
    pub fn set_record_fields(&mut self, next: Vec<Field>) {
        if let Document::Draft {
            fields: Some(fields),
            ..
        } = &mut self.document
        {
            *fields = next;
            self.refresh();
        }
    }

    /// The schema changed.
    pub fn set_entry(&mut self, entry: Option<Collection>) {
        let inferred = self.infers_fields();
        self.entry = entry;
        if self.guesses_fields() {
            let shown = std::mem::take(&mut self.inferred);
            self.inferred = own_fields(self.entry.as_ref(), &self.values);
            // One whose value was just cleared stays, though no entry has it
            // any more.
            for field in shown {
                if !self.inferred.iter().any(|known| known.name == field.name) {
                    self.inferred.push(field);
                }
            }
        } else if !inferred && self.infers_fields() {
            self.inferred = infer_fields(&self.values);
        }
        self.refresh();
    }

    /// Whether the collection's fields are a guess, to which the file adds
    /// what's different in it.
    fn guesses_fields(&self) -> bool {
        let entry = self.entry.as_ref();
        entry.is_some_and(|entry| has_guesses(&entry.fields))
    }

    /// Whether the fields come from the values, for want of a schema.
    fn infers_fields(&self) -> bool {
        let given = matches!(
            self.document,
            Document::Props { .. }
                | Document::Draft {
                    fields: Some(_),
                    ..
                }
        );
        !given
            && self
                .entry
                .as_ref()
                .is_none_or(|entry| frontmatter_fields(entry).is_empty())
    }

    /// The fields the form shows, in order.
    pub fn fields(&self) -> Vec<Field> {
        let mut fields = self.declared_fields();
        if self.is_toml() {
            fields.iter_mut().for_each(require_value);
        }
        fields
    }

    fn is_toml(&self) -> bool {
        match &self.document {
            Document::Frontmatter { parsed, .. } => parsed.doc.format() == DocumentFormat::Toml,
            Document::Data { entry, .. } => entry.format == DataFormat::Toml,
            Document::Draft { doc, .. } => doc.format() == DocumentFormat::Toml,
            Document::Props { .. } => false,
        }
    }

    fn declared_fields(&self) -> Vec<Field> {
        match (&self.document, &self.entry) {
            (
                Document::Props { fields }
                | Document::Draft {
                    fields: Some(fields),
                    ..
                },
                _,
            ) => fields.clone(),
            (_, Some(entry)) if !self.infers_fields() && !self.guesses_fields() => {
                frontmatter_fields(entry).into_iter().cloned().collect()
            }
            _ => self.inferred.clone(),
        }
    }

    /// The values the form shows: as of the last edit or outside change.
    pub fn values(&self) -> &Map<String, Value> {
        &self.values
    }

    pub fn errors(&self) -> &Errors {
        &self.errors
    }

    pub fn is_valid(&self) -> bool {
        self.errors.is_empty()
    }

    /// The value at a path, as the form shows it.
    pub fn value(&self, path: &[PathSegment]) -> Option<Value> {
        self.current_value(path)
    }

    /// The path relative media values resolve against. The data form has
    /// none, as in the TypeScript.
    pub fn document_path(&self) -> Option<&str> {
        match self.document {
            Document::Data { .. } => None,
            _ => Some(&self.path),
        }
    }

    fn current_value(&self, path: &[PathSegment]) -> Option<Value> {
        if let Some(value) = value_in(&self.values, path) {
            return Some(value.clone());
        }
        // An item of what isn't in a list yet.
        let (PathSegment::Index(index), list) = path.split_last()? else {
            return None;
        };
        let value = value_in(&self.values, list)?;
        list_items(&self.field(list)?, value)?.get(*index).cloned()
    }

    /// Whether some value can only be changed in the raw file, wherever in the
    /// form it is.
    pub fn needs_raw(&self) -> bool {
        self.needs_raw
    }

    /// The field at `path`, in the branch the values pick.
    pub fn field(&self, path: &[PathSegment]) -> Option<Field> {
        field_for(&self.fields(), &self.values, path).cloned()
    }

    /// The default the site's build uses for the first missing key on `path`,
    /// and how much of the path leads there.
    fn build_default(&self, path: &[PathSegment]) -> Option<(usize, Value)> {
        if matches!(self.document, Document::Props { .. }) {
            return None;
        }
        let missing = (1..=path.len()).find(|end| self.current_value(&path[..*end]).is_none())?;
        let field = self.field(&path[..missing])?;
        Some((missing, field.options.build_default?))
    }

    /// The value the site has at `path`: the file's, or else the default its
    /// build uses.
    fn effective_value(&self, path: &[PathSegment]) -> Option<Value> {
        self.current_value(path).or_else(|| {
            let (missing, default) = self.build_default(path)?;
            let inside = Map::from_iter([(String::new(), default)]);
            let path = [&["".into()], &path[missing..]].concat();
            value_in(&inside, &path).cloned()
        })
    }

    /// The body below the frontmatter, for the body editor. A data file has
    /// none.
    pub fn body(&self) -> Option<&str> {
        match &self.document {
            Document::Frontmatter { body, parsed, .. } if !parsed.is_data() => Some(body),
            _ => None,
        }
    }

    /// Why the form can't be shown, if it can't.
    pub fn notice(&self) -> Option<FormNotice> {
        match &self.document {
            Document::Frontmatter { parsed, .. } => {
                parsed.error.clone().map(FormNotice::FrontmatterError)
            }
            Document::Data { problem, .. } => {
                problem.as_ref().map(|problem| problem.notice.clone())
            }
            Document::Draft { .. } | Document::Props { .. } => None,
        }
    }

    /// The whole file's text as the form holds it; empty for props.
    pub fn content(&self) -> String {
        match &self.document {
            Document::Frontmatter { parsed, .. } => serialize_file(parsed),
            Document::Data {
                parsed, problem, ..
            } => match problem {
                Some(problem) => problem.content.clone(),
                None => serialize_data_document(parsed),
            },
            Document::Draft { doc, .. } => doc.source().to_string(),
            Document::Props { .. } => String::new(),
        }
    }

    /// The values to save, without those in [`Form::unsaved`].
    pub fn draft_values(&self) -> Map<String, Value> {
        self.file_values()
    }

    /// The file's content changed. Content this form produced is ignored;
    /// anything else (Raw edits, a reload, a schema default) is re-read.
    pub fn sync(&mut self, content: &str) {
        let Document::Data {
            parsed: before,
            entry,
            problem,
        } = &self.document
        else {
            return self.read_again(content, None);
        };
        let parsed = parse_data_document(content, document_format(entry.format));
        let missing = problem.as_ref().and_then(|problem| match problem.notice {
            FormNotice::MissingEntry { problem, .. } => Some(problem),
            _ => None,
        });
        let found = match (missing, before.doc.get(&entry.path)) {
            // The one that's left later can be the other one.
            (Some(EntryProblem::Ambiguous), _) => Err(EntryProblem::Ambiguous),
            (None, Some(Value::Object(_))) => follow_entry(before, &parsed, entry),
            // One that was gone is only back if it's as it was.
            _ => find_entry(&parsed, entry),
        };
        self.read_again(content, Some(found));
    }

    /// The same for an entry of a data document, which is `found` in it. The
    /// open file knows more of how the content came about than the form does:
    /// see [`CurrentFile::found_entry`](crate::current_file::CurrentFile::found_entry).
    pub fn sync_entry(&mut self, content: &str, found: Result<DataEntryRef, EntryProblem>) {
        self.read_again(content, Some(found));
    }

    fn read_again(&mut self, content: &str, found: Option<Result<DataEntryRef, EntryProblem>>) {
        let shown = self.last_emitted.as_deref().unwrap_or(&self.processed);
        if content == shown {
            return;
        }
        self.typing = None;
        let before = self.file_values();
        self.processed = content.to_string();
        self.last_emitted = None;
        self.nulls_written = false;
        match &mut self.document {
            Document::Frontmatter {
                parsed,
                body_prefix: prefix,
                body,
            } => {
                *parsed = parse_entry(&self.path, content);
                *prefix = body_prefix(&parsed.body);
                *body = parsed.body[prefix.len()..].to_string();
                self.values = parsed.doc.plain_values();
            }
            Document::Data { entry, .. } => {
                let Some(found) = found else { return };
                let parsed = parse_data_document(content, document_format(entry.format));
                self.show_entry(parsed, content, found);
                // What it had stays, with everything the user typed.
                if !self.editable() {
                    return;
                }
                self.values = self.file_values();
            }
            Document::Draft { .. } | Document::Props { .. } => return,
        }
        if self.infers_fields() || self.guesses_fields() {
            self.inferred = own_fields(self.entry.as_ref(), &self.values);
        }
        self.keep_held(&before);
        self.refresh();
        self.fit_lists();
    }

    /// Takes a new version of the data document, if it has the entry.
    fn show_entry(
        &mut self,
        next: ParsedDataDocument,
        content: &str,
        found: Result<DataEntryRef, EntryProblem>,
    ) {
        let name = self.entry_name();
        let path = self.path.clone();
        let Document::Data {
            parsed,
            entry,
            problem,
        } = &mut self.document
        else {
            return;
        };
        let notice = match (&next.error, found) {
            (Some(error), _) => FormNotice::DataError(error.clone()),
            (None, Ok(found)) => {
                (*parsed, *entry, *problem) = (next, found, None);
                return;
            }
            (None, Err(problem)) => FormNotice::MissingEntry {
                name,
                path,
                problem,
            },
        };
        *problem = Some(DataProblem {
            notice,
            content: content.to_string(),
        });
    }

    /// The entry of a data document that this form edits.
    pub fn data_entry(&self) -> Option<&DataEntryRef> {
        match &self.document {
            Document::Data { entry, .. } => Some(entry),
            _ => None,
        }
    }

    /// What the user knows the entry of a data document by.
    fn entry_name(&self) -> String {
        let Some(entry) = self.data_entry() else {
            return String::new();
        };
        let positional = self.entry.as_ref().is_some_and(is_positional);
        let title = entry_title(&self.values, positional);
        title.unwrap_or(&entry.id).to_string()
    }

    /// The values of an entry that's gone from its file, as text, with what the
    /// user typed.
    pub fn left_over(&self) -> Option<String> {
        let missing = matches!(self.notice(), Some(FormNotice::MissingEntry { .. }));
        let values = Value::Object(self.values.clone());
        (missing && !self.values.is_empty()).then(|| yaml_text(Some(&values)))
    }

    /// Whether [`Form::add_again`] can bring the entry back.
    pub fn can_add_again(&self) -> bool {
        let gone = matches!(
            self.notice(),
            Some(FormNotice::MissingEntry {
                problem: EntryProblem::Gone,
                ..
            })
        );
        gone && !self.values.is_empty()
    }

    /// Puts an entry that's gone back in the file, where it was if there's
    /// still a place like it. `None` when the file can't have it.
    pub fn add_again(&mut self) -> Option<FormChange> {
        if !self.can_add_again() {
            return None;
        }
        let values = self.file_values();
        let fields = self.fields();
        let Document::Data {
            parsed,
            entry,
            problem,
        } = &mut self.document
        else {
            return None;
        };
        let content = &problem.as_ref()?.content;
        let mut next = parse_data_document(content, document_format(entry.format));
        let (place, list) = entry.path.split_last()?;
        let (value, len) = (Value::Object(values.clone()), next.doc.list_len(list));
        let place = match place {
            PathSegment::Key(_) if next.doc.get(&entry.path).is_some() => return None,
            PathSegment::Key(key) => {
                let options = SetOptions::default();
                next.doc.set(&entry.path, &value, options);
                PathSegment::from(key.as_str())
            }
            PathSegment::Index(index) => {
                next.doc.push(list, &value);
                next.doc.move_item(list, len, *index.min(&len));
                PathSegment::Index(*index.min(&len))
            }
        };
        let path = [list, std::slice::from_ref(&place)].concat();
        write_fields(&mut next.doc, &path, &fields, &values);
        if next.doc.get(&path) != Some(value) {
            return None;
        }
        *entry = entry_at(&next, entry, place)?;
        (*parsed, *problem) = (next, None);
        Some(self.emit())
    }

    fn editable(&self) -> bool {
        self.notice().is_none()
    }

    /// `inside` is the list or object the edit changes a part of.
    fn before_edit(&mut self, inside: &[PathSegment]) {
        self.make_lists(inside);
        if !std::mem::replace(&mut self.nulls_written, true) {
            let fields = self.fields();
            match &mut self.document {
                Document::Frontmatter { parsed, .. } => write_nulls(&mut parsed.doc, &fields, &[]),
                Document::Data { parsed, entry, .. } => {
                    write_nulls(&mut parsed.doc, &fields, &entry.path)
                }
                Document::Draft { .. } | Document::Props { .. } => {}
            }
        }
        self.open_containers(inside);
    }

    fn emit(&mut self) -> FormChange {
        self.refresh();
        self.fit_lists();
        if let Document::Draft { .. } | Document::Props { .. } = self.document {
            return FormChange {
                content: String::new(),
                entry: None,
            };
        }
        // An edit can change the ID, or the content that it goes by.
        if let Document::Data { parsed, entry, .. } = &mut self.document {
            let place = entry.path.last().cloned();
            if let Some(now) = place.and_then(|place| entry_at(parsed, entry, place)) {
                *entry = now;
            }
        }
        self.change()
    }

    fn change(&mut self) -> FormChange {
        let content = self.content();
        self.last_emitted = Some(content.clone());
        FormChange {
            content,
            entry: self.data_entry().cloned(),
        }
    }

    /// Sets (or with `None`, clears) the value at `path`, then recomputes
    /// controlled fields. A value the schema rejects stays out of the document:
    /// see [`Form::unsaved`]. `None` while the form can't be edited.
    pub fn edit(&mut self, path: &[PathSegment], value: Option<Value>) -> Option<FormChange> {
        self.typing = None;
        if !self.editable() {
            return None;
        }
        let field = self.field(path);
        let kind = field.as_ref().map(|field| field.kind.as_str());
        if kind == Some(UNSUPPORTED) || self.is_in_misfit(path) {
            return None;
        }
        let props = matches!(self.document, Document::Props { .. });
        let value = match props {
            true => value,
            false => match self.accept(path, field.as_ref(), value) {
                Some(value) => value,
                None => return Some(self.emit()),
            },
        };
        self.restart_block(path, value.as_ref());
        self.before_edit(&path[..path.len().saturating_sub(1)]);
        let date_field = plain_date_field(field.as_ref());
        let (shown, given) = (path, value.clone());
        let path = &self.file_path(path);
        let collection = self.entry.clone();
        // Inferred fields exist only while their key does, so a cleared
        // control writes "" instead of deleting it, or null where text would be
        // the wrong kind.
        let value = match (value, &field) {
            (None, Some(field))
                if self.infers_fields()
                    && matches!(field.kind.as_str(), "date" | "number" | "boolean") =>
            {
                Some(Value::Null)
            }
            (None, _) if self.infers_fields() => Some(Value::String(String::new())),
            (value, _) => value,
        };
        match &mut self.document {
            Document::Frontmatter { parsed, .. } => {
                match value {
                    None => parsed.doc.delete(path),
                    Some(value) => parsed.doc.set(path, &value, SetOptions { date_field }),
                }
                apply_controlled_templates(&mut parsed.doc, &[], collection.as_ref());
            }
            Document::Data { parsed, entry, .. } => {
                let full = [entry.path.as_slice(), path].concat();
                match value {
                    None => delete_data_value(parsed, &full),
                    Some(value) => set_data_value(parsed, &full, &value, SetOptions { date_field }),
                }
                apply_controlled_templates(&mut parsed.doc, &entry.path, collection.as_ref());
            }
            Document::Draft { doc, .. } => {
                match value {
                    None => doc.delete(path),
                    Some(value) => doc.set(path, &value, SetOptions::default()),
                }
                apply_controlled_templates(doc, &[], collection.as_ref());
            }
            Document::Props { .. } => {
                // A cleared list item keeps an "" placeholder so its row
                // stays; a cleared member or prop drops out.
                let leaf = match (path.len(), path.last()) {
                    (1, _) => value,
                    (_, Some(PathSegment::Index(_))) => {
                        value.or_else(|| Some(Value::String(String::new())))
                    }
                    _ => value,
                };
                update_prop(&mut self.values, path, |_| leaf);
            }
        }
        if !props {
            self.confirm(shown, given.as_ref());
        }
        Some(self.emit())
    }

    /// Whether the value at `path` doesn't fit its field, or is in one that
    /// doesn't. The form only shows those.
    fn is_in_misfit(&self, path: &[PathSegment]) -> bool {
        let fields = self.fields();
        (1..=path.len()).any(|end| {
            let path = &path[..end];
            let is_item = matches!(path.last(), Some(PathSegment::Index(_)));
            let field = field_for(&fields, &self.values, path);
            let found = field.zip(value_in(&self.values, path));
            found.is_some_and(|(field, value)| match is_item {
                _ if field.kind == UNSUPPORTED => true,
                true => misfits_one(field, value),
                false => misfits(field, value),
            })
        })
    }

    /// Text-like input (string, text, a date the picker can't read).
    /// Clearing it removes the key, so optional fields don't leave `key: ""`
    /// behind. A required field keeps an empty value, if it can have one.
    pub fn set_text(&mut self, path: &[PathSegment], text: &str) -> Option<FormChange> {
        let field = self.field(path);
        let several = field.filter(|field| field.options.types.is_some());
        let Some(field) = several else {
            let value = (!text.is_empty()).then(|| Value::String(text.to_string()));
            return self.edit(path, value);
        };
        // A number stays a number, also when it was `5.` on the way to `5.2`.
        let before = match self.typing.take() {
            Some((typed, before)) if typed == path => before,
            _ => self.current_value(path).as_ref().and_then(Scalar::of),
        };
        let value = (!text.is_empty()).then(|| value_of_text(&field, text, before));
        let change = self.edit(path, value);
        self.typing = Some((path.to_vec(), before));
        change
    }

    /// A number input; `None` when cleared.
    pub fn set_number(&mut self, path: &[PathSegment], number: Option<f64>) -> Option<FormChange> {
        self.edit(path, number.map(number_value))
    }

    pub fn set_bool(&mut self, path: &[PathSegment], checked: bool) -> Option<FormChange> {
        self.edit(path, Some(Value::Bool(checked)))
    }

    /// A select or reference choice; `None` when cleared.
    pub fn set_choice(&mut self, path: &[PathSegment], choice: Option<&str>) -> Option<FormChange> {
        let field = self.field(path).filter(|field| field.kind == "select");
        match choice.and_then(|choice| select_value(&field?, choice)) {
            Some(value) => self.edit(path, Some(value)),
            None => self.set_text(path, choice.unwrap_or_default()),
        }
    }

    /// A picked image's output path, or `None` to clear the field.
    pub fn set_image(&mut self, path: &[PathSegment], output: Option<&str>) -> Option<FormChange> {
        self.edit(path, output.map(|output| Value::String(output.to_string())))
    }

    /// A date or date-and-time picker's value, converted back to the
    /// document's own spelling (see [`Control::Date`]).
    pub fn set_date(&mut self, path: &[PathSegment], input: &str) -> Option<FormChange> {
        let raw = as_string(self.current_value(path).as_ref());
        let value = match self.field(path) {
            Some(field) => date_input_value(&field, &raw, input),
            None => input.to_string(),
        };
        self.set_text(path, &value)
    }

    /// Fills a field from a template over the current values; nothing while
    /// a referenced field is empty.
    pub fn regenerate(&mut self, path: &[PathSegment], template: &str) -> Option<FormChange> {
        let values = match &self.document {
            Document::Draft { .. } => self.file_values(),
            _ => self.template_values(),
        };
        let expanded = expand_field_template(template, &values)?;
        self.edit(path, Some(Value::String(expanded)))
    }

    /// Adds an item built from the list field's defaults, or a row for one the
    /// user has to give a value first. A new object item starts expanded.
    pub fn list_append(&mut self, path: &[PathSegment]) -> Option<FormChange> {
        let field = self.field(path)?;
        if self.is_in_misfit(path) {
            return None;
        }
        let objects = field.kind == "object";
        let len = self.list_len(path);
        let value = match new_item_value(&field) {
            Some(value) => value,
            None if matches!(self.document, Document::Props { .. }) => "".into(),
            None => {
                self.editable().then(|| self.list_rows(path, len))?;
                self.hold_item(path, len);
                return Some(self.emit());
            }
        };
        let change = self.list_append_value(path, value)?;
        if objects {
            self.list_rows(path, len).expanded.insert(len);
        }
        Some(change)
    }

    /// Adds a given item, such as a created reference.
    pub fn list_append_value(&mut self, path: &[PathSegment], value: Value) -> Option<FormChange> {
        self.typing = None;
        if !self.editable() || self.is_in_misfit(path) {
            return None;
        }
        let len = self.list_len(path);
        self.list_rows(path, len);
        self.before_edit(path);
        let field = self.field(path);
        let path = &self.file_path(path);
        match &mut self.document {
            Document::Frontmatter { parsed, .. } => match &field {
                Some(field) => parsed.doc.push_field(path, field, &value),
                None => parsed.doc.push(path, &value),
            },
            Document::Data { parsed, entry, .. } => {
                let full = [entry.path.as_slice(), path].concat();
                match &field {
                    Some(field) => parsed.doc.push_field(&full, field, &value),
                    None => append_data_list_item(parsed, &full, &value),
                }
            }
            Document::Draft { doc, .. } => doc.push(path, &value),
            Document::Props { .. } => update_prop(&mut self.values, path, |current| {
                let mut items = match current {
                    Some(Value::Array(items)) => items,
                    _ => Vec::new(),
                };
                items.push(value);
                Some(Value::Array(items))
            }),
        }
        Some(self.emit())
    }

    pub fn list_remove(&mut self, path: &[PathSegment], index: usize) -> Option<FormChange> {
        self.typing = None;
        if !self.editable() || self.is_in_misfit(path) {
            return None;
        }
        let len = self.list_len(path);
        let rows = self.list_rows(path, len);
        if index < rows.ids.len() {
            rows.ids.remove(index);
        }
        rows.expanded = rows
            .expanded
            .iter()
            .filter(|expanded| **expanded != index)
            .map(|expanded| {
                if *expanded > index {
                    expanded - 1
                } else {
                    *expanded
                }
            })
            .collect();
        let key = key_of(path);
        let remap = |item: usize| match item {
            item if item == index => None,
            item if item > index => Some(item - 1),
            item => Some(item),
        };
        self.remap_nested(&key, remap);
        let held = self.is_held_item(&joined(path, index));
        if !held {
            self.before_edit(path);
        }
        let (list, index) = (path, self.file_index(path, index));
        let path = &self.file_path(path);
        self.remap_held(list, remap);
        if held {
            return Some(self.emit());
        }
        match &mut self.document {
            Document::Frontmatter { parsed, .. } => parsed.doc.remove_item(path, index),
            Document::Data { parsed, entry, .. } => {
                remove_data_list_item(parsed, &[entry.path.as_slice(), path].concat(), index)
            }
            Document::Draft { doc, .. } => doc.remove_item(path, index),
            Document::Props { .. } => update_prop(&mut self.values, path, |current| {
                let mut items = match current {
                    Some(Value::Array(items)) => items,
                    _ => Vec::new(),
                };
                if index < items.len() {
                    items.remove(index);
                }
                Some(Value::Array(items))
            }),
        }
        Some(self.emit())
    }

    pub fn list_move(
        &mut self,
        path: &[PathSegment],
        from: usize,
        to: usize,
    ) -> Option<FormChange> {
        self.typing = None;
        if !self.editable() || self.is_in_misfit(path) {
            return None;
        }
        let len = self.list_len(path);
        let rows = self.list_rows(path, len);
        if from < rows.ids.len() {
            let moved = rows.ids.remove(from);
            let at = to.min(rows.ids.len());
            rows.ids.insert(at, moved);
        }
        let remap = move |item: usize| {
            Some(if item == from {
                to
            } else if from < to && item > from && item <= to {
                item - 1
            } else if to < from && item >= to && item < from {
                item + 1
            } else {
                item
            })
        };
        rows.expanded = rows
            .expanded
            .iter()
            .filter_map(|item| remap(*item))
            .collect();
        let key = key_of(path);
        self.remap_nested(&key, remap);
        let held = self.is_held_item(&joined(path, from));
        if !held {
            self.before_edit(path);
        }
        let (list, from) = (path, self.file_index(path, from));
        let path = &self.file_path(path);
        self.remap_held(list, remap);
        if held {
            return Some(self.emit());
        }
        let to = self.file_index(list, to);
        match &mut self.document {
            Document::Frontmatter { parsed, .. } => parsed.doc.move_item(path, from, to),
            Document::Data { parsed, entry, .. } => {
                move_data_list_item(parsed, &[entry.path.as_slice(), path].concat(), from, to)
            }
            Document::Draft { doc, .. } => doc.move_item(path, from, to),
            Document::Props { .. } => update_prop(&mut self.values, path, |current| {
                let mut items = match current {
                    Some(Value::Array(items)) => items,
                    _ => Vec::new(),
                };
                if from < items.len() {
                    let moved = items.remove(from);
                    items.insert(to.min(items.len()), moved);
                }
                Some(Value::Array(items))
            }),
        }
        Some(self.emit())
    }

    /// Shows or collapses an object list item.
    pub fn set_item_expanded(&mut self, path: &[PathSegment], index: usize, expanded: bool) {
        let len = self.list_len(path);
        let rows = self.list_rows(path, len);
        if expanded {
            rows.expanded.insert(index);
        } else {
            rows.expanded.remove(&index);
        }
    }

    /// The body editor's text changed.
    pub fn edit_body(&mut self, text: &str) -> Option<FormChange> {
        if !self.editable() {
            return None;
        }
        let Document::Frontmatter {
            parsed,
            body_prefix,
            body,
        } = &mut self.document
        else {
            return None;
        };
        if parsed.is_data() {
            return None;
        }
        // A body of one line doesn't say how the file's lines end.
        let text = match parsed.newline() == "\r\n" && !text.contains("\r\n") {
            true => text.replace('\n', "\r\n"),
            false => text.to_string(),
        };
        parsed.body = format!("{body_prefix}{text}");
        *body = text;
        Some(self.change())
    }

    fn list_len(&self, path: &[PathSegment]) -> usize {
        self.shown_items(path).map_or(0, |items| items.len())
    }

    /// The items the list at `path` has in the form.
    fn shown_items(&self, path: &[PathSegment]) -> Option<Vec<Value>> {
        let value = self.effective_value(path)?;
        Some(list_items(&self.field(path)?, &value)?.into_owned())
    }

    fn list_rows(&mut self, path: &[PathSegment], len: usize) -> &mut ListRows {
        self.lists
            .entry(key_of(path))
            .or_insert_with(|| ListRows::new(len))
    }

    /// Lists nested inside the items of the list at `key` follow their item
    /// when it moves; those inside a removed item are forgotten.
    fn remap_nested(&mut self, key: &str, remap: impl Fn(usize) -> Option<usize>) {
        let prefix = format!("{key}.");
        let nested: Vec<String> = self
            .lists
            .keys()
            .filter(|candidate| candidate.starts_with(&prefix))
            .cloned()
            .collect();
        let mut moved = Vec::new();
        for old in nested {
            let Some(rows) = self.lists.remove(&old) else {
                continue;
            };
            let rest = &old[prefix.len()..];
            let (index, tail) = rest.split_once('.').unwrap_or((rest, ""));
            let Some(index) = index.parse::<usize>().ok().and_then(&remap) else {
                continue;
            };
            let new = if tail.is_empty() {
                format!("{prefix}{index}")
            } else {
                format!("{prefix}{index}.{tail}")
            };
            moved.push((new, rows));
        }
        self.lists.extend(moved);
    }

    /// Lists whose length changed from outside get ids for new items.
    fn fit_lists(&mut self) {
        let keys: Vec<String> = self.lists.keys().cloned().collect();
        for key in keys {
            let path: Vec<PathSegment> = key
                .split('.')
                .map(|part| match part.parse::<usize>() {
                    Ok(index) => PathSegment::Index(index),
                    Err(_) => PathSegment::Key(part.to_string()),
                })
                .collect();
            let len = self.list_len(&path);
            if let Some(rows) = self.lists.get_mut(&key) {
                rows.fit(len);
            }
        }
    }

    /// The rows to draw, one per visible field.
    pub fn rows(&self, context: &FormContext) -> Vec<FieldRow> {
        if !self.editable() {
            return Vec::new();
        }
        self.fields()
            .iter()
            .filter(|field| field_applies(field, &self.values))
            .filter_map(|field| {
                self.row(field, vec![PathSegment::Key(field.name.clone())], context)
            })
            .collect()
    }

    fn row(
        &self,
        field: &Field,
        path: Vec<PathSegment>,
        context: &FormContext,
    ) -> Option<FieldRow> {
        if field.hidden == Some(true) {
            return None;
        }
        Some(if field.is_list() && field.kind != UNSUPPORTED {
            self.list_row(field, path, context)
        } else {
            self.single_row(field, path, context)
        })
    }

    fn template_values(&self) -> Map<String, Value> {
        self.outside_values
            .clone()
            .unwrap_or_else(|| self.values.clone())
    }

    fn shell(
        &self,
        field: &Field,
        path: Vec<PathSegment>,
        control: Control,
        mut actions: Vec<FieldAction>,
        context: &FormContext,
    ) -> FieldRow {
        let key = key_of(&path);
        let label = label_text(field);
        if label.is_none() {
            actions.clear();
        } else if image_pickable(field) {
            let values = self.template_values();
            let current = as_string(self.current_value(&path).as_ref());
            let media = if current.is_empty() {
                resolve_media(context.config, field, Some(&values))
            } else {
                resolve_media_for_value(context.config, field, &current, &values)
            };
            if let Some(media) = media {
                let cdn_source = field_cdn_source(context.config, field, &media);
                actions.insert(0, FieldAction::PickImage { media, cdn_source });
            }
        }
        let value = self.current_value(&path);
        let text = matches!(field.kind.as_str(), "string" | "text" | "number");
        let default = field.options.build_default.as_ref().filter(|_| text);
        let error = self.errors.get(&key).map(str::to_string);
        let inherited = field.options.inherited.as_ref();
        let inherited = inherited
            .filter(|inherited| inherited.joined || value.is_none())
            .map(inherited_text);
        FieldRow {
            unsaved: self.is_unsaved(&path),
            hint: hint(field, value.as_ref()).filter(|_| error.is_none()),
            placeholder: default
                .map(|default| as_string(Some(default)))
                .filter(|text| !text.is_empty() && value.is_none()),
            error,
            key,
            path,
            name: field.name.clone(),
            kind: field.kind.clone(),
            label,
            required: field.required == Some(true),
            description: field.description.clone().filter(|text| !text.is_empty()),
            inherited,
            locked: is_locked_field(field),
            actions,
            control,
        }
    }

    fn single_row(&self, field: &Field, path: Vec<PathSegment>, context: &FormContext) -> FieldRow {
        // Text the build fills in isn't text the user can clear, so it isn't
        // shown as theirs, unless it's part of something that is.
        let typed = matches!(field.kind.as_str(), "string" | "text" | "number" | "image");
        let parent = &path[..path.len() - 1];
        let value = if typed && (parent.is_empty() || self.current_value(parent).is_some()) {
            self.current_value(&path)
        } else {
            self.effective_value(&path)
        };
        let names: Vec<String> = path
            .iter()
            .filter_map(|segment| match segment {
                PathSegment::Key(key) => Some(key.clone()),
                PathSegment::Index(_) => None,
            })
            .collect();
        let entry = self.entry.as_ref();
        let template_schema = entry.and_then(|entry| field_schema(entry, &names));
        let templatable = !path
            .iter()
            .any(|segment| matches!(segment, PathSegment::Index(_)));
        let mut actions = Vec::new();
        // Component props have no `.posto` templates of their own.
        let props = matches!(self.document, Document::Props { .. });
        if templatable && self.entry.is_some() && context.developer_mode && !props {
            actions.push(FieldAction::Template {
                names: names.clone(),
                has_template: template_schema
                    .and_then(|schema| schema.template.as_deref())
                    .is_some_and(|template| !template.is_empty()),
            });
            actions.push(FieldAction::Rows {
                names,
                customized: template_schema.and_then(|schema| schema.rows).unwrap_or(1) > 1,
            });
        }
        if field.kind == "reference" {
            actions.push(create_reference_action(context.config, field));
        }
        let locked = is_locked_field(field);
        let text = as_string(value.as_ref());
        let misfit = value.as_ref().filter(|value| misfits_one(field, value));
        let control = match field.kind.as_str() {
            _ if misfit.is_some() => Control::Unsupported {
                value: yaml_text(misfit),
            },
            "string" => {
                let controlled = template_schema
                    .is_some_and(|schema| schema.edit_behavior == TemplateEditBehavior::Controlled);
                let regenerate = template_schema
                    .filter(|schema| schema.edit_behavior == TemplateEditBehavior::Manual)
                    .and_then(|schema| schema.template.clone())
                    .filter(|template| !template.is_empty());
                let suggestions = self.suggestions(field, &path, &text);
                Control::Text {
                    value: text,
                    rows: template_schema.and_then(|schema| schema.rows).unwrap_or(1),
                    disabled: locked || controlled,
                    regenerate,
                    suggestions,
                }
            }
            "number" => Control::Number {
                value: value.as_ref().and_then(Value::as_f64),
                text,
                min: field.options.min.as_ref().and_then(Number::as_f64),
                max: field.options.max.as_ref().and_then(Number::as_f64),
                disabled: locked,
            },
            "date" => {
                let (granularity, value) = date_control(field, &text);
                Control::Date {
                    value,
                    granularity,
                    disabled: locked,
                }
            }
            "boolean" => Control::Boolean {
                checked: value == Some(Value::Bool(true)),
            },
            "select" => Control::Select {
                value: (!text.is_empty()).then_some(text),
                options: Arc::new(select_values(field)),
                clearable: field.required != Some(true),
            },
            "image" => Control::Image(self.image_control(field, &text, context)),
            "reference" => match image_library(context.config, field, context) {
                Some(library) => Control::ImageLibraryReference {
                    value,
                    library: library.clone(),
                },
                None => self.reference_control(field, &text, context),
            },
            UNSUPPORTED => Control::Unsupported {
                value: yaml_text(value.as_ref()),
            },
            "object" => {
                let children = field.fields.iter().flatten();
                let mut children: Vec<_> = children
                    .filter(|child| {
                        let record = value.as_ref().and_then(Value::as_object);
                        field_applies(child, record.unwrap_or(&Map::new()))
                    })
                    .filter_map(|child| self.row(child, joined(&path, child.name.clone()), context))
                    .collect();
                if field.options.block_key.is_some() {
                    children.iter_mut().for_each(without_templates);
                }
                Control::Object { children }
            }
            // `text`, and anything the form doesn't know how to show.
            _ => Control::LongText { value: text },
        };
        self.shell(field, path, control, actions, context)
    }

    fn suggestions(&self, field: &Field, path: &[PathSegment], text: &str) -> Vec<String> {
        let Some(known) = &field.options.suggestions else {
            return Vec::new();
        };
        let list = match path.split_last() {
            Some((PathSegment::Index(_), list)) => self.shown_items(list),
            _ => None,
        };
        let taken: Vec<_> = list.iter().flatten().filter_map(Value::as_str).collect();
        suggestions(known, text, &taken)
    }

    fn image_control(&self, field: &Field, value: &str, context: &FormContext) -> ImageControl {
        let values = self.template_values();
        let media = resolve_media(context.config, field, Some(&values));
        let preview_path = if value.is_empty() {
            None
        } else if is_remote_media_url(value) {
            Some(value.to_string())
        } else {
            Reference {
                root: context.root,
                config: context.config,
                document: self.document_path(),
                field,
                values: &values,
                value,
            }
            .file()
        };
        let cdn_source = media
            .as_ref()
            .and_then(|media| field_cdn_source(context.config, field, media));
        ImageControl {
            value: value.to_string(),
            media,
            preview_path,
            cdn_source,
        }
    }

    fn reference_control(&self, field: &Field, value: &str, context: &FormContext) -> Control {
        let collection = reference_collection(context.config, field);
        let mut options = reference_choices(field, context);
        if !value.is_empty() && !options.iter().any(|option| option.value == value) {
            Arc::make_mut(&mut options).insert(
                0,
                SelectValue {
                    value: value.to_string(),
                    label: format!("{value} (missing)"),
                },
            );
        }
        Control::Reference {
            value: (!value.is_empty()).then(|| value.to_string()),
            options,
            clearable: field.required != Some(true),
            placeholder: collection
                .is_none()
                .then(|| "Unknown collection".to_string()),
        }
    }

    fn list_row(&self, field: &Field, path: Vec<PathSegment>, context: &FormContext) -> FieldRow {
        let value = self.effective_value(&path).unwrap_or_default();
        let Some(items) = list_items(field, &value) else {
            let value = yaml_text(Some(&value));
            let control = Control::Unsupported { value };
            return self.shell(field, path, control, Vec::new(), context);
        };
        let (min, max) = list_limits(field);
        let item_field = Field {
            list: None,
            label: Some(Label::Hidden(false)),
            required: Some(false),
            ..field.clone()
        };
        let objects = field.kind == "object";
        let thumbnails = image_descendant(field, None).is_some();
        let state = self.lists.get(&key_of(&path));
        let list_items = items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                let id = state
                    .and_then(|state| state.ids.get(index).copied())
                    .unwrap_or(index as u64);
                let expanded = state.is_some_and(|state| state.expanded.contains(&index));
                let item_path = joined(&path, index);
                let preview = image_descendant(field, Some(item));
                let show = !objects || expanded;
                ListItem {
                    id,
                    index,
                    expanded,
                    summary: if objects {
                        self.item_summary(field, preview.as_ref(), item, index, context)
                    } else {
                        String::new()
                    },
                    thumbnail: preview.as_ref().and_then(|(image, image_path)| {
                        self.thumbnail(image, image_path, item, context)
                    }),
                    row: show.then(|| Box::new(self.single_row(&item_field, item_path, context))),
                }
            })
            .collect();
        let mut actions = Vec::new();
        if field.kind == "reference" {
            actions.push(create_reference_action(context.config, field));
        }
        let control = Control::List(ListControl {
            items: list_items,
            objects,
            thumbnails,
            can_add: !max.is_some_and(|max| items.len() as f64 >= max),
            can_remove: items.len() as f64 > min.unwrap_or(0.0),
        });
        self.shell(field, path, control, actions, context)
    }

    /// A line for a collapsed item: which kind of block it is, and what its
    /// first value is.
    fn item_summary(
        &self,
        field: &Field,
        preview: Option<&(&Field, Vec<String>)>,
        item: &Value,
        index: usize,
        context: &FormContext,
    ) -> String {
        let Some(key) = &field.options.block_key else {
            let text = self.item_text(field, preview, item, context);
            return text.unwrap_or_else(|| format!("Item {}", index + 1));
        };
        let mut fields = field.fields.iter().flatten();
        let choices = fields.find(|field| field.name == *key).map(select_values);
        let kind = as_string(item.get(key));
        let choice = choices
            .into_iter()
            .flatten()
            .find(|choice| choice.value == kind);
        let kind = choice.map_or(kind, |choice| choice.label);
        let text = self.item_text(field, preview, item, context);
        match (kind.is_empty(), text) {
            (true, text) => text.unwrap_or_else(|| format!("Item {}", index + 1)),
            (false, Some(text)) => format!("{kind}: {text}"),
            (false, None) => kind,
        }
    }

    fn item_text(
        &self,
        field: &Field,
        preview: Option<&(&Field, Vec<String>)>,
        item: &Value,
        context: &FormContext,
    ) -> Option<String> {
        let empty = Map::new();
        let record = item.as_object().unwrap_or(&empty);
        if let Some((_, image_path)) = preview {
            if let Some(value) = descendant_string(&Value::Object(record.clone()), image_path) {
                return Some(value.rsplit('/').next().unwrap_or(&value).to_string());
            }
        }
        let is_kind = |child: &&Field| field.options.block_key.as_ref() == Some(&child.name);
        let children = field.fields.iter().flatten();
        for child in children.filter(|child| !is_kind(child) && field_applies(child, record)) {
            match record.get(&child.name) {
                Some(Value::String(text)) if !crate::date_values::js_trim(text).is_empty() => {
                    return Some(if child.kind == "reference" {
                        reference_label(context, child, text)
                    } else {
                        text.clone()
                    });
                }
                Some(number @ Value::Number(_)) => return Some(as_string(Some(number))),
                _ => {}
            }
        }
        None
    }

    fn thumbnail(
        &self,
        image: &Field,
        image_path: &[String],
        item: &Value,
        context: &FormContext,
    ) -> Option<String> {
        let record = Value::Object(item.as_object().cloned().unwrap_or_default());
        let value = descendant_string(&record, image_path)?;
        if is_remote_media_url(&value) {
            return Some(value);
        }
        Reference {
            root: context.root,
            config: context.config,
            document: self.document_path(),
            field: image,
            values: &self.template_values(),
            value: &value,
        }
        .file()
    }
}

/// Templates are for a field that every entry has, which one in a block isn't.
fn without_templates(row: &mut FieldRow) {
    row.actions.retain(|action| {
        !matches!(
            action,
            FieldAction::Template { .. } | FieldAction::Rows { .. }
        )
    });
    if let Control::Object { children } = &mut row.control {
        children.iter_mut().for_each(without_templates);
    }
}

fn create_reference_action(config: &SiteConfig, field: &Field) -> FieldAction {
    let collection = reference_collection(config, field).filter(|entry| takes_entries(entry));
    let fallback = field.options.collection.as_deref().unwrap_or("item");
    let label = collection
        .map(|collection| {
            collection
                .label
                .clone()
                .unwrap_or_else(|| collection.name.clone())
        })
        .unwrap_or_else(|| fallback.to_string());
    FieldAction::CreateReference {
        collection: collection.map(|collection| collection.name.clone()),
        title: if collection.is_some() {
            format!("Create {label}")
        } else {
            "Reference collection is unavailable".to_string()
        },
    }
}

fn body_prefix(body: &str) -> String {
    if body.starts_with("\r\n") {
        "\r\n".to_string()
    } else if body.starts_with('\n') {
        "\n".to_string()
    } else {
        String::new()
    }
}

/// Values as a document to edit.
fn record_doc(values: &Map<String, Value>) -> EditableDoc {
    let source = serde_json::to_string(values).unwrap_or_default();
    EditableDoc::parse(&source, DocumentFormat::Json)
}

/// Writes a props form edit: `update` gets the value at `path` (the prop
/// itself, or a member or item inside it) and returns its new value, `None`
/// to drop it. Containers along the way are made as needed, like
/// `setNestedValue` in `MdxNodes.tsx`.
fn update_prop(
    values: &mut Map<String, Value>,
    path: &[PathSegment],
    update: impl FnOnce(Option<Value>) -> Option<Value>,
) {
    let Some((first, rest)) = path.split_first() else {
        return;
    };
    let name = match first {
        PathSegment::Key(key) => key.clone(),
        PathSegment::Index(index) => index.to_string(),
    };
    match set_nested(values.get(&name).cloned(), rest, update) {
        Some(value) => {
            values.insert(name, value);
        }
        None => {
            values.shift_remove(&name);
        }
    }
}

fn set_nested(
    container: Option<Value>,
    path: &[PathSegment],
    update: impl FnOnce(Option<Value>) -> Option<Value>,
) -> Option<Value> {
    let Some((first, rest)) = path.split_first() else {
        return update(container);
    };
    match first {
        PathSegment::Index(index) => {
            let mut items = match container {
                Some(Value::Array(items)) => items,
                _ => Vec::new(),
            };
            if items.len() <= *index {
                items.resize(index + 1, Value::Null);
            }
            let current = std::mem::take(&mut items[*index]);
            let current = (!current.is_null()).then_some(current);
            items[*index] = set_nested(current, rest, update).unwrap_or(Value::Null);
            Some(Value::Array(items))
        }
        PathSegment::Key(key) => {
            let mut record = match container {
                Some(Value::Object(record)) => record,
                _ => Map::new(),
            };
            match set_nested(record.get(key).cloned(), rest, update) {
                Some(value) => {
                    record.insert(key.clone(), value);
                }
                None => {
                    record.shift_remove(key);
                }
            }
            Some(Value::Object(record))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use posto_core::project::detect::ProjectType;
    use serde_json::json;

    fn fields(value: Value) -> Vec<Field> {
        serde_json::from_value(value).expect("fields")
    }

    fn map(value: Value) -> Map<String, Value> {
        match value {
            Value::Object(map) => map,
            _ => Map::new(),
        }
    }

    fn key(name: &str) -> PathSegment {
        PathSegment::Key(name.to_string())
    }

    fn context(config: &SiteConfig) -> FormContext<'_> {
        static GENERIC: LazyLock<Project> = LazyLock::new(|| ProjectType::Generic.into());
        FormContext {
            config,
            root: "/site",
            groups: &[],
            project: &GENERIC,
            developer_mode: true,
            choices: None,
        }
    }

    #[test]
    fn props_edit_values_in_place_without_defaults() {
        let props_fields = fields(json!([
            {"name": "title", "type": "string", "required": true},
            {"name": "count", "type": "number", "default": 3},
            {"name": "links", "type": "object", "list": true, "fields": [
                {"name": "label", "type": "string"}, {"name": "href", "type": "string"}
            ]},
            {"name": "tags", "type": "string", "list": true}
        ]));
        let values =
            map(json!({"title": "Hi", "links": [{"label": "A", "href": "/a"}], "extra": "{x}"}));
        let mut form = Form::props("/site/posts/a.mdx", props_fields, values);
        assert_eq!(form.document_path(), Some("/site/posts/a.mdx"));
        assert!(form.notice().is_none());

        let change = form.set_text(&[key("title")], "Hello").expect("editable");
        assert_eq!(
            change,
            FormChange {
                content: String::new(),
                entry: None,
            }
        );
        // No default for `count` was written; keys keep their order.
        let keys: Vec<_> = form.values().keys().cloned().collect();
        assert_eq!(keys, ["title", "links", "extra"]);

        // Clearing removes the key and the form reports it invalid.
        form.set_text(&[key("title")], "").expect("editable");
        assert!(!form.is_valid());
        assert!(!form.values().contains_key("title"));

        // A cleared member drops out; a cleared list item keeps "".
        form.set_text(&[key("links"), 0.into(), key("href")], "");
        form.list_append_value(&[key("tags")], json!("a"));
        form.set_text(&[key("tags"), 0.into()], "");
        assert_eq!(
            Value::Object(form.values().clone()),
            json!({"links": [{"label": "A"}], "extra": "{x}", "tags": [""]})
        );

        form.set_text(&[key("title")], "Back");
        let keys: Vec<_> = form.values().keys().cloned().collect();
        assert_eq!(keys, ["links", "extra", "tags", "title"]);
    }

    #[test]
    fn props_values_from_outside_keep_list_rows() {
        let props_fields = fields(json!([
            {"name": "links", "type": "object", "list": true, "fields": [{"name": "label", "type": "string"}]}
        ]));
        let values = map(json!({"links": [{"label": "A"}, {"label": "B"}]}));
        let mut form = Form::props("/site/a.mdx", props_fields, values);
        let links = [key("links")];
        form.list_append(&links).expect("appended");
        form.list_move(&links, 2, 0).expect("moved");
        let config = SiteConfig::default();
        let ids = |form: &Form| match &form.rows(&context(&config))[0].control {
            Control::List(list) => list
                .items
                .iter()
                .map(|item| (item.id, item.expanded))
                .collect::<Vec<_>>(),
            other => panic!("not a list: {other:?}"),
        };
        let before = ids(&form);
        assert_eq!(before, [(2, true), (0, false), (1, false)]);

        // The same values change nothing; new values keep ids and expansion.
        form.set_values(form.values().clone());
        assert_eq!(ids(&form), before);
        form.set_values(map(
            json!({"links": [{"label": "C"}, {"label": "A"}, {"label": "B"}, {"label": "D"}]}),
        ));
        assert_eq!(ids(&form), [(2, true), (0, false), (1, false), (3, false)]);
        assert_eq!(
            form.value(&[key("links"), 0.into(), key("label")]),
            Some(json!("C"))
        );
    }

    #[test]
    fn finds_the_first_unsaved_field_inside_of_closed_items() {
        let entry = Collection {
            fields: fields(json!([
                {"name": "zoo", "type": "string"},
                {"name": "links", "type": "object", "list": true, "fields": [
                    {"name": "url", "type": "number", "options": {"max": 5}}
                ]},
                {"name": "age", "type": "number", "options": {"max": 5}}
            ])),
            ..Collection::default()
        };
        let content = "---\nzoo: a\nlinks:\n  - url: 1\n  - url: 2\nage: 3\n---\n";
        let mut form = Form::frontmatter("/site/a.md", content, Some(entry));
        let config = SiteConfig::default();
        assert_eq!(first_unsaved(&form.rows(&context(&config))), None);
        let url: Vec<PathSegment> = vec!["links".into(), 1.into(), "url".into()];
        form.set_number(&["age".into()], Some(9.0));
        form.set_number(&url, Some(9.0));
        assert_eq!(first_unsaved(&form.rows(&context(&config))), Some("age"));
        form.open_unsaved();
        let rows = form.rows(&context(&config));
        assert_eq!(first_unsaved(&rows), Some("links.1.url"));
    }

    #[test]
    fn only_values_without_a_control_need_the_raw_file() {
        let needs = |kind: &str| {
            let entry = Collection {
                fields: fields(json!([
                    {"name": "seo", "type": "object", "fields": [{"name": "meta", "type": kind}]}
                ])),
                ..Collection::default()
            };
            let content = "---\nseo:\n  meta: a\n---\n";
            let form = Form::frontmatter("/site/a.md", content, Some(entry));
            form.needs_raw()
        };
        assert!(needs(UNSUPPORTED));
        assert!(!needs("string"));
    }

    #[test]
    fn rows_describe_each_field() {
        let entry: Collection = serde_json::from_value(json!({
            "name": "posts", "type": "collection", "path": "posts",
            "fieldSchemas": {"summary": {"template": "{fields.title}", "editBehavior": "controlled", "rows": 3}},
            "fields": [
                {"name": "title", "type": "string", "required": true, "description": "Shown on the page"},
                {"name": "summary", "type": "string"},
                {"name": "date", "type": "date"},
                {"name": "taken", "type": "date"},
                {"name": "draft", "type": "boolean"},
                {"name": "kind", "type": "select", "options": {"values": ["a", "b"]}},
                {"name": "secret", "type": "string", "hidden": true},
                {"name": "tags", "type": "string", "list": {"max": 1}},
                {"name": "author", "type": "reference", "options": {"collection": "people"}}
            ]
        }))
        .expect("entry");
        let content = "---\ntitle: Hello\ndate: Jul 08 2022\ntaken: 2026-10-06T14:27:43\ndraft: true\ntags: [x]\nauthor: people/ada.md\n---\nBody\n";
        let form = Form::frontmatter("/site/posts/a.md", content, Some(entry));
        let config = SiteConfig::default();
        let rows = form.rows(&context(&config));
        let names: Vec<_> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(
            names,
            ["title", "summary", "date", "taken", "draft", "kind", "tags", "author"]
        );
        assert_eq!(rows[0].description.as_deref(), Some("Shown on the page"));
        assert!(rows[0].required);
        assert!(matches!(
            &rows[1].control,
            Control::Text {
                rows: 3,
                disabled: true,
                ..
            }
        ));
        assert!(matches!(
            &rows[1].actions[..],
            [
                FieldAction::Template {
                    has_template: true,
                    ..
                },
                FieldAction::Rows {
                    customized: true,
                    ..
                }
            ]
        ));
        assert_eq!(
            rows[2].control,
            Control::Date {
                value: "2022-07-08".into(),
                granularity: DateGranularity::Date,
                disabled: false
            }
        );
        assert_eq!(
            rows[3].control,
            Control::Date {
                value: "2026-10-06T14:27:43".into(),
                granularity: DateGranularity::DateTime,
                disabled: false
            }
        );
        assert_eq!(rows[4].control, Control::Boolean { checked: true });
        let Control::List(tags) = &rows[6].control else {
            panic!("tags is a list")
        };
        assert!(!tags.can_add);
        assert_eq!(
            tags.items[0].row.as_ref().map(|row| row.label.clone()),
            Some(None)
        );
        let Control::Reference {
            options,
            placeholder,
            ..
        } = &rows[7].control
        else {
            panic!("reference")
        };
        assert_eq!(options[0].label, "people/ada.md (missing)");
        assert_eq!(placeholder.as_deref(), Some("Unknown collection"));
        assert!(matches!(
            &rows[7].actions[..],
            [
                ..,
                FieldAction::CreateReference {
                    collection: None,
                    ..
                }
            ]
        ));
        assert_eq!(form.body(), Some("Body\n"));
    }

    #[test]
    fn bodies_get_the_line_endings_of_the_frontmatter() {
        let content = "---\r\ntitle: a\r\n---\r\nOne";
        let mut form = Form::frontmatter("/site/posts/a.md", content, None);
        let change = form.edit_body("One\n\nTwo").expect("editable");
        assert_eq!(change.content, "---\r\ntitle: a\r\n---\r\nOne\r\n\r\nTwo");
    }

    #[test]
    fn edits_keep_the_documents_date_spelling_and_echoes_are_ignored() {
        let entry: Collection = serde_json::from_value(json!({
            "name": "posts", "type": "collection", "path": "posts",
            "fields": [{"name": "date", "type": "date"}, {"name": "draft", "type": "boolean", "default": false}]
        }))
        .expect("entry");
        let content = "---\n# when\ndate: Jul 08 2022\n---\n\nBody\n";
        let mut form = Form::frontmatter("/site/posts/a.md", content, Some(entry));
        let change = form
            .set_date(&[key("date")], "2022-07-09")
            .expect("editable");
        assert_eq!(
            change.content,
            "---\n# when\ndate: \"Jul 09 2022\"\n---\n\nBody\n"
        );
        form.sync(&change.content);
        let change = form.edit_body("New").expect("editable");
        assert!(change.content.ends_with("---\n\nNew"));
        // Undone outside the app, back to how it was opened.
        form.sync(content);
        assert_eq!(form.body(), Some("Body\n"));
        assert_eq!(form.content(), content);
        form.sync("---\ndate: 2020-01-01\n---\nOutside");
        assert_eq!(form.body(), Some("Outside"));
        assert_eq!(form.value(&[key("date")]), Some(json!("2020-01-01")));
    }

    /// Ported from `date-field-granularity.test.tsx`: a capture time gets a
    /// date-and-time control that keeps the time; a plain date keeps the
    /// date control.
    #[test]
    fn date_controls_follow_the_values_granularity() {
        let field = fields(json!([{"name": "taken_at", "type": "date"}])).remove(0);
        assert_eq!(
            date_control(&field, "2026-10-06T14:27:43"),
            (DateGranularity::DateTime, "2026-10-06T14:27:43".to_string())
        );
        assert_eq!(
            date_input_value(&field, "2026-10-06T14:27:43", "2026-10-07T09:05:12"),
            "2026-10-07T09:05:12"
        );
        assert_eq!(
            date_control(&field, "2026-10-06"),
            (DateGranularity::Date, "2026-10-06".to_string())
        );
        assert_eq!(date_control(&field, "someday").0, DateGranularity::Text);
    }

    /// Ported from `field-list-identity.test.tsx`: editing an item keeps
    /// its row (the UI keys inputs by the id, so focus stays).
    #[test]
    fn list_rows_keep_their_ids_while_values_change() {
        let mut form = Form::frontmatter("/repo/post.md", "---\ntags:\n  - first\n---\n", None);
        let config = SiteConfig::default();
        let items = |form: &Form| match &form.rows(&context(&config))[0].control {
            Control::List(list) => list
                .items
                .iter()
                .map(|item| (item.id, item.row.as_ref().map(|row| row.control.clone())))
                .collect::<Vec<_>>(),
            other => panic!("not a list: {other:?}"),
        };
        let before = items(&form);
        let change = form
            .set_text(&[key("tags"), 0.into()], "first edit")
            .expect("editable");
        form.sync(&change.content);
        let after = items(&form);
        assert_eq!(after[0].0, before[0].0);
        assert!(matches!(&after[0].1, Some(Control::Text { value, .. }) if value == "first edit"));
    }

    #[test]
    fn broken_frontmatter_shows_a_notice_and_refuses_edits() {
        let mut form = Form::frontmatter("/site/a.md", "---\ntitle: [\n---\n", None);
        assert_eq!(form.notice().map(|notice| notice.message()).as_deref(), Some("Form editing is unavailable: the frontmatter has a YAML syntax error. Fix it in the raw file view."));
        assert!(form.set_text(&[key("title")], "x").is_none());
    }

    /// A schema with a default, which edits don't write.
    fn posts() -> Collection {
        serde_json::from_value(json!({
            "name": "posts", "type": "collection", "path": "posts",
            "fields": [
                {"name": "title", "type": "string"},
                {"name": "date", "type": "date"},
                {"name": "draft", "type": "boolean", "default": false},
                {"name": "gallery", "type": "object", "list": true, "fields": [
                    {"name": "src", "type": "string"}
                ]}
            ]
        }))
        .expect("entry")
    }

    #[test]
    fn edits_keep_each_files_frontmatter_format() {
        let cases = [
            (
                "+++\ntitle = 'One' # c\ndate = 2024-02-01\n+++\n\nBody\n",
                "+++\ntitle = \"Two\" # c\ndate = 2025-01-02\n\n[[gallery]]\nsrc = \"a.png\"\n+++\n\nNew\n",
            ),
            (
                "{\n  \"title\": \"One\",\n  \"date\": \"2024-02-01\"\n}\n\nBody\n",
                "{\n  \"title\": \"Two\",\n  \"date\": \"2025-01-02\",\n  \"gallery\": [\n    {\n      \"src\": \"a.png\"\n    }\n  ]\n}\n\nNew\n",
            ),
            (
                "\u{feff}--- \r\ntitle: One\r\ndate: 2024-02-01\r\n---\r\n\r\nBody\r\n",
                "\u{feff}--- \r\ntitle: \"Two\"\r\ndate: 2025-01-02\r\ngallery:\r\n  - src: \"a.png\"\r\n---\r\n\r\nNew\r\n",
            ),
        ];
        for (before, after) in cases {
            let mut form = Form::frontmatter("/site/posts/a.md", before, Some(posts()));
            assert_eq!(form.content(), before);
            form.set_text(&[key("title")], "Two").expect("editable");
            form.set_date(&[key("date")], "2025-01-02")
                .expect("editable");
            form.list_append(&[key("gallery")]).expect("editable");
            form.set_text(&[key("gallery"), 0.into(), key("src")], "a.png")
                .expect("editable");
            let change = form.edit_body("New\n").expect("editable");
            assert_eq!(change.content, after);
        }
    }

    #[test]
    fn a_body_edit_changes_nothing_else() {
        let mut form = Form::frontmatter(
            "/site/posts/a.md",
            "+++\ntitle = 'One'\n+++\nBody",
            Some(posts()),
        );
        let change = form.edit_body("New").expect("editable");
        assert_eq!(change.content, "+++\ntitle = 'One'\n+++\nNew");
    }

    #[test]
    fn unreadable_frontmatter_is_read_only() {
        let cases = [
            (
                "---js\n{ title: 1 }\n---\nBody\n",
                "the frontmatter is JavaScript (---js), which Posto doesn't change. Edit it",
            ),
            (
                "---\ntitle: x\n",
                "the frontmatter that starts with --- is never closed. Fix it",
            ),
            (
                "+++\ntitle = \n+++\n",
                "the frontmatter has a TOML syntax error. Fix it",
            ),
        ];
        for (content, message) in cases {
            let mut form = Form::frontmatter("/site/posts/a.md", content, Some(posts()));
            assert_eq!(
                form.notice().map(|notice| notice.message()),
                Some(format!(
                    "Form editing is unavailable: {message} in the raw file view."
                ))
            );
            assert_eq!(form.set_text(&[key("title")], "x"), None);
            assert_eq!(form.edit_body("x"), None);
            assert_eq!(form.content(), content);
        }
    }

    #[test]
    fn values_without_a_schema_keep_their_kind() {
        let content = "---\ndate: 2024-02-01 10:00:00\nzoned: 2024-02-01 10:00:00 +0200\nquoted: '2024-02-01'\ncount: 2\n---\n";
        let mut form = Form::frontmatter("/site/a.md", content, None);
        for name in ["date", "zoned"] {
            assert_eq!(
                form.fields()
                    .iter()
                    .find(|f| f.name == name)
                    .map(|f| f.kind.as_str()),
                Some("date")
            );
            form.set_date(&[key(name)], "2025-03-04T11:30:00")
                .expect("editable");
        }
        form.set_date(&[key("quoted")], "2025-03-04")
            .expect("editable");
        form.set_number(&[key("count")], Some(3.0))
            .expect("editable");
        assert_eq!(
            form.content(),
            "---\ndate: 2025-03-04 11:30:00\nzoned: 2025-03-04 11:30:00 +0200\nquoted: \"2025-03-04\"\ncount: 3\n---\n"
        );
        form.set_number(&[key("count")], None).expect("editable");
        form.set_date(&[key("date")], "").expect("editable");
        assert_eq!(form.value(&[key("count")]), Some(Value::Null));
        assert_eq!(form.value(&[key("date")]), Some(Value::Null));
        // The date's row is still there, and still writes a date.
        form.set_date(&[key("date")], "2025-03-04")
            .expect("editable");
        assert!(form.content().contains("\ndate: 2025-03-04\n"));
    }

    /// Values from a folder's data file are shown, and stay out of the file.
    #[test]
    fn inherited_values_are_shown_but_not_written() {
        let entry: Collection = serde_json::from_value(json!({
            "name": "posts", "type": "collection", "path": "posts",
            "fields": [
                {"name": "title", "type": "string"},
                {"name": "layout", "type": "string"},
                {"name": "comments", "type": "boolean"},
                {"name": "permalink", "type": "string"},
                {"name": "tags", "type": "string", "list": true}
            ],
            "inherited": [
                {"path": "", "source": "_config.yml", "values": {"layout": "base", "tags": ["all"]}, "joined": ["tags"]},
                {"path": "posts", "source": "posts/posts.json", "joined": ["tags"],
                 "values": {"layout": "post", "comments": true, "permalink": null, "tags": "post"}},
                {"path": "posts/old", "source": "posts/old/old.json", "values": {"layout": "old"}}
            ]
        }))
        .expect("entry");
        let open = |path: &str, content: &str| {
            let entry = posto_core::schema::inherited::for_file(&entry, "/site", path);
            Form::frontmatter(path, content, Some(entry))
        };
        let config = SiteConfig::default();
        let shown = |form: &Form| -> Vec<String> {
            let rows = form.rows(&context(&config)).into_iter();
            rows.filter_map(|row| Some(format!("{}: {}", row.name, row.inherited?)))
                .collect()
        };
        let content = "---\ntitle: A\ntags: [mine]\n---\n";
        let mut form = open("/site/posts/a.md", content);
        assert_eq!(
            shown(&form),
            [
                "layout: From posts/posts.json",
                "comments: From posts/posts.json",
                "permalink: Set in posts/posts.json",
                "tags: Added by posts/posts.json: all, post",
            ]
        );
        let rows = form.rows(&context(&config));
        assert_eq!(rows[1].placeholder.as_deref(), Some("post"));
        assert_eq!(rows[2].control, Control::Boolean { checked: true });
        form.set_text(&[key("title")], "B").expect("editable");
        let change = form.list_append_value(&[key("tags")], "new".into());
        assert_eq!(
            change.expect("editable").content,
            "---\ntitle: \"B\"\ntags: [mine, \"new\"]\n---\n"
        );
        // The nearest folder's comes last, and the file's own before that.
        let form = open("/site/posts/old/a.md", "---\ncomments: false\n---\n");
        let inherited = shown(&form);
        assert_eq!(inherited[0], "layout: From posts/old/old.json");
        assert_eq!(inherited.len(), 3);
        let rows = form.rows(&context(&config));
        assert_eq!(rows[2].control, Control::Boolean { checked: false });
    }
}
