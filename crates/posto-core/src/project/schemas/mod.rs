//! Collections whose schemas a config in the site's source declares, as those of
//! Astro and of content libraries are. What the config says is read into a
//! [`content_config::ContentConfig`], whose schemas are the JSON schemas that
//! [`crate::zod`] makes. [`json_schema`] turns those into fields.

pub mod content_config;
pub(crate) mod entries;
pub(crate) mod fields;
pub mod json_schema;
pub(crate) mod library;
pub(crate) mod options;
pub(crate) mod source_schema;

/// Keys of the schemas that a framework's own helpers make, as Astro's
/// `reference()` and `image()` do. JSON Schema has nothing for these.
pub(crate) const REFERENCE: &str = "x-reference";
pub(crate) const IMAGE: &str = "x-image";
/// What a schema says of its field for forms: a `label`, a `description`, that
/// it's `hidden`, or a `type` or `media` folder of Posto's.
pub(crate) const FORM: &str = "x-form";

/// The site's scripts, and the settings that say what an import means. A config
/// can take something from any of them.
pub(crate) const SCRIPTS: [&str; 10] = [
    "**.ts",
    "**.tsx",
    "**.mts",
    "**.cts",
    "**.js",
    "**.jsx",
    "**.mjs",
    "**.cjs",
    "tsconfig.json",
    "jsconfig.json",
];
