//! What a site is built with: its framework and content sources.

pub mod adapter;
pub mod app_frameworks;
pub mod astro;
pub mod content_collections;
pub mod content_source;
pub(crate) mod conventions;
pub mod data_document;
pub mod data_files;
pub mod described;
pub mod detect;
pub mod dev_server;
pub mod eleventy;
pub mod entry_identity;
pub mod entry_ids;
pub mod entry_merge;
pub mod folders;
pub mod fumadocs;
pub mod generic;
pub mod hugo;
pub mod jekyll;
pub(crate) mod js_components;
pub(crate) mod js_config;
pub mod layout;
pub mod media_library;
pub mod nuxt_content;
pub mod package_json;
pub mod page_names;
pub mod registry;
pub mod routes;
pub mod schemas;
mod settings;
mod site;
pub mod velite;
pub mod workspace;
pub mod zola;

pub use site::{Derived, Project, ProjectComponents, SiteView};
