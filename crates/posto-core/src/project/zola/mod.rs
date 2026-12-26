//! The adapter for Zola. Its pages are the Markdown files in `content/`, whose
//! folders are its sections.

mod config;
mod content;
mod routes;

use crate::body_syntax::{BodySyntax, TemplateSyntax};
use crate::paths::folder_of;
use crate::project::adapter::{
    BaseUse, DerivedConfig, InvalidationRule, InvalidationScope, ProjectAdapter,
};
use crate::project::content_source::{
    BodyFile, Capabilities, ContentSource, NewEntry, StartingContent,
};
use crate::project::conventions::{keeping_date, like_siblings, starting_with};
use crate::project::data_document::data_document_format;
use crate::project::detect::{FoundConfig, Marker, ProjectType};
use crate::project::dev_server::{FrameworkServer, Tool};
use crate::project::layout::{SiteLayout, StaticFolder};
use crate::project::page_names::PageNames;
use crate::project::routes::{FileRoute, SiteFiles};
use crate::project::settings::{base_path, folder_or, toml_settings};
use crate::types::{ProjectIo, SiteConfig};
use config::{ZolaConfig, CONFIG, OLD_CONFIG};
use regex::Regex;
use std::sync::{Arc, LazyLock};

static ZOLA: Tool = Tool {
    program: "zola",
    label: "Zola",
    version_argument: "--version",
    missing: "Not found. Install it as described at \
              getzola.org/documentation/getting-started/installation \
              (on a Mac: brew install zola), then retry.",
    packages: None,
};

pub struct ZolaAdapter;

pub static ZOLA_ADAPTER: ZolaAdapter = ZolaAdapter;

impl ProjectAdapter for ZolaAdapter {
    fn kind(&self) -> ProjectType {
        ProjectType::Zola
    }

    fn content(&self) -> Option<&'static dyn ContentSource> {
        Some(&ZOLA_ADAPTER)
    }

    fn markers(&self) -> Vec<Marker> {
        // The one setting that a site has to have.
        let is_own = |found: &FoundConfig| {
            toml_settings(found.source).is_some_and(|settings| settings.contains_key("base_url"))
        };
        vec![
            Marker::Config(CONFIG),
            Marker::SharedConfig(OLD_CONFIG, is_own),
        ]
    }

    fn own_folders(&self) -> &'static [&'static str] {
        &["themes"]
    }

    fn package_folders(&self, _root: &str, _io: &dyn ProjectIo) -> Vec<String> {
        vec!["themes".into()]
    }

    fn layout(&self, root: &str, io: &dyn ProjectIo) -> SiteLayout {
        SiteLayout {
            base: base_path(ZolaConfig::read(root, io).text("base_url")),
            page_files: true,
            section_pages: true,
            ..SiteLayout::of(vec![StaticFolder::at_top("static")])
        }
        .outside(&self.output_paths(root, io))
    }

    /// It serves the site at the top, wherever `base_url` has it.
    fn base_use(&self, _root: &str, _io: &dyn ProjectIo) -> BaseUse {
        BaseUse {
            in_text: true,
            in_preview: false,
        }
    }

    fn invalidations(&self, _config: Option<&SiteConfig>) -> Vec<InvalidationRule> {
        let configs = [CONFIG, OLD_CONFIG];
        let rule = |refresh, paths: &[&'static str]| {
            InvalidationRule::new(refresh, configs.iter().chain(paths).copied())
        };
        vec![
            rule(InvalidationScope::SiteUrl, &["**CNAME"]),
            // The fields of a collection are what its entries have.
            rule(InvalidationScope::DerivedConfig, &["content/**"]),
            rule(InvalidationScope::Routes, &["**_index.*"]),
        ]
    }

    fn file_routes(&self, site: &SiteFiles) -> Vec<FileRoute> {
        routes::zola_routes(site)
    }

    fn site_address(&self, root: &str, io: &dyn ProjectIo) -> Option<String> {
        ZolaConfig::read(root, io).text("base_url")
    }

    fn dev_server(&self, _root: &str, _io: &dyn ProjectIo) -> Result<FrameworkServer, String> {
        Ok(FrameworkServer {
            command: Some("zola serve --port {port} --drafts".into()),
            tool: Some(&ZOLA),
            // It serves the site at the top, wherever `base_url` has it.
            ..FrameworkServer::default()
        })
    }

    fn output_paths(&self, root: &str, io: &dyn ProjectIo) -> Vec<String> {
        let output = ZolaConfig::read(root, io).text("output_dir");
        vec![folder_or(output, "public")]
    }
}

impl ContentSource for ZolaAdapter {
    fn name(&self) -> &'static str {
        self.kind().as_str()
    }

    fn load_derived_config(
        &self,
        root: &str,
        io: &dyn ProjectIo,
    ) -> Result<Option<DerivedConfig>, String> {
        content::derived_config(root, io)
    }

    /// Every page is a template of its own.
    fn body_syntax(&self, file: &BodyFile) -> BodySyntax {
        BodySyntax::for_markdown(file.path, TemplateSyntax::TERA, None)
    }

    /// Zola passes over a page without what its section sorts by.
    fn starting_content(
        &self,
        entry: &NewEntry,
        io: &dyn ProjectIo,
    ) -> Result<Option<StartingContent>, String> {
        // It isn't a page.
        if data_document_format(entry.path).is_some() {
            return Ok(None);
        }
        let mut more = like_siblings(entry, &["template"], io)?;
        let section = content::section_of(entry.path);
        match content::sorted_by(entry.root, section, io) {
            Some("date") if keeping_date(entry.path, "").is_empty() => {
                let today = entry.now.format("%Y-%m-%d").to_string();
                more.insert("date".into(), today.into());
            }
            Some("weight") => {
                let last = content::last_weight(entry.root, section, io)?;
                more.insert("weight".into(), (last + 1).into());
            }
            _ => {}
        }
        Ok(Some(starting_with(entry, &more)))
    }

    /// A page can have its date in its name.
    fn entry_name(&self, path: &str, wanted: &str) -> String {
        match path.ends_with("/index.md") {
            true => keeping_date(folder_of(path), wanted),
            false => keeping_date(path, wanted),
        }
    }

    fn page_names(&self, _root: &str, _io: &dyn ProjectIo) -> Option<PageNames> {
        static LINKS: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"[("'<]\s*(?P<page>@/[^\s"')>]+)"#).expect("internal links")
        });
        Some(PageNames {
            folders: vec!["content".into()],
            links: &LINKS,
            of: Arc::new(|path| vec![format!("@/{path}")]),
        })
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            derives_collections: true,
            ..Capabilities::default()
        }
    }
}
