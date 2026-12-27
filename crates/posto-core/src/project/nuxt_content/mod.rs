//! Nuxt Content 3: collections of Markdown and data files that
//! `content.config.ts` defines, with Vue components in the Markdown.

mod characters;
mod config;
mod paths;

use crate::body_syntax::{BodySyntax, TemplateSyntax, UnknownSyntax};
use crate::paths::name_of;
use crate::project::adapter::{DerivedConfig, InvalidationRule, InvalidationScope};
use crate::project::content_source::{BodyFile, Capabilities, ContentSource, SchemaSources};
use crate::project::detect::Marker;
use crate::project::routes::{FileRoute, SiteFiles};
use crate::project::schemas::fields::report_unread;
use crate::project::schemas::library::entry_routes;
use crate::project::schemas::SCRIPTS;
use crate::types::{ProjectIo, SiteConfig};
use config::{CONFIGS, NUXT_CONFIGS};
use paths::{order_of, page, NuxtIds};

const PACKAGE: &str = "@nuxt/content";

pub struct NuxtContent;

pub static NUXT_CONTENT: NuxtContent = NuxtContent;

/// MDC: `::card` up to `::`, `:icon{name="x"}`, `[text]{.class}` and the
/// `{.class}` that can follow a link, an image or marked text.
pub static MDC: UnknownSyntax = UnknownSyntax {
    blocks: &[
        r#" {0,3}(:{2,})[a-zA-Z][\w-]*(?:\[[^\]\n]*\])?(?:\{(?:"[^"\n]*"|'[^'\n]*'|[^}"'\n])*\})?[ \t]*$"#,
    ],
    inline: &[
        r#":[a-zA-Z][\w-]*(?:\[[^\]\n]*\](?:\{(?:"[^"]*"|'[^']*'|[^}"'])*\})?|\{(?:"[^"]*"|'[^']*'|[^}"'])*\}(?:\[[^\]\n]*\])?)"#,
        r#"\[[^\[\]\n]*\]\{(?:"[^"]*"|'[^']*'|[^}"'])*\}"#,
        r#"\{\s*(?:[.#][\w-]|:?[a-zA-Z@][\w:.-]*=)(?:"[^"]*"|'[^']*'|[^}"'])*\}"#,
    ],
};

impl ContentSource for NuxtContent {
    fn name(&self) -> &'static str {
        "nuxt-content"
    }

    fn markers(&self) -> Vec<Marker> {
        vec![Marker::Package(PACKAGE)]
    }

    fn load_derived_config(
        &self,
        root: &str,
        io: &dyn ProjectIo,
    ) -> Result<Option<DerivedConfig>, String> {
        config::read(root, io).map(|library| Some(library.into_config()))
    }

    fn settle(&self, _root: &str, config: &mut SiteConfig, _io: &dyn ProjectIo) {
        report_unread(config, None);
    }

    fn body_syntax(&self, file: &BodyFile) -> BodySyntax {
        let templates = TemplateSyntax {
            output: true,
            ..TemplateSyntax::NONE
        };
        BodySyntax {
            unknown: Some(&MDC),
            ..BodySyntax::for_markdown(file.path, templates, None)
        }
    }

    /// `ProseImg` puts Nuxt's `app.baseURL` before the images of a document, and
    /// a link that has it already leads nowhere.
    fn adds_base(&self) -> bool {
        true
    }

    fn schema_sources(&self, _root: &str, _io: &dyn ProjectIo) -> Option<SchemaSources> {
        Some(SchemaSources {
            definitions: CONFIGS.map(String::from).to_vec(),
            generated: None,
        })
    }

    /// `2.intro.md` keeps its place among the others.
    fn entry_name(&self, path: &str, wanted: &str) -> String {
        match order_of(name_of(path)) {
            number if order_of(wanted).is_empty() => format!("{number}{wanted}"),
            _ => wanted.to_string(),
        }
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            derives_collections: true,
            entry_ids: Some(&NuxtIds),
            ..Capabilities::default()
        }
    }

    fn entry_routes(&self, site: &SiteFiles) -> Vec<FileRoute> {
        entry_routes(site, self.name(), &|collection, path| {
            page(site, collection, path)
        })
    }

    fn content_invalidations(&self, _config: Option<&SiteConfig>) -> Vec<InvalidationRule> {
        let configs = CONFIGS.iter().chain(&NUXT_CONFIGS).chain(&["package.json"]);
        vec![InvalidationRule::new(
            InvalidationScope::DerivedConfig,
            configs.chain(&SCRIPTS).copied(),
        )]
    }

    /// Its database, and the repositories it fetches.
    fn generated_paths(&self, _root: &str, _io: &dyn ProjectIo) -> Vec<String> {
        vec![".data/content".into()]
    }
}
