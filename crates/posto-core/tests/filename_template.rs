//! Port of `packages/core/test/filename-template.test.ts`.

mod project_support;

use posto_core::schema::filename::{
    entry_filename_pattern, generate_filename, renamed_filename, DEFAULT_FILENAME_PATTERN,
};
use posto_core::{Collection, EntryType};
use project_support::field;
use serde_json::{json, Map, Value};

fn blog() -> Collection {
    Collection {
        name: "blog".into(),
        kind: EntryType::Collection,
        path: "src/blog".into(),
        fields: vec![field("title", "string"), field("slug", "string")],
        ..Collection::default()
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
    let fallback = Collection {
        filename_fallback: Some("{primary}.mdx".into()),
        ..blog()
    };
    assert_eq!(entry_filename_pattern(&fallback), "{primary}.mdx");
    let explicit = Collection {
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

#[test]
fn renames_keep_index_files_and_languages() {
    let renamed = |pattern: &str, name: &str, title: &str| {
        let values = json!({ "title": title, "lang": "de" });
        renamed_filename(pattern, &blog(), values.as_object().unwrap(), name)
    };
    let template = "{fields.title|slug}.md";
    for name in ["index.md", "index.fr.md", "_index.md", "_index.pt-br.md"] {
        assert_eq!(renamed(template, name, "New"), None, "{name}");
    }
    for (name, expected) in [
        ("first.fr.md", "new.fr.md"),
        ("first.free.fr.md", "new.fr.md"),
        ("first.zh-hans.md", "new.zh-hans.md"),
        // Not languages.
        ("indexes.md", "new.md"),
        ("node.js.md", "new.md"),
        ("first.old.md", "new.md"),
    ] {
        assert_eq!(renamed(template, name, "New").as_deref(), Some(expected));
    }
    assert_eq!(renamed(template, "new.fr.md", "New"), None);
    // A dated name keeps its date, and a template can name the language.
    assert_eq!(
        renamed(
            "{year}-{month}-{day}-{primary}.md",
            "2020-01-02-old.fr.md",
            "New"
        )
        .as_deref(),
        Some("2020-01-02-new.fr.md")
    );
    assert_eq!(
        renamed("{fields.title|slug}.{fields.lang}.md", "old.fr.md", "New").as_deref(),
        Some("new.de.md")
    );
}
