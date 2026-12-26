//! Builds the config of a content library's collections from what the site's
//! source says of them.

use crate::posto::definition::data_format;
use crate::project::adapter::DerivedConfig;
use crate::project::astro::collections::{collection_entry, data_files};
use crate::project::schemas::content_config::{CollectionSource, ContentConfig, Location};
use crate::project::schemas::fields::{
    derived_diagnostic, unread_schema, unresolved_location, FieldResolver,
};
use crate::project::schemas::source_schema::SourceSchema;
use crate::project::schemas::FORM;
use crate::types::{
    Collection, CollectionSchema, DataFile, Diagnostic, EntryType, Field, Label, MediaEntry,
    PageFolder, SiteConfig, UNREAD_COLLECTIONS,
};
use crate::zod;
use serde_json::Value;
use std::collections::BTreeMap;

/// What a library's config says, in its own order.
#[derive(Default)]
pub(crate) struct Library {
    pub collections: Vec<Declared>,
    /// Flags of the regular expressions in it, by their source.
    pub regex_flags: BTreeMap<String, String>,
    /// Why there can be collections that aren't here, completing "Posto may not
    /// know all collections of this site, because …".
    pub problem: Option<String>,
    pub diagnostics: Vec<Diagnostic>,
    /// Folders for images that aren't the framework's.
    pub media: Vec<MediaEntry>,
}

/// A collection of a library.
pub(crate) struct Declared {
    pub name: String,
    pub source: CollectionSource,
    /// Where its pages are, if the library says.
    pub pages: Vec<PageFolder>,
}

/// What a schema's own notes for forms change in its fields.
fn add_notes(fields: &mut [Field], schema: &Value) {
    let mut notes = Vec::new();
    zod::walk(schema, &mut |place, schema| {
        if let Some(Value::Object(note)) = schema.get(FORM) {
            notes.push((place.path.clone(), note.clone()));
        }
    });
    for (path, note) in notes {
        note_at(fields, &path, &|field| {
            let text = |key: &str| Some(note.get(key)?.as_str()?.to_string());
            if let Some(label) = text("label") {
                field.label = Some(Label::Text(label));
            }
            field.description = text("description").or(field.description.take());
            if note.get("hidden") == Some(&Value::Bool(true)) {
                field.hidden = Some(true);
            }
            if field.kind == "image" {
                field.options.media = text("media").or(field.options.media.take());
            }
            if let Some(kind) = text("type").filter(|_| field.kind == "string") {
                field.kind = kind;
            }
            if note.get("inferred") == Some(&Value::Bool(true)) {
                field.kind = text("kind").unwrap_or(field.kind.clone());
                field.options.inferred = Some(true);
            }
        });
    }
}

/// Changes the fields at a path, of which the branches of a union can have
/// several.
fn note_at(fields: &mut [Field], path: &[String], change: &dyn Fn(&mut Field)) {
    let Some((name, rest)) = path.split_first() else {
        return;
    };
    for field in fields.iter_mut().filter(|field| field.name == *name) {
        match rest {
            [] => change(field),
            rest => note_at(
                field.fields.as_deref_mut().unwrap_or_default(),
                rest,
                change,
            ),
        }
    }
}

/// The only file a collection can have, as its config names it.
fn only_file(location: &Location) -> Option<String> {
    let Location::Folder { base, include, .. } = location else {
        return None;
    };
    match include.as_slice() {
        [file] if !file.contains(['*', '?', '[', '{', '(', '!']) => {
            Some(crate::paths::joined(base, file))
        }
        _ => None,
    }
}

/// A collection's entry in the config. `None` when its files are data with an
/// entry each, which only its schema is kept of.
fn entry_of(declared: &Declared, fields: Vec<Field>) -> Option<Collection> {
    let Declared { name, source, .. } = declared;
    let Some(path) = only_file(&source.location) else {
        return collection_entry(name, source, fields);
    };
    let folder = CollectionSource::new(Location::Folder {
        base: String::new(),
        include: Vec::new(),
        exclude: Vec::new(),
    });
    let entry = collection_entry(name, &folder, fields)?;
    Some(Collection {
        kind: EntryType::File,
        data_file: data_format(&path).map(|format| DataFile {
            format,
            path: path.clone(),
            positional: None,
        }),
        path,
        filename_fallback: None,
        ..entry
    })
}

impl Declared {
    pub fn unresolved(name: &str, reason: impl Into<String>) -> Self {
        Self::at(name, CollectionSource::unresolved(reason))
    }

    pub fn at(name: &str, source: CollectionSource) -> Self {
        Self {
            name: name.to_string(),
            source,
            pages: Vec::new(),
        }
    }
}

impl Library {
    /// One whose config can't be followed.
    pub fn unread(valid: bool) -> Self {
        let problem = match valid {
            true => "the config lists them in a way Posto can't read",
            false => "the config has a syntax error",
        };
        Self {
            problem: Some(problem.into()),
            ..Self::default()
        }
    }

    pub fn into_config(self) -> DerivedConfig {
        let mut diagnostics = self.diagnostics;
        let config = ContentConfig {
            regex_flags: self.regex_flags,
            ..ContentConfig::default()
        };
        let (mut content, mut schemas) = (Vec::new(), Vec::new());
        for declared in &self.collections {
            let Declared { name, source, .. } = declared;
            let read = source.schema.as_ref().map(SourceSchema::read);
            let mut fields = read.as_ref().and_then(|read| read.fields.clone());
            if let (Some(read), Some(fields)) = (&read, &mut fields) {
                read.mark_unread(fields);
            }
            diagnostics.extend(read.iter().flat_map(|read| unread_schema(name, read, None)));
            let mut resolver = FieldResolver {
                config: &config,
                source: Some(source),
                collection: name,
                diagnostics: Vec::new(),
            };
            let mut fields = fields.map(|fields| resolver.resolve(&fields, &[]));
            if let (Some(fields), Some(schema)) = (&mut fields, &source.schema) {
                add_notes(fields, schema);
            }
            diagnostics.append(&mut resolver.diagnostics);
            diagnostics.extend(unresolved_location(name, source));
            let entry = entry_of(declared, fields.clone().unwrap_or_default());
            if let Some(fields) = fields {
                schemas.push(CollectionSchema {
                    name: name.clone(),
                    fields,
                    files: match entry {
                        Some(_) => None,
                        None => data_files(name, source),
                    },
                });
            }
            content.extend(entry.map(|entry| Collection {
                pages: declared.pages.clone(),
                ..entry
            }));
        }
        diagnostics.extend(self.problem.map(|problem| Diagnostic {
            collection: None,
            ..derived_diagnostic(
                "",
                UNREAD_COLLECTIONS,
                format!("Posto may not know all collections of this site, because {problem}. Describe the missing ones in .posto/collections."),
            )
        }));
        DerivedConfig {
            config: SiteConfig {
                media: self.media,
                content,
                collection_schemas: Some(schemas),
                ..SiteConfig::default()
            },
            diagnostics,
        }
    }
}
