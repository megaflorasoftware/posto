//! The adapter for a site without a framework that Posto knows.

use crate::body_syntax::{BodySyntax, TemplateSyntax};
use crate::project::adapter::{InvalidationRule, InvalidationScope, ProjectAdapter};
use crate::project::detect::{Marker, ProjectType};
use crate::project::dev_server::{site_command, FrameworkServer};
use crate::project::layout::{is_folder, SiteLayout, StaticFolder};
use crate::project::routes::{FileRoute, SiteFiles};
use crate::shortcodes::Shortcodes;
use crate::types::{PathKind, ProjectIo, SiteConfig};
use std::sync::Arc;

pub struct GenericAdapter;

pub static GENERIC_ADAPTER: GenericAdapter = GenericAdapter;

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

    fn markers(&self) -> Vec<Marker> {
        Vec::new()
    }

    fn layout(&self, root: &str, io: &dyn ProjectIo) -> SiteLayout {
        generic_layout(root, io)
    }

    /// Only the folders that any tool may build into, which are left out as it is.
    fn output_paths(&self, _root: &str, _io: &dyn ProjectIo) -> Vec<String> {
        Vec::new()
    }

    fn body_syntax(&self, path: &str, shortcodes: &Arc<Shortcodes>) -> BodySyntax {
        // Whatever it's built with, templates are more than text.
        BodySyntax::for_markdown(path, TemplateSyntax::ANY, Some(shortcodes))
    }

    fn invalidations(&self, _config: Option<&SiteConfig>) -> Vec<InvalidationRule> {
        let paths = ["package.json", "**CNAME"];
        vec![InvalidationRule::new(InvalidationScope::SiteUrl, paths)]
    }

    fn file_routes(&self, site: &SiteFiles) -> Vec<FileRoute> {
        html_routes(site)
    }

    fn dev_server(&self, root: &str, io: &dyn ProjectIo) -> Result<FrameworkServer, String> {
        plain_server(root, io)
    }
}
