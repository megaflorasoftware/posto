//! The Jekyll adapter.

mod config;
mod content;
mod routes;

use crate::body_syntax::{BodySyntax, TemplateSyntax};
use crate::paths::{folder_of, joined};
use crate::project::adapter::{DerivedConfig, InvalidationRule, InvalidationScope, ProjectAdapter};
use crate::project::content_source::{
    BodyFile, Capabilities, ContentSource, NewEntry, StartingContent,
};
use crate::project::conventions::{keeping_date, like_siblings, starting_with, DATED};
use crate::project::detect::{FoundConfig, Marker, ProjectType};
use crate::project::dev_server::FrameworkServer;
use crate::project::layout::SiteLayout;
use crate::project::page_names::PageNames;
use crate::project::routes::{FileRoute, SiteFiles};
use crate::schema::matching::new_entry_folder;
use crate::types::{Field, ProjectIo, SiteConfig};
use chrono::{DateTime, FixedOffset, Utc};
pub use config::CONFIGS;
use config::{jekyll_layout, jekyll_output, jekyll_server, jekyll_setting, JekyllSite, Part};
use content::{layouts, load_jekyll_config};
use regex::Regex;
use routes::jekyll_routes;
use std::sync::{Arc, LazyLock};

/// What `link` can call the page with this file, and `post_url` a post.
fn names_of(path: &str) -> Vec<String> {
    let mut names = vec![path.to_string(), format!("/{path}")];
    let categories = path.split_once("_posts/");
    if let Some((categories, post)) = categories {
        let post = post.rsplit_once('.').map_or(post, |(post, _)| post);
        let whole = format!("{categories}{post}");
        names.extend([whole.clone(), format!("/{whole}"), post.to_string()]);
    }
    names
}

pub struct JekyllAdapter;

pub static JEKYLL_ADAPTER: JekyllAdapter = JekyllAdapter;

impl ProjectAdapter for JekyllAdapter {
    fn kind(&self) -> ProjectType {
        ProjectType::Jekyll
    }

    fn content(&self) -> Option<&'static dyn ContentSource> {
        Some(&JEKYLL_ADAPTER)
    }

    fn markers(&self) -> Vec<Marker> {
        // Hexo's config is named like Jekyll's.
        let is_own = |found: &FoundConfig| {
            let package = found.package;
            !package.is_some_and(|package| package.depends_on("hexo"))
        };
        let markers = CONFIGS.map(|path| Marker::SharedConfig(path, is_own));
        markers.to_vec()
    }

    fn layout(&self, root: &str, io: &dyn ProjectIo) -> SiteLayout {
        jekyll_layout(root, io, &jekyll_output(root, io))
    }

    fn invalidations(&self, _config: Option<&SiteConfig>) -> Vec<InvalidationRule> {
        let rule = |refresh, paths: &[&str]| {
            let settings = CONFIGS.iter().chain(&["Gemfile"]);
            InvalidationRule::new(refresh, settings.chain(paths).copied())
        };
        let data = ["**.yml", "**.yaml", "**.json", "**.toml", "**_layouts/**"];
        vec![
            rule(InvalidationScope::SiteUrl, &["**CNAME"]),
            rule(InvalidationScope::Routes, &["**.html"]),
            rule(InvalidationScope::DerivedConfig, &data),
        ]
    }

    fn file_routes(&self, site: &SiteFiles) -> Vec<FileRoute> {
        jekyll_routes(site)
    }

    fn site_address(&self, root: &str, io: &dyn ProjectIo) -> Option<String> {
        jekyll_setting(root, "url", io)
    }

    fn dev_server(&self, root: &str, io: &dyn ProjectIo) -> Result<FrameworkServer, String> {
        jekyll_server(root, io)
    }

    fn has_pages_in(&self, root: &str, name: &str, io: &dyn ProjectIo) -> bool {
        let site = JekyllSite::read(root, io);
        site.part_in_site(&format!("{name}/page.md")).is_some()
    }

    fn output_paths(&self, root: &str, io: &dyn ProjectIo) -> Vec<String> {
        jekyll_output(root, io)
    }

    /// Jekyll leaves out a post of a day that hasn't begun by the site's clock.
    fn now(&self, root: &str, io: &dyn ProjectIo) -> DateTime<FixedOffset> {
        JekyllSite::read(root, io).local(Utc::now())
    }
}

impl ContentSource for JekyllAdapter {
    fn name(&self) -> &'static str {
        self.kind().as_str()
    }

    fn load_derived_config(
        &self,
        root: &str,
        io: &dyn ProjectIo,
    ) -> Result<Option<DerivedConfig>, String> {
        load_jekyll_config(root, io)
    }

    fn body_syntax(&self, file: &BodyFile) -> BodySyntax {
        BodySyntax::for_markdown(file.path, TemplateSyntax::LIQUID, Some(file.shortcodes))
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
            let has_words = |field: &&mut Field| {
                matches!(field.name.as_str(), "categories" | "tags") && field.is_list()
            };
            for field in collection.fields.iter_mut().filter(has_words) {
                field.options.words = Some(true);
            }
        }
    }

    /// Jekyll takes a post's date from its name, and leaves out one without.
    fn entry_name(&self, path: &str, wanted: &str) -> String {
        match folder_of(path).split('/').any(|name| name == "_posts") {
            true => keeping_date(path, wanted),
            false => wanted.to_string(),
        }
    }

    fn page_names(&self, root: &str, io: &dyn ProjectIo) -> Option<PageNames> {
        static LINKS: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"\{%-?\s*(?:post_url|link)\s+(?P<page>[^\s%]+)").expect("link tags")
        });
        Some(PageNames {
            folders: vec![JekyllSite::read(root, io).folder("source", "")],
            links: &LINKS,
            of: Arc::new(names_of),
        })
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            derives_collections: true,
            component_blocks: None,
            entry_ids: None,
        }
    }
}
