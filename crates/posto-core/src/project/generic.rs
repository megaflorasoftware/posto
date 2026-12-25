//! The generic fallback adapter, and the Hugo adapter built on it.

use crate::body_syntax::{BodySyntax, TemplateSyntax};
use crate::project::adapter::{
    Capabilities, DerivedConfig, IgnoreRule, InvalidationRule, InvalidationScope, PathMatcher,
    ProjectAdapter, SchemaSources,
};
use crate::project::detect::{marker_paths, ProjectEvidence, ProjectType, PROJECT_MARKERS};
use crate::project::dev_server::{site_command, FrameworkServer};
use crate::project::layout::{generic_layout, hugo_layout, SiteLayout};
use crate::project::routes::hugo::{hugo_page_list, hugo_routes};
use crate::project::routes::{FileRoute, PageList, SiteFiles};
use crate::project::serving::{hugo_address, hugo_output, hugo_server, plain_server};
use crate::project::shortcodes::hugo::HUGO_SHORTCODES;
use crate::shortcodes::Shortcodes;
use crate::types::{ProjectIo, SiteConfig};
use std::sync::Arc;

/// Generic behavior under one project type, which decides how the site is
/// served, what its builds write and where its pages are.
pub struct GenericAdapter {
    kind: ProjectType,
}

pub static GENERIC_ADAPTER: GenericAdapter = GenericAdapter {
    kind: ProjectType::Generic,
};
pub static HUGO_ADAPTER: GenericAdapter = GenericAdapter {
    kind: ProjectType::Hugo,
};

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

impl ProjectAdapter for GenericAdapter {
    fn kind(&self) -> ProjectType {
        self.kind
    }

    fn layout(&self, root: &str, io: &dyn ProjectIo) -> SiteLayout {
        let output = self.output_paths(root, io);
        match self.kind {
            ProjectType::Hugo => hugo_layout(root, io, &output),
            _ => generic_layout(root, io),
        }
    }

    fn load_derived_config(
        &self,
        _root: &str,
        _io: &dyn ProjectIo,
    ) -> Result<Option<DerivedConfig>, String> {
        Ok(None)
    }

    fn body_syntax(&self, path: &str, shortcodes: &Arc<Shortcodes>) -> BodySyntax {
        let templates = match self.kind {
            ProjectType::Hugo => TemplateSyntax::HUGO,
            // Whatever it's built with, templates are more than text.
            _ => TemplateSyntax::ANY,
        };
        BodySyntax::for_markdown(path, templates, Some(shortcodes))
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
        let (evidence, own, templates): (_, &[&str], &[&str]) = match self.kind {
            ProjectType::Hugo => (
                ProjectEvidence::HugoConfig,
                &["config.*", "config/**"],
                &["**.html"],
            ),
            _ => return rules,
        };
        let globs = |paths: &[&str]| -> Vec<_> {
            let paths = paths.iter();
            paths
                .map(|path| PathMatcher::glob(format!("{root}/{path}")))
                .collect()
        };
        let settings = [globs(&marker_paths(evidence)), globs(own)].concat();
        rules.push(InvalidationRule {
            paths: settings.clone(),
            refresh: InvalidationScope::SiteUrl,
        });
        // They say where the site keeps its images.
        rules.push(InvalidationRule {
            paths: settings.clone(),
            refresh: InvalidationScope::DerivedConfig,
        });
        // Documents count too, but only when their fields change. Listing the
        // files finds that out.
        rules.push(InvalidationRule {
            paths: [settings.clone(), globs(templates)].concat(),
            refresh: InvalidationScope::Routes,
        });
        // Its shortcodes: templates, and the config that says which theme has
        // more.
        rules.push(InvalidationRule {
            paths: [settings, globs(&["**shortcodes/**", "_vendor/modules.txt"])].concat(),
            refresh: InvalidationScope::ComponentSchemas,
        });
        rules
    }

    fn file_routes(&self, site: &SiteFiles) -> Vec<FileRoute> {
        match self.kind {
            ProjectType::Hugo => hugo_routes(site),
            _ => html_routes(site),
        }
    }

    fn page_list(&self, root: &str, io: &dyn ProjectIo) -> Option<PageList> {
        match self.kind {
            ProjectType::Hugo => Some(hugo_page_list(root, io)),
            _ => None,
        }
    }

    fn site_address(&self, root: &str, io: &dyn ProjectIo) -> Option<String> {
        match self.kind {
            ProjectType::Hugo => hugo_address(root, io),
            _ => None,
        }
    }

    fn dev_server(&self, root: &str, io: &dyn ProjectIo) -> Result<FrameworkServer, String> {
        match self.kind {
            ProjectType::Hugo => Ok(hugo_server(root, io)),
            _ => plain_server(root, io),
        }
    }

    fn output_paths(&self, root: &str, io: &dyn ProjectIo) -> Vec<String> {
        match self.kind {
            ProjectType::Hugo => hugo_output(root, io),
            _ => Vec::new(),
        }
    }

    fn watch_ignores(&self) -> Vec<IgnoreRule> {
        Vec::new()
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            derives_collections: false,
            component_blocks: match self.kind {
                ProjectType::Hugo => Some(&HUGO_SHORTCODES),
                _ => None,
            },
            entry_ids: None,
        }
    }
}
