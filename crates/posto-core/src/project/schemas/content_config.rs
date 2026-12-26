//! What a site's content config says of its collections: where the files of each
//! are, what they have in them, what references point at, and which strings are
//! images. Astro's generated schemas have only the second.
//!
//! [`crate::project::astro::config_source`] and the content libraries fill it from
//! the config's source. It serializes, so something that runs the config can fill
//! it instead, and save the result for a device that can't.

use crate::posto::annotations::media_source_from_description;
use crate::project::schemas::{IMAGE, REFERENCE};
use crate::zod;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// The names of an entry's fields from its root. List items add nothing: the
/// `alt` of every image in `gallery` is `["gallery", "alt"]`.
pub type FieldPath = Vec<String>;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ContentConfig {
    /// The site has one, if only one that can't be read.
    pub exists: bool,
    /// By exported name, which Astro names the schema files after.
    pub collections: BTreeMap<String, CollectionSource>,
    /// `collections` names every collection the site has, so a schema file for
    /// any other is left over from one that was renamed or removed.
    pub complete: bool,
    /// Why it isn't, completing "Posto can't tell where the files of a
    /// collection are, because …".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// Flags of the regular expressions in the config, by their source.
    /// JSON Schema patterns have none.
    pub regex_flags: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectionSource {
    pub location: Location,
    /// The JSON schema of an entry, read from the source of the collection's
    /// own. `None` when it has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<Value>,
    /// The loader is Astro's `file()`, wherever its file is. The schema that
    /// Astro generates is then of the whole file.
    #[serde(default)]
    pub one_file: bool,
    #[serde(default)]
    pub references: Vec<ReferenceField>,
    #[serde(default)]
    pub images: Vec<ImageField>,
    /// Entry IDs come from the site's own code, not from file paths.
    #[serde(default)]
    pub custom_ids: bool,
    /// An entry's ID is its path without the extension, just as it's written.
    #[serde(default)]
    pub plain_ids: bool,
    /// Its entries aren't photos with what's known of each beside them, but
    /// have an image from elsewhere, as authors have a portrait.
    #[serde(default)]
    pub images_elsewhere: bool,
}

impl CollectionSource {
    pub fn new(location: Location) -> Self {
        Self {
            location,
            schema: None,
            one_file: false,
            references: Vec::new(),
            images: Vec::new(),
            custom_ids: false,
            plain_ids: false,
            images_elsewhere: false,
        }
    }

    pub fn unresolved(reason: impl Into<String>) -> Self {
        Self::new(Location::Unresolved {
            reason: reason.into(),
        })
    }

    /// Sets what an entry has, with where that has references and images.
    pub(crate) fn set_schema(&mut self, schema: Value) {
        zod::walk(&schema, &mut |place, schema| {
            if let Some(Value::String(collection)) = schema.get(REFERENCE) {
                self.references.push(ReferenceField {
                    path: place.path.clone(),
                    collection: collection.clone(),
                });
            }
            if schema.contains_key(IMAGE) && !place.path.is_empty() {
                let mut descriptions = place.descriptions.iter();
                self.images.push(ImageField {
                    path: place.path.clone(),
                    writable: !place.in_list,
                    media_source: descriptions.find_map(|text| media_source_from_description(text)),
                });
            }
        });
        self.schema = Some(schema);
    }
}

/// Paths are relative to the site, without a leading `./`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Location {
    /// One file per entry. An empty `base` is the site's own folder.
    Folder {
        base: String,
        /// Globs relative to `base`. Empty means every content file.
        #[serde(default)]
        include: Vec<String>,
        #[serde(default)]
        exclude: Vec<String>,
    },
    /// One file with every entry.
    File { path: String },
    /// The same, which only a parser of the site's own finds the entries in.
    Parsed { path: String },
    /// `reason` completes "Posto can't tell where its files are, because …".
    Unresolved { reason: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReferenceField {
    pub path: FieldPath,
    /// The collection its value names an entry of.
    pub collection: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageField {
    pub path: FieldPath,
    /// Imports can assign this field without having to invent list items.
    pub writable: bool,
    /// CDN source named by a `value=posto.media.<name>` schema description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_source: Option<String>,
}

/// A path the config gives, relative to the site; `None` when it leaves it.
pub fn site_path(path: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}
