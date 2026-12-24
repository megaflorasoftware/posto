//! Port of `packages/core/test/filename-template.test.ts`.

mod project_support;

use posto_core::pagescms::config::{
    entry_filename_pattern, generate_filename, renamed_filename, DEFAULT_FILENAME_PATTERN,
};
use posto_core::{ContentEntry, EntryType};
use project_support::field;
use serde_json::{json, Map, Value};

fn blog() -> ContentEntry {
    ContentEntry {
        name: "blog".into(),
        kind: EntryType::Collection,
        path: "src/blog".into(),
        fields: vec![field("title", "string"), field("slug", "string")],
        ..ContentEntry::default()
    }
}

fn values() -> Map<String, Value> {
    json!({ "title": "A Different Title", "slug": "custom-slug" })
        .as_object()
        .unwrap()
        .clone()
}

#[test]
fn generates_filenames_from_explicit_and_legacy_slug_tokens() {
    // An explicit fields.slug token uses the actual slug field.
    assert_eq!(
        generate_filename("{fields.slug}.mdx", &blog(), &values(), None),
        "custom-slug.mdx"
    );
    // The legacy bare slug token remains an alias for the primary field.
    assert_eq!(
        generate_filename("{slug}.mdx", &blog(), &values(), None),
        "a-different-title.mdx"
    );
}

#[test]
fn produces_a_rename_target_when_the_slug_changes() {
    assert_eq!(
        renamed_filename(
            "{fields.slug}.mdx",
            &blog(),
            &values(),
            "a-different-title.mdx"
        )
        .as_deref(),
        Some("custom-slug.mdx")
    );
}

#[test]
fn filename_defaults_come_from_neutral_entry_metadata() {
    assert_eq!(entry_filename_pattern(&blog()), DEFAULT_FILENAME_PATTERN);
    let fallback = ContentEntry {
        filename_fallback: Some("{primary}.mdx".into()),
        ..blog()
    };
    assert_eq!(entry_filename_pattern(&fallback), "{primary}.mdx");
    let explicit = ContentEntry {
        filename: Some("{fields.slug}.md".into()),
        ..fallback
    };
    assert_eq!(entry_filename_pattern(&explicit), "{fields.slug}.md");
}

#[test]
fn renames_keep_the_dates_in_the_current_name() {
    let entry = blog();
    let values = values();
    assert_eq!(
        renamed_filename(
            "{year}-{month}-{day}-{primary}.md",
            &entry,
            &values,
            "2019-03-04-old-title.md"
        )
        .as_deref(),
        Some("2019-03-04-a-different-title.md")
    );
    assert_eq!(
        renamed_filename(
            "{year}-{primary}.md",
            &entry,
            &values,
            "2019-a-different-title.md"
        ),
        None
    );
}
