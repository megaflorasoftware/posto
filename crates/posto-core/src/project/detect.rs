//! Classifies a working directory as Astro, Eleventy, Hugo, Jekyll or generic.

use crate::project::package_json::PackageJson;
use crate::project::support::project_type_implemented;
use crate::project::workspace::{classify, ProjectInventory};
use crate::types::{PathKind, ProjectIo};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProjectType {
    Astro,
    Eleventy,
    Hugo,
    Jekyll,
    Generic,
}

pub const PROJECT_TYPES: [ProjectType; 5] = [
    ProjectType::Astro,
    ProjectType::Eleventy,
    ProjectType::Hugo,
    ProjectType::Jekyll,
    ProjectType::Generic,
];

impl ProjectType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Astro => "astro",
            Self::Eleventy => "eleventy",
            Self::Hugo => "hugo",
            Self::Jekyll => "jekyll",
            Self::Generic => "generic",
        }
    }

    /// The framework's name, if it is one.
    pub fn framework(self) -> Option<&'static str> {
        match self {
            Self::Astro => Some("Astro"),
            Self::Eleventy => Some("Eleventy"),
            Self::Hugo => Some("Hugo"),
            Self::Jekyll => Some("Jekyll"),
            Self::Generic => None,
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        PROJECT_TYPES.into_iter().find(|kind| kind.as_str() == text)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectInfo {
    #[serde(rename = "type")]
    pub kind: ProjectType,
    pub signals: Vec<String>,
    pub has_pages_yml: bool,
    pub has_posto_dir: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectEvidence {
    AstroConfig,
    AstroState,
    EleventyConfig,
    HugoConfig,
    HugoGenericConfig,
    HugoLayout,
    JekyllConfig,
    Manifest,
    Pages,
    Posto,
    PostoIndex,
    Workspace,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProjectMarker {
    pub path: &'static str,
    pub kind: PathKind,
    pub evidence: ProjectEvidence,
}

const fn file(path: &'static str, evidence: ProjectEvidence) -> ProjectMarker {
    ProjectMarker {
        path,
        kind: PathKind::File,
        evidence,
    }
}

const fn directory(path: &'static str, evidence: ProjectEvidence) -> ProjectMarker {
    ProjectMarker {
        path,
        kind: PathKind::Directory,
        evidence,
    }
}

/// Every path that detection looks at. Finding projects in a folder, watching
/// it and the adapters' invalidation rules all use this list.
pub const PROJECT_MARKERS: &[ProjectMarker] = {
    use ProjectEvidence::*;
    &[
        file("astro.config.mjs", AstroConfig),
        file("astro.config.ts", AstroConfig),
        file("astro.config.js", AstroConfig),
        file("astro.config.mts", AstroConfig),
        file("astro.config.cjs", AstroConfig),
        file(".eleventy.js", EleventyConfig),
        file("eleventy.config.js", EleventyConfig),
        file("eleventy.config.cjs", EleventyConfig),
        file("eleventy.config.mjs", EleventyConfig),
        file("hugo.toml", HugoConfig),
        file("hugo.yaml", HugoConfig),
        file("hugo.yml", HugoConfig),
        file("hugo.json", HugoConfig),
        directory("config/_default", HugoConfig),
        file("config.toml", HugoGenericConfig),
        file("config.yaml", HugoGenericConfig),
        file("config.yml", HugoGenericConfig),
        file("config.json", HugoGenericConfig),
        file("_config.yml", JekyllConfig),
        file("_config.yaml", JekyllConfig),
        file("_config.toml", JekyllConfig),
        file("package.json", Manifest),
        file("pnpm-workspace.yaml", Workspace),
        file("lerna.json", Workspace),
        file("turbo.json", Workspace),
        file(".pages.yml", Pages),
        directory(".posto", Posto),
        file(".posto/index.json", PostoIndex),
        directory(".astro", AstroState),
        directory("content", HugoLayout),
        directory("archetypes", HugoLayout),
    ]
};

/// `package.json` declares a workspace.
pub(crate) const PACKAGE_WORKSPACES: &str = "package.json#workspaces";

/// The paths that count as `evidence`, in order of precedence.
pub fn marker_paths(evidence: ProjectEvidence) -> Vec<&'static str> {
    PROJECT_MARKERS
        .iter()
        .filter(|marker| marker.evidence == evidence)
        .map(|marker| marker.path)
        .collect()
}

/// Other generators have a config file of the same name: Zola's has a
/// `base_url`.
fn is_other_config(marker: &ProjectMarker, source: &str) -> bool {
    static ZOLA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\s*base_url\s*=").unwrap());
    marker.evidence == ProjectEvidence::HugoGenericConfig && ZOLA.is_match(source)
}

/// The markers in `dir`, given which paths are there. Besides those paths,
/// `dependency:<name>` for a framework in `package.json`, and
/// `package.json#workspaces`.
pub fn project_inventory(
    dir: &str,
    io: &dyn ProjectIo,
    is_there: impl Fn(&ProjectMarker) -> Result<bool, String>,
) -> Result<ProjectInventory, String> {
    use ProjectEvidence::*;
    let dir = dir.strip_suffix('/').unwrap_or(dir);
    let mut inventory = ProjectInventory {
        dir: dir.to_string(),
        ..ProjectInventory::default()
    };
    let mut package = None;
    for marker in PROJECT_MARKERS {
        if !is_there(marker)? {
            continue;
        }
        if matches!(marker.evidence, HugoGenericConfig | Manifest | PostoIndex) {
            let source = io.read_text_file_optional(&format!("{dir}/{}", marker.path))?;
            let source = source.unwrap_or_default();
            if is_other_config(marker, &source) {
                continue;
            }
            match marker.evidence {
                Manifest => package = PackageJson::parse(&source).ok(),
                PostoIndex => inventory.posto_index = Some(source),
                _ => {}
            }
        }
        inventory.markers.push(marker.path.to_string());
    }
    if let Some(package) = package {
        // Hexo's config is named like Jekyll's.
        if package.depends_on("hexo") {
            let jekyll = marker_paths(JekyllConfig);
            inventory
                .markers
                .retain(|marker| !jekyll.contains(&marker.as_str()));
        }
        if package.has_workspaces() {
            inventory.markers.push(PACKAGE_WORKSPACES.to_string());
        }
        for dependency in ["astro", "@11ty/eleventy"] {
            if package.depends_on(dependency) {
                inventory.markers.push(format!("dependency:{dependency}"));
            }
        }
    }
    inventory.markers.sort();
    Ok(inventory)
}

/// Classifies one selected working directory.
pub fn detect_project(root: &str, io: &dyn ProjectIo) -> Result<ProjectInfo, String> {
    let dir = root.strip_suffix('/').unwrap_or(root);
    let inventory = project_inventory(root, io, |marker| {
        io.path_exists(&format!("{dir}/{}", marker.path), Some(marker.kind))
    })?;
    Ok(classify(Some(&inventory)))
}

fn limited_support(kind: ProjectType) -> Option<String> {
    let framework = kind
        .framework()
        .filter(|_| !project_type_implemented(kind))?;
    Some(format!(
        "Posto doesn't fully support {framework} yet. Fields come from each file's own values, \
         and the preview doesn't follow the open file."
    ))
}

/// Classifies a folder by its markers. A framework's own config file says more
/// than a dependency, and that more than what could be left over or belong to
/// something else.
pub fn project_info_from_markers<S: AsRef<str>>(markers: &[S]) -> ProjectInfo {
    use ProjectEvidence::*;
    let marker_set: HashSet<&str> = markers.iter().map(AsRef::as_ref).collect();
    let has = |marker: &str| marker_set.contains(marker);
    let project_override = markers
        .iter()
        .map(AsRef::as_ref)
        .find_map(|marker| marker.strip_prefix("project:"));
    let has_pages_yml = has(".pages.yml");
    let has_posto_dir = has(".posto") || has(".posto/index.json");
    let info = |kind: ProjectType, signals: Vec<String>, diagnostic: Option<String>| ProjectInfo {
        kind,
        signals,
        has_pages_yml,
        has_posto_dir,
        diagnostic,
    };
    if let Some(name) = project_override.filter(|name| !name.is_empty()) {
        let recognized = ProjectType::parse(name);
        let kind = recognized.unwrap_or(ProjectType::Generic);
        let diagnostic = match recognized {
            Some(kind) => limited_support(kind),
            None => Some(format!(
                "Posto doesn't know the project type \"{name}\" from .posto/index.json, \
                 so it treats this site as a generic one."
            )),
        };
        return info(kind, vec!["overridden via .posto".into()], diagnostic);
    }
    let first_of = |evidence: ProjectEvidence| {
        marker_paths(evidence)
            .into_iter()
            .find(|marker| has(marker))
    };
    let has_layout = first_of(HugoLayout).is_some();
    let signals = [
        (ProjectType::Astro, first_of(AstroConfig)),
        (ProjectType::Eleventy, first_of(EleventyConfig)),
        (ProjectType::Hugo, first_of(HugoConfig)),
        (
            ProjectType::Astro,
            has("dependency:astro").then_some("astro dependency"),
        ),
        (
            ProjectType::Eleventy,
            has("dependency:@11ty/eleventy").then_some("@11ty/eleventy dependency"),
        ),
        (
            ProjectType::Hugo,
            first_of(HugoGenericConfig).filter(|_| has_layout),
        ),
        (ProjectType::Jekyll, first_of(JekyllConfig)),
        (
            ProjectType::Astro,
            has(".astro").then_some(".astro directory"),
        ),
    ];
    let Some(kind) = signals
        .iter()
        .find_map(|(kind, signal)| signal.map(|_| *kind))
    else {
        return info(ProjectType::Generic, Vec::new(), None);
    };
    let found = signals
        .iter()
        .filter(|(other, _)| *other == kind)
        .filter_map(|(_, signal)| signal.map(str::to_string))
        .collect();
    info(kind, found, limited_support(kind))
}
