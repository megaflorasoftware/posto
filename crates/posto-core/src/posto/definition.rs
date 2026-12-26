//! What `.posto/collections/<name>.json` says a collection is: where its
//! entries are and which fields they have. On a collection the framework
//! defines, the framework's own types stand and the rest is adjusted.

use super::check::{child, Report};
use crate::jsext::js_trim;
use crate::paths::capitalized;
use crate::schema::filename::bundle_pattern;
use crate::schema::matching::{new_entry_extension, new_entry_folder, takes_type};
use crate::schema::names::{field_path_named, splits};
use crate::types::{
    Collection, DataFile, DataFormat, EntryLayout, EntryType, Field, FieldCondition, FieldOptions,
    IdScheme, Label, MediaEntry, UNSUPPORTED,
};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

/// The type of a field for blocks: objects of one of several kinds.
pub(super) const BLOCK: &str = "block";
/// The key that says which kind a block is, unless `blockKey` does.
pub(super) const BLOCK_KEY: &str = "type";

const FIELD_TYPES: [&str; 10] = [
    "string",
    "text",
    "number",
    "boolean",
    "date",
    "select",
    "image",
    "reference",
    "object",
    BLOCK,
];

/// The keys that say where a collection is. It's in one place, so the first of
/// these that a file has counts.
pub(super) const PLACES: [&str; 3] = ["path", "dataFile", "file"];

