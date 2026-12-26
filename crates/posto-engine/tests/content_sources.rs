//! What the apps do with a site that has a content library: see
//! `posto-core/tests/content_sources.rs`.

#[path = "../../posto-core/tests/support/notes_source.rs"]
mod notes_source;

use notes_source::NOTES;
use posto_backend::paths::PathExt as _;
use posto_backend::NativeIo;
use posto_core::project::detect::ProjectType;
use posto_core::project::registry::project_adapter;
use posto_core::project::routes::{RouteIndex, SiteFiles};
use posto_core::project::Project;
use posto_core::schema::matching::match_entry;
use posto_core::Field;
use posto_engine::changes::affected_by;
use posto_engine::file_actions::{rename_open_filename, FilenameRename};
use posto_engine::file_groups::load_physical_groups;
use posto_engine::form::FormContext;
use posto_engine::page_links::{plan_link_updates, LinkedSite};
use posto_engine::reference_entry::create_reference_entry;
use posto_engine::schemas::Schemas;
use serde_json::json;

struct Site {
    dir: tempfile::TempDir,
    root: String,
}

impl Site {
    fn new(files: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        for (path, text) in files {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
            std::fs::write(path, text).expect("written");
        }
        let root = dir.path().to_text();
        Self { dir, root }
    }

    fn at(&self, path: &str) -> String {
        format!("{}/{path}", self.root)
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.dir.path().join(path)).expect("file")
    }
}

fn with_notes(kind: ProjectType) -> Project {
    Project::new(project_adapter(kind), [&NOTES as _])
}

const JEKYLL: [(&str, &str); 4] = [
    ("_config.yml", "title: Site\n"),
    ("_posts/2024-01-02-a.md", "---\ntitle: A\n---\n"),
    (
        "notes.config",
        "posts _notes/posts posts\ntags _notes/tags posts\n",
    ),
    ("_notes/posts/1.md", "---\ntitle: One\n---\n"),
];

#[test]
fn posto_settings_are_for_the_name_in_the_config() {
    let more = [
        (
            ".posto/index.json",
            r#"{"collections": {"order": ["notes-posts", "posts"]}}"#,
        ),
        (
            ".posto/collections/notes-posts.json",
            r#"{"displayName": "Notes"}"#,
        ),
        (
            ".posto/collections/posts.json",
            r#"{"displayName": "Journal"}"#,
        ),
        (".posto/collections/gone.json", r#"{"displayName": "?"}"#),
    ];
    let site = Site::new(&[&JEKYLL[..], &more].concat());
    let project = with_notes(ProjectType::Jekyll);
    let schemas = Schemas::load(&site.root, &project, &NativeIo, None);
    let entry = |name: &str| {
        let mut content = schemas.config.content.iter();
        content.find(|entry| entry.name == name).expect(name)
    };
    assert_eq!(entry("notes-posts").label.as_deref(), Some("Notes"));
    assert_eq!(entry("posts").label.as_deref(), Some("Journal"));
    assert!(entry("notes-posts").order < entry("posts").order);
    let found = schemas.config.diagnostics.iter().flatten();
    let unknown: Vec<_> = found
        .filter(|found| found.code != "test")
        .filter_map(|found| found.collection.as_deref())
        .collect();
    assert_eq!(unknown, ["gone"]);
    // Both are read anew only when something says so.
    let changed = [site.at("notes.config")];
    let scopes = affected_by(&site.root, &project, &schemas.config, &changed);
    assert_eq!(format!("{scopes:?}"), "[DerivedConfig]");
}

/// `.posto/` can add to a library's site, whose framework has no content.
#[test]
fn a_collection_of_posto_is_nobodys() {
    let site = Site::new(&[
        ("notes.config", "posts _notes/posts posts\n"),
        ("docs/a.md", "a"),
        (".posto/collections/docs.json", r#"{"path": "docs"}"#),
    ]);
    let project = with_notes(ProjectType::Next);
    let config = Schemas::load(&site.root, &project, &NativeIo, None).config;
    let docs = match_entry(&config, &site.root, &site.at("docs/a.md")).expect("docs");
    assert!(project.entry_ids(&site.root, &config, docs).is_none());
    let renamed = project.entry_name((&site.root, &config), &site.at("docs/a.md"), "b.md");
    assert_eq!(renamed, "b.md");
}

#[test]
fn entries_are_made_named_and_referred_to_by_their_source() {
    let code = r#"note("posts", "posts:1"); note("posts", "posts:2");"#;
    let tag = "---\ntitle: T\nrelated: posts:1\n---\n";
    let more = [("src/page.ts", code), ("_notes/tags/t.md", tag)];
    let site = Site::new(&[&JEKYLL[..], &more].concat());
    let project = with_notes(ProjectType::Jekyll);
    let config = Schemas::load(&site.root, &project, &NativeIo, None).config;
    let entry = |name: &str| {
        let mut content = config.content.iter();
        content.find(|entry| entry.name == name).expect(name)
    };
    let context = FormContext {
        config: &config,
        root: &site.root,
        groups: &[],
        project: &project,
        developer_mode: false,
        choices: None,
    };
    let related: &Field = &entry("tags").fields[1];
    let values = json!({"title": "Two", "key": "own"});
    let values = values.as_object().expect("values");
    let made = create_reference_entry(entry("notes-posts"), related, values, &context);
    assert_eq!(made.expect("made").value, "posts:own");
    // What its source starts it with, and names it.
    let text = site.read("_notes/posts/two.note.md");
    assert!(text.contains("kind: note"), "{text}");

    let groups = load_physical_groups(&site.root, &config).expect("groups");
    let from = site.at("_notes/posts/1.md");
    let rename = rename_open_filename(&site.root, Some(&from), "9.md", &config, &groups, &project);
    let to = site.at("_notes/posts/1.9.md");
    let expected = FilenameRename::Rename {
        from: from.clone(),
        to,
    };
    assert_eq!(rename, expected);

    let to = site.at("_notes/posts/7.md");
    let routes = project.file_routes(&SiteFiles {
        root: &site.root,
        config: &config,
        groups: &groups,
        io: &NativeIo,
    });
    let linked = LinkedSite {
        root: &site.root,
        config: &config,
        project: &project,
        groups: &groups,
        routes: &RouteIndex::new(routes, &[]),
        io: &NativeIo,
    };
    let plan = plan_link_updates(&linked, &[(from.clone(), to.clone())]);
    std::fs::rename(&from, &to).expect("renamed");
    assert_eq!(plan.apply(&site.root).expect("applied"), [""; 0]);
    let code = site.read("src/page.ts");
    assert_eq!(
        code,
        r#"note("posts", "posts:7"); note("posts", "posts:2");"#
    );
    assert_eq!(
        site.read("_notes/tags/t.md"),
        tag.replace("posts:1", "\"posts:7\"")
    );
}
