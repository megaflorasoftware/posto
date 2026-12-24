//! Classifies a working directory as Astro, Eleventy, Hugo or generic.

use crate::jsext::parse_json;
use crate::posto::config::parse_posto_index;
use crate::project::support::project_type_implemented;
use crate::types::{PathKind, ProjectIo};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProjectType {
    Astro,
    Eleventy,
    Hugo,
    Generic,
}

pub const PROJECT_TYPES: [ProjectType; 4] = [
    ProjectType::Astro,
    ProjectType::Eleventy,
    ProjectType::Hugo,
    ProjectType::Generic,
];

impl ProjectType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Astro => "astro",
            Self::Eleventy => "eleventy",
            Self::Hugo => "hugo",
            Self::Generic => "generic",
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
    Manifest,
    Pages,
    Posto,
    PostoIndex,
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

/// Canonical detection inputs, shared with adapter invalidation rules.
pub const PROJECT_MARKERS: [ProjectMarker; 22] = {
    use ProjectEvidence::*;
    [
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
        file("hugo.json", HugoConfig),
        file("config.toml", HugoGenericConfig),
        file("config.yaml", HugoGenericConfig),
        file("config.json", HugoGenericConfig),
        file("package.json", Manifest),
        file(".pages.yml", Pages),
        directory(".posto", Posto),
        file(".posto/index.json", PostoIndex),
        directory(".astro", AstroState),
        directory("content", HugoLayout),
        // Listed after `content` so the layout check reads both in order.
        directory("archetypes", HugoLayout),
    ]
};

fn evidence_paths(evidence: ProjectEvidence) -> Vec<&'static str> {
    PROJECT_MARKERS
        .iter()
        .filter(|marker| marker.evidence == evidence)
        .map(|marker| marker.path)
        .collect()
}

fn marker_path(evidence: ProjectEvidence) -> &'static str {
    evidence_paths(evidence)[0]
}

fn join(root: &str, path: &str) -> String {
    format!("{}/{path}", root.strip_suffix('/').unwrap_or(root))
}

fn first_existing(
    root: &str,
    names: &[&'static str],
    io: &dyn ProjectIo,
) -> Result<Option<&'static str>, String> {
    for name in names {
        if io.path_exists(&join(root, name), Some(PathKind::File))? {
            return Ok(Some(name));
        }
    }
    Ok(None)
}

fn dependencies(source: Option<&str>) -> HashSet<String> {
    let mut names = HashSet::new();
    let Some(parsed) = source.and_then(|source| parse_json(source).ok()) else {
        return names;
    };
    for key in ["dependencies", "devDependencies", "peerDependencies"] {
        if let Some(Value::Object(group)) = parsed.get(key) {
            names.extend(group.keys().cloned());
        }
    }
    names
}

/// Classifies one selected working directory. Rules are ordered by precedence.
pub fn detect_project(root: &str, io: &dyn ProjectIo) -> Result<ProjectInfo, String> {
    use ProjectEvidence::*;
    let has_pages_yml = io.path_exists(&join(root, marker_path(Pages)), Some(PathKind::File))?;
    let has_posto_dir =
        io.path_exists(&join(root, marker_path(Posto)), Some(PathKind::Directory))?;
    let posto_source = io.read_text_file_optional(&join(root, marker_path(PostoIndex)))?;
    let package_source = io.read_text_file_optional(&join(root, marker_path(Manifest)))?;
    let astro_config = first_existing(root, &evidence_paths(AstroConfig), io)?;
    let eleventy_config = first_existing(root, &evidence_paths(EleventyConfig), io)?;
    let hugo_config = first_existing(root, &evidence_paths(HugoConfig), io)?;
    let generic_hugo_config = first_existing(root, &evidence_paths(HugoGenericConfig), io)?;
    let has_astro_dir = io.path_exists(
        &join(root, marker_path(AstroState)),
        Some(PathKind::Directory),
    )?;
    let layout = evidence_paths(HugoLayout);
    let has_content_dir = io.path_exists(&join(root, layout[0]), Some(PathKind::Directory))?;
    let has_archetypes_dir = io.path_exists(&join(root, layout[1]), Some(PathKind::Directory))?;

    let deps = dependencies(package_source.as_deref());
    let project_override = posto_source
        .as_deref()
        .and_then(|source| parse_posto_index(source).project);
    let mut markers: Vec<String> = Vec::new();
    let mut add = |present: bool, marker: &str| {
        if present {
            markers.push(marker.to_string());
        }
    };
    add(has_pages_yml, ".pages.yml");
    add(has_posto_dir, ".posto");
    add(posto_source.is_some(), ".posto/index.json");
    if let Some(project) = &project_override {
        add(true, &format!("project:{project}"));
    }
    add(astro_config.is_some(), astro_config.unwrap_or_default());
    add(deps.contains("astro"), "dependency:astro");
    add(has_astro_dir, ".astro");
    add(
        eleventy_config.is_some(),
        eleventy_config.unwrap_or_default(),
    );
    add(deps.contains("@11ty/eleventy"), "dependency:@11ty/eleventy");
    add(hugo_config.is_some(), hugo_config.unwrap_or_default());
    add(
        generic_hugo_config.is_some(),
        generic_hugo_config.unwrap_or_default(),
    );
    add(has_content_dir, "content");
    add(has_archetypes_dir, "archetypes");
    Ok(project_info_from_markers(&markers))
}

/// Classifies evidence returned by the bounded backend workspace inventory.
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
            None => Some(format!("project type '{name}' is not supported by this version; treating as generic")),
            Some(kind) if !project_type_implemented(kind) => Some(format!(
                "project type '{}' is recognized but not implemented by this version; using generic behavior",
                kind.as_str()
            )),
            Some(_) => None,
        };
        return info(kind, vec!["overridden via .posto".into()], diagnostic);
    }
    let first_of = |evidence: ProjectEvidence| {
        evidence_paths(evidence)
            .into_iter()
            .find(|marker| has(marker))
    };
    let astro = first_of(AstroConfig);
    if astro.is_some() || has("dependency:astro") || has(".astro") {
        let mut signals: Vec<String> = astro.into_iter().map(str::to_string).collect();
        if has("dependency:astro") {
            signals.push("astro dependency".into());
        }
        if has(".astro") {
            signals.push(".astro directory".into());
        }
        return info(ProjectType::Astro, signals, None);
    }
    let eleventy = first_of(EleventyConfig);
    if eleventy.is_some() || has("dependency:@11ty/eleventy") {
        let mut signals: Vec<String> = eleventy.into_iter().map(str::to_string).collect();
        if has("dependency:@11ty/eleventy") {
            signals.push("@11ty/eleventy dependency".into());
        }
        return info(ProjectType::Eleventy, signals, None);
    }
    let hugo = first_of(HugoConfig);
    let generic_hugo = first_of(HugoGenericConfig);
    let hugo_layout = generic_hugo.is_some() && (has("content") || has("archetypes"));
    if let Some(config) = hugo.or(generic_hugo.filter(|_| hugo_layout)) {
        let signal = if hugo_layout {
            "Hugo content layout"
        } else {
            "Hugo config"
        };
        return info(
            ProjectType::Hugo,
            vec![config.to_string(), signal.to_string()],
            Some("project type 'hugo' is recognized but not implemented by this version; using generic behavior".into()),
        );
    }
    info(ProjectType::Generic, Vec::new(), None)
}
