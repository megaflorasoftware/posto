//! What a config's source adds to the fields of a schema, and what to say where
//! it can't be read.

use crate::project::schemas::content_config::{
    CollectionSource, ContentConfig, ImageField, Location,
};
use crate::project::schemas::source_schema::{listed, unread_fields, SourceSchema};
use crate::types::{Diagnostic, Field, IdScheme, Pattern, SiteConfig, UNRESOLVED_COLLECTION};

pub(crate) fn derived_diagnostic(collection: &str, code: &str, message: String) -> Diagnostic {
    Diagnostic {
        feature: "derived-config".into(),
        collection: Some(collection.to_string()),
        code: code.into(),
        message,
    }
}

/// Adds what the content config knows about a collection's fields: the target
/// of each reference, which strings are images, and the flags of patterns.
pub(crate) struct FieldResolver<'a> {
    pub config: &'a ContentConfig,
    pub source: Option<&'a CollectionSource>,
    pub collection: &'a str,
    pub diagnostics: Vec<Diagnostic>,
}

impl FieldResolver<'_> {
    pub fn resolve(&mut self, fields: &[Field], prefix: &[String]) -> Vec<Field> {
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
        field.options.collection = Some(target);
        field.options.id_scheme = Some(IdScheme::Framework);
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

/// What to do about a collection without a place.
pub(crate) fn unresolved_location(name: &str, source: &CollectionSource) -> Option<Diagnostic> {
    let settings = format!(".posto/collections/{name}.json");
    let message = match &source.location {
        Location::Unresolved { reason } => {
            let (key, them) = match source.one_file {
                true => ("dataFile", "it's a file of this site"),
                false => ("path", "they're in a folder of this site"),
            };
            format!(
                "Posto can't tell where the files of {name} are, because {reason}. If {them}, set \"{key}\" to it in {settings}."
            )
        }
        Location::Parsed { path } => format!(
            "Posto can't edit the entries of {name}, because the site reads {path} with a parser of its own. If the file is a list or an object of entries by itself, set \"dataFile\" to \"{path}\" in {settings}."
        ),
        _ => return None,
    };
    Some(derived_diagnostic(name, UNRESOLVED_COLLECTION, message))
}

/// What the form lacks because a schema's source can't be read. Fields without
/// a type wait for `.posto`: see [`report_unread`]. `run` says what would have
/// the framework describe it.
pub(crate) fn unread_schema(name: &str, read: &SourceSchema, run: Option<&str>) -> Vec<Diagnostic> {
    let described = |what: &str| match run {
        Some(run) => format!("{run} {what}."),
        None => format!("Describe {what} in .posto/collections/{name}.json."),
    };
    let whole = read.unknown.iter().chain(&read.open).any(Vec::is_empty);
    let mut found = Vec::new();
    let mut add = |code: &str, message: String| {
        found.push(derived_diagnostic(name, code, message));
    };
    match &read.fields {
        None if !whole => add(
            "unsupported-schema",
            format!("Posto can't make a form from the schema of {name}, so it shows what each file has."),
        ),
        Some(fields) if whole && !fields.is_empty() => add(
            "unread-schema",
            format!("The schema of {name} has fields that Posto can't read from the content config, so the form leaves them out. {}", described("them")),
        ),
        _ if whole => add(
            "unread-schema",
            format!("Posto can't read the schema of {name} from the content config, so it shows what each file has. {}", described("it")),
        ),
        _ => {}
    }
    let names = |paths: &[Vec<String>]| {
        let paths = paths.iter().filter(|path| !path.is_empty());
        paths.map(|path| path.join(".")).collect::<Vec<_>>()
    };
    let open = names(&read.open);
    if !open.is_empty() {
        add(
            "unread-schema",
            format!("Posto can't read all that {} can have in {name}, so the form leaves some of it out. {}", listed(&open), described("the rest")),
        );
    }
    let unruled = names(&read.unruled);
    if !unruled.is_empty() {
        // `.posto/` can't change those.
        let run = run.map(|run| format!(" {run} them.")).unwrap_or_default();
        add(
            "unread-rules",
            format!("Posto can't read every rule or default of {} in {name}, so the form doesn't go by all of them.{run}", listed(&unruled)),
        );
    }
    found
}

/// Names the fields that are read-only because their type can't be read, now
/// that `.posto` had a chance to give them one. `run` says what else would.
pub(crate) fn report_unread(config: &mut SiteConfig, run: Option<&str>) {
    let run = run.map_or_else(|| "Give".to_string(), |run| format!("{run} them, or give"));
    let entries = config.content.iter();
    let found: Vec<_> = entries
        .filter_map(|entry| {
            let names = unread_fields(&entry.fields);
            (!names.is_empty()).then(|| {
                let name = &entry.name;
                derived_diagnostic(
                    name,
                    "unread-fields",
                    format!(
                        "Posto can't read the type of {} in {name} from the content config, so the form only shows what's there. {run} them a type in .posto/collections/{name}.json.",
                        listed(&names)
                    ),
                )
            })
        })
        .collect();
    if !found.is_empty() {
        config.diagnostics.get_or_insert_default().extend(found);
    }
}
