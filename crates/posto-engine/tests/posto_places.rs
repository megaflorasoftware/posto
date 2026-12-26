//! What `.posto/` says of places in a site, with the files that are there.

use posto_backend::paths::PathExt as _;
use posto_backend::NativeIo;
use posto_core::project::adapter::InvalidationScope;
use posto_core::project::detect::ProjectType;
use posto_core::project::registry::project_adapter;
use posto_core::{Collection, SiteConfig};
use posto_engine::changes::affected_by;
use posto_engine::data_entries::{add_data_entry, remove_data_entry_from};
use posto_engine::file_groups::load_data_groups;
use posto_engine::schemas::Schemas;
use serde_json::{json, Value};

struct Site {
    dir: tempfile::TempDir,
    root: String,
}

impl Site {
    fn new(files: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        let site = Self {
            root: dir.path().to_text(),
            dir,
        };
        for (path, content) in files {
            site.write(path, content);
        }
        site
    }

    fn write(&self, path: &str, content: &str) {
        let path = self.dir.path().join(path);
        std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
        std::fs::write(path, content).expect("file");
    }

    fn config(&self) -> SiteConfig {
        let adapter = project_adapter(ProjectType::Generic);
        let schemas = Schemas::load(&self.root, adapter, &NativeIo, None);
        assert_eq!(schemas.error, None);
        (*schemas.config).clone()
    }

    fn problems(&self) -> Vec<String> {
        let found = self.config().diagnostics.into_iter().flatten();
        found.map(|found| found.message).collect()
    }
}

/// A site with one described data file.
fn described(path: &str, content: &str, fields: Value) -> (Site, Collection) {
    let doc = json!({ "dataFile": path, "fields": fields }).to_string();
    let site = Site::new(&[(path, content), (".posto/collections/menu.json", &doc)]);
    let collection = site.config().content.remove(0);
    (site, collection)
}

fn titles(site: &Site) -> Vec<String> {
    let groups = load_data_groups(&site.root, Some(&site.config()));
    let files = groups.into_iter().flat_map(|group| group.files);
    files.map(|file| file.title.unwrap_or_default()).collect()
}

const NAV: &str = r#"[{"label": "Home", "href": "/"}, {"label": "About", "href": "/about"}]"#;

fn nav_fields() -> Value {
    json!({ "label": { "type": "string" }, "href": { "type": "string" } })
}

#[test]
fn a_described_list_without_ids_has_all_of_its_entries() {
    for fields in [json!({}), nav_fields()] {
        let (site, menu) = described("menu.json", NAV, fields);
        assert_eq!(titles(&site), ["Home", "About"]);
        assert_eq!(site.problems(), Vec::<String>::new());

        // A new one is like the others, and gets no ID that they don't have.
        let (entry, added) = add_data_entry(NAV, &menu, None).expect("added");
        assert_eq!(entry.id, "3");
        let added: Value = serde_json::from_str(&added).expect("json");
        assert_eq!(added.as_array().map(Vec::len), Some(3));
        assert_eq!(added[2]["label"], "Untitled");
        assert_eq!(added[2].get("id"), None);
    }
}

/// TOML can't have a list at the top.
#[test]
fn the_only_list_in_a_file_has_its_entries() {
    let nav = "# Menu\n[[items]]\nlabel = \"Home\"\n\n[[items]]\nlabel = \"About\"\n";
    let (site, menu) = described("menu.toml", nav, json!({}));
    assert_eq!(titles(&site), ["Home", "About"]);
    let (entry, added) = add_data_entry(nav, &menu, None).expect("added");
    assert_eq!(entry.id, "3");
    assert!(added.starts_with(nav) && added.matches("[[items]]").count() == 3);
    assert!(!added.contains("id ="), "{added}");

    site.write("menu.toml", &added);
    let groups = load_data_groups(&site.root, Some(&site.config()));
    let removed = remove_data_entry_from(&added, &groups[0].files[2]).expect("removed");
    assert_eq!(removed.trim_end(), nav.trim_end());
}

