//! The Eleventy adapter.

pub(crate) mod config;
mod content;
mod layout;
mod routes;
mod shortcodes;
mod site;

use crate::body_syntax::{BodySyntax, TemplateSyntax};
use crate::project::adapter::{
    Capabilities, DerivedConfig, IgnoreRule, InvalidationRule, InvalidationScope, NewEntry,
    PathMatcher, ProjectAdapter, SchemaSources, StartingContent,
};
use crate::project::conventions::{like_siblings, starting_with};
use crate::project::detect::{marker_paths, ProjectEvidence, ProjectType};
use crate::project::dev_server::FrameworkServer;
use crate::project::generic::project_type_rules;
use crate::project::layout::SiteLayout;
use crate::project::routes::{FileRoute, PageList, SiteFiles};
use crate::shortcodes::Shortcodes;
use crate::types::{ProjectIo, SiteConfig};
use config::{eleventy_output, eleventy_server};
use content::load_eleventy_config;
use layout::eleventy_layout;
use routes::{eleventy_page_list, eleventy_routes};
use shortcodes::ELEVENTY_SHORTCODES;
use std::sync::Arc;

pub struct EleventyAdapter;

pub static ELEVENTY_ADAPTER: EleventyAdapter = EleventyAdapter;

impl ProjectAdapter for EleventyAdapter {
    fn kind(&self) -> ProjectType {
        ProjectType::Eleventy
    }

    fn layout(&self, root: &str, io: &dyn ProjectIo) -> SiteLayout {
        eleventy_layout(root, io, &eleventy_output(root, io))
    }

    fn load_derived_config(
        &self,
        root: &str,
        io: &dyn ProjectIo,
    ) -> Result<Option<DerivedConfig>, String> {
        load_eleventy_config(root, io)
    }

    fn body_syntax(&self, path: &str, shortcodes: &Arc<Shortcodes>) -> BodySyntax {
        BodySyntax::for_markdown(path, TemplateSyntax::ELEVENTY, Some(shortcodes))
    }

    fn schema_sources(&self, _root: &str, _io: &dyn ProjectIo) -> Option<SchemaSources> {
        None
    }

    fn invalidations(&self, root: &str, _config: Option<&SiteConfig>) -> Vec<InvalidationRule> {
        let settings = marker_paths(ProjectEvidence::EleventyConfig);
        let settings: Vec<_> = settings
            .into_iter()
            .map(|path| PathMatcher::exact(format!("{root}/{path}")))
            .collect();
        let with = |globs: &[&str]| -> Vec<PathMatcher> {
            let globs = globs.iter();
            let globs = globs.map(|glob| PathMatcher::glob(format!("{root}/{glob}")));
            settings.iter().cloned().chain(globs).collect()
        };
        // The config and data files can be made of other scripts.
        let data = [
            "**.js", "**.cjs", "**.mjs", "**.json", "**.yml", "**.yaml", "**.toml",
        ];
        let mut rules: Vec<_> = project_type_rules(root).collect();
        rules.push(InvalidationRule {
            paths: with(&["package.json", "**CNAME"]),
            refresh: InvalidationScope::SiteUrl,
        });
        rules.push(InvalidationRule {
            paths: with(&[&data[..], &["**.njk", "**.liquid", "**.html"]].concat()),
            refresh: InvalidationScope::Routes,
        });
        rules.push(InvalidationRule {
            paths: with(&[&data[..], &["**ignore", "**_includes/**", "**_layouts/**"]].concat()),
            refresh: InvalidationScope::DerivedConfig,
        });
        rules.push(InvalidationRule {
            paths: with(&["**.js", "**.cjs", "**.mjs", "**.ts"]),
            refresh: InvalidationScope::ComponentSchemas,
        });
        rules
    }

    fn file_routes(&self, site: &SiteFiles) -> Vec<FileRoute> {
        eleventy_routes(site)
    }

    fn page_list(&self, root: &str, io: &dyn ProjectIo) -> Option<PageList> {
        Some(eleventy_page_list(root, io))
    }

    fn site_address(&self, _root: &str, _io: &dyn ProjectIo) -> Option<String> {
        None
    }

    fn dev_server(&self, root: &str, io: &dyn ProjectIo) -> Result<FrameworkServer, String> {
        Ok(eleventy_server(root, io))
    }

    fn output_paths(&self, root: &str, io: &dyn ProjectIo) -> Vec<String> {
        eleventy_output(root, io)
    }

    fn watch_ignores(&self) -> Vec<IgnoreRule> {
        Vec::new()
    }

    /// The layout and tags that the others have themselves. Without its tag, a
    /// post isn't in the site's list of posts.
    fn starting_content(
        &self,
        entry: &NewEntry,
        io: &dyn ProjectIo,
    ) -> Result<Option<StartingContent>, String> {
        if entry.collection.is_none() {
            return Ok(None);
        }
        let more = like_siblings(entry, &["layout", "tags"], io)?;
        Ok(Some(starting_with(entry, &more)))
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            derives_collections: true,
            component_blocks: Some(&ELEVENTY_SHORTCODES),
            entry_ids: None,
        }
    }
}
