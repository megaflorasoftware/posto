//! Annotations in schema descriptions follow `action=global.key.subkey`. The
//! action is `initial` for an editable default, or `value` for a value Posto
//! controls and shows locked:
//!
//! ```text
//! initial=schema.image.width              default to the `image` photo's width
//! value=schema.image.width                always the `image` photo's width
//! value=schema.image.srcset               its sizes on a CDN, for `srcset`
//! value=schema.image.placeholder          a tiny copy as a `data:` URI
//! value=posto.media.bunny-photos-bucket   images live in that CDN source
//! ```
//!
//! The global key says where the value comes from, so annotations can't
//! collide with field names. Astro copies descriptions into its generated JSON
//! schemas, so they work without running the site.

use crate::jsext::js_pattern;
use crate::types::Field;
use fancy_regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::LazyLock;

/// Values Posto can take from an entry's image. `srcset` and `placeholder`
/// are set when Publish uploads the image to a CDN.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FieldDefault {
    CaptureDate,
    Width,
    Height,
    Srcset,
    Placeholder,
}

pub const FIELD_DEFAULTS: [FieldDefault; 5] = [
    FieldDefault::CaptureDate,
    FieldDefault::Width,
    FieldDefault::Height,
    FieldDefault::Srcset,
    FieldDefault::Placeholder,
];

impl FieldDefault {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CaptureDate => "capture-date",
            Self::Width => "width",
            Self::Height => "height",
            Self::Srcset => "srcset",
            Self::Placeholder => "placeholder",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        FIELD_DEFAULTS
            .into_iter()
            .find(|known| known.as_str() == text)
    }
}

/// A value taken from the image in another field.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldDefaultSource {
    /// Path to the image field, from the entry's root.
    pub field: Vec<String>,
    pub value: FieldDefault,
    /// `value=` annotations are locked; `initial=` ones are editable defaults.
    #[serde(default)]
    pub locked: bool,
}

struct Annotation {
    action: String,
    /// The global key, then the key path, then the subkey.
    path: Vec<String>,
}

static ANNOTATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&js_pattern(
        r"(?:^|{s})([a-z][a-z-]*)=([A-Za-z0-9_$-]+(?:\.[A-Za-z0-9_$-]+){2,})(?={s}|$)",
    ))
    .unwrap()
});

fn identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

fn source_name(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn annotations(text: &str) -> Vec<Annotation> {
    ANNOTATION
        .captures_iter(text)
        // A pathological description could exhaust the backtracking limit;
        // it then simply has no annotations.
        .map_while(Result::ok)
        .map(|captures| Annotation {
            action: captures[1].to_string(),
            path: captures[2].split('.').map(str::to_string).collect(),
        })
        .collect()
}

/// Reads `initial=schema.<image field>.<value>` or the locked
/// `value=schema.…` form from a schema description. Unknown values are
/// ignored, so a typo leaves the field empty.
pub fn field_default_annotation(description: Option<&Value>) -> Option<FieldDefaultSource> {
    let description = description?.as_str()?;
    for Annotation { action, path } in annotations(description) {
        if (action != "initial" && action != "value") || path[0] != "schema" {
            continue;
        }
        let rest = &path[1..];
        let field = &rest[..rest.len() - 1];
        let value = rest.last().and_then(|last| FieldDefault::parse(last));
        if let Some(value) = value {
            if !field.is_empty() && field.iter().all(|part| identifier(part)) {
                return Some(FieldDefaultSource {
                    field: field.to_vec(),
                    value,
                    locked: action == "value",
                });
            }
        }
    }
    None
}

/// Reads `value=posto.media.<source>`, the CDN source that stores a field's
/// images, from description text.
pub fn media_source_from_description(description: &str) -> Option<String> {
    for Annotation { action, path } in annotations(description) {
        let media =
            action == "value" && path.len() == 3 && path[0] == "posto" && path[1] == "media";
        if media && source_name(&path[2]) {
            return Some(path[2].clone());
        }
    }
    None
}

pub fn default_source_of(field: &Field) -> Option<FieldDefaultSource> {
    let source = field.options.as_ref()?.get("defaultFrom")?;
    serde_json::from_value(source.clone()).ok()
}

/// Whether Posto controls the field's value, so editors can't change it.
pub fn is_locked_field(field: &Field) -> bool {
    default_source_of(field).is_some_and(|source| source.locked)
}

#[derive(Clone, Debug, PartialEq)]
pub struct AnnotatedField {
    pub path: Vec<String>,
    pub field: Field,
    pub source: FieldDefaultSource,
}

/// Every annotated field outside lists, with the path it's stored at.
pub fn annotated_fields(fields: &[Field], prefix: &[String]) -> Vec<AnnotatedField> {
    let mut found = Vec::new();
    for field in fields {
        if field.is_list() {
            continue;
        }
        let mut path = prefix.to_vec();
        path.push(field.name.clone());
        if let Some(source) = default_source_of(field) {
            found.push(AnnotatedField {
                path: path.clone(),
                field: field.clone(),
                source,
            });
        }
        found.extend(annotated_fields(
            field.fields.as_deref().unwrap_or_default(),
            &path,
        ));
    }
    found
}

/// Annotated fields that take their value from the image at `image_field`.
pub fn image_fields(fields: &[Field], image_field: &[String]) -> Vec<AnnotatedField> {
    annotated_fields(fields, &[])
        .into_iter()
        .filter(|annotated| annotated.source.field == image_field)
        .collect()
}

/// Paths of the fields filled with `value` from the image at `image_field`.
pub fn fields_with_default(
    fields: &[Field],
    value: FieldDefault,
    image_field: &[String],
) -> Vec<Vec<String>> {
    image_fields(fields, image_field)
        .into_iter()
        .filter(|annotated| annotated.source.value == value)
        .map(|annotated| annotated.path)
        .collect()
}
