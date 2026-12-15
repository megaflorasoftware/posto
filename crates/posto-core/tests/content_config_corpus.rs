//! Port of `packages/core/test/content-config-corpus.test.ts`, reading the
//! same fixture files in place.

mod project_support;

use posto_core::astro::collections::{parse_loader_config, LoaderKind};
use project_support::{read_core_fixture, strings};

fn fixture(name: &str) -> String {
    read_core_fixture(&format!("fixtures/content-config/{name}.txt"))
}

#[test]
fn static_glob_collection() {
    let parsed = parse_loader_config(&fixture("basic"));
    let posts = &parsed.loaders["posts"];
    assert_eq!(posts.kind, LoaderKind::Glob);
    assert_eq!(posts.base.as_deref(), Some("./src/content/posts"));
    assert_eq!(posts.patterns, Some(strings(&["**/*.md"])));
    assert_eq!(parsed.diagnostics, vec![]);
}

#[test]
fn file_loader_collection() {
    let parsed = parse_loader_config(&fixture("file-loader"));
    let authors = &parsed.loaders["authors"];
    assert_eq!(authors.kind, LoaderKind::File);
    assert_eq!(authors.file_path.as_deref(), Some("src/data/authors.yaml"));
}

#[test]
fn multiline_globs_exclusions_references_and_custom_ids() {
    let parsed = parse_loader_config(&fixture("references"));
    let posts = &parsed.loaders["posts"];
    assert_eq!(posts.kind, LoaderKind::Glob);
    assert_eq!(posts.base.as_deref(), Some("src/posts"));
    assert_eq!(posts.patterns, Some(strings(&["**/*.md", "!drafts/**"])));
    assert_eq!(
        posts.references,
        Some(vec![("author".to_string(), "authors".to_string())])
    );
    assert_eq!(parsed.loaders["authors"].custom_ids, Some(true));
}
