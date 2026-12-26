//! Types shared by every module, matching the TypeScript `@posto/core` shapes.
//! They serialize to the same JSON, so golden fixtures generated from the
//! TypeScript compare directly and the iOS app can adopt this crate later.

use crate::frontmatter::{FrontMatter, FrontmatterFormat};
use crate::posto::annotations::FieldDefaultSource;
use crate::project::entry_identity::EntryIdentity;
use crate::project::layout::SiteLayout;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Number, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

/// One step into a frontmatter or data document.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PathSegment {
    Index(usize),
    Key(String),
}

pub type ValuePath = Vec<PathSegment>;

impl From<&str> for PathSegment {
    fn from(key: &str) -> Self {
        Self::Key(key.to_string())
    }
}

impl From<String> for PathSegment {
    fn from(key: String) -> Self {
        Self::Key(key)
    }
}

impl From<usize> for PathSegment {
    fn from(index: usize) -> Self {
        Self::Index(index)
    }
}

/// `label: "Text"`, or `label: false` to show no label.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Label {
    Text(String),
    /// Always `false` in configuration.
    Hidden(bool),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ListOption {
    Enabled(bool),
    Limits {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<f64>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Pattern {
    Regex(String),
    WithMessage {
        regex: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Field {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<Label>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub required: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    /// `None` is an absent default; a YAML `null` is `Some(Value::Null)`.
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "present")]
    pub default: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub list: Option<ListOption>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pattern: Option<Pattern>,
    #[serde(skip_serializing_if = "FieldOptions::is_empty")]
    pub options: FieldOptions,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fields: Option<Vec<Field>>,
}

/// How a reference field's value names its entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IdScheme {
    /// The ID the framework gives the entry, instead of its path.
    Framework,
}

/// The kinds of value that one control can edit as text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scalar {
    String,
    Number,
    Boolean,
}

impl Scalar {
    pub fn of(value: &Value) -> Option<Self> {
        match value {
            Value::String(_) => Some(Self::String),
            Value::Number(_) => Some(Self::Number),
            Value::Bool(_) => Some(Self::Boolean),
            _ => None,
        }
    }
}

/// The [`Field::kind`] of a value whose shape the form can't edit. It's shown
/// as it is and never written.
pub const UNSUPPORTED: &str = "unsupported";

/// Limits a field to entries whose `field`, beside it, has one of `values`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FieldCondition {
    pub field: String,
    pub values: Vec<Value>,
}

/// A value a file has without it being in the file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Inherited {
    /// `None` when it can't be told without running the site.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    /// The file it's from, relative to the site.
    pub source: String,
    /// The file's own value is added to it instead of replacing it.
    #[serde(default)]
    pub joined: bool,
}

/// What one file in the site gives to others.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct InheritedValues {
    /// The file or folder that gets them, relative to the site: empty for all
    /// of it. Can have `*`.
    pub path: String,
    /// The file they're from, relative to the site.
    pub source: String,
    /// `null` for one that can't be told without running the site.
    pub values: Map<String, Value>,
    /// The names of those that a file's own are added to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub joined: Vec<String>,
}

