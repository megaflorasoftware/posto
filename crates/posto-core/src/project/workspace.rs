//! Nested projects inside an opened folder, such as a monorepo's sites.

use crate::posto::config::parse_posto_index;
use crate::project::detect::{
    project_info_from_markers, ProjectInfo, ProjectType, PROJECT_MARKERS,
};
use serde::{Deserialize, Serialize};

/// One directory's detection markers, from the backend's bounded scan.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectInventory {
    pub dir: String,
    pub markers: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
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

const WORKSPACE_LAYOUT_FILES: [&str; 4] = [
    "package.json",
    "pnpm-workspace.yaml",
    "lerna.json",
    "turbo.json",
];

/// Whether a changed path can alter the workspace layout outside the active project.
pub fn workspace_layout_changed<S: AsRef<str>>(
    repo_root: &str,
    work_dir: &str,
    paths: &[S],
) -> bool {
    if repo_root == work_dir {
        return false;
    }
    paths.iter().map(AsRef::as_ref).any(|path| {
        let Some(relative) = path.strip_prefix(&format!("{repo_root}/")) else {
            return false;
        };
        if path.starts_with(&format!("{work_dir}/")) {
            return false;
        }
        WORKSPACE_LAYOUT_FILES.contains(&relative)
            || PROJECT_MARKERS.iter().any(|marker| {
                relative == marker.path || relative.ends_with(&format!("/{}", marker.path))
            })
    })
}

const WORKSPACE_MARKERS: [&str; 4] = [
    "pnpm-workspace.yaml",
    "lerna.json",
    "turbo.json",
    "package.json#workspaces",
];

fn classify(item: Option<&ProjectInventory>) -> ProjectInfo {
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
    let mut candidates: Vec<ProjectCandidate> = inventory
        .iter()
        .filter(|item| item.dir != root)
        .map(|item| ProjectCandidate {
            dir: item.dir.clone(),
            info: classify(Some(item)),
        })
        .filter(|candidate| {
            candidate.info.kind != ProjectType::Generic || candidate.info.has_pages_yml
        })
        .collect();
    candidates.sort_by(|a, b| crate::js::locale_compare(&a.dir, &b.dir));
    WorkspaceScan {
        root: root_info,
        candidates,
        has_workspace_manifest: inventory.iter().any(|item| {
            item.markers
                .iter()
                .any(|marker| WORKSPACE_MARKERS.contains(&marker.as_str()))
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
