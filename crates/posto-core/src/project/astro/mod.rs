//! The Astro adapter: derived config from generated collection schemas,
//! component blocks from `.astro` props, and page routes.
//!
//! Astro generates a JSON schema per collection ([`json_schema`]), and the
//! site's content config has what those leave out ([`content_config`], read
//! from its source by [`config_source`]). [`collections`] puts the two
//! together.

pub mod collections;
mod components;
mod config;
pub mod config_source;
pub mod content_config;
pub mod json_schema;
mod routes;
mod source_schema;

use crate::body_syntax::{BodySyntax, TemplateSyntax};
use crate::project::adapter::{
    DerivedConfig, IgnoreRule, InvalidationRule, InvalidationScope, ProjectAdapter,
};
use crate::project::content_source::{BodyFile, Capabilities, ContentSource, SchemaSources};
use crate::project::detect::{Marker, ProjectType};
use crate::project::dev_server::FrameworkServer;
use crate::project::entry_ids::PATH_ENTRY_IDS;
use crate::project::layout::SiteLayout;
use crate::project::routes::{FileRoute, SiteFiles};
use crate::types::{ProjectIo, SiteConfig};
use collections::{build_astro_config, find_images_elsewhere, report_unread, settle_references};
pub use components::ASTRO_COMPONENT_BLOCKS;
use config::{astro_config, astro_layout, astro_output, astro_server};
use config_source::{load_content_config, source_folder, ASTRO_CONFIGS, CONTENT_CONFIGS};
use json_schema::schema_fields;
use routes::astro_routes;
use std::collections::BTreeMap;

/// Reads the content config, and what Astro generated from it in
/// `.astro/collections/*.schema.json`, if it has run. `None` when the site has
/// no collections.
pub fn load_astro_derived_config(
    root: &str,
    io: &dyn ProjectIo,
) -> Result<Option<DerivedConfig>, String> {
    const SUFFIX: &str = ".schema.json";
    let listed = io.list_dir_files_optional(&format!("{root}/{GENERATED_SCHEMAS}"), &["json"])?;
    let mut content_config = load_content_config(root, io)?;
    find_images_elsewhere(root, &mut content_config, io);
    let mut schemas = BTreeMap::new();
    for file in listed.into_iter().flatten() {
        let Some(name) = file.name.strip_suffix(SUFFIX) else {
            continue;
        };
        let Some(source) = io.read_text_file_optional(&file.path)? else {
            continue;
        };
        let collection = content_config.collections.get(name);
        let items = collection.is_some_and(|source| source.one_file);
        schemas.insert(name.to_string(), schema_fields(&source, items));
    }
    if schemas.is_empty() && !content_config.exists {
        return Ok(None);
    }
    let mut config = build_astro_config(&schemas, &content_config);
    let said = config.diagnostics.iter().flatten().next().is_some();
    let read = config.collection_schemas.iter().flatten().next().is_some();
    if config.content.is_empty() && !read && !said {
        return Ok(None);
    }
    config.media = ASTRO_ADAPTER.layout(root, io).media();
    let diagnostics = config.diagnostics.clone().unwrap_or_default();
    Ok(Some(DerivedConfig {
        config,
        diagnostics,
    }))
}

const GENERATED_SCHEMAS: &str = ".astro/collections";