#[test]
fn entries_with_ids_keep_going_by_those() {
    let ids = r#"[{"id": "a", "name": "A"}, {"id": "b", "name": "B"}]"#;
    let (_, menu) = described("menu.json", ids, json!({}));
    let (entry, added) = add_data_entry(ids, &menu, None).expect("added");
    assert_eq!(entry.id, "untitled");
    assert!(added.contains(r#""id": "untitled""#), "{added}");

    let slugs = r#"[{"slug": "a", "name": "A"}]"#;
    let (_, menu) = described("menu.json", slugs, json!({}));
    let (entry, added) = add_data_entry(slugs, &menu, None).expect("added");
    assert_eq!(entry.id, "untitled");
    let added: Value = serde_json::from_str(&added).expect("json");
    assert_eq!(added[1], json!({ "slug": "untitled", "name": "Untitled" }));

    let keyed = "ada:\n  name: Ada\nbob:\n  name: Bob\n";
    let (site, _) = described("menu.yml", keyed, json!({}));
    assert_eq!(titles(&site), ["Ada", "Bob"]);

    // An ID that only some have, or that two share, tells nothing apart.
    for list in [
        r#"[{"id": "a", "name": "A"}, {"name": "B"}]"#,
        r#"[{"id": "a", "name": "A"}, {"id": "a", "name": "B"}]"#,
    ] {
        let (site, _) = described("menu.json", list, json!({}));
        assert_eq!(titles(&site), ["A", "B"]);
    }
}

#[test]
fn an_empty_list_goes_by_the_fields_it_is_to_have() {
    let first = |fields: Value| {
        let (_, menu) = described("menu.json", "[]", fields);
        let (_, added) = add_data_entry("[]", &menu, None).expect("added");
        serde_json::from_str::<Value>(&added).expect("json")
    };
    assert_eq!(first(nav_fields())[0].get("id"), None);
    let with_id = json!({ "id": { "type": "string" }, "name": { "type": "string" } });
    assert_eq!(first(with_id)[0]["id"], "untitled");
}

#[test]
fn a_file_without_entries_gets_none_that_are_made_up() {
    for content in [
        r#"{"main": [{"a": 1}], "footer": [{"a": 2}]}"#,
        r#"{"title": "Site"}"#,
        r#"["a", "b"]"#,
    ] {
        let (site, menu) = described("menu.json", content, json!({}));
        let problems = site.problems();
        assert_eq!(problems.len(), 1, "{content}: {problems:?}");
        assert!(problems[0].contains("dataFile names menu.json, which has no list or map"));
        assert!(add_data_entry(content, &menu, None).is_err(), "{content}");
    }
}

#[test]
fn the_file_can_change_how_its_entries_are_told_apart() {
    let (site, _) = described("menu.json", NAV, json!({}));
    let config = site.config();
    let changed = [format!("{}/menu.json", site.root)];
    let adapter = project_adapter(ProjectType::Generic);
    let affected = affected_by(&site.root, adapter, &config, &changed);
    assert!(affected.contains(&InvalidationScope::DerivedConfig));
    site.write("menu.json", r#"[{"id": "a", "label": "A"}]"#);
    let data_file = site.config().content.remove(0).data_file;
    assert_eq!(data_file.expect("data file").positional, None);
}

#[test]
fn places_that_are_not_there_are_reported() {
    let site = Site::new(&[
        (".posto/collections/a.json", r#"{"path": "content/post"}"#),
        (
            ".posto/collections/b.json",
            r#"{"dataFile": "data/b.json"}"#,
        ),
        (
            ".posto/collections/c.json",
            r#"{"file": "content/_index.md"}"#,
        ),
        (".posto/collections/d.json", r#"{"path": "content/posts"}"#),
        (
            ".posto/collections/e.json",
            r#"{"dataFile": "data/e.json"}"#,
        ),
        (".posto/collections/f.json", r#"{"path": "."}"#),
        ("content/posts/one.md", "One\n"),
        ("data/e.json", "[{"),
    ]);
    let problems = site.problems();
    let expected = [
        ".posto/collections/a.json: path names content/post, and the site has no such folder",
        ".posto/collections/b.json: dataFile names data/b.json, and the site has no such file",
        ".posto/collections/c.json: file names content/_index.md, and the site has no such file",
        ".posto/collections/e.json: dataFile names data/e.json, which has a mistake in it: ",
    ];
    assert_eq!(problems.len(), expected.len(), "{problems:?}");
    for (problem, expected) in problems.iter().zip(expected) {
        assert!(problem.starts_with(expected), "{problem}");
    }

    // Once it's there, that's looked at again.
    let config = site.config();
    site.write("content/_index.md", "Home\n");
    let added = [format!("{}/content/_index.md", site.root)];
    let adapter = project_adapter(ProjectType::Generic);
    let affected = affected_by(&site.root, adapter, &config, &added);
    assert!(affected.contains(&InvalidationScope::DerivedConfig));
    assert_eq!(site.problems().len(), 3);
}

#[test]
fn collections_for_the_same_files_are_reported() {
    let problems = |a: &str, b: &str| {
        let site = Site::new(&[
            (".posto/collections/a.json", a),
            (".posto/collections/b.json", b),
            ("posts/one.md", "One\n"),
            ("posts/en/two.md", "Two\n"),
            ("data.json", r#"{"title": "Site"}"#),
        ]);
        site.problems()
    };
    let whole = r#"{"path": "posts"}"#;
    let found = problems(whole, whole);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with(
        ".posto/collections/b.json: path has the same files as the collection \"a\", and neither"
    ));
    let site = r#"{"file": "data.json"}"#;
    let found = problems(site, site);
    assert!(found[0].contains("b.json: file names the same file as the collection \"a\""));

    // These only meet in a file that's there.
    let found = problems(
        r#"{"path": "posts", "include": ["*/two.md"]}"#,
        r#"{"path": "posts", "include": ["en/*.md"], "exclude": ["en/untitled.*"]}"#,
    );
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("such as posts/en/two.md"), "{found:?}");

    for (a, b) in [
        (whole, r#"{"path": "posts", "include": ["en/**/*.md"]}"#),
        (whole, r#"{"path": "posts/en"}"#),
        (whole, r#"{"path": "posts", "include": ["**/*.md"]}"#),
        (
            r#"{"path": "posts", "include": ["en/**/*.md"]}"#,
            r#"{"path": "posts", "include": ["fr/**/*.md"]}"#,
        ),
        (r#"{"path": "."}"#, r#"{"path": "posts"}"#),
    ] {
        assert_eq!(problems(a, b), Vec::<String>::new(), "{a} {b}");
    }
}
