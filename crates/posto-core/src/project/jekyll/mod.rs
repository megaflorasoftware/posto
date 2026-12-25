//! The Jekyll adapter.

mod config;
mod content;
mod routes;

use crate::body_syntax::{BodySyntax, TemplateSyntax};
use crate::paths::joined;
use crate::project::adapter::{
    Capabilities, DerivedConfig, IgnoreRule, InvalidationRule, InvalidationScope, NewEntry,
    PathMatcher, ProjectAdapter, SchemaSources, StartingContent,
};
use crate::project::conventions::{date_of, like_siblings, starting_with, DATED};
use crate::project::detect::{marker_paths, ProjectEvidence, ProjectType};
use crate::project::dev_server::FrameworkServer;
use crate::project::generic::project_type_rules;
use crate::project::layout::SiteLayout;
use crate::project::routes::{FileRoute, PageList, SiteFiles};
use crate::schema::matching::new_entry_folder;
use crate::shortcodes::Shortcodes;
use crate::types::{ProjectIo, SiteConfig};
use config::{jekyll_layout, jekyll_output, jekyll_server, jekyll_setting, JekyllSite, Part};
use content::{layouts, load_jekyll_config};
use routes::jekyll_routes;
use std::sync::Arc;

pub struct JekyllAdapter;

pub static JEKYLL_ADAPTER: JekyllAdapter = JekyllAdapter;

impl ProjectAdapter for JekyllAdapter {
    fn kind(&self) -> ProjectType {
        ProjectType::Jekyll
    }

    fn layout(&self, root: &str, io: &dyn ProjectIo) -> SiteLayout {
        jekyll_layout(root, io, &jekyll_output(root, io))
    }

    fn load_derived_config(
        &self,
        root: &str,
        io: &dyn ProjectIo,
    ) -> Result<Option<DerivedConfig>, String> {
        load_jekyll_config(root, io)
    }

    fn body_syntax(&self, path: &str, shortcodes: &Arc<Shortcodes>) -> BodySyntax {
        BodySyntax::for_markdown(path, TemplateSyntax::LIQUID, Some(shortcodes))
    }

    fn schema_sources(&self, _root: &str, _io: &dyn ProjectIo) -> Option<SchemaSources> {
        None
    }

    fn invalidations(&self, root: &str, _config: Option<&SiteConfig>) -> Vec<InvalidationRule> {
        let settings = marker_paths(ProjectEvidence::JekyllConfig);
        let settings: Vec<_> = settings
            .into_iter()
            .chain(["Gemfile"])
            .map(|path| PathMatcher::exact(format!("{root}/{path}")))
            .collect();
        let with = |globs: &[&str]| -> Vec<PathMatcher> {
            let globs = globs.iter();
            let globs = globs.map(|glob| PathMatcher::glob(format!("{root}/{glob}")));
            settings.iter().cloned().chain(globs).collect()
        };
        let mut rules: Vec<_> = project_type_rules(root).collect();
        rules.push(InvalidationRule {
            paths: with(&["**CNAME"]),
            refresh: InvalidationScope::SiteUrl,
        });
        rules.push(InvalidationRule {
            paths: with(&["**.html"]),
            refresh: InvalidationScope::Routes,
        });
        rules.push(InvalidationRule {
            paths: with(&["**.yml", "**.yaml", "**.json", "**.toml", "**_layouts/**"]),
            refresh: InvalidationScope::DerivedConfig,
        });
        rules
    }

    fn file_routes(&self, site: &SiteFiles) -> Vec<FileRoute> {
        jekyll_routes(site)
    }

    fn page_list(&self, _root: &str, _io: &dyn ProjectIo) -> Option<PageList> {
        None
    }

    fn site_address(&self, root: &str, io: &dyn ProjectIo) -> Option<String> {
        jekyll_setting(root, "url", io)
    }

    fn dev_server(&self, root: &str, io: &dyn ProjectIo) -> Result<FrameworkServer, String> {
        jekyll_server(root, io)
    }

    fn output_paths(&self, root: &str, io: &dyn ProjectIo) -> Vec<String> {
        jekyll_output(root, io)
    }

    fn watch_ignores(&self) -> Vec<IgnoreRule> {
        Vec::new()
    }

    /// The layout that the others have. Without one, a post is a bare text.
    fn starting_content(
        &self,
        entry: &NewEntry,
        io: &dyn ProjectIo,
    ) -> Result<Option<StartingContent>, String> {
        let Some(collection) = entry.collection else {
            return Ok(None);
        };
        let mut more = like_siblings(entry, &["layout"], io)?;
        let given = collection.inherited.iter().flatten();
        let mut given = given.filter(|given| given.applies_to(entry.path));
        let inherits = given.any(|given| given.values.contains_key("layout"));
        let site = JekyllSite::read(entry.root, io);
        let is_post = matches!(
            site.part_in_site(entry.path),
            Some(Part::Post(_) | Part::Draft(_))
        );
        if more.is_empty() && !inherits && is_post {
            let folder = joined(
                &site.folder("source", ""),
                &site.folder("layouts_dir", "_layouts"),
            );
            if layouts(entry.root, &folder, io)?
                .iter()
                .any(|name| name == "post")
            {
                more.insert("layout".into(), "post".into());
            }
        }
        Ok(Some(starting_with(entry, &more)))
    }

    /// Posts are what's in a folder for them, whatever the collection is called
    /// and whoever described it.
    fn settle(&self, root: &str, config: &mut SiteConfig, io: &dyn ProjectIo) {
        let site = JekyllSite::read(root, io);
        for collection in &mut config.content {
            let entry = new_entry_folder(collection).map(|folder| format!("{folder}/untitled.md"));
            let part = entry.as_deref().and_then(|path| site.part_in_site(path));
            if let (Some(Part::Post(_)), Some(name)) = (part, &mut collection.filename_fallback) {
                if !name.starts_with(DATED) {
                    name.insert_str(0, DATED);
                }
            }
        }
    }

    /// Jekyll takes a post's date from its name, and leaves out one without.
    fn entry_name(&self, path: &str, wanted: &str) -> String {
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        let is_post = folder.split('/').any(|name| name == "_posts");
        match date_of(name).filter(|_| is_post && date_of(wanted).is_none()) {
            Some(date) => format!("{date}{wanted}"),
            None => wanted.to_string(),
        }
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            derives_collections: true,
            component_blocks: None,
            entry_ids: None,
        }
    }
}
