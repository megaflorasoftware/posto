//! The generic fallback adapter, and the Eleventy, Hugo and Jekyll
//! adapters built on it.

use crate::project::adapter::{
    Capabilities, DerivedConfig, FileRoute, IgnoreRule, InvalidationRule, InvalidationScope,
    PathMatcher, ProjectAdapter, SchemaSources, SiteUrlSource,
};
use crate::project::detect::{ProjectType, PROJECT_MARKERS};
use crate::project::dev_server::FrameworkServer;
use crate::project::layout::{
    eleventy_layout, generic_layout, hugo_layout, jekyll_layout, SiteLayout,
};
use crate::project::serving::{
    eleventy_output, eleventy_server, hugo_output, hugo_server, jekyll_output, jekyll_server,
};
use crate::types::{ProjectIo, SiteConfig};
use regex::Regex;
use std::sync::LazyLock;

/// Generic behavior under one project type, which decides how the site is
/// served and what its builds write. Eleventy adds a conservative markdown
/// route.
pub struct GenericAdapter {
    kind: ProjectType,
}

pub static GENERIC_ADAPTER: GenericAdapter = GenericAdapter {
    kind: ProjectType::Generic,
};
pub static ELEVENTY_ADAPTER: GenericAdapter = GenericAdapter {
    kind: ProjectType::Eleventy,
};
pub static HUGO_ADAPTER: GenericAdapter = GenericAdapter {
    kind: ProjectType::Hugo,
};
pub static JEKYLL_ADAPTER: GenericAdapter = GenericAdapter {
    kind: ProjectType::Jekyll,
};

/// Detection markers changing can change the project type.
pub(crate) fn project_type_rules(root: &str) -> impl Iterator<Item = InvalidationRule> + '_ {
    PROJECT_MARKERS.iter().map(move |marker| InvalidationRule {
        paths: vec![PathMatcher::exact(format!("{root}/{}", marker.path))],
        refresh: InvalidationScope::ProjectType,
    })
}

fn eleventy_route(root: &str, path: &str) -> Option<FileRoute> {
    static MARKDOWN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\.(?:md|markdown)$").unwrap());
    static SLASHES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"/+").unwrap());
    if !MARKDOWN.is_match(path) {
        return None;
    }
    let rel = path.strip_prefix(&format!("{root}/"))?;
    let mut rel = MARKDOWN.replace(rel, "").into_owned();
    if rel == "index" || rel.ends_with("/index") {
        rel.truncate(rel.len() - "index".len());
    }
    let route = SLASHES.replace_all(&format!("/{rel}"), "/").into_owned();
    let route = if route == "/" {
        route
    } else {
        format!("{}/", route.strip_suffix('/').unwrap_or(&route))
    };
    Some(FileRoute {
        route,
        certain: false,
    })
}

impl ProjectAdapter for GenericAdapter {
    fn kind(&self) -> ProjectType {
        self.kind
    }

    fn layout(&self, root: &str, io: &dyn ProjectIo) -> SiteLayout {
        let output = self.output_paths(root, io);
        match self.kind {
            ProjectType::Eleventy => eleventy_layout(root, io, &output),
            ProjectType::Hugo => hugo_layout(root, io, &output),
            ProjectType::Jekyll => jekyll_layout(root, io, &output),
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

    fn schema_sources(&self) -> Option<SchemaSources> {
        None
    }

    fn invalidations(&self, root: &str, _config: Option<&SiteConfig>) -> Vec<InvalidationRule> {
        let mut rules: Vec<InvalidationRule> = project_type_rules(root).collect();
        rules.push(InvalidationRule {
            paths: vec![
                PathMatcher::exact(format!("{root}/package.json")),
                PathMatcher::exact(format!("{root}/public/CNAME")),
            ],
            refresh: InvalidationScope::SiteUrl,
        });
        if self.kind == ProjectType::Hugo {
            rules.push(InvalidationRule {
                paths: vec![PathMatcher::prefix(format!("{root}/config/"))],
                refresh: InvalidationScope::DerivedConfig,
            });
        }
        rules
    }

    fn route_for_file(&self, root: &str, path: &str, _content: &str) -> Option<FileRoute> {
        match self.kind {
            ProjectType::Eleventy => eleventy_route(root, path),
            _ => None,
        }
    }

    fn site_url_sources(&self, _root: &str) -> Vec<SiteUrlSource> {
        Vec::new()
    }

    fn dev_server(&self, root: &str, io: &dyn ProjectIo) -> Result<FrameworkServer, String> {
        match self.kind {
            ProjectType::Eleventy => Ok(eleventy_server(root, io)),
            ProjectType::Hugo => Ok(hugo_server(root, io)),
            ProjectType::Jekyll => jekyll_server(root, io),
            _ => Ok(FrameworkServer::default()),
        }
    }

    fn output_paths(&self, root: &str, io: &dyn ProjectIo) -> Vec<String> {
        match self.kind {
            ProjectType::Eleventy => eleventy_output(root, io),
            ProjectType::Hugo => hugo_output(root, io),
            ProjectType::Jekyll => jekyll_output(root, io),
            _ => Vec::new(),
        }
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
