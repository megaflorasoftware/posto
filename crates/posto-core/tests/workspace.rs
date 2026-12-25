//! Port of `packages/core/test/workspace.test.ts`.

mod project_support;

use posto_core::project::detect::{project_inventory, ProjectMarker, ProjectType};
use posto_core::project::workspace::{
    decide_workspace, is_project_marker, scan_workspace, workspace_layout_changed,
    workspace_projects, ProjectInventory, WorkspaceDecision,
};
use posto_core::ProjectIo as _;
use project_support::MemoryIo;

/// A folder with these files.
fn inventory(dir: &str, files: &[&str]) -> ProjectInventory {
    let source = |file: &str| match file {
        "package.json" => r#"{"dependencies":{"astro":"5"}}"#,
        ".posto/index.json" => r#"{"project":"hugo"}"#,
        _ => "",
    };
    let paths: Vec<_> = files.iter().map(|file| format!("{dir}/{file}")).collect();
    let io = MemoryIo::new(
        paths
            .iter()
            .zip(files)
            .map(|(path, file)| (&**path, source(file))),
    );
    let is_there = |marker: ProjectMarker| {
        io.path_exists(&format!("{dir}/{}", marker.path), Some(marker.kind))
    };
    project_inventory(dir, &io, is_there).unwrap()
}

fn chosen(decision: WorkspaceDecision) -> Vec<(String, ProjectType)> {
    match decision {
        WorkspaceDecision::Choose { candidates } => candidates
            .into_iter()
            .map(|candidate| (candidate.dir, candidate.info.kind))
            .collect(),
        WorkspaceDecision::Open { .. } => panic!("expected a choice"),
    }
}

#[test]
fn offers_the_opened_root_alongside_a_single_nested_project() {
    let scan = scan_workspace(
        "/repo",
        &[
            inventory("/repo", &["pnpm-workspace.yaml"]),
            inventory("/repo/apps/docs", &["package.json"]),
        ],
    );
    assert_eq!(
        chosen(decide_workspace("/repo", &scan)),
        [
            ("/repo".to_string(), ProjectType::Generic),
            ("/repo/apps/docs".to_string(), ProjectType::Astro)
        ]
    );
}

#[test]
fn a_configured_root_still_offers_another_configured_nested_project() {
    let scan = scan_workspace(
        "/repo",
        &[
            inventory("/repo", &["package.json", "pnpm-workspace.yaml"]),
            inventory("/repo/apps/docs", &["package.json"]),
        ],
    );
    assert_eq!(
        chosen(decide_workspace("/repo", &scan)),
        [
            ("/repo".to_string(), ProjectType::Astro),
            ("/repo/apps/docs".to_string(), ProjectType::Astro)
        ]
    );
}

#[test]
fn switchable_directories_include_the_opened_root() {
    for root_markers in [&["pnpm-workspace.yaml"][..], &["package.json"][..]] {
        let scan = scan_workspace(
            "/repo",
            &[
                inventory("/repo", root_markers),
                inventory("/repo/apps/docs", &["package.json"]),
            ],
        );
        let dirs: Vec<String> = workspace_projects("/repo", &scan)
            .into_iter()
            .map(|project| project.dir)
            .collect();
        assert_eq!(dirs, ["/repo", "/repo/apps/docs"]);
    }
}

#[test]
fn workspace_classification_uses_the_canonical_posto_parser() {
    let scan = scan_workspace(
        "/repo",
        &[inventory(
            "/repo",
            &[".posto/index.json", "astro.config.mjs"],
        )],
    );
    assert_eq!(scan.root.kind, ProjectType::Hugo);
    assert_eq!(scan.root.signals, ["overridden via .posto"]);
}

#[test]
fn a_hugo_sites_themes_and_config_folders_are_not_projects() {
    let scan = scan_workspace(
        "/repo",
        &[
            inventory("/repo", &["config/_default/hugo.toml"]),
            inventory("/repo/config/_default", &["hugo.toml"]),
            inventory("/repo/config/production", &["hugo.toml"]),
            inventory("/repo/themes/plain", &["hugo.toml"]),
            inventory("/repo/themes/plain/exampleSite", &["hugo.toml"]),
            inventory("/repo/docs", &["astro.config.mjs"]),
        ],
    );
    let candidates: Vec<&str> = scan.candidates.iter().map(|item| &*item.dir).collect();
    assert_eq!(candidates, ["/repo/docs"]);
}

#[test]
fn only_markers_near_the_top_and_outside_installed_packages_count() {
    let counts = |path: &str| is_project_marker("/repo", path);
    for path in [
        "/repo/hugo.yml",
        "/repo/apps/new-site/astro.config.mjs",
        "/repo/packages/site/.posto/index.json",
        "/repo/a/b/c/config/_default",
    ] {
        assert!(counts(path), "{path}");
    }
    for path in [
        "/repo/a/b/c/d/astro.config.mjs",
        "/repo/node_modules/theme/astro.config.mjs",
        "/repo/my-hugo.yml",
        "/repository/hugo.yml",
        "/repo",
    ] {
        assert!(!counts(path), "{path}");
    }
}

#[test]
fn a_directly_opened_project_has_no_picker_without_nested_projects() {
    let scan = scan_workspace(
        "/repo/apps/docs",
        &[inventory("/repo/apps/docs", &["package.json"])],
    );
    assert_eq!(
        decide_workspace("/repo/apps/docs", &scan),
        WorkspaceDecision::Open {
            work_dir: "/repo/apps/docs".into(),
            automatic: false
        }
    );
}

#[test]
fn a_workspace_manifest_alone_does_not_create_a_project_picker() {
    let scan = scan_workspace("/repo", &[inventory("/repo", &["pnpm-workspace.yaml"])]);
    assert_eq!(
        decide_workspace("/repo", &scan),
        WorkspaceDecision::Open {
            work_dir: "/repo".into(),
            automatic: false
        }
    );
}

#[test]
fn workspace_manifests_never_invalidate_a_single_project_session() {
    assert!(!workspace_layout_changed(
        "/repo",
        "/repo",
        &["/repo/package.json"]
    ));
    assert!(workspace_layout_changed(
        "/repo",
        "/repo/apps/site",
        &["/repo/pnpm-workspace.yaml"]
    ));
    assert!(!workspace_layout_changed(
        "/repo",
        "/repo/apps/site",
        &["/repo/apps/site/package.json"]
    ));
    assert!(workspace_layout_changed(
        "/repo",
        "/repo/apps/site",
        &["/repo/apps/new-site/astro.config.mjs"]
    ));
}
