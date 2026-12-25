//! Which framework a folder belongs to.

mod project_support;

use posto_core::project::detect::{detect_project, project_info_from_markers, ProjectType};
use project_support::MemoryIo;

fn detect(files: &[(&str, &str)]) -> posto_core::project::detect::ProjectInfo {
    detect_project("/site", &MemoryIo::new(files.iter().copied())).unwrap()
}

const BOTH: &str = r#"{"dependencies":{"astro":"5","@11ty/eleventy":"3"}}"#;

#[test]
fn a_config_file_says_more_than_a_dependency_or_leftovers() {
    let kind = |files: Files| detect(files).kind;
    let info = detect(&[
        ("/site/package.json", BOTH),
        ("/site/eleventy.config.js", ""),
    ]);
    assert_eq!(info.kind, ProjectType::Eleventy);
    assert_eq!(
        info.signals,
        ["eleventy.config.js", "@11ty/eleventy dependency"]
    );
    assert_eq!(kind(&[("/site/package.json", BOTH)]), ProjectType::Astro);
    let files = &[
        ("/site/astro.config.mjs", ""),
        ("/site/eleventy.config.js", ""),
        ("/site/hugo.toml", ""),
    ];
    assert_eq!(kind(files), ProjectType::Astro);
    // Left behind by a site that was moved to another framework.
    let files = &[("/site/.astro/types.d.ts", ""), ("/site/_config.yml", "")];
    assert_eq!(kind(files), ProjectType::Jekyll);
    let files = &[("/site/.astro/types.d.ts", "")];
    assert_eq!(kind(files), ProjectType::Astro);
}

#[test]
fn detects_every_place_hugo_reads_its_config() {
    for config in [
        "hugo.toml",
        "hugo.yaml",
        "hugo.yml",
        "hugo.json",
        "config/_default/hugo.toml",
        "config/_default/params.yaml",
    ] {
        let info = detect(&[(&format!("/site/{config}"), "")]);
        assert_eq!(info.kind, ProjectType::Hugo, "{config}");
        assert!(info.diagnostic.unwrap().contains("Hugo"));
    }
    for config in ["config.toml", "config.yaml", "config.yml", "config.json"] {
        let config = format!("/site/{config}");
        let info = detect(&[(&config, ""), ("/site/content/post.md", "")]);
        assert_eq!(info.kind, ProjectType::Hugo, "{config}");
        assert_eq!(detect(&[(&config, "")]).kind, ProjectType::Generic);
    }
}

#[test]
fn other_generators_with_the_same_config_name_are_generic() {
    let zola = [
        ("/site/config.toml", "base_url = \"https://example.org\""),
        ("/site/content/post.md", ""),
    ];
    assert_eq!(detect(&zola).kind, ProjectType::Generic);
    let hexo = [
        ("/site/_config.yml", "title: Hexo"),
        ("/site/package.json", r#"{"dependencies":{"hexo":"8"}}"#),
    ];
    assert_eq!(detect(&hexo).kind, ProjectType::Generic);
}

#[test]
fn detects_jekyll() {
    let info = detect(&[("/site/_config.yml", "title: Site")]);
    assert_eq!(info.kind, ProjectType::Jekyll);
    assert!(info.diagnostic.unwrap().contains("Jekyll"));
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
        Some(
            "Posto doesn't fully support Hugo yet. Fields come from each file's own values, \
             and the preview doesn't follow the open file."
        )
    );
}

#[test]
fn unknown_posto_overrides_degrade_to_generic() {
    let info = detect(&[("/site/.posto/index.json", r#"{"project":"gatsby"}"#)]);
    assert_eq!(info.kind, ProjectType::Generic);
    assert_eq!(
        info.diagnostic.as_deref(),
        Some(
            "Posto doesn't know the project type \"gatsby\" from .posto/index.json, \
             so it treats this site as a generic one."
        )
    );
    let info = detect(&[("/site/.posto/index.json", r#"{"project":"jekyll"}"#)]);
    assert_eq!(info.kind, ProjectType::Jekyll);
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
            "a config file wins over a dependency",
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
            "hugo layout",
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
