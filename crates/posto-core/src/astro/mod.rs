//! Astro content collections. Astro generates a JSON schema per collection
//! ([`json_schema`]), and the site's content config has what those leave out
//! ([`content_config`]). [`collections`] puts the two together.

pub mod collections;
pub mod content_config;
pub mod json_schema;
pub mod scan;
