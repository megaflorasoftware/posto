//! Nested projects inside an opened folder, such as a monorepo's sites.

use crate::posto::config::parse_posto_index;
use crate::project::detect::{
    marker_paths, project_info_from_markers, ProjectEvidence, ProjectInfo, ProjectType,
    PACKAGE_WORKSPACES, PROJECT_MARKERS,
};
use crate::project::folders::{is_build_folder, is_package_folder};
use serde::{Deserialize, Serialize};

/// How many folders down from the opened one projects are looked for.
pub const SCAN_DEPTH: usize = 3;

/// One directory's detection markers.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectInventory {
    pub dir: String,
    pub markers: Vec<String>,
    /// The contents of `.posto/index.json`, when present.
    #[serde(default)]
    pub posto_index: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectCandidate {
    pub dir: String,
    #[serde(flatten)]
    pub info: ProjectInfo,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceScan {
    pub root: ProjectInfo,
    pub candidates: Vec<ProjectCandidate>,
    pub has_workspace_manifest: bool,
}

/// Directories available from the context the user opened. The opened root
/// remains an explicit option even when it is only a generic container.
pub fn workspace_projects(root: &str, scan: &WorkspaceScan) -> Vec<ProjectCandidate> {
    let mut projects = vec![ProjectCandidate {
        dir: root.to_string(),
        info: scan.root.clone(),
    }];
    projects.extend(scan.candidates.iter().cloned());
    projects
}

/// Files at the top of a repository that decide which projects it has.
pub fn workspace_files() -> Vec<&'static str> {
    [ProjectEvidence::Manifest, ProjectEvidence::Workspace]
        .into_iter()
        .flat_map(marker_paths)
        .collect()
}

/// Whether projects aren't looked for in a folder with this name.
pub fn has_no_projects(name: &str) -> bool {
    name.starts_with('.') || is_package_folder(name) || is_build_folder(name)
}

/// Whether a changed path can add a project under `root`, take one away or
/// change its type.
pub fn is_project_marker(root: &str, path: &str) -> bool {
    let relative = path
        .strip_prefix(root)
        .and_then(|path| path.strip_prefix('/'));
    let Some(relative) = relative else {
        return false;
    };
    PROJECT_MARKERS.iter().any(|marker| {
        let Some(dir) = relative.strip_suffix(marker.path) else {
            return false;
        };
        let Some(dir) = dir.strip_suffix('/').or(dir.is_empty().then_some("")) else {
            return false;
        };
        let folders = || dir.split('/').filter(|name| !name.is_empty());
        folders().count() <= SCAN_DEPTH && !folders().any(has_no_projects)
    })
}

/// Whether a changed path can alter the workspace layout outside the active project.
pub fn workspace_layout_changed<S: AsRef<str>>(
    repo_root: &str,
    work_dir: &str,
    paths: &[S],
) -> bool {
    repo_root != work_dir
        && paths.iter().map(AsRef::as_ref).any(|path| {
            !path.starts_with(&format!("{work_dir}/")) && is_project_marker(repo_root, path)
        })
}

pub(crate) fn classify(item: Option<&ProjectInventory>) -> ProjectInfo {
    let mut markers: Vec<String> = item.map(|item| item.markers.clone()).unwrap_or_default();
    let project = item
        .and_then(|item| item.posto_index.as_deref())
        .filter(|source| !source.is_empty())
        .and_then(|source| parse_posto_index(source).project);
    if let Some(project) = project {
        markers.push(format!("project:{project}"));
    }
    project_info_from_markers(&markers)
}

/// Classifies a bounded backend marker inventory using the canonical detector.
pub fn scan_workspace(root: &str, inventory: &[ProjectInventory]) -> WorkspaceScan {
    let root_info = classify(inventory.iter().find(|item| item.dir == root));
    // Hugo's config can be split over folders, and a theme has a config of its
    // own, and often an example site.
    let parts: Vec<String> = inventory
        .iter()
        .filter(|item| classify(Some(item)).kind == ProjectType::Hugo)
        .flat_map(|item| ["themes", "config"].map(|part| format!("{}/{part}/", item.dir)))
        .collect();
    let mut candidates: Vec<ProjectCandidate> = inventory
        .iter()
        .filter(|item| item.dir != root && !parts.iter().any(|part| item.dir.starts_with(part)))
        .map(|item| ProjectCandidate {
            dir: item.dir.clone(),
            info: classify(Some(item)),
        })
        .filter(|candidate| candidate.info.kind != ProjectType::Generic)
        .collect();
    candidates.sort_by(|a, b| crate::js::locale_compare(&a.dir, &b.dir));
    WorkspaceScan {
        root: root_info,
        candidates,
        has_workspace_manifest: inventory.iter().any(|item| {
            let manifests = marker_paths(ProjectEvidence::Workspace);
            item.markers
                .iter()
                .any(|marker| marker == PACKAGE_WORKSPACES || manifests.contains(&marker.as_str()))
        }),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum WorkspaceDecision {
    #[serde(rename_all = "camelCase")]
    Open {
        work_dir: String,
        automatic: bool,
    },
    Choose {
        candidates: Vec<ProjectCandidate>,
    },
}

pub fn decide_workspace(root: &str, scan: &WorkspaceScan) -> WorkspaceDecision {
    if !scan.candidates.is_empty() {
        return WorkspaceDecision::Choose {
            candidates: workspace_projects(root, scan),
        };
    }
    WorkspaceDecision::Open {
        work_dir: root.to_string(),
        automatic: false,
    }
}
