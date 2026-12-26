//! Sites whose content is a library's, beside a framework that has its own or
//! none.

#[path = "support/notes_source.rs"]
mod notes_source;
mod project_support;

use notes_source::NOTES;
use posto_core::project::adapter::{invalidation_scopes_for_paths, InvalidationScope};
use posto_core::project::detect::ProjectType;
use posto_core::project::folders::watch_ignores;
use posto_core::project::nuxt_content::MDC;
use posto_core::project::registry::project_adapter;
use posto_core::project::routes::SiteFiles;
use posto_core::project::{Derived, Project, ProjectComponents, SiteView};
use posto_core::{FileEntry, FileGroup, SiteConfig};
use project_support::MemoryIo;

const CONFIG: (&str, &str) = (
    "/site/notes.config",
    "posts notes/posts posts\ntags notes/tags posts",
);
/// Has a collection `posts` too.
const JEKYLL: [(&str, &str); 3] = [
    ("/site/_config.yml", "title: Site"),
    ("/site/_posts/2024-01-02-a.md", "---\ntitle: A\n---\n"),
    CONFIG,
];

fn with_notes(kind: ProjectType) -> Project {
    Project::new(project_adapter(kind), [&NOTES as _])
}

fn derived(project: &Project, io: &MemoryIo) -> Derived {
    let mut errors = Vec::new();
    let derived = project.derive("/site", io, None, &mut errors);
    assert_eq!(errors, [""; 0]);
    derived
}

fn names(config: &SiteConfig) -> Vec<&str> {
    let content = config.content.iter();
    content.map(|entry| entry.name.as_str()).collect()
}

#[test]
fn a_library_gives_a_framework_without_content_its_collections() {
    let io = MemoryIo::new([CONFIG]);
    for kind in [ProjectType::Next, ProjectType::Generic] {
        let project = with_notes(kind);
        assert_eq!(project.source_names().collect::<Vec<_>>(), ["notes"]);
        let config = derived(&project, &io).config.unwrap();
        assert_eq!(names(&config), ["posts", "tags"]);
        assert_eq!(config.sources["posts"].source, "notes");
        assert_eq!(config.sources["posts"].name, None);
    }
}

#[test]
fn the_second_collection_of_a_name_gets_its_source_in_front() {
    let io = MemoryIo::new(JEKYLL);
    let project = with_notes(ProjectType::Jekyll);
    let config = derived(&project, &io).config.unwrap();
    assert!(names(&config).ends_with(&["notes-posts", "tags"]));
    assert_eq!(config.own_name("notes-posts"), "posts");
    assert_eq!(config.own_name("tags"), "tags");
    // The library means its own by `posts`, wherever it says that.
    let entry = |name: &str| config.content.iter().find(|entry| entry.name == name);
    for name in ["notes-posts", "tags"] {
        let related = &entry(name).unwrap().fields[1].options;
        assert_eq!(related.collection.as_deref(), Some("notes-posts"));
    }
    assert!(entry("posts").unwrap().path == "_posts" && !config.sources.contains_key("posts"));
    let found = config.diagnostics.iter().flatten();
    let found: Vec<_> = found.map(|found| found.message.as_str()).collect();
    assert_eq!(
        found,
        [
            "Write .posto/collections/notes-posts.json.",
            "Write .posto/collections/tags.json."
        ]
    );
    // The site's code has the name that the library knows.
    let code = r#"note("posts", "posts:1") note("tags", "x")"#;
    let calls = project.entry_calls(&config, code).into_iter();
    let calls: Vec<_> = calls.map(|(name, id)| (name, &code[id])).collect();
    assert_eq!(
        calls,
        [("notes-posts".into(), "posts:1"), ("tags".into(), "x")]
    );
}

#[test]
fn a_file_is_up_to_the_source_that_has_its_collection() {
    let io = MemoryIo::new(JEKYLL);
    let project = with_notes(ProjectType::Jekyll);
    let config = derived(&project, &io).config.unwrap();
    let view = SiteView {
        root: "/site",
        config: &config,
        io: &io,
    };
    let syntax = |project: &Project, path: &str| {
        project.body_syntax(&view, path, &ProjectComponents::default())
    };
    let note = syntax(&project, "/site/notes/posts/1.md");
    assert!(note.unknown == Some(&MDC) && !note.templates.tags);
    // Jekyll's own, and what's in no collection.
    for path in ["/site/_posts/2024-01-02-a.md", "/site/LICENSE.md"] {
        let own = syntax(&project, path);
        assert!(own.unknown.is_none() && own.templates.tags, "{path}");
    }
    // Without a framework that has content, nobody knows, and what the library
    // has is kept as well.
    let next = with_notes(ProjectType::Next);
    let other = syntax(&next, "/site/README.md");
    assert!(other.unknown == Some(&MDC) && other.templates.comments);
    let plain = MemoryIo::new([("/site/plain", "")]);
    let view = SiteView { io: &plain, ..view };
    let syntax = next.body_syntax(
        &view,
        "/site/notes/posts/1.md",
        &ProjectComponents::default(),
    );
    assert!(syntax.unknown.is_none());

    let name = |path: &str| project.entry_name(("/site", &config), path, "b.md");
    assert_eq!(name("/site/notes/tags/a.md"), "1.b.md");
    assert_eq!(name("/site/_posts/2024-01-02-a.md"), "2024-01-02-b.md");
}