/// Type-specific settings of a field.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", from = "Map<String, Value>")]
pub struct FieldOptions {
    /// The collection a reference field picks from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub collection: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id_scheme: Option<IdScheme>,
    /// Template for the value a reference field stores.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// Template for how a reference field shows an entry.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// A select's choices: scalars, or objects with `value` (or `name`) and
    /// `label`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub values: Option<Vec<Value>>,
    /// What a `string` field takes when that isn't only text, as a union of
    /// text and a number does. `schema::values::value_of_text` says which of
    /// them something typed is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub types: Option<Vec<Scalar>>,
    /// The date is backed by a string schema, so it's written quoted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quoted: Option<bool>,
    /// The date field also edits a time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time: Option<bool>,
    // Numbers keep their spelling, so `1` isn't written back as `1.0`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<Number>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<Number>,
    /// The number has to be above `min`, not equal to it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exclusive_min: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exclusive_max: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub integer: Option<bool>,
    #[serde(rename = "minlength", skip_serializing_if = "Option::is_none")]
    pub min_length: Option<Number>,
    #[serde(rename = "maxlength", skip_serializing_if = "Option::is_none")]
    pub max_length: Option<Number>,
    /// The key has to be there, so an empty value is written as `null`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub empty_as_null: Option<bool>,
    /// What the site's build uses when the key is missing. It's shown, but not
    /// written: unlike `default`, the file is complete without it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build_default: Option<Value>,
    /// What the open file gets here from somewhere else in the site. Filled in
    /// by [`crate::schema::inherited::for_file`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inherited: Option<Inherited>,
    /// The field belongs to one branch of a union.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub when: Option<FieldCondition>,
    /// The object is a block of one of several kinds, and this key in it says
    /// which. The select for it lists the kinds that are known. One of another
    /// kind is shown as it is and never written: see
    /// [`crate::schema::is_unlisted_block`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_key: Option<String>,
    /// Values other entries have here, offered while typing. Any other is as
    /// good, unlike in a select.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggestions: Option<Vec<String>>,
    /// The field is a guess from what the site's entries have, for want of a
    /// schema. `.posto` can change all of it, and an entry whose value is
    /// another kind isn't wrong: see `schema::usage::fields_in`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inferred: Option<bool>,
    /// The field is `unsupported` because its type can't be read from the
    /// site's source. One in `.posto` settles it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unread: Option<bool>,
    /// The media folder an image field uses, by name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media: Option<String>,
    /// The value comes from the image in another field.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_from: Option<FieldDefaultSource>,
    /// The CDN source that stores the field's images.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_source: Option<String>,
    /// The declared type of a component prop without a control: a text input
    /// when `mdx_text` is set, and an expression otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mdx_raw_type: Option<String>,
    /// The declared type of a component prop.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mdx_declared_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mdx_text: Option<bool>,
    /// The prop's `false` or empty list has to be written, because leaving it
    /// out means something else.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mdx_explicit: Option<bool>,
    /// Keys Posto doesn't know, and known ones with a value of the wrong
    /// shape, kept as they are.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

impl FieldOptions {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

impl From<Map<String, Value>> for FieldOptions {
    fn from(mut other: Map<String, Value>) -> Self {
        fn take<T: serde::de::DeserializeOwned>(
            map: &mut Map<String, Value>,
            key: &str,
        ) -> Option<T> {
            let value = T::deserialize(map.get(key)?).ok()?;
            map.shift_remove(key);
            Some(value)
        }
        Self {
            collection: take(&mut other, "collection"),
            id_scheme: take(&mut other, "idScheme"),
            value: take(&mut other, "value"),
            label: take(&mut other, "label"),
            values: take(&mut other, "values"),
            types: take(&mut other, "types"),
            quoted: take(&mut other, "quoted"),
            time: take(&mut other, "time"),
            min: take(&mut other, "min"),
            max: take(&mut other, "max"),
            exclusive_min: take(&mut other, "exclusiveMin"),
            exclusive_max: take(&mut other, "exclusiveMax"),
            integer: take(&mut other, "integer"),
            min_length: take(&mut other, "minlength"),
            max_length: take(&mut other, "maxlength"),
            empty_as_null: take(&mut other, "emptyAsNull"),
            build_default: take(&mut other, "buildDefault"),
            inherited: take(&mut other, "inherited"),
            when: take(&mut other, "when"),
            block_key: take(&mut other, "blockKey"),
            suggestions: take(&mut other, "suggestions"),
            inferred: take(&mut other, "inferred"),
            unread: take(&mut other, "unread"),
            media: take(&mut other, "media"),
            default_from: take(&mut other, "defaultFrom"),
            media_source: take(&mut other, "mediaSource"),
            mdx_raw_type: take(&mut other, "mdxRawType"),
            mdx_declared_type: take(&mut other, "mdxDeclaredType"),
            mdx_text: take(&mut other, "mdxText"),
            mdx_explicit: take(&mut other, "mdxExplicit"),
            other,
        }
    }
}

/// Keeps an explicit `null` apart from a missing key.
fn present<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(deserializer).map(Some)
}

impl Field {
    /// Whether the field repeats (`list: true` or `list: { min, max }`).
    pub fn is_list(&self) -> bool {
        match &self.list {
            None | Some(ListOption::Enabled(false)) => false,
            Some(_) => true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TemplateEditBehavior {
    Controlled,
    Manual,
}

/// Collection-level behavior for one string field. `filename` uses the same
/// schema even though it lives on disk rather than in frontmatter.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldTemplateSchema {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
    pub edit_behavior: TemplateEditBehavior,
    /// Visible rows for this string input. One renders a single-line input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MetadataExtension {
    Yaml,
    Yml,
    Json,
}

/// A metadata-backed collection of paired media and metadata files.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaLibrary {
    pub collection: String,
    pub base: String,
    pub patterns: Vec<String>,
    pub metadata_extensions: Vec<MetadataExtension>,
    pub image_field_path: Vec<String>,
    pub fields: Vec<Field>,
    /// CDN source that receives this library's images at publish.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_source: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub feature: String,
    /// `null` (project-wide) and absent are both `None`.
    #[serde(default)]
    pub collection: Option<String>,
    pub code: String,
    pub message: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MediaEntry {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub input: String,
    pub output: String,
    /// Stores paths relative to the edited document instead of a public URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relative: Option<bool>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryType {
    #[default]
    Collection,
    File,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SortDirection {
    Asc,
    Desc,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CollectionSort {
    pub by: String,
    pub direction: SortDirection,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DataFormat {
    Json,
    Yaml,
    Toml,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DataFile {
    pub format: DataFormat,
    /// Repo-root-relative backing file.
    pub path: String,
    /// The document is a list whose items have no ID, or has only such a list in
    /// it. An entry is known by its place, counted from 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub positional: Option<bool>,
}

/// Code of the diagnostic for a collection that is `unresolved`. Saying in
/// `.posto` where it is settles it.
pub const UNRESOLVED_COLLECTION: &str = "unresolved-collection";

/// Code of the diagnostic for a site whose list of collections can't be read,
/// so any name may be one of them.
pub const UNREAD_COLLECTIONS: &str = "unread-collections";

/// How a collection's entries are stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryLayout {
    /// One file per entry.
    File,
    /// A folder per entry, holding an index file (see
    /// [`Collection::index_name`]) and its images.
    Bundle,
    /// Either: a folder with an index file is one entry with all that's in it,
    /// and other files are an entry each.
    Mixed,
}

/// Which page each entry of a collection makes, as `.posto/` has it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum EntryRoute {
    /// They make none. Always `false`.
    None(bool),
    /// Its address, such as `/blog/{path}`: see `schema::route`.
    Template(String),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Collection {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(rename = "type")]
    pub kind: EntryType,
    /// The folder its files are in, relative to the site. Empty is the site's
    /// own folder, unless the collection is `unresolved`.
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subfolders: Option<bool>,
    /// Globs relative to `path` for the files that belong. Every content file
    /// does without them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub include: Option<Vec<String>>,
    /// Globs relative to `path` for files that don't belong.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exclude: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<EntryLayout>,
    /// What the file of an entry that is a folder is called, without its
    /// extension or language: `index` without it. See [`Collection::is_index`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index_name: Option<String>,
    /// Where the entries are couldn't be determined. `path` is then empty, no
    /// file belongs to the collection, and a diagnostic says why.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unresolved: Option<bool>,
    /// Filename template for new entries.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
    /// Adapter default used only when `filename` is not configured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filename_fallback: Option<String>,
    /// Explicit extension for the collection's entries (no leading dot).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extension: Option<String>,
    pub fields: Vec<Field>,
    /// The collection is what the site's folders look like, for want of a
    /// config that says so. One in `.posto` for the same place replaces it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guessed: Option<bool>,
    /// What entries get from elsewhere in the site. Later ones replace those
    /// before them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inherited: Option<Vec<InheritedValues>>,
    // `.posto` overlay settings, filled by `posto::config::merge_posto_config`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sort: Option<CollectionSort>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pinned: Option<Vec<String>>,
    /// The page that each entry makes. The framework's own rules go without it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub route: Option<EntryRoute>,
    /// Template controls by field path; `filename` is the synthetic file name.
    /// Order matters (controlled templates run in it), so this is a list.
    #[serde(skip_serializing_if = "Option::is_none", with = "ordered_map")]
    pub field_schemas: Option<Vec<(String, FieldTemplateSchema)>>,
    /// The glob loader has a custom `generateId`, so ids can't be derived.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opaque_entry_ids: Option<bool>,
    /// One physical data document stores many logical entries.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_file: Option<DataFile>,
    /// Where a content library's conventions put the pages of entries, for its
    /// own [`EntryIdSource`](crate::project::entry_ids::EntryIdSource) and
    /// routes. Empty when it has none for them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pages: Vec<PageFolder>,
}

/// A folder of entries, and what the addresses of their pages start with
/// instead of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageFolder {
    /// Relative to the site, with the slash after it. What `.posto/` moves a
    /// collection to isn't in it any more.
    pub path: String,
    pub url: String,
}

/// A JSON object kept in source order.
mod ordered_map {
    use super::FieldTemplateSchema;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use serde_json::{Map, Value};

    pub fn serialize<S: Serializer>(
        value: &Option<Vec<(String, FieldTemplateSchema)>>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let mut map = Map::new();
        for (key, schema) in value.iter().flatten() {
            let schema = serde_json::to_value(schema).map_err(serde::ser::Error::custom)?;
            map.insert(key.clone(), schema);
        }
        map.serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Vec<(String, FieldTemplateSchema)>>, D::Error> {
        let Some(map) = Option::<Map<String, Value>>::deserialize(deserializer)? else {
            return Ok(None);
        };
        map.into_iter()
            .map(|(key, value)| Ok((key, serde_json::from_value(value)?)))
            .collect::<Result<Vec<_>, serde_json::Error>>()
            .map(Some)
            .map_err(serde::de::Error::custom)
    }
}

/// A named derived schema, including collections whose source is read-only.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CollectionSchema {
    pub name: String,
    pub fields: Vec<Field>,
    /// Where its entries are, for one that isn't in [`SiteConfig::content`]
    /// because they're all data, with a file for each.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<EntryFiles>,
}

/// The files in a folder that match any of some globs.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryFiles {
    /// Relative to the site.
    pub path: String,
    /// Relative to `path`, as is `exclude`.
    pub include: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<String>,
}

impl EntryFiles {
    /// Whether a file, relative to the site, is one of them.
    pub fn have(&self, path: &str) -> bool {
        let Some(inside) = crate::paths::below(&self.path, path) else {
            return false;
        };
        let any = |globs: &[String]| globs.iter().any(|glob| crate::js::glob_match(glob, inside));
        any(&self.include) && !any(&self.exclude)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CdnProvider {
    Bunny,
    S3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageFormat {
    Webp,
    Jpeg,
}

/// Smaller copies Publish makes of each image it uploads, for `srcset`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CdnImageSizes {
    /// Widths in pixels, smallest first. Wider than the photo are skipped.
    pub widths: Vec<u32>,
    pub format: ImageFormat,
    /// 1 to 100.
    pub quality: u32,
}

/// Connection details for a CDN source. Secrets are never part of this model.
/// Fields are in the order `parseCdnSources` builds them, so JSON matches.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CdnSource {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Bunny storage zone name or S3 bucket.
    pub bucket: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
    /// Public base URL stored in content, without a trailing slash.
    pub public_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub images: Option<CdnImageSizes>,
    pub provider: CdnProvider,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path_style: Option<bool>,
}

/// A language that a site has its content in.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Language {
    /// As in file names: `fr` in `first.fr.md`.
    pub code: String,
    /// The folder of its content, relative to the site, if it has its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
}

/// The content library that a collection is from.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    pub source: String,
    /// What the library calls it, where that's something else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SiteConfig {
    pub media: Vec<MediaEntry>,
    pub content: Vec<Collection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub collection_schemas: Option<Vec<CollectionSchema>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_libraries: Option<Vec<MediaLibrary>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cdn_sources: Option<Vec<CdnSource>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnostics: Option<Vec<Diagnostic>>,
    /// The frontmatter format of new files, when the site is set to one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frontmatter: Option<FrontmatterFormat>,
    /// The one that new files have without others to go by, if the framework
    /// prefers one to YAML.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usual_frontmatter: Option<FrontmatterFormat>,
    /// Empty for a site in one language, or whose framework has no way to say.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub languages: Vec<Language>,
    /// The codes that a file's name can end in, as `first.fr.md` does, in lower
    /// case and also for a language that's off. Any other dot is the name's own.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub name_languages: Vec<String>,
    /// Where collections are from, by name. Those that aren't in it are the
    /// framework's own, or defined by `.posto/`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub sources: BTreeMap<String, Origin>,
    /// Where the site keeps its static files and images.
    #[serde(skip_serializing_if = "is_default")]
    pub layout: SiteLayout,
}

impl SiteConfig {
    /// What a collection's own source calls it. That's in the site's code.
    pub fn own_name<'a>(&'a self, collection: &'a str) -> &'a str {
        let origin = self.sources.get(collection);
        let own = origin.and_then(|origin| origin.name.as_deref());
        own.unwrap_or(collection)
    }

