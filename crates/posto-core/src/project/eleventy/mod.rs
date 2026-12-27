//! The Eleventy adapter.

pub(crate) mod config;
mod content;
mod layout;
mod routes;
mod shortcodes;
mod site;

use crate::body_syntax::{BodySyntax, TemplateSyntax};
use crate::paths::{literal, name_of};
use crate::project::adapter::{
    BaseUse, DerivedConfig, InvalidationRule, InvalidationScope, ProjectAdapter,
};
use crate::project::content_source::{
    BodyFile, Capabilities, ContentSource, NewEntry, StartingContent,
};
use crate::project::conventions::{like_siblings, starting_with};
use crate::project::detect::{Marker, ProjectType};
use crate::project::dev_server::FrameworkServer;
use crate::project::layout::SiteLayout;
use crate::project::routes::{FileRoute, PageList, SiteFiles};
use crate::schema::matching::belongs;
use crate::types::{ProjectIo, SiteConfig};
use config::{eleventy_output, eleventy_server, CONFIGS, TYPESCRIPT_CONFIGS};
use content::load_eleventy_config;
use layout::{adds_base, eleventy_layout};
use routes::{eleventy_page_list, eleventy_routes};
use shortcodes::ELEVENTY_SHORTCODES;
use site::EleventySite;

pub struct EleventyAdapter;

pub static ELEVENTY_ADAPTER: EleventyAdapter = EleventyAdapter;

impl ProjectAdapter for EleventyAdapter {
    fn kind(&self) -> ProjectType {
        ProjectType::Eleventy
    }

    fn content(&self) -> Option<&'static dyn ContentSource> {
        Some(&ELEVENTY_ADAPTER)
    }

    fn markers(&self) -> Vec<Marker> {
        let configs = CONFIGS.into_iter().chain(TYPESCRIPT_CONFIGS);
        let configs = configs.map(Marker::Config);
        configs.chain([Marker::Package("@11ty/eleventy")]).collect()
    }

    fn layout(&self, root: &str, io: &dyn ProjectIo) -> SiteLayout {
        eleventy_layout(root, io, &eleventy_output(root, io))
    }

    fn base_use(&self, root: &str, io: &dyn ProjectIo) -> BaseUse {
        BaseUse {
            in_text: !adds_base(root, io),
            in_preview: true,
        }
    }

    fn invalidations(&self, _config: Option<&SiteConfig>) -> Vec<InvalidationRule> {
        // The config and data files can be made of other scripts.
        const DATA: [&str; 10] = [
            "**.js", "**.cjs", "**.mjs", "**.ts", "**.cts", "**.mts", "**.json", "**.yml",
            "**.yaml", "**.toml",
        ];
        let rule = |refresh, paths: &[&[&str]]| {
            // Its scripts say which config Eleventy reads.
            let settings = CONFIGS.iter().chain(&TYPESCRIPT_CONFIGS);
            let settings = settings.chain(&["package.json"]);
            let settings = settings.chain(paths.iter().copied().flatten());
            InvalidationRule::new(refresh, settings.copied())
        };
        vec![
            rule(InvalidationScope::SiteUrl, &[&["**CNAME"]]),
            rule(
                InvalidationScope::Routes,
                &[&DATA, &["**.njk", "**.liquid", "**.html", "**.webc"]],
            ),
            rule(
                InvalidationScope::DerivedConfig,
                &[&DATA, &["**ignore", "**_includes/**", "**_layouts/**"]],
            ),
            rule(InvalidationScope::ComponentSchemas, &[&DATA[..6]]),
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
}

impl ContentSource for EleventyAdapter {
    fn name(&self) -> &'static str {
        self.kind().as_str()
    }

    fn load_derived_config(
        &self,
        root: &str,
        io: &dyn ProjectIo,
    ) -> Result<Option<DerivedConfig>, String> {
        load_eleventy_config(root, io)
    }

    fn body_syntax(&self, file: &BodyFile) -> BodySyntax {
        BodySyntax::for_markdown(file.path, TemplateSyntax::ELEVENTY, Some(file.shortcodes))
    }

    /// `posts/posts.json` has values for all that's in the folder, and is no
    /// entry of it.
    fn settle(&self, _root: &str, config: &mut SiteConfig, _io: &dyn ProjectIo) {
        for collection in &mut config.content {
            let own = format!("{}.json", name_of(&collection.path));
            let path = format!("/{}/{own}", collection.path);
            let named = collection.include.iter().flatten().any(|glob| *glob == own);
            if !named && collection.data_file.is_none() && belongs(collection, "", &path) {
                let exclude = collection.exclude.get_or_insert_default();
                exclude.push(literal(&own));
            }
        }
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
