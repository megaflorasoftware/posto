//! Builds a `SiteConfig` from Astro content collections: the fields from the
//! JSON schemas Astro generates (`astro sync`, dev and build all do) or, before
//! it has, from the source of the content config, which also says where the files
//! are.
//!
//! There are no labels, media folders or select labels: neither source has
//! them.

use crate::js::glob_match;
use crate::posto::annotations::annotated_fields;
use crate::project::media_library::has_images_elsewhere;
use crate::project::schemas::content_config::{
    CollectionSource, ContentConfig, ImageField, Location,
};
use crate::project::schemas::entries::{collection_entry, entry_extensions, is_markdown};
use crate::project::schemas::fields::{
    derived_diagnostic, unread_schema, unresolved_location, FieldResolver,
};
use crate::project::schemas::source_schema::{listed, SourceSchema};
use crate::schema::matching::takes_entries;
use crate::types::{
    CollectionSchema, Diagnostic, Field, MediaLibrary, MetadataExtension, ProjectIo, SiteConfig,
    UNREAD_COLLECTIONS,
};
use std::collections::{BTreeMap, BTreeSet};

fn metadata_extensions(extensions: &[String]) -> Vec<MetadataExtension> {
    extensions
        .iter()
        .filter_map(|extension| match extension.as_str() {
            "yaml" => Some(MetadataExtension::Yaml),
            "yml" => Some(MetadataExtension::Yml),
            "json" => Some(MetadataExtension::Json),
            _ => None,
        })
        .collect()
}

fn has_field(fields: &[Field], path: &[String]) -> bool {
    let Some((name, rest)) = path.split_first() else {
        return true;
    };
    fields.iter().any(|field| {
        field.name == *name && has_field(field.fields.as_deref().unwrap_or_default(), rest)
    })
}

fn library_diagnostic(collection: &str, code: &str, message: String) -> Diagnostic {
    Diagnostic {
        feature: "media-library".into(),
        collection: Some(collection.to_string()),
        code: code.into(),
        message,
    }
}

/// Finds the collections of data files whose images are only a part of them,
/// which the schema can't tell from an image library.
pub fn find_images_elsewhere(root: &str, config: &mut ContentConfig, io: &dyn ProjectIo) {
    for source in config.collections.values_mut() {
        let Location::Folder {
            base,
            include,
            exclude,
        } = &source.location
        else {
            continue;
        };
        let ([image], Some(types)) = (source.images.as_slice(), entry_extensions(include)) else {
            continue;
        };
        // One that names a place to publish to is for a library.
        let is_said = image.media_source.is_some();
        if is_said || base.is_empty() || types.iter().any(|extension| is_markdown(extension)) {
            continue;
        }
        let is_entry = |path: &str| {
            let any = |globs: &[String]| globs.iter().any(|glob| glob_match(glob, path));
            any(include) && !any(exclude)
        };
        let folder = format!("{root}/{base}");
        source.images_elsewhere = has_images_elsewhere(&folder, &image.path, is_entry, io);
    }
}

fn discover_image_libraries(
    collections: &[CollectionSchema],
    config: &ContentConfig,
) -> (Vec<MediaLibrary>, Vec<Diagnostic>) {
    let mut libraries = Vec::new();
    let mut diagnostics = Vec::new();
    for collection in collections {
        let name = &collection.name;
        let Some(source) = config.collections.get(name) else {
            continue;
        };
        // The config may declare more than the build's schema kept.
        let images: Vec<&ImageField> = source
            .images
            .iter()
            .filter(|image| has_field(&collection.fields, &image.path))
            .collect();
        let Location::Folder {
            base,
            include,
            exclude,
        } = &source.location
        else {
            continue;
        };
        // An image in a Markdown file is a cover, not an entry of a library.
        let Some(data) = entry_extensions(include)
            .filter(|_| !images.is_empty())
            .filter(|extensions| !extensions.iter().any(|extension| is_markdown(extension)))
        else {
            continue;
        };
        if images.len() > 1 {
            diagnostics.push(library_diagnostic(
                name,
                "multiple-image-fields",
                format!("Collection {name} has multiple image fields and cannot be managed as an image library."),
            ));
            continue;
        }
        if base.is_empty() {
            diagnostics.push(library_diagnostic(
                name,
                "missing-loader-base",
                format!("Collection {name} has no glob loader base."),
            ));
            continue;
        }
        // A photo's ID is one that Astro makes a page's address of.
        if source.plain_ids || source.images_elsewhere {
            continue;
        }
        if source.custom_ids {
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
        let extensions = metadata_extensions(&data);
        if extensions.is_empty() {
            diagnostics.push(library_diagnostic(
                name,
                "unsupported-metadata-format",
                format!("Collection {name} does not use YAML or JSON metadata."),
            ));
            continue;
        }
        let fields = &collection.fields;
        let image_field = images[0].path.join(".");
        for annotated in annotated_fields(fields, &[]) {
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
            base: base.clone(),
            patterns: include
                .iter()
                .cloned()
                .chain(exclude.iter().map(|pattern| format!("!{pattern}")))
                .collect(),
            metadata_extensions: extensions,
            image_field_path: images[0].path.clone(),
            fields: fields.clone(),
            media_source: images[0]
                .media_source
                .clone()
                .filter(|source| !source.is_empty()),
        });
    }
    (libraries, diagnostics)
}

