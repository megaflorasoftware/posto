//! Port of `packages/core/test/filename-template.test.ts`.

mod project_support;

use posto_core::schema::filename::{
    entry_filename_pattern, expand_field_template, generate_filename, new_entry_values,
    renamed_filename, DEFAULT_FILENAME_PATTERN,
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

/// The entry's values with today's date as `today`.
fn starting(fields: Value) -> Value {
    let entry = Collection {
        fields: serde_json::from_value(fields).unwrap(),
        ..blog()
    };
    let today = generate_filename("{year}-{month}-{day}", &entry, &Map::new(), None);
    let values = new_entry_values(DEFAULT_FILENAME_PATTERN, &entry);
    let text = serde_json::to_string(&values).unwrap();
    serde_json::from_str(&text.replace(&today, "today")).unwrap()
}

#[test]
fn only_a_text_field_is_untitled() {
    // As the sidebar shows it, whatever comes first.
    assert_eq!(
        starting(json!([
            {"name": "draft", "type": "boolean"},
            {"name": "role", "type": "string"},
            {"name": "name", "type": "string"},
        ])),
        json!({ "name": "Untitled" })
    );
    // Without a title or name, the text its filename comes from.
    assert_eq!(
        starting(json!([
            {"name": "cover", "type": "image", "required": true},
            {"name": "heading", "type": "string"},
        ])),
        json!({ "heading": "Untitled" })
    );
    for kind in ["number", "select", "boolean", "image", "reference"] {
        let fields = json!([{"name": "first", "type": kind}]);
        assert_eq!(starting(fields), json!({}), "{kind}");
    }
    let list = json!([{"name": "title", "type": "string", "list": true}]);
    assert_eq!(starting(list), json!({}));
    // A title that can't be "Untitled" is for the user to give.
    let short =
        json!([{"name": "title", "type": "string", "required": true, "options": {"maxlength": 5}}]);
    assert_eq!(starting(short), json!({ "title": "" }));
}

#[test]
fn dates_a_new_entry_needs_are_today() {
    assert_eq!(
        starting(json!([
            {"name": "title", "type": "string"},
            {"name": "date", "type": "date", "required": true},
            {"name": "updated", "type": "date"},
        ])),
        json!({ "title": "Untitled", "date": "today" })
    );
    let timed = json!([{"name": "at", "type": "date", "required": true, "options": {"time": true, "quoted": true}}]);
    let at = starting(timed)["at"].as_str().unwrap().to_string();
    assert!(at.ends_with('Z') && at.contains('T'), "{at}");
}

#[test]
fn a_filename_never_has_a_hole_where_the_title_goes() {
    let entry = blog();
    let name = generate_filename("{primary}.md", &entry, &Map::new(), None);
    assert_eq!(name, "untitled.md");
}

#[test]
fn renames_keep_index_files_and_languages() {
    let renamed = |pattern: &str, name: &str, title: &str| {
        let values = json!({ "title": title, "lang": "de" });
        renamed_filename(pattern, &blog(), values.as_object().unwrap(), name)
    };
    let template = "{fields.title|slug}.md";
    for name in ["index.md", "index.fr.md", "index.pt-br.md"] {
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

/// Only new files get the template's extension.
#[test]
fn renaming_keeps_what_kind_of_file_it_is() {
    let values = values();
    for (current, expected) in [
        ("old.mdx", "custom-slug.mdx"),
        ("old.html", "custom-slug.html"),
        ("old.njk", "custom-slug.njk"),
        ("old.md", "custom-slug.md"),
        ("old.fr.mdx", "custom-slug.fr.mdx"),
        ("old", "custom-slug"),
    ] {
        for pattern in ["{fields.slug}.md", "{fields.slug}"] {
            let renamed = renamed_filename(pattern, &blog(), &values, current);
            assert_eq!(renamed.as_deref(), Some(expected), "{pattern} {current}");
        }
    }
    let kept = renamed_filename("{fields.slug}.md", &blog(), &values, "custom-slug.mdx");
    assert_eq!(kept, None);
}

/// As in `packages/core/test/filename-template.test.ts`.
#[test]
fn filters_make_something_else_of_a_value() {
    let entry = Collection {
        fields: vec![field("title", "string"), field("date", "date")],
        ..Collection::default()
    };
    let values =
        json!({ "title": "2. Hello World", "date": "2024-5-01T10:00:00Z", "slug": "日本" });
    let values = values.as_object().unwrap();
    let name = |template: &str| generate_filename(template, &entry, values, None);
    let dated = "{fields.date|year}-{fields.date|month}-{fields.title|unnumbered|slug}.md";
    assert_eq!(name(dated), "2024-05-hello-world.md");
    assert_eq!(
        expand_field_template(dated, values).as_deref(),
        Some("2024-05-hello-world.md")
    );
    assert_eq!(name("{primary|unnumbered}.md"), "hello-world.md");
    // The title isn't a date.
    assert_eq!(name("{fields.title|year}.md"), ".md");
    assert_eq!(expand_field_template("{title|year}", values), None);
    assert_eq!(
        renamed_filename("{fields.title|year}.md", &entry, values, "a.md"),
        None
    );
    assert_eq!(
        renamed_filename(dated, &entry, values, "2024-05-old.md").as_deref(),
        Some("2024-05-hello-world.md")
    );
    // What a filter leaves nothing of, and what isn't one, stay what they were.
    assert_eq!(
        expand_field_template("a{slug|slug}", values).as_deref(),
        Some("a")
    );
    assert_eq!(name("{title|upper}.md"), "{title|upper}.md");
}
