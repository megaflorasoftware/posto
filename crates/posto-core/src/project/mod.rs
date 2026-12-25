//! Project detection and the per-framework adapters.

pub mod adapter;
pub mod astro;
pub(crate) mod conventions;
pub mod data_document;
pub mod data_files;
pub mod detect;
pub mod dev_server;
pub mod eleventy;
pub mod entry_identity;
pub mod entry_ids;
pub mod entry_merge;
pub mod folders;
pub mod generic;
pub mod hugo;
pub mod jekyll;
pub(crate) mod js_components;
pub(crate) mod js_config;
pub mod layout;
pub mod media_library;
pub mod package_json;
pub mod page_names;
pub mod registry;
pub mod routes;
mod settings;
pub mod workspace;
pub mod zola;