    /// Every field of the site's collections and libraries, with those in
    /// others.
    pub(crate) fn for_each_field(&mut self, change: &mut dyn FnMut(&mut Field)) {
        fn each(fields: &mut [Field], change: &mut dyn FnMut(&mut Field)) {
            for field in fields {
                change(field);
                each(field.fields.as_deref_mut().unwrap_or_default(), change);
            }
        }
        let content = self.content.iter_mut().map(|entry| &mut entry.fields);
        let schemas = self.collection_schemas.iter_mut().flatten();
        let libraries = self.media_libraries.iter_mut().flatten();
        content
            .chain(schemas.map(|schema| &mut schema.fields))
            .chain(libraries.map(|library| &mut library.fields))
            .for_each(|fields| each(fields, change));
    }
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// A logical entry inside a data document. The file can change behind it, so
/// before writing, look up where it is with
/// [`find_entry`](crate::project::entry_identity::find_entry).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataEntryRef {
    pub collection: String,
    pub id: String,
    /// Where it was when it was last seen.
    pub path: ValuePath,
    pub format: DataFormat,
    /// What tells it from the file's other entries.
    #[serde(default)]
    pub identity: EntryIdentity,
}

impl DataEntryRef {
    /// [`FileEntry::key`] of the entry, in the file at `path`.
    pub fn key(&self, path: &str) -> String {
        let place: Vec<String> = self
            .path
            .iter()
            .map(|segment| match segment {
                PathSegment::Key(key) => key.clone(),
                PathSegment::Index(index) => index.to_string(),
            })
            .collect();
        format!("{path}#{}:{}", self.collection, place.join("."))
    }
}

/// A file in the sidebar. The backend returns these; `.posto` settings and
/// data documents add to them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    /// Frontmatter `title:` (else `name:`); the filename when absent.
    pub title: Option<String>,
    /// Top-level scalar frontmatter, for entry names and sorting.
    pub frontmatter: Option<BTreeMap<String, String>>,
    /// Stable identity when several logical entries share one physical file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_entry: Option<DataEntryRef>,
    /// The folder that is all of the entry, with its images, if it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
}

impl FileEntry {
    pub fn key(&self) -> &str {
        self.key.as_deref().unwrap_or(&self.path)
    }

