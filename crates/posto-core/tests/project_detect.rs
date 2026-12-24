//! Port of `packages/core/test/project-detect.test.ts`.

mod project_support;

use posto_core::project::detect::{detect_project, project_info_from_markers, ProjectType};
use project_support::MemoryIo;

fn detect(files: &[(&str, &str)]) -> posto_core::project::detect::ProjectInfo {
    detect_project("/site", &MemoryIo::new(files.iter().copied())).unwrap()
}

#[test]
fn detects_frameworks_in_precedence_order() {
    let info = detect(&[
        (
            "/site/package.json",
            r#"{"dependencies":{"astro":"5","@11ty/eleventy":"3"}}"#,
        ),
        ("/site/eleventy.config.js", ""),
    ]);
    assert_eq!(info.kind, ProjectType::Astro);
    assert_eq!(info.signals, ["astro dependency"]);
}

#[test]
fn detects_reserved_hugo_projects() {
    let info = detect(&[("/site/config.toml", ""), ("/site/content/post.md", "")]);
    assert_eq!(info.kind, ProjectType::Hugo);
    assert!(info
        .diagnostic
        .unwrap()
        .contains("recognized but not implemented"));
}

#[test]
fn detects_eleventy_from_its_config_or_dependency() {
    let info = detect(&[("/site/eleventy.config.mjs", "export default {}")]);
    assert_eq!(
        (info.kind, info.signals),
        (
            ProjectType::Eleventy,
            vec!["eleventy.config.mjs".to_string()]
        )
    );
    let info = detect(&[(
        "/site/package.json",
        r#"{"devDependencies":{"@11ty/eleventy":"3"}}"#,
    )]);
    assert_eq!(
        (info.kind, info.signals),
        (
            ProjectType::Eleventy,
            vec!["@11ty/eleventy dependency".to_string()]
        )
    );
}

#[test]
fn tracks_overlays_on_generic_projects() {
    let info = detect(&[
        ("/site/.pages.yml", "content: []"),
        ("/site/.posto/index.json", "{}"),
    ]);
    assert_eq!(
        (info.kind, info.has_pages_yml, info.has_posto_dir),
        (ProjectType::Generic, true, true)
    );
}

#[test]
fn tracks_posto_collection_overlays_without_an_index() {
    let info = detect(&[(
        "/site/.posto/collections/posts.json",
        r#"{"displayName":"Posts"}"#,
    )]);
    assert_eq!(
        (info.kind, info.has_posto_dir),
        (ProjectType::Generic, true)
    );
    assert!(project_info_from_markers(&[".posto"]).has_posto_dir);
}

#[test]
fn posto_can_override_detection_to_any_registered_project_type() {
    let info = detect(&[
        ("/site/astro.config.mjs", ""),
        ("/site/.posto/index.json", r#"{"project":"hugo"}"#),
    ]);
    assert_eq!(info.kind, ProjectType::Hugo);
    assert_eq!(info.signals, ["overridden via .posto"]);
    assert_eq!(
        info.diagnostic.as_deref(),
        Some("project type 'hugo' is recognized but not implemented by this version; using generic behavior")
    );
}

#[test]
fn unknown_posto_overrides_degrade_to_generic() {
    let info = detect(&[("/site/.posto/index.json", r#"{"project":"jekyll"}"#)]);
    assert_eq!(info.kind, ProjectType::Generic);
    assert_eq!(
        info.diagnostic.as_deref(),
        Some("project type 'jekyll' is not supported by this version; treating as generic")
    );
}

type Files<'a> = &'a [(&'a str, &'a str)];

#[test]
fn io_and_inventory_detection_agree() {
    let fixtures: [(&str, Files, &[&str]); 5] = [
        (
            "posto override wins",
            &[
                ("/site/.posto/index.json", r#"{"project":"hugo"}"#),
                ("/site/astro.config.mjs", ""),
            ],
            &[".posto/index.json", "project:hugo", "astro.config.mjs"],
        ),
        (
            "astro wins over eleventy",
            &[
                ("/site/package.json", r#"{"dependencies":{"astro":"5"}}"#),
                ("/site/eleventy.config.js", ""),
            ],
            &["dependency:astro", "eleventy.config.js"],
        ),
        (
            "eleventy dependency",
            &[(
                "/site/package.json",
                r#"{"devDependencies":{"@11ty/eleventy":"3"}}"#,
            )],
            &["dependency:@11ty/eleventy"],
        ),
        (
            "reserved hugo layout",
            &[("/site/config.toml", ""), ("/site/content/post.md", "")],
            &["config.toml", "content"],
        ),
        (
            "generic overlays",
            &[
                ("/site/.pages.yml", "content: []"),
                ("/site/.posto/index.json", "{}"),
            ],
            &[".pages.yml", ".posto/index.json"],
        ),
    ];
    for (name, files, markers) in fixtures {
        assert_eq!(detect(files), project_info_from_markers(markers), "{name}");
    }
}