/// Where a collection's entries are, relative to the site.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    /// A folder with a file or folder per entry.
    Folder(String),
    /// One document with many entries.
    DataFile(DataFile),
    /// One file that is all there is.
    File(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Definition {
    pub place: Option<Place>,
    pub include: Option<Vec<String>>,
    pub exclude: Option<Vec<String>>,
    pub layout: Option<EntryLayout>,
    /// What the file of an entry that is a folder is called.
    pub index_name: Option<String>,
    /// Without a type, a field only says how the framework's own looks.
    pub fields: Vec<Field>,
}

/// A path in the site, without a slash at either end: empty for the site
/// itself, `None` for one that leads out of it.
pub(super) fn site_path(text: &str) -> Option<String> {
    let text = js_trim(text).replace('\\', "/");
    if text.is_empty() {
        return None;
    }
    let segments: Vec<&str> = text
        .split('/')
        .filter(|segment| !matches!(*segment, "" | "."))
        .collect();
    (!segments.contains(&"..")).then(|| segments.join("/"))
}

/// Whether this can be what index files are called. What follows a dot is their
/// language or extension.
pub(super) fn is_index_name(name: &str) -> bool {
    !js_trim(name).is_empty() && !name.contains(['.', '/', '\\'])
}

pub(crate) fn data_format(path: &str) -> Option<DataFormat> {
    let (_, extension) = path.rsplit_once('.')?;
    match extension.to_ascii_lowercase().as_str() {
        "json" => Some(DataFormat::Json),
        "yaml" | "yml" => Some(DataFormat::Yaml),
        "toml" => Some(DataFormat::Toml),
        _ => None,
    }
}

/// Whether a glob is for what it doesn't match, which one among others can't
/// say.
pub(super) fn is_negated(glob: &str) -> bool {
    glob.starts_with('!') && !glob.starts_with("!(")
}

/// One of `media.folders`.
pub(super) fn media_folder(value: &Value) -> Option<MediaEntry> {
    let text = |key: &str| {
        let text = js_trim(value.get(key)?.as_str()?);
        (!text.is_empty()).then(|| text.to_string())
    };
    let input = site_path(&text("input")?)?;
    let relative = value.get("relative").and_then(Value::as_bool);
    // Files stored by their path from the document have no address.
    let output = text("output").or_else(|| (relative == Some(true)).then(|| input.clone()))?;
    Some(MediaEntry {
        name: text("name")?,
        label: text("label"),
        input,
        output,
        relative,
    })
}

pub(super) fn takes_children(kind: &str) -> bool {
    kind == "object"
}

/// Whether an option does something on a type of field. `None` for one that
/// isn't an option of `.posto` fields.
pub(super) fn field_option_applies(kind: &str, option: &str) -> Option<bool> {
    let kinds: &[&str] = match option {
        "values" => &["select"],
        "collection" | "value" | "label" => &["reference"],
        "media" | "mediaSource" => &["image"],
        "time" | "quoted" => &["date"],
        "min" | "max" => &["number"],
        "minlength" | "maxlength" => &["string", "text"],
        _ => return None,
    };
    Some(kinds.contains(&kind))
}

fn take<T: DeserializeOwned>(map: &Map<String, Value>, key: &str) -> Option<T> {
    T::deserialize(map.get(key)?).ok()
}

pub(super) fn parse_definition(doc: &Map<String, Value>) -> Definition {
    let path = |key: &str| site_path(doc.get(key)?.as_str()?);
    let data_file = |path: String| {
        let format = data_format(&path)?;
        Some(Place::DataFile(DataFile {
            format,
            path,
            // Up to the file: `places` reads it.
            positional: None,
        }))
    };
    let globs = |key: &str| {
        let globs: Vec<String> = doc
            .get(key)?
            .as_array()?
            .iter()
            .filter_map(Value::as_str)
            .filter(|glob| !is_negated(glob))
            .map(|glob| glob.strip_prefix("./").unwrap_or(glob).to_string())
            .collect();
        (!globs.is_empty()).then_some(globs)
    };
    Definition {
        place: match PLACES.into_iter().find(|key| doc.contains_key(*key)) {
            Some("path") => path("path").map(Place::Folder),
            Some("dataFile") => path("dataFile").and_then(data_file),
            _ => path("file")
                .filter(|path| !path.is_empty())
                .map(Place::File),
        },
        include: globs("include"),
        exclude: globs("exclude"),
        layout: take(doc, "layout"),
        index_name: take(doc, "indexName").filter(|name: &String| is_index_name(name)),
        fields: doc
            .get("fields")
            .and_then(Value::as_object)
            .map(|fields| parse_fields(fields, true))
            .unwrap_or_default(),
    }
}

/// The fields that say more than how a template fills them.
fn parse_fields(fields: &Map<String, Value>, top: bool) -> Vec<Field> {
    // Only the entry itself has a body, but any object can have a field for one.
    let reserved = |name: &str| top && matches!(name, "body" | "filename");
    fields
        .iter()
        .filter(|(name, _)| !reserved(name))
        .filter_map(|(name, value)| Some(parse_field(name, value.as_object()?)))
        .filter(|field| {
            *field
                != Field {
                    name: field.name.clone(),
                    ..Field::default()
                }
        })
        .collect()
}

fn parse_field(name: &str, map: &Map<String, Value>) -> Field {
    let mut options = Map::new();
    if let Some(given) = map.get("options").and_then(Value::as_object) {
        options.extend(
            given
                .iter()
                .filter(|(option, _)| field_option_applies("", option).is_some())
                .map(|(option, value)| (option.clone(), value.clone())),
        );
    }
    let mut options = FieldOptions::from(options);
    options.other.clear();
    // What the site's framework or library calls the entry.
    if options.value.as_deref() == Some("{id}") {
        options.value = None;
        options.id_scheme = Some(IdScheme::Framework);
    }
    let kind: Option<String> = take(map, "type");
    let mut kind = kind
        .filter(|kind| FIELD_TYPES.contains(&kind.as_str()))
        .unwrap_or_default();
    let children = map.get("fields").and_then(Value::as_object);
    let mut children = children.map(|children| parse_fields(children, false));
    if kind == BLOCK {
        let key = block_key(map);
        children = map
            .get("blocks")
            .and_then(Value::as_object)
            .and_then(|blocks| block_fields(blocks, key));
        // Without any kinds, nothing is known of the value.
        kind = match children {
            Some(_) => "object".to_string(),
            None => UNSUPPORTED.to_string(),
        };
        options.block_key = children.is_some().then(|| key.to_string());
    }
    Field {
        name: name.to_string(),
        label: take(map, "label").filter(|label| *label != Label::Hidden(true)),
        description: take(map, "description"),
        required: take(map, "required"),
        hidden: take(map, "hidden"),
        default: map.get("default").cloned(),
        list: take(map, "list"),
        pattern: take(map, "pattern"),
        options,
        // Templates in there say nothing of the object itself.
        fields: children.filter(|children| !kind.is_empty() || !children.is_empty()),
        kind,
    }
}

/// The key that says which kind a block is.
pub(super) fn block_key(field: &Map<String, Value>) -> &str {
    let key = field.get("blockKey").and_then(Value::as_str);
    key.filter(|key| !key.is_empty()).unwrap_or(BLOCK_KEY)
}

/// One list of fields for blocks of several kinds, as for a union: a select for
/// the kind, and the fields of each kind for as long as it's that. They stay
/// apart, also where two kinds have the same one, for each to have its own
/// order.
fn block_fields(blocks: &Map<String, Value>, key: &str) -> Option<Vec<Field>> {
    let blocks: Vec<_> = blocks
        .iter()
        .filter_map(|(name, block)| Some((name, block.as_object()?)))
        .collect();
    let (first, _) = blocks.first()?;
    let choices = blocks.iter().map(|(name, block)| {
        let label = take::<String>(block, "label").filter(|label| !label.is_empty());
        match label {
            Some(label) => serde_json::json!({ "value": name, "label": label }),
            None => Value::from(name.as_str()),
        }
    });
    let kind = Field {
        name: key.to_string(),
        kind: "select".into(),
        required: Some(true),
        // What a new block starts as.
        default: Some(Value::from(first.as_str())),
        options: FieldOptions {
            values: Some(choices.collect()),
            ..FieldOptions::default()
        },
        ..Field::default()
    };
    let mut fields = vec![kind];
    for (name, block) in blocks {
        let own = block.get("fields").and_then(Value::as_object);
        let own = own.map(|own| parse_fields(own, false)).unwrap_or_default();
        fields.extend(
            own.into_iter()
                .filter(|field| field.name != key)
                .map(|mut field| {
                    field.options.when = Some(FieldCondition {
                        field: key.to_string(),
                        values: vec![Value::from(name.as_str())],
                    });
                    field
                }),
        );
    }
    Some(fields)
}

/// The key of a field in one that has the key `parent`. Only blocks give fields
/// of `.posto` a condition.
pub(super) fn key_of_field(parent: &str, field: &Field) -> String {
    let kind = field.options.when.as_ref();
    match kind.and_then(|kind| kind.values.first()?.as_str()) {
        Some(kind) => child(&child(&child(parent, "blocks"), kind), &field.name),
        None => child(parent, &field.name),
    }
}

/// Fields that stand by themselves, which takes a type.
fn typed(fields: &[Field]) -> Vec<Field> {
    fields
        .iter()
        .filter(|field| !field.kind.is_empty())
        .map(|field| Field {
            fields: field.fields.as_deref().map(typed),
            ..field.clone()
        })
        .collect()
}

impl Definition {
    /// The collection this file makes, if it says where the entries are.
    /// `derived` are those of the framework.
    pub(super) fn define(
        &self,
        name: &str,
        derived: &[Collection],
        report: &mut Report,
    ) -> Option<Collection> {
        self.place.as_ref()?;
        let mut collection = Collection {
            name: name.to_string(),
            label: Some(capitalized(name)),
            fields: typed(&self.fields),
            ..Collection::default()
        };
        self.locate(&mut collection, derived);
        self.report_unused_index_name(&collection, report);
        report_untyped(&self.fields, "fields", report);
        Some(collection)
    }

    /// Adjusts a collection the framework defines.
    pub(super) fn adjust(
        &self,
        collection: &mut Collection,
        derived: &[Collection],
        report: &mut Report,
    ) {
        self.locate(collection, derived);
        if self.place.is_none()
            && (collection.kind == EntryType::File || collection.data_file.is_some())
        {
            for (key, given) in [
                ("include", self.include.is_some()),
                ("exclude", self.exclude.is_some()),
                ("layout", self.layout.is_some()),
                ("indexName", self.index_name.is_some()),
            ] {
                if given {
                    report.add(
                        "unused-key",
                        key,
                        "isn't used: the collection is a single file",
                    );
                }
            }
        }
        self.report_unused_index_name(collection, report);
        adjust_fields(&mut collection.fields, &self.fields, "fields", report);
    }

    fn report_unused_index_name(&self, collection: &Collection, report: &mut Report) {
        let is_folder = collection.kind == EntryType::Collection && collection.data_file.is_none();
        let files = matches!(collection.layout, None | Some(EntryLayout::File));
        if self.index_name.is_some() && is_folder && files {
            let reason = "is for entries that are folders, and here each is a file. Set \
                          \"layout\" to \"bundle\" or \"mixed\"";
            report.add("unused-key", "indexName", reason);
        }
    }

    /// What's said here about the location replaces what was known of it.
    fn locate(&self, collection: &mut Collection, derived: &[Collection]) {
        if let Some(place) = &self.place {
            collection.unresolved = None;
            collection.include = None;
            collection.exclude = None;
            collection.layout = None;
            collection.index_name = None;
            collection.kind = EntryType::Collection;
            collection.data_file = None;
            match place {
                Place::Folder(path) => collection.path.clone_from(path),
                Place::DataFile(data_file) => {
                    collection.path.clone_from(&data_file.path);
                    collection.data_file = Some(data_file.clone());
                }
                Place::File(path) => {
                    collection.kind = EntryType::File;
                    collection.path.clone_from(path);
                    collection.data_file = data_format(path).map(|format| DataFile {
                        format,
                        path: path.clone(),
                        positional: None,
                    });
                }
            }
        }
        if collection.kind == EntryType::File || collection.data_file.is_some() {
            return;
        }
        if self.exclude.is_some() {
            collection.exclude.clone_from(&self.exclude);
        }
        if self.layout.is_some() {
            collection.layout = self.layout;
        }
        if self.include.is_some() {
            collection.include.clone_from(&self.include);
        }
        // What the name of new entries is written with.
        let mut index = collection.index().to_string();
        if self.index_name.is_some() {
            collection.index_name.clone_from(&self.index_name);
        }
        if self.place.is_some() || self.include.is_some() {
            // These said the same of the location that was replaced.
            collection.subfolders = None;
            collection.extension = None;
            collection.filename_fallback = None;
            let folder = new_entry_folder(collection);
            // Whatever it's called now, entries there are what they were.
            let known = derived.iter().find(|known| {
                known.data_file.is_none() && folder.is_some() && new_entry_folder(known) == folder
            });
            if self.layout.is_none() && self.place.is_some() {
                collection.layout = known.and_then(|known| known.layout);
            }
            if self.index_name.is_none() && self.place.is_some() {
                collection.index_name = known.and_then(|known| known.index_name.clone());
            }
            if let Some(known) = known {
                index = known.index().to_string();
            }
            let known = known.and_then(|known| known.filename_fallback.as_deref());
            let known = known.filter(|name| {
                bundle_pattern(name, &index).is_none()
                    || collection.layout != Some(EntryLayout::File)
            });
            let known = known.and_then(|name| name.rsplit_once('.'));
            let (name, usual) = known.unwrap_or(("{primary}", "md"));
            let takes = |extension: &str| {
                let folder = folder.as_deref().unwrap_or_default();
                takes_type(collection, folder, extension)
            };
            let extension = match folder.as_deref() {
                Some(folder) if !takes(usual) => new_entry_extension(collection, folder),
                _ => None,
            };
            let extension = extension.as_deref().unwrap_or(usual);
            collection.filename_fallback = Some(format!("{name}.{extension}"));
        }
        self.name_new_folders(collection, &index);
    }

    /// Has new entries get the index name that's given, where the template for
    /// them had `index`. A framework that has another name for those files makes
    /// no pages of others, so without a template each entry gets a folder.
    fn name_new_folders(&self, collection: &mut Collection, index: &str) {
        if self.index_name.is_none() {
            return;
        }
        let own = collection.index().to_string();
        let Some(pattern) = &mut collection.filename_fallback else {
            return;
        };
        let renamed = match bundle_pattern(pattern, index) {
            Some((folder, file)) => format!("{folder}/{own}{}", &file[index.len()..]),
            None if collection.layout == Some(EntryLayout::Bundle) && !pattern.contains('/') => {
                let (name, extension) = pattern.rsplit_once('.').unwrap_or((pattern, "md"));
                format!("{name}/{own}.{extension}")
            }
            None => return,
        };
        *pattern = renamed;
    }
}

fn report_untyped(fields: &[Field], key: &str, report: &mut Report) {
    for field in fields {
        let key = key_of_field(key, field);
        if field.kind.is_empty() {
            match dotted_key(fields, &field.name) {
                Some(reason) => report.add(DOTTED_KEY, &key, reason),
                None => report.add("missing-key", &key, "needs a \"type\" to be a field"),
            }
        }
        report_untyped(field.fields.as_deref().unwrap_or_default(), &key, report);
    }
}

/// Code of the diagnostic for a key with a dot in it that looks like a path.
const DOTTED_KEY: &str = "dotted-key";

/// The names of the object and the field in it that a dotted key could be meant
/// for: one that's there, or a new one.
fn nested_names<'a>(fields: &'a [Field], key: &'a str) -> Option<Vec<&'a str>> {
    splits(key).find_map(|(parent, rest)| {
        let parent = fields.iter().find(|field| field.name == parent)?;
        let children = parent.fields.as_deref()?;
        let mut names = match field_path_named(children, rest) {
            Some(path) => path.iter().map(|field| field.name.as_str()).collect(),
            None if rest.contains('.') => nested_names(children, rest)?,
            None => vec![rest],
        };
        names.insert(0, &parent.name);
        Some(names)
    })
}

/// What to say of a dotted key where a path would lead into an object, which
/// keys once were: how to write that.
fn dotted_key(fields: &[Field], key: &str) -> Option<String> {
    let names = nested_names(fields, key)?;
    let (field, objects) = names.split_last()?;
    let nested = format!("\"{field}\": {{ … }}");
    let nested = objects.iter().rev().fold(nested, |nested, object| {
        format!("\"{object}\": {{ \"fields\": {{ {nested} }} }}")
    });
    Some(format!(
        "is a field with a dot in its name, not \"{field}\" in \"{}\". For that, write {nested}",
        objects.join(".")
    ))
}

/// Says why settings for a field do nothing.
pub(super) fn report_unknown_field(fields: &[Field], name: &str, key: &str, report: &mut Report) {
    match dotted_key(fields, name) {
        Some(reason) => report.add(DOTTED_KEY, key, reason),
        None => report.add("unknown-field", key, NO_SUCH_FIELD),
    }
}

/// What to say of settings for a field that isn't there.
const NO_SUCH_FIELD: &str = "isn't a field of this collection. Give it a type to add it";

fn adjust_fields(fields: &mut Vec<Field>, changes: &[Field], key: &str, report: &mut Report) {
    for change in changes {
        let key = child(key, &change.name);
        let known = fields.iter_mut().find(|field| field.name == change.name);
        if let Some(field) = known {
            adjust_field(field, change, &key, report);
            continue;
        }
        if change.kind.is_empty() {
            report_unknown_field(fields, &change.name, &key, report);
            continue;
        }
        if let Some(reason) = dotted_key(fields, &change.name) {
            report.add(DOTTED_KEY, &key, reason);
        }
        report_untyped(change.fields.as_deref().unwrap_or_default(), &key, report);
        fields.extend(typed(std::slice::from_ref(change)));
    }
}

/// A guess gives way to all that's said of the field.
fn refine_field(field: &mut Field, change: &Field, key: &str, report: &mut Report) {
    if !change.kind.is_empty() {
        // The kinds of blocks are nothing to add to an object's fields.
        let same = change.kind == field.kind && change.options.block_key.is_none();
        field.kind.clone_from(&change.kind);
        // Whoever says the type means it.
        field.options.inferred = None;
        if !same {
            field.list = None;
            field.fields = None;
            field.options = FieldOptions::default();
        }
    }
    for (known, given) in [
        (&mut field.required, change.required),
        (&mut field.hidden, change.hidden),
    ] {
        *known = given.or(*known);
    }
    if change.list.is_some() {
        field.list.clone_from(&change.list);
    }
    if change.label.is_some() {
        field.label.clone_from(&change.label);
    }
    if change.description.is_some() {
        field.description.clone_from(&change.description);
    }
    if change.default.is_some() {
        field.default.clone_from(&change.default);
    }
    if change.pattern.is_some() {
        field.pattern.clone_from(&change.pattern);
    }
    let mut options = option_map(&field.options);
    options.extend(option_map(&change.options));
    field.options = options.into();
    let Some(changes) = &change.fields else {
        return;
    };
    match &mut field.fields {
        Some(fields) => adjust_fields(fields, changes, key, report),
        None if takes_children(&field.kind) => {
            report_untyped(changes, key, report);
            field.fields = Some(typed(changes));
        }
        None => report.add("bad-fields", key, "has fields, which only an object can"),
    }
}

fn option_map(options: &FieldOptions) -> Map<String, Value> {
    match serde_json::to_value(options) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

fn adjust_field(field: &mut Field, change: &Field, key: &str, report: &mut Report) {
    if field.options.inferred == Some(true) {
        return refine_field(field, change, key, report);
    }
    if field.kind == UNSUPPORTED && !change.kind.is_empty() {
        let children = change.fields.as_deref();
        report_untyped(children.unwrap_or_default(), key, report);
        let known = std::mem::take(field);
        *field = Field {
            name: known.name,
            label: change.label.clone().or(known.label),
            description: change.description.clone().or(known.description),
            required: known.required.or(change.required),
            fields: children.map(typed),
            ..change.clone()
        };
        return;
    }
    let mut fixed = |name: &str, given: bool| {
        if given {
            let reason = "is set by the site's own schema, which Posto follows";
            report.add("fixed-key", &child(key, name), reason);
        }
    };
    let differs = |given: &str, known: &str| !given.is_empty() && given != known;
    let is_block = change.options.block_key.is_some();
    fixed("type", is_block || differs(&change.kind, &field.kind));
    fixed(
        "required",
        change.required.is_some() && change.required != field.required,
    );
    fixed(
        "default",
        change.default.is_some() && change.default != field.default,
    );
    fixed("list", change.list.is_some() && change.list != field.list);
    fixed(
        "pattern",
        change.pattern.is_some() && change.pattern != field.pattern,
    );
    if change.label.is_some() {
        field.label.clone_from(&change.label);
    }
    if change.description.is_some() {
        field.description.clone_from(&change.description);
    }
    if change.hidden.is_some() {
        field.hidden = change.hidden;
    }
    if is_block {
        return;
    }
    adjust_options(field, &change.options, key, report);
    if let Some(changes) = &change.fields {
        match &mut field.fields {
            Some(fields) => adjust_fields(fields, changes, key, report),
            None => report.add("bad-fields", key, "has fields, which only an object can"),
        }
    }
}

/// A select's labels and the folder an image is picked from aren't part of
/// the value, so those can change.
fn adjust_options(field: &mut Field, change: &FieldOptions, key: &str, report: &mut Report) {
    let key = child(key, "options");
    if field.kind == "image" && change.media.is_some() {
        field.options.media.clone_from(&change.media);
    }
    if field.kind == "select" {
        for choice in change.values.iter().flatten() {
            let value = choice_value(choice);
            let known = field.options.values.iter_mut().flatten();
            match known.into_iter().find(|known| choice_value(known) == value) {
                Some(known) => *known = choice.clone(),
                None => {
                    let reason = format!("has {value}, which the site's own schema doesn't allow");
                    report.add("fixed-key", &child(&key, "values"), reason);
                }
            }
        }
    }
    let known = option_map(&field.options);
    for (option, value) in option_map(change) {
        let adjustable = matches!(
            (field.kind.as_str(), option.as_str()),
            ("image", "media") | ("select", "values")
        );
        if !adjustable && known.get(&option) != Some(&value) {
            let reason = "is set by the site's own schema, which Posto follows";
            report.add("fixed-key", &child(&key, &option), reason);
        }
    }
}

fn choice_value(choice: &Value) -> &Value {
    let named = choice.get("value").or_else(|| choice.get("name"));
    named.unwrap_or(choice)
}