    /// Whether both are the same file, or the same entry of one. The key of an
    /// entry says where it was, so another can have it later.
    pub fn is_same(&self, other: &Self) -> bool {
        match (&self.data_entry, &other.data_entry) {
            (Some(one), Some(two)) => {
                self.path == other.path
                    && one.collection == two.collection
                    && one.identity.is_same(&two.identity)
            }
            (None, None) => self.key() == other.key(),
            _ => false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FileGroup {
    pub label: String,
    pub path: String,
    /// Synthetic-group marker (`"styles"` for the tree-wide CSS section).
    pub kind: Option<String>,
    pub files: Vec<FileEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_collection: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathKind {
    File,
    Directory,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirFile {
    pub name: String,
    pub path: String,
}

/// The file access project detection and adapters need. Calls block; run them
/// on a background thread. Errors are user-readable messages.
pub trait ProjectIo: Send + Sync {
    fn path_exists(&self, path: &str, kind: Option<PathKind>) -> Result<bool, String>;
    /// `None` when the file doesn't exist.
    fn read_text_file_optional(&self, path: &str) -> Result<Option<String>, String>;
    /// What the frontmatter of a file says. `None` when it can't be read or
    /// has none. Adapters ask for that of every entry, so an implementation
    /// had better remember it.
    fn front_matter(&self, path: &str) -> Option<Arc<FrontMatter>> {
        let source = self.read_text_file_optional(path).ok()??;
        FrontMatter::read(&source).map(Arc::new)
    }
    /// The frontmatter of all these files is going to be asked for, so it can
    /// be read at once.
    fn prepare_front_matter(&self, _paths: &[String]) {}
    /// `None` when the directory doesn't exist. `extensions` have no dot.
    fn list_dir_files_optional(
        &self,
        dir: &str,
        extensions: &[&str],
    ) -> Result<Option<Vec<DirFile>>, String>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn field_options_keep_the_json_they_were_read_from() {
        let source = json!({
            "collection": "authors",
            "idScheme": "framework",
            "values": ["a", { "value": "b" }],
            "min": 1,
            "max": 2.5,
            "defaultFrom": { "field": ["image"], "value": "width", "locked": true },
            // Unknown, or not the shape the key should have.
            "step": 5,
            "maxlength": "ten",
            "quoted": null,
        });
        let options: FieldOptions = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(options.id_scheme, Some(IdScheme::Framework));
        assert_eq!(options.max_length, None);
        assert_eq!(
            options.other.keys().collect::<Vec<_>>(),
            ["step", "maxlength", "quoted"]
        );
        assert_eq!(
            serde_json::to_string(&options).unwrap(),
            serde_json::to_string(&source).unwrap()
        );
    }

    #[test]
    fn empty_field_options_are_not_written() {
        let field: Field =
            serde_json::from_value(json!({ "name": "a", "type": "string", "options": {} }))
                .unwrap();
        assert_eq!(
            serde_json::to_value(&field).unwrap(),
            json!({ "name": "a", "type": "string" })
        );
    }
}
