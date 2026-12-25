//! References to entries that are renamed or deleted: the values of reference
//! fields, wherever a site has them.
//!
//! A value counts when its field is for the entry's collection and it's exactly
//! what the field stores for the entry. If an entry that stays has the same,
//! nobody knows which of them is meant, so it's reported. Fields that are only a guess hold
//! names, such as those of authors, and those aren't changed.

use crate::form::FormContext;
use crate::media::image_library_references::Mention;
use crate::reference_entry::{reference_value, value_of_file};
use posto_core::mdx::{
    import_bindings, parse_props, prop_js_value, scan_any_element, JsValue, MdxProp, PropValue,
};
use posto_core::project::adapter::{ComponentFields, ComponentSchemaSource, ProjectAdapter};
use posto_core::project::entry_ids::EntryIdSource;
use posto_core::schema::matching::belongs;
use posto_core::shortcodes::TagForm;
use posto_core::{
    Collection, Field, FieldOptions, FileEntry, FileGroup, IdScheme, ProjectIo, SiteConfig,
};
use regex::Regex;
use serde_json::{Map, Value};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::sync::LazyLock;

/// An entry that's a file.
pub(crate) struct MovedEntry {
    pub from: String,
    pub to: String,
    /// Its frontmatter, which can hold its ID.
    pub values: Map<String, Value>,
}

/// An entry of a data file.
pub(crate) struct DataEntry {
    pub collection: String,
    pub id: String,
}

/// A component's file, and the name it exports it by.
type Component = (String, Option<String>);

/// A collection, whether a field has the framework's IDs of its entries or by
/// which template it names them, and what the field has.
type Stored = (String, bool, Option<String>, String);

pub(crate) struct References<'a> {
    root: &'a str,
    config: &'a SiteConfig,
    io: &'a dyn ProjectIo,
    groups: &'a [FileGroup],
    entry_ids: Option<&'static dyn EntryIdSource>,
    components: Option<&'static dyn ComponentSchemaSource>,
    moved: Vec<MovedEntry>,
    deleted: Option<DataEntry>,
    /// The entries go, so that a reference to one matters even if it has an ID
    /// of its own.
    gone: bool,
    /// Every value that a field can have for one of them.
    values: BTreeSet<String>,
    /// The reference fields of components, by their file and export.
    known: RefCell<HashMap<Component, Vec<Field>>>,
    /// Whether an entry that stays has a value.
    stays: RefCell<HashMap<Stored, bool>>,
}

/// Whether text goes on as a name.
fn in_name(c: char) -> bool {
    c.is_alphanumeric() || "_$.-".contains(c)
}

/// The strings in a literal, by itself or in a list.
fn strings(prop: &MdxProp) -> Vec<String> {
    let text = |value: &JsValue| match value {
        JsValue::String(text) => Some(text.clone()),
        _ => None,
    };
    match prop_js_value(prop) {
        PropValue::Value(JsValue::Array(items)) => items.iter().filter_map(text).collect(),
        PropValue::Value(value) => text(&value).into_iter().collect(),
        _ => Vec::new(),
    }
}

fn each_reference(fields: &[Field], found: &mut dyn FnMut(&Field)) {
    for field in fields {
        if field.kind == "reference" {
            found(field);
        }
        each_reference(field.fields.as_deref().unwrap_or_default(), found);
    }
}

impl<'a> References<'a> {
    pub fn new(
        root: &'a str,
        config: &'a SiteConfig,
        adapter: &dyn ProjectAdapter,
        io: &'a dyn ProjectIo,
        groups: &'a [FileGroup],
        moved: Vec<MovedEntry>,
        deleted: Option<DataEntry>,
        gone: bool,
    ) -> Self {
        let capabilities = adapter.capabilities();
        let components = capabilities.component_blocks;
        let mut references = Self {
            root,
            config,
            io,
            groups,
            entry_ids: capabilities.entry_ids,
            components: components.filter(|source| source.form() == TagForm::Jsx),
            moved,
            deleted,
            gone,
            values: BTreeSet::new(),
            known: RefCell::default(),
            stays: RefCell::default(),
        };
        references.values = references.every_value();
        references
    }