/// A reference whose entries can't be listed is edited as its ID. Those that
/// can are of the collections Posto lists files of, and of image libraries. The
/// site's own IDs can't be worked out.
pub fn settle_references(config: &mut SiteConfig) {
    let entries = config.content.iter();
    let entries = entries.filter(|entry| entry.opaque_entry_ids != Some(true));
    let entries = entries.filter(|entry| takes_entries(entry));
    let libraries = config.media_libraries.iter().flatten();
    let listable: BTreeSet<String> = entries
        .map(|entry| entry.name.clone())
        .chain(libraries.map(|library| library.collection.clone()))
        .collect();
    config.for_each_field(&mut |field| {
        let target = field.options.collection.as_ref();
        if field.kind == "reference" && target.is_some_and(|name| !listable.contains(name)) {
            field.kind = "string".into();
            field.options.collection = None;
            field.options.id_scheme = None;
        }
    });
}

/// What makes Astro write its schemas, which say what the source doesn't.
pub(super) const RUN_ASTRO: &str =
    "Start the preview or run \"astro sync\", so that Astro describes";

/// Says that a generated schema is of an older content config.
fn stale_schema(name: &str, read: &SourceSchema, generated: &[Field]) -> Option<Diagnostic> {
    let (added, removed) = read.compare(generated);
    let mut differences = Vec::new();
    if !added.is_empty() {
        differences.push(format!("doesn't have {}", listed(&added)));
    }
    if !removed.is_empty() {
        differences.push(format!("still has {}", listed(&removed)));
    }
    (!differences.is_empty()).then(|| {
        derived_diagnostic(
            name,
            "stale-schema",
            format!(
                "The schema that Astro generated for {name} is older than the content config: it {}. Start the preview or run \"astro sync\" to update it.",
                differences.join(" and ")
            ),
        )
    })
}

/// Says that the site can have collections that Posto doesn't know of.
fn unread_collections(problem: &str) -> Diagnostic {
    Diagnostic {
        collection: None,
        ..derived_diagnostic(
            "",
            UNREAD_COLLECTIONS,
            format!("Posto may not know all collections of this site, because {problem}. Start the preview or run \"astro sync\", so that Astro lists them, or describe the missing ones in .posto/collections."),
        )
    }
}

/// Assembles the config. `schemas` has the fields of each generated schema,
/// by collection; `None` for one the form can't show. Where one is missing, the
/// source's own schema stands in. Schemas of collections the site no longer has
/// are left out.
pub fn build_astro_config(
    schemas: &BTreeMap<String, Option<Vec<Field>>>,
    config: &ContentConfig,
) -> SiteConfig {
    let mut content = Vec::new();
    let mut collection_schemas = Vec::new();
    let mut diagnostics = Vec::new();
    let unread = CollectionSource::unresolved(
        config
            .problem
            .as_deref()
            .unwrap_or("the content config doesn't define it"),
    );
    let mut names: Vec<&String> = schemas
        .keys()
        .filter(|name| !config.complete || config.collections.contains_key(*name))
        .collect();
    names.extend(
        config
            .collections
            .keys()
            .filter(|name| !schemas.contains_key(*name)),
    );
    for name in names {
        let source = config.collections.get(name);
        let mut resolver = FieldResolver {
            config,
            source,
            collection: name,
            diagnostics: Vec::new(),
        };
        let mut add_schema = |fields: Vec<Field>| {
            collection_schemas.push(CollectionSchema {
                name: name.clone(),
                fields: fields.clone(),
            });
            fields
        };
        let fields = match schemas.get(name) {
            Some(Some(fields)) => {
                let schema = source.and_then(|source| source.schema.as_ref());
                let read = schema.map(SourceSchema::read);
                diagnostics.extend(read.and_then(|read| stale_schema(name, &read, fields)));
                add_schema(resolver.resolve(fields, &[]))
            }
            Some(None) => {
                diagnostics.push(derived_diagnostic(
                    name,
                    "unsupported-schema",
                    format!("Posto can't make a form from the schema of {name}, so it shows what each file has."),
                ));
                Vec::new()
            }
            None => {
                let schema = source.and_then(|source| source.schema.as_ref());
                let read = schema.map(SourceSchema::read);
                if let Some(read) = &read {
                    diagnostics.extend(unread_schema(name, read, Some(RUN_ASTRO)));
                }
                match read.map(|read| (read.fields.clone(), read)) {
                    Some((Some(mut fields), read)) => {
                        read.mark_unread(&mut fields);
                        add_schema(resolver.resolve(&fields, &[]))
                    }
                    _ => Vec::new(),
                }
            }
        };
        let source = source.unwrap_or(&unread);
        diagnostics.extend(unresolved_location(name, source));
        diagnostics.append(&mut resolver.diagnostics);
        content.extend(collection_entry(name, source, fields));
    }
    // Once Astro has run, there's a schema for each.
    if let Some(problem) = config.problem.as_ref().filter(|_| schemas.is_empty()) {
        diagnostics.push(unread_collections(problem));
    }
    let (libraries, library_diagnostics) = discover_image_libraries(&collection_schemas, config);
    diagnostics.extend(library_diagnostics);
    // The media views have its entries, as photos.
    content.retain(|entry| {
        let mut libraries = libraries.iter();
        !libraries.any(|library| library.collection == entry.name)
    });
    SiteConfig {
        content,
        collection_schemas: Some(collection_schemas),
        media_libraries: Some(libraries),
        diagnostics: Some(diagnostics),
        ..SiteConfig::default()
    }
}
