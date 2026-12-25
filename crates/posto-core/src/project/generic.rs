//! The adapter for a site without a framework that Posto knows.

use crate::body_syntax::{BodySyntax, TemplateSyntax};
use crate::project::adapter::{
    Capabilities, DerivedConfig, IgnoreRule, InvalidationRule, InvalidationScope, PathMatcher,
    ProjectAdapter, SchemaSources,
};
use crate::project::detect::{ProjectType, PROJECT_MARKERS};
use crate::project::dev_server::{site_command, FrameworkServer};
use crate::project::layout::{is_folder, SiteLayout, StaticFolder};
use crate::project::routes::{FileRoute, PageList, SiteFiles};
use crate::shortcodes::Shortcodes;
use crate::types::{PathKind, ProjectIo, SiteConfig};
use std::sync::Arc;

pub struct GenericAdapter;

pub static GENERIC_ADAPTER: GenericAdapter = GenericAdapter;

/// Detection markers changing can change the project type.
pub(crate) fn project_type_rules(root: &str) -> impl Iterator<Item = InvalidationRule> + '_ {
    PROJECT_MARKERS.iter().map(move |marker| InvalidationRule {
        paths: vec![PathMatcher::exact(format!("{root}/{}", marker.path))],
        refresh: InvalidationScope::ProjectType,
    })
}

/// A site without a framework is its HTML files. When it has no server of its
/// own either, Posto serves them, so they're sure to be there.
fn html_routes(site: &SiteFiles) -> Vec<FileRoute> {
    let command = site_command(site.root, site.io).ok().flatten();
    let plain = plain_server(site.root, site.io).is_ok_and(|server| server.plain_files);
    let certain = plain && command.is_none();
    let pages = site
        .entries()
        .filter(|(_, path)| path.ends_with(".html") || path.ends_with(".htm"));
    pages
        .map(|(file, path)| {
            let folder = path.strip_suffix("index.html");
            let folder = folder.filter(|folder| folder.is_empty() || folder.ends_with('/'));
            let page = folder.unwrap_or(path);
            FileRoute::new(file.key(), &format!("/{page}"), certain)
        })
        .collect()
}

/// A site without a framework may be plain HTML.
fn plain_server(root: &str, io: &dyn ProjectIo) -> Result<FrameworkServer, String> {
    Ok(FrameworkServer {
        plain_files: io.path_exists(&format!("{root}/index.html"), Some(PathKind::File))?,
        ..FrameworkServer::default()
    })
}

/// A guess for a framework Posto doesn't know. Those with a `static` folder
/// tend to build into `public`, and a page at the top is served as it is.
fn generic_layout(root: &str, io: &dyn ProjectIo) -> SiteLayout {
    let is_file = |path: &str| {
        let kind = Some(PathKind::File);
        io.path_exists(&format!("{root}/{path}"), kind)
            .unwrap_or(false)
    };
    let mut usual = ["static", "public"].into_iter();
    let folder = match usual.find(|path| is_folder(root, path, io)) {
        Some(path) => path,
        None if is_file("index.html") && !is_file("package.json") => "",
        None => "public",
    };
    SiteLayout::of(vec![StaticFolder::at_top(folder)])
}

impl ProjectAdapter for GenericAdapter {
    fn kind(&self) -> ProjectType {
        ProjectType::Generic
    }

    fn layout(&self, root: &str, io: &dyn ProjectIo) -> SiteLayout {
        generic_layout(root, io)
    }

    fn load_derived_config(
        &self,
        _root: &str,
        _io: &dyn ProjectIo,
    ) -> Result<Option<DerivedConfig>, String> {
        Ok(None)
    }

    fn body_syntax(&self, path: &str, shortcodes: &Arc<Shortcodes>) -> BodySyntax {
        // Whatever it's built with, templates are more than text.
        BodySyntax::for_markdown(path, TemplateSyntax::ANY, Some(shortcodes))
    }

    fn schema_sources(&self, _root: &str, _io: &dyn ProjectIo) -> Option<SchemaSources> {
        None
    }

    fn invalidations(&self, root: &str, _config: Option<&SiteConfig>) -> Vec<InvalidationRule> {
        let mut rules: Vec<InvalidationRule> = project_type_rules(root).collect();
        rules.push(InvalidationRule {
            paths: vec![
                PathMatcher::exact(format!("{root}/package.json")),
                PathMatcher::glob(format!("{root}/**CNAME")),
            ],
            refresh: InvalidationScope::SiteUrl,
        });
        rules
    }

    fn file_routes(&self, site: &SiteFiles) -> Vec<FileRoute> {
        html_routes(site)
    }

    fn page_list(&self, _root: &str, _io: &dyn ProjectIo) -> Option<PageList> {
        None
    }

    fn site_address(&self, _root: &str, _io: &dyn ProjectIo) -> Option<String> {
        None
    }

    fn dev_server(&self, root: &str, io: &dyn ProjectIo) -> Result<FrameworkServer, String> {
        plain_server(root, io)
    }

    fn output_paths(&self, _root: &str, _io: &dyn ProjectIo) -> Vec<String> {
        Vec::new()
    }

    fn watch_ignores(&self) -> Vec<IgnoreRule> {
        Vec::new()
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            derives_collections: false,
            component_blocks: None,
            entry_ids: None,
        }
    }
}
