//! Builds a `SiteConfig` from Astro content collections: the fields from the
//! JSON schemas Astro generates (`astro sync`, dev and build all do), and
//! where the files are from the content config.
//!
//! There are no labels, media folders or select labels: neither source has
//! them.

use crate::astro::content_config::{CollectionSource, ContentConfig, ImageField, Location};
use crate::media::paths::default_media;
use crate::posto::annotations::annotated_fields;
use crate::types::{
    Collection, CollectionSchema, DataFile, DataFormat, Diagnostic, EntryType, Field, IdScheme,
    MediaEntry, MediaLibrary, MetadataExtension, Pattern, SiteConfig,
};
use regex::Regex;
use std::collections::BTreeMap;
use std::sync::LazyLock;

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

fn derived_diagnostic(collection: &str, code: &str, message: String) -> Diagnostic {
    Diagnostic {
        feature: "derived-config".into(),
        collection: Some(collection.to_string()),
        code: code.into(),
        message,
    }
}

/// Extension implied by a glob pattern, when unambiguous (`*.md` → `md`).
fn pattern_extension(pattern: &str) -> Option<String> {
    static EXTENSION: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\*\.([a-z0-9]+)$").unwrap());
    EXTENSION
        .captures(pattern)
        .map(|captures| captures[1].to_lowercase())
}

/// Adds what the content config knows about a collection's fields: the target
/// of each reference, which strings are images, and the flags of patterns.
struct FieldResolver<'a> {
    config: &'a ContentConfig,
    source: Option<&'a CollectionSource>,
    collection: &'a str,
    diagnostics: Vec<Diagnostic>,
}

impl FieldResolver<'_> {
    fn resolve(&mut self, fields: &[Field], prefix: &[String]) -> Vec<Field> {
        fields
            .iter()
            .map(|field| {
                let mut field = field.clone();
                let path = [prefix, std::slice::from_ref(&field.name)].concat();
                match field.kind.as_str() {
                    "reference" => self.reference(&mut field, &path),
                    "string" => {
                        let images = self.source.map_or(&[][..], |source| &source.images);
                        resolve_image(&mut field, &path, images);
                        self.pattern_flags(&mut field);
                    }
                    _ => {}
                }
                if let Some(children) = &field.fields {
                    field.fields = Some(self.resolve(children, &path));
                }
                field
            })
            .collect()
    }

    /// A reference whose entries can't be listed is edited as its ID.
    fn reference(&mut self, field: &mut Field, path: &[String]) {
        let target = self
            .source
            .into_iter()
            .flat_map(|source| &source.references)
            .find(|reference| reference.path == path)
            .map(|reference| reference.collection.clone());
        let Some(target) = target else {
            field.kind = "string".into();
            self.diagnostics.push(derived_diagnostic(
                self.collection,
                "unresolved-reference",
                format!(
                    "Posto can't tell which collection {} in {} refers to, so it's edited as text.",
                    path.join("."),
                    self.collection
                ),
            ));
            return;
        };
        let listable = self.config.collections.get(&target).is_some_and(|target| {
            !target.custom_ids && !matches!(target.location, Location::Unresolved { .. })
        });
        if listable {
            field.options.collection = Some(target);
            field.options.id_scheme = Some(IdScheme::Framework);
        } else {
            field.kind = "string".into();
        }
    }

    fn pattern_flags(&self, field: &mut Field) {
        let Some(Pattern::Regex(source)) = &field.pattern else {
            return;
        };
        let Some(flags) = self.config.regex_flags.get(source) else {
            return;
        };
        let inline: String = flags.chars().filter(|flag| "ims".contains(*flag)).collect();
        if !inline.is_empty() {
            field.pattern = Some(Pattern::WithMessage {
                regex: format!("(?{inline}){source}"),
                message: Some(format!("Must match pattern /{source}/{flags}")),
            });
        }
    }
}