#[test]
fn ids_are_up_to_the_source_of_the_collection() {
    let io = MemoryIo::new(JEKYLL);
    let project = with_notes(ProjectType::Jekyll);
    let config = derived(&project, &io).config.unwrap();
    let ids = |name: &str| {
        let entry = config.content.iter().find(|entry| entry.name == name);
        project.entry_ids("/site", &config, entry.unwrap())
    };
    let notes = ids("notes-posts").unwrap();
    assert_eq!(notes.of("/site/notes/posts/1.md", None), "posts:1");
    let fields = [("key".to_string(), "own".to_string())].into();
    assert_eq!(
        notes.of("/site/notes/posts/1.md", Some(&fields)),
        "posts:own"
    );
    // Jekyll has none.
    assert!(ids("posts").is_none());
    assert!(project.names_entries(&config, "tags") && !project.names_entries(&config, "posts"));
}

#[test]
fn a_source_only_settles_its_own_collections() {
    let io = MemoryIo::new(JEKYLL);
    let project = with_notes(ProjectType::Jekyll);
    let mut config = derived(&project, &io).config.unwrap();
    project.settle("/site", &mut config, &io);
    let fallback = |name: &str| {
        let mut content = config.content.iter();
        let entry = content.find(|entry| entry.name == name).unwrap();
        entry.filename_fallback.clone().unwrap()
    };
    assert_eq!(fallback("tags"), "{primary}.note.md");
    assert!(fallback("posts").starts_with("{year}-"));
}

#[test]
fn what_sources_write_and_read_adds_up() {
    use InvalidationScope::{DerivedConfig, SiteUrl};
    let io = MemoryIo::new([CONFIG, ("/site/public/notes/a.png", "")]);
    let project = with_notes(ProjectType::Next);
    let scopes = |path: &str| {
        invalidation_scopes_for_paths(&project, "/site", &[format!("/site/{path}")], None)
    };
    assert_eq!(scopes("notes.config"), [DerivedConfig]);
    assert_eq!(
        scopes("next.config.ts"),
        [InvalidationScope::ProjectType, SiteUrl, DerivedConfig]
    );
    let output = project.output_paths("/site", &io);
    assert_eq!(output, [".next", "out", ".notes", "public/notes"]);
    let ignored = watch_ignores(&project, "/site", &io);
    assert!(ignored.iter().any(|rule| rule.path == ".notes"));
    let layout = project.layout("/site", &io);
    assert_eq!(
        layout.url_of("/site", "/site/public/a.png").unwrap(),
        "/a.png"
    );
    assert_eq!(layout.url_of("/site", "/site/public/notes/a.png"), None);
    let sources = project.schema_sources("/site", &io);
    assert!(sources.len() == 1 && sources[0].generated.is_none());

    let config = derived(&project, &io).config.unwrap();
    let file = |path: &str| FileEntry {
        path: format!("/site/{path}"),
        ..FileEntry::default()
    };
    let routes = project.file_routes(&SiteFiles {
        root: "/site",
        config: &config,
        groups: &[FileGroup {
            files: vec![file("notes/tags/a.md"), file("README.md")],
            ..FileGroup::default()
        }],
        io: &io,
    });
    assert_eq!(routes.len(), 1);
    assert_eq!(routes[0].route, "/notes/tags/a.md");
}

/// The others stay as they are.
#[test]
fn a_source_that_cannot_be_read_keeps_what_it_said() {
    let project = with_notes(ProjectType::Jekyll);
    let before = derived(&project, &MemoryIo::new(JEKYLL));
    assert!(before.complete);
    let without = MemoryIo::new([JEKYLL[0], JEKYLL[1]]);
    let now = project.derive("/site", &without, Some(&before), &mut Vec::new());
    // It says nothing now, which isn't an error.
    assert!(!now.complete);
    assert!(!names(now.config.as_ref().unwrap()).contains(&"tags"));
}