/// The site's scripts, and the settings that say what an import means. The
/// configs, the components' props and the pages' paths can take something from
/// any of them, wherever the site's source folder is.
const SCRIPTS: [&str; 10] = [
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

pub struct AstroAdapter;

pub static ASTRO_ADAPTER: AstroAdapter = AstroAdapter;

impl ProjectAdapter for AstroAdapter {
    fn kind(&self) -> ProjectType {
        ProjectType::Astro
    }

    fn content(&self) -> Option<&'static dyn ContentSource> {
        Some(&ASTRO_ADAPTER)
    }

    fn markers(&self) -> Vec<Marker> {
        let configs = ASTRO_CONFIGS.into_iter().map(Marker::Config);
        configs
            .chain([Marker::Package("astro"), Marker::Leftover(".astro")])
            .collect()
    }

    fn layout(&self, root: &str, io: &dyn ProjectIo) -> SiteLayout {
        astro_layout(root, io, &self.output_paths(root, io))
    }

    fn invalidations(&self, config: Option<&SiteConfig>) -> Vec<InvalidationRule> {
        let rule = |refresh, paths: &[&str]| {
            InvalidationRule::new(refresh, SCRIPTS.iter().chain(paths).copied())
        };
        let generated = format!("{GENERATED_SCHEMAS}/**");
        let mut rules = vec![
            rule(InvalidationScope::DerivedConfig, &[&generated]),
            rule(
                InvalidationScope::ComponentSchemas,
                &["components/**", "**/components/**"],
            ),
            rule(InvalidationScope::SiteUrl, &["package.json", "**CNAME"]),
            rule(InvalidationScope::Routes, &["pages/**", "**/pages/**"]),
        ];
        if let Some(config) = config {
            let libraries = config.media_libraries.iter().flatten();
            let libraries = libraries.map(|library| format!("{}/**", library.base));
            rules.push(InvalidationRule::new(
                InvalidationScope::MediaLibraries,
                libraries,
            ));
            let content = config.content.iter();
            let documents = content.filter_map(|entry| Some(&entry.data_file.as_ref()?.path));
            rules.push(InvalidationRule::new(
                InvalidationScope::DataDocuments,
                documents,
            ));
        }
        rules
    }

    fn file_routes(&self, site: &SiteFiles) -> Vec<FileRoute> {
        astro_routes(site)
    }

    fn site_address(&self, root: &str, io: &dyn ProjectIo) -> Option<String> {
        astro_config(root, io).text(&["site"])
    }

    fn dev_server(&self, root: &str, io: &dyn ProjectIo) -> Result<FrameworkServer, String> {
        Ok(astro_server(root, io))
    }

    fn output_paths(&self, root: &str, io: &dyn ProjectIo) -> Vec<String> {
        astro_output(root, io)
    }

    fn watch_ignores(&self) -> Vec<IgnoreRule> {
        // The dev server rewrites most of it all the time. The schemas are
        // committed for the mobile app, which can't generate them.
        vec![IgnoreRule {
            path: ".astro".into(),
            except: vec![GENERATED_SCHEMAS.into()],
        }]
    }
}

impl ContentSource for AstroAdapter {
    fn name(&self) -> &'static str {
        self.kind().as_str()
    }

    fn load_derived_config(
        &self,
        root: &str,
        io: &dyn ProjectIo,
    ) -> Result<Option<DerivedConfig>, String> {
        load_astro_derived_config(root, io)
    }

    fn body_syntax(&self, file: &BodyFile) -> BodySyntax {
        // Braces are only text in its Markdown.
        BodySyntax::for_markdown(file.path, TemplateSyntax::NONE, None)
    }

    fn schema_sources(&self, root: &str, io: &dyn ProjectIo) -> Option<SchemaSources> {
        let folder = source_folder(root, io).unwrap_or_else(|| "src".into());
        let definitions = CONTENT_CONFIGS.iter();
        Some(SchemaSources {
            definitions: definitions
                .map(|name| {
                    format!("{folder}/{name}")
                        .trim_start_matches('/')
                        .to_string()
                })
                .collect(),
            generated: Some(GENERATED_SCHEMAS),
        })
    }

    fn settle(&self, _root: &str, config: &mut SiteConfig, _io: &dyn ProjectIo) {
        settle_references(config);
        report_unread(config);
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            derives_collections: true,
            component_blocks: Some(&ASTRO_COMPONENT_BLOCKS),
            entry_ids: Some(&PATH_ENTRY_IDS),
        }
    }
}
