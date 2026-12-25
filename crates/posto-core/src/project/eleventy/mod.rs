//! The Eleventy adapter.

pub(crate) mod config;
mod content;
mod layout;
mod routes;
mod shortcodes;
mod site;

use crate::body_syntax::{BodySyntax, TemplateSyntax};
use crate::project::adapter::{
    Capabilities, DerivedConfig, InvalidationRule, InvalidationScope, NewEntry, ProjectAdapter,
    StartingContent,
};
use crate::project::conventions::{like_siblings, starting_with};
use crate::project::detect::{Marker, ProjectType};
use crate::project::dev_server::FrameworkServer;
use crate::project::layout::SiteLayout;
use crate::project::routes::{FileRoute, PageList, SiteFiles};
use crate::shortcodes::Shortcodes;
use crate::types::{ProjectIo, SiteConfig};
use config::{eleventy_output, eleventy_server, CONFIGS};
use content::load_eleventy_config;
use layout::eleventy_layout;
use routes::{eleventy_page_list, eleventy_routes};
use shortcodes::ELEVENTY_SHORTCODES;
use site::EleventySite;
use std::sync::Arc;

pub struct EleventyAdapter;

pub static ELEVENTY_ADAPTER: EleventyAdapter = EleventyAdapter;

impl ProjectAdapter for EleventyAdapter {
    fn kind(&self) -> ProjectType {
        ProjectType::Eleventy
    }

    fn markers(&self) -> Vec<Marker> {
        let configs = CONFIGS.into_iter().map(Marker::Config);
        configs.chain([Marker::Package("@11ty/eleventy")]).collect()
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

    fn invalidations(&self, _config: Option<&SiteConfig>) -> Vec<InvalidationRule> {
        // The config and data files can be made of other scripts.
        const DATA: [&str; 7] = [
            "**.js", "**.cjs", "**.mjs", "**.json", "**.yml", "**.yaml", "**.toml",
        ];
        let rule = |refresh, paths: &[&[&str]]| {
            let settings = CONFIGS.iter().chain(paths.iter().copied().flatten());
            InvalidationRule::new(refresh, settings.copied())
        };
        vec![
            rule(InvalidationScope::SiteUrl, &[&["package.json", "**CNAME"]]),
            rule(
                InvalidationScope::Routes,
                &[&DATA, &["**.njk", "**.liquid", "**.html"]],
            ),
            rule(
                InvalidationScope::DerivedConfig,
                &[&DATA, &["**ignore", "**_includes/**", "**_layouts/**"]],
            ),
            rule(
                InvalidationScope::ComponentSchemas,
                &[&["**.js", "**.cjs", "**.mjs", "**.ts"]],
            ),
        ]
    }

    fn file_routes(&self, site: &SiteFiles) -> Vec<FileRoute> {
        eleventy_routes(site)
    }

    fn page_list(&self, root: &str, io: &dyn ProjectIo) -> Option<PageList> {
        Some(eleventy_page_list(root, io))
    }

    fn dev_server(&self, root: &str, io: &dyn ProjectIo) -> Result<FrameworkServer, String> {
        Ok(eleventy_server(root, io))
    }

    fn has_pages_in(&self, root: &str, name: &str, io: &dyn ProjectIo) -> bool {
        EleventySite::read(root, io).is_page(&format!("{name}/page.md"))
    }

    fn output_paths(&self, root: &str, io: &dyn ProjectIo) -> Vec<String> {
        eleventy_output(root, io)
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