/// `image()` is a plain string in the generated schema.
fn resolve_image(field: &mut Field, path: &[String], images: &[ImageField]) {
    let Some(image) = images.iter().find(|image| image.path == path) else {
        return;
    };
    field.kind = "image".into();
    if let Some(source) = image
        .media_source
        .as_ref()
        .filter(|source| !source.is_empty())
    {
        field.options.media_source = Some(source.clone());
    }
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
    config: &ContentConfig,
) -> (Vec<MediaLibrary>, Vec<Diagnostic>) {
    let mut libraries = Vec::new();
    let mut diagnostics = Vec::new();
    for collection in collections {
        let name = &collection.name;
        let Some(source) = config.collections.get(name) else {
            continue;
        };
        let images = &source.images;
        let Location::Folder {
            base,
            include,
            exclude,
        } = &source.location
        else {
            continue;
        };
        if images.is_empty() {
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
        if base.is_empty() {
            diagnostics.push(library_diagnostic(
                name,
                "missing-loader-base",
                format!("Collection {name} has no glob loader base."),
            ));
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
        let extensions = metadata_extensions(include);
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

/// `name.charAt(0).toUpperCase() + name.slice(1)`.
fn capitalized(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// A collection's entry in the config. `None` when its files hold neither
/// frontmatter nor data the form can edit.
fn collection_entry(
    name: &str,
    source: &CollectionSource,
    fields: Vec<Field>,
) -> Option<Collection> {
    static DATA_FORMAT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\.(json|ya?ml|toml)$").unwrap());
    let entry = Collection {
        name: name.to_string(),
        label: Some(capitalized(name)),
        kind: EntryType::Collection,
        fields,
        opaque_entry_ids: source.custom_ids.then_some(true),
        ..Collection::default()
    };
    let (base, include, exclude) = match &source.location {
        Location::Unresolved { .. } => {
            return Some(Collection {
                unresolved: Some(true),
                ..entry
            })
        }
        Location::File { path } => {
            let format = DATA_FORMAT.captures(path)?[1].to_lowercase();
            let format = match format.as_str() {
                "json" => DataFormat::Json,
                "toml" => DataFormat::Toml,
                _ => DataFormat::Yaml,
            };
            return Some(Collection {
                path: path.clone(),
                data_file: Some(DataFile {
                    format,
                    path: path.clone(),
                }),
                ..entry
            });
        }
        Location::Folder {
            base,
            include,
            exclude,
        } => (base, include, exclude),
    };
    // A single unambiguous extension across all patterns; mixes (md + mdx)
    // leave it open so any extension is accepted.
    let mut extensions: Vec<Option<String>> = include
        .iter()
        .map(|pattern| pattern_extension(pattern))
        .collect();
    extensions.dedup();
    let extension = match extensions.as_slice() {
        [only] => only.clone(),
        _ => None,
    };
    // Forms read Markdown frontmatter. Data and Markdoc collections stay in
    // the type registry, without a sidebar collection that couldn't be read
    // or written.
    if extension
        .as_deref()
        .is_some_and(|extension| !["md", "mdx", "markdown"].contains(&extension))
    {
        return None;
    }
    let patterns = |patterns: &[String]| (!patterns.is_empty()).then(|| patterns.to_vec());
    Some(Collection {
        path: base.clone(),
        include: patterns(include),
        exclude: patterns(exclude),
        subfolders: (!include.is_empty() && include.iter().all(|pattern| !pattern.contains('/')))
            .then_some(false),
        filename_fallback: Some(format!(
            "{{primary}}.{}",
            extension.as_deref().unwrap_or("md")
        )),
        extension,
        ..entry
    })
}

/// Assembles the config. `schemas` has the fields of each generated schema,
/// by collection; `None` for one the form can't show. Schemas of collections
/// the site no longer has are left out.
pub fn build_astro_config(
    schemas: &BTreeMap<String, Option<Vec<Field>>>,
    config: &ContentConfig,
) -> SiteConfig {
    let mut content = Vec::new();
    let mut collection_schemas = Vec::new();
    let mut diagnostics = Vec::new();
    let unread = CollectionSource::unresolved(
        "the content config doesn't define it in a way Posto can read",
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
        let fields = match schemas.get(name) {
            Some(Some(fields)) => {
                let fields = resolver.resolve(fields, &[]);
                collection_schemas.push(CollectionSchema {
                    name: name.clone(),
                    fields: fields.clone(),
                });
                fields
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
                if source.is_some_and(|source| source.has_schema) {
                    diagnostics.push(derived_diagnostic(
                        name,
                        "missing-schema",
                        format!("Astro hasn't written a schema for {name} yet. Start the preview to update it."),
                    ));
                }
                Vec::new()
            }
        };
        let source = source.unwrap_or(&unread);
        if let Location::Unresolved { reason } = &source.location {
            diagnostics.push(derived_diagnostic(
                name,
                "unresolved-collection",
                format!("Posto can't tell where the files of {name} are, because {reason}."),
            ));
        }
        diagnostics.append(&mut resolver.diagnostics);
        content.extend(collection_entry(name, source, fields));
    }
    let (libraries, library_diagnostics) = discover_image_libraries(&collection_schemas, config);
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
