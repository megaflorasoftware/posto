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

use crate::body_syntax::{BodySyntax, TemplateSyntax};
use crate::project::adapter::{
    Capabilities, DerivedConfig, IgnoreRule, InvalidationRule, InvalidationScope, PathMatcher,
    ProjectAdapter, SchemaSources,
};
use crate::project::detect::ProjectType;
use crate::project::dev_server::FrameworkServer;
use crate::project::entry_ids::PATH_ENTRY_IDS;
use crate::project::generic::project_type_rules;
use crate::project::layout::SiteLayout;
use crate::project::routes::{FileRoute, PageList, SiteFiles};
use crate::shortcodes::Shortcodes;
use crate::types::{ProjectIo, SiteConfig};
use collections::{build_astro_config, settle_references};
pub use components::ASTRO_COMPONENT_BLOCKS;
use config::{astro_config, astro_layout, astro_output, astro_server};
use config_source::{load_content_config, source_folder, CONTENT_CONFIGS};
use content_config::Location;
use json_schema::schema_fields;
use routes::astro_routes;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Reads `.astro/collections/*.schema.json` and the content config.
/// `None` when Astro hasn't generated anything for the site yet.
pub fn load_astro_derived_config(
    root: &str,
    io: &dyn ProjectIo,
) -> Result<Option<DerivedConfig>, String> {
    const SUFFIX: &str = ".schema.json";
    let Some(listed) =
        io.list_dir_files_optional(&format!("{root}/{GENERATED_SCHEMAS}"), &["json"])?
    else {
        return Ok(None);
    };
    let content_config = load_content_config(root, io)?;
    let mut schemas = BTreeMap::new();
    for file in listed {
        let Some(name) = file.name.strip_suffix(SUFFIX) else {
            continue;
        };
        let Some(source) = io.read_text_file_optional(&file.path)? else {
            continue;
        };
        let items = content_config
            .collections
            .get(name)
            .is_some_and(|source| matches!(source.location, Location::File { .. }));
        schemas.insert(name.to_string(), schema_fields(&source, items));
    }
    let mut config = build_astro_config(&schemas, &content_config);
    if config.content.is_empty() && config.collection_schemas.iter().flatten().next().is_none() {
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
fn script_paths(root: &str) -> Vec<PathMatcher> {
    let scripts = ["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"]
        .map(|extension| PathMatcher::glob(format!("{root}/**.{extension}")));
    let settings =
        ["tsconfig.json", "jsconfig.json"].map(|name| PathMatcher::exact(format!("{root}/{name}")));
    scripts.into_iter().chain(settings).collect()
}

pub struct AstroAdapter;

pub static ASTRO_ADAPTER: AstroAdapter = AstroAdapter;

impl ProjectAdapter for AstroAdapter {
    fn kind(&self) -> ProjectType {
        ProjectType::Astro
    }

    fn layout(&self, root: &str, io: &dyn ProjectIo) -> SiteLayout {
        astro_layout(root, io, &self.output_paths(root, io))
    }

    fn load_derived_config(
        &self,
        root: &str,
        io: &dyn ProjectIo,
    ) -> Result<Option<DerivedConfig>, String> {
        load_astro_derived_config(root, io)
    }

    fn body_syntax(&self, path: &str, _: &Arc<Shortcodes>) -> BodySyntax {
        // Braces are only text in its Markdown.
        BodySyntax::for_markdown(path, TemplateSyntax::NONE, None)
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
            generated: GENERATED_SCHEMAS,
        })
    }

    fn invalidations(&self, root: &str, config: Option<&SiteConfig>) -> Vec<InvalidationRule> {
        let scripts = script_paths(root);
        let with_scripts = |paths: Vec<PathMatcher>| [paths, scripts.clone()].concat();
        let mut rules = vec![
            InvalidationRule {
                paths: with_scripts(vec![PathMatcher::prefix(format!(
                    "{root}/{GENERATED_SCHEMAS}/"
                ))]),
                refresh: InvalidationScope::DerivedConfig,
            },
            InvalidationRule {
                paths: with_scripts(vec![
                    PathMatcher::prefix(format!("{root}/components/")),
                    PathMatcher::glob(format!("{root}/**/components/**")),
                ]),
                refresh: InvalidationScope::ComponentSchemas,
            },
        ];
        rules.extend(project_type_rules(root));
        rules.push(InvalidationRule {
            paths: with_scripts(vec![
                PathMatcher::exact(format!("{root}/package.json")),
                PathMatcher::glob(format!("{root}/**CNAME")),
            ]),
            refresh: InvalidationScope::SiteUrl,
        });
        rules.push(InvalidationRule {
            paths: with_scripts(vec![
                PathMatcher::prefix(format!("{root}/pages/")),
                PathMatcher::glob(format!("{root}/**/pages/**")),
            ]),
            refresh: InvalidationScope::Routes,
        });
        if let Some(config) = config {
            for library in config.media_libraries.iter().flatten() {
                rules.push(InvalidationRule {
                    paths: vec![PathMatcher::prefix(format!("{root}/{}/", library.base))],
                    refresh: InvalidationScope::MediaLibraries,
                });
            }
            for data_file in config
                .content
                .iter()
                .filter_map(|entry| entry.data_file.as_ref())
            {
                rules.push(InvalidationRule {
                    paths: vec![PathMatcher::exact(format!("{root}/{}", data_file.path))],
                    refresh: InvalidationScope::DataDocuments,
                });
            }
        }
        rules
    }

    fn file_routes(&self, site: &SiteFiles) -> Vec<FileRoute> {
        astro_routes(site)
    }

    fn page_list(&self, _root: &str, _io: &dyn ProjectIo) -> Option<PageList> {
        None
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

    fn settle(&self, _root: &str, config: &mut SiteConfig, _io: &dyn ProjectIo) {
        settle_references(config);
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            derives_collections: true,
            component_blocks: Some(&ASTRO_COMPONENT_BLOCKS),
            entry_ids: Some(&PATH_ENTRY_IDS),
        }
    }
}