    fn every_value(&self) -> BTreeSet<String> {
        let mut values: BTreeSet<_> = self.deleted.iter().map(|entry| entry.id.clone()).collect();
        let mut add = |field: &Field| {
            let Some(target) = self.target(field) else {
                return;
            };
            let entries = self.moved.iter();
            let entries = entries.filter(|entry| belongs(target, self.root, &entry.from));
            values.extend(entries.map(|entry| self.value(target, field, entry, &entry.from)));
        };
        let content = self.config.content.iter().map(|entry| &entry.fields);
        let schemas = self.config.collection_schemas.iter().flatten();
        for fields in content.chain(schemas.map(|schema| &schema.fields)) {
            each_reference(fields, &mut add);
        }
        // What a site's code and components call them.
        for collection in &self.config.content {
            add(&Self::by_id(&collection.name));
        }
        values.remove("");
        values
    }

    /// A field for the framework's own IDs of a collection's entries.
    fn by_id(collection: &str) -> Field {
        Field {
            kind: "reference".into(),
            options: FieldOptions {
                collection: Some(collection.into()),
                id_scheme: Some(IdScheme::Framework),
                ..FieldOptions::default()
            },
            ..Field::default()
        }
    }

    /// The collection whose entries a field names.
    fn target(&self, field: &Field) -> Option<&'a Collection> {
        if field.kind != "reference" || field.options.inferred == Some(true) {
            return None;
        }
        let name = field.options.collection.as_ref()?;
        let mut content = self.config.content.iter();
        let target = content.find(|entry| entry.name == *name)?;
        // The site's own code makes these.
        let unknown = target.opaque_entry_ids == Some(true)
            && field.options.id_scheme == Some(IdScheme::Framework);
        (!unknown).then_some(target)
    }

    fn context(&self) -> FormContext<'_> {
        FormContext {
            config: self.config,
            root: self.root,
            groups: &[],
            entry_ids: self.entry_ids.map(|ids| ids as &dyn EntryIdSource),
            developer_mode: false,
            choices: None,
        }
    }

    fn value(&self, target: &Collection, field: &Field, entry: &MovedEntry, path: &str) -> String {
        reference_value(target, field, path, &entry.values, &self.context())
    }

    /// Whether a field has this value for an entry that doesn't move.
    fn stays(&self, target: &Collection, field: &Field, value: &str) -> bool {
        let options = &field.options;
        let stored = (
            target.name.clone(),
            options.id_scheme == Some(IdScheme::Framework),
            options.value.clone(),
            value.to_string(),
        );
        if let Some(known) = self.stays.borrow().get(&stored) {
            return *known;
        }
        let groups = self.groups.iter().filter(|group| group.kind.is_none());
        let has_it = |file: &FileEntry| {
            belongs(target, self.root, &file.path)
                && !self.moved.iter().any(|moved| moved.from == file.path)
                && value_of_file(target, field, file, &self.context()) == value
        };
        let found = groups.flat_map(|group| &group.files).any(has_it);
        self.stays.borrow_mut().insert(stored, found);
        found
    }

    pub fn concerns(&self, text: &str) -> bool {
        self.values
            .iter()
            .any(|value| text.contains(value.as_str()))
    }

    /// What a field has for an entry afterwards, if this value is for one of
    /// them. For one that's gone, just something else.
    pub fn renamed(&self, field: &Field, value: &str) -> Option<Mention> {
        if !self.values.contains(value) {
            return None;
        }
        let target = self.target(field)?;
        let gone = || Mention::Renamed(format!("{value}-deleted"));
        let mut deleted = self.deleted.iter();
        if deleted.any(|entry| entry.collection == target.name && entry.id == value) {
            return Some(gone());
        }
        let mut entries = self.moved.iter();
        let entry = entries.find(|entry| {
            belongs(target, self.root, &entry.from)
                && self.value(target, field, entry, &entry.from) == value
        })?;
        if self.gone {
            return Some(gone());
        }
        let next = self.value(target, field, entry, &entry.to);
        // The framework's own ID is only another entry's if that's a version of
        // this one, such as a translation.
        let is_id = field.options.id_scheme == Some(IdScheme::Framework);
        let unsure = next != value
            && (self.stays(target, field, value) || (!is_id && self.stays(target, field, &next)));
        Some(match unsure {
            true => Mention::Unsure,
            false => Mention::Renamed(next),
        })
    }

    /// The references in a document's components, and in code, with what they
    /// are afterwards. `examples` are the parts that only show code.
    pub fn find(
        &self,
        path: &str,
        text: &str,
        examples: &[Range<usize>],
        found: &mut Vec<(Range<usize>, Option<String>)>,
    ) {
        const CODE: [&str; 11] = [
            "astro", "mdx", "ts", "tsx", "js", "jsx", "mjs", "mts", "cjs", "vue", "svelte",
        ];
        let extension = path.rsplit_once('.').map_or("", |(_, extension)| extension);
        if !CODE.contains(&extension) || !self.concerns(text) {
            return;
        }
        let is_example = |at: usize| examples.iter().any(|range| range.contains(&at));
        for calls in self.entry_ids.map_or(&[][..], |ids| ids.calls()) {
            for call in calls.captures_iter(text) {
                let (Some(collection), Some(id)) = (call.name("collection"), call.name("id"))
                else {
                    continue;
                };
                let field = Self::by_id(collection.as_str());
                let next = self.renamed(&field, id.as_str());
                if let Some(next) = next.filter(|_| !is_example(id.start())) {
                    found.push((id.range(), next.known()));
                }
            }
        }
        if !matches!(extension, "astro" | "mdx") {
            return;
        }
        for (local, fields) in self.components_in(path, text) {
            let opening = format!("<{local}");
            for (at, _) in text.match_indices(&opening) {
                let after = at + opening.len();
                let is_other = text[after..].chars().next().is_some_and(in_name);
                if is_other || is_example(at) {
                    continue;
                }
                let Some(tag) = scan_any_element(&text[at..]) else {
                    continue;
                };
                let Some(start) = text[after..].find(&tag.props_source) else {
                    continue;
                };
                let props = self.in_props(&tag.props_source, &fields).into_iter();
                found.extend(props.map(|(range, next)| {
                    let start = after + start;
                    (start + range.start..start + range.end, next)
                }));
            }
        }
    }

    /// The components that a file imports and that have reference props, by
    /// their names in it.
    fn components_in(&self, path: &str, text: &str) -> Vec<(String, Vec<Field>)> {
        static IMPORT: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"(?m)^[ \t]*import\s[^;'"]*?from\s*["'][^"'\n]+["']"#).expect("imports")
        });
        let Some(source) = self.components else {
            return Vec::new();
        };
        let statements = IMPORT.find_iter(text);
        let imports = statements.flat_map(|statement| import_bindings(statement.as_str()));
        let imports = imports.filter(|import| text.contains(&format!("<{}", import.local)));
        let components = imports.filter_map(|import| {
            let component = source.imported_component(path, &import, self.io)?;
            let key = (component.path.clone(), component.export.clone());
            let known = self.known.borrow().get(&key).cloned();
            let fields = known.unwrap_or_else(|| {
                let fields = source.component_fields(&component, self.io, Some(self.config));
                let ComponentFields { mut fields, .. } = fields.ok().flatten().unwrap_or_default();
                fields.retain(|field| field.kind == "reference");
                self.known.borrow_mut().insert(key, fields.clone());
                fields
            });
            (!fields.is_empty()).then_some((import.local, fields))
        });
        components.collect()
    }

    /// The strings in a tag's props that name one of the entries. Changing one
    /// has to change just that prop, or it's something else in quotes.
    fn in_props(&self, source: &str, fields: &[Field]) -> Vec<(Range<usize>, Option<String>)> {
        let Some(before) = parse_props(source) else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for field in fields {
            for value in &self.values {
                let Some(mention) = self.renamed(field, value) else {
                    continue;
                };
                let known = mention.known();
                let next = known.clone().unwrap_or_else(|| format!("{value}-renamed"));
                for quote in ["\"", "'", "`"] {
                    let quoted = format!("{quote}{value}{quote}");
                    for (at, _) in source.match_indices(&quoted) {
                        let range = at + 1..at + 1 + value.len();
                        let changed =
                            format!("{}{next}{}", &source[..range.start], &source[range.end..]);
                        let after = parse_props(&changed).unwrap_or_default();
                        if after.len() != before.len() {
                            continue;
                        }
                        let both = before.iter().zip(&after);
                        let mut different = both.filter(|(old, new)| old != new);
                        let only = different.next().filter(|_| different.next().is_none());
                        let is_reference = only.is_some_and(|(old, new)| {
                            old.name == field.name
                                && strings(old).contains(value)
                                && strings(new).contains(&next)
                        });
                        if is_reference {
                            found.push((range, known.clone()));
                        }
                    }
                }
            }
        }
        found
    }
}
