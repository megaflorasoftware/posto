//! Zola sites. The routes are where Zola 0.23 puts the same files.

mod project_support;

use chrono::DateTime;
use posto_core::frontmatter::FrontmatterFormat;
use posto_core::project::adapter::ProjectAdapter as _;
use posto_core::project::content_source::{ContentSource as _, NewEntry};
use posto_core::project::detect::{detect_project, ProjectType};
use posto_core::project::routes::SiteFiles;
use posto_core::project::zola::ZOLA_ADAPTER;
use posto_core::schema::matching::match_entry;
use posto_core::{Collection, Field, FileEntry, FileGroup, SiteConfig};
use project_support::MemoryIo;

const CONFIG: &str = "base_url = \"https://example.org/sub\"\n\
    taxonomies = [{name = \"tags\"}, {name = \"authors\"}]\n\
    [languages.fr]\ntaxonomies = [{name = \"tags\"}]\n";

fn page(fields: &str) -> String {
    format!("+++\ntitle = \"T\"\n{fields}\n+++\ntext")
}

fn site() -> MemoryIo {
    let pages = [
        ("_index.md", ""),
        ("_index.fr.md", ""),
        ("about/index.md", ""),
        ("blog/_index.md", "sort_by = \"date\""),
        (
            "blog/2024-01-05-first.md",
            "[taxonomies]\ntags = [\"b\", \"a\"]\n[extra]\ncover = \"a.png\"",
        ),
        (
            "blog/2024-01-05-first.fr.md",
            "[taxonomies]\ntags = [\"a\"]",
        ),
        ("blog/2024-01-06T10:00:00Z-time.md", ""),
        ("blog/2024-02-01.md", ""),
        ("blog/My Second.md", "date = 2024-01-01"),
        ("blog/trip/index.md", ""),
        ("docs/_index.md", "sort_by = \"weight\""),
        ("docs/moved.md", "path = \"elsewhere/x\"\nweight = 1"),
        ("docs/off.md", "render = false\nweight = 2"),
        ("docs/slugged.md", "slug = \"other name\"\nweight = 7"),
        ("My Notes/élan.md", ""),
    ];
    let mut files: Vec<_> = pages
        .map(|(path, fields)| (format!("/site/content/{path}"), page(fields)))
        .into();
    files.push(("/site/zola.toml".into(), CONFIG.into()));
    MemoryIo::new(files.iter().map(|(path, text)| (&**path, &**text)))
}

fn derived(io: &MemoryIo) -> SiteConfig {
    let derived = ZOLA_ADAPTER.load_derived_config("/site", io).unwrap();
    derived.expect("collections").config
}

fn get<'a>(config: &'a SiteConfig, name: &str) -> &'a Collection {
    let mut content = config.content.iter();
    content.find(|entry| entry.name == name).expect(name)
}

fn shown(fields: &[Field]) -> Vec<String> {
    let one = |field: &Field| {
        let list = if field.is_list() { "[]" } else { "" };
        let inside = field.fields.as_deref().map(shown).unwrap_or_default();
        let inside = match inside.is_empty() {
            true => String::new(),
            false => format!("({})", inside.join(" ")),
        };
        format!("{}:{}{list}{inside}", field.name, field.kind)
    };
    fields.iter().map(one).collect()
}

#[test]
fn a_config_with_a_base_url_is_zolas() {
    let kind = |files: &[(&str, &str)]| {
        let io = MemoryIo::new(files.iter().copied());
        detect_project("/site", &io).unwrap().kind
    };
    let post = ("/site/content/a.md", "");
    let old = "/site/config.toml";
    assert_eq!(kind(&[("/site/zola.toml", "")]), ProjectType::Zola);
    let own = "title = 'x'\nbase_url = \"https://example.org\"\n";
    assert_eq!(kind(&[(old, own), post]), ProjectType::Zola);
    // Hugo's is the same but for the name of that setting.
    let hugo = "baseURL = 'https://example.org'\n[params]\nbase_url = 'x'\n";
    assert_eq!(kind(&[(old, hugo), post]), ProjectType::Hugo);
}

#[test]
fn folders_in_content_are_collections() {
    let config = derived(&site());
    let collections: Vec<_> = config
        .content
        .iter()
        .map(|entry| format!("{}: {}", entry.name, entry.path))
        .collect();
    assert_eq!(
        collections,
        [
            "My Notes: content/My Notes",
            "blog: content/blog",
            "docs: content/docs",
            "_pages: content",
            "_index: content",
            "settings: zola.toml"
        ]
    );
    for (path, owner) in [
        ("blog/2024-02-01.md", Some("blog")),
        ("blog/trip/index.md", Some("blog")),
        ("blog/_index.md", Some("_index")),
        ("_index.fr.md", Some("_index")),
        ("about/index.md", Some("_pages")),
        ("new.md", Some("_pages")),
    ] {
        let path = format!("/site/content/{path}");
        let found = match_entry(&config, "/site", &path);
        assert_eq!(found.map(|entry| &*entry.name), owner, "{path}");
    }
    let languages: Vec<_> = config.languages.iter().map(|known| &*known.code).collect();
    assert_eq!(languages, ["en", "fr"]);
}

#[test]
fn taxonomies_and_extra_are_fields_with_fields() {
    let config = derived(&site());
    let blog = get(&config, "blog");
    assert_eq!(
        shown(&blog.fields),
        [
            "title:string",
            "date:date",
            "taxonomies:object(tags:string[] authors:string[])",
            "extra:object(cover:image)",
            "description:text",
            "draft:boolean",
        ]
    );
    let tags = &blog.fields[2].fields.as_ref().unwrap()[0];
    let suggested = tags.options.suggestions.as_deref().unwrap();
    assert_eq!(suggested, ["a", "b"]);
    assert_eq!(blog.filename_fallback.as_deref(), Some("{primary}.md"));
    let sections = shown(&get(&config, "_index").fields);
    assert!(sections.contains(&"sort_by:string".to_string()));
}

#[test]
fn pages_are_where_zola_puts_them() {
    let io = site();
    let files = io.files.keys().map(|path| FileEntry {
        name: path.rsplit('/').next().unwrap().into(),
        path: path.clone(),
        ..FileEntry::default()
    });
    let groups = [FileGroup {
        files: files.collect(),
        ..FileGroup::default()
    }];
    let routes = ZOLA_ADAPTER.file_routes(&SiteFiles {
        root: "/site",
        config: &derived(&io),
        groups: &groups,
        io: &io,
    });
    let mut shown: Vec<_> = routes
        .iter()
        .map(|page| format!("{}{}", page.route, if page.certain { "" } else { "?" }))
        .collect();
    shown.sort();
    assert_eq!(
        shown,
        [
            "/",
            "/My%20Notes/elan/?",
            "/about/",
            "/blog/",
            "/blog/2024-02-01/",
            "/blog/first/",
            "/blog/my-second/",
            "/blog/time/",
            // Without a date, the blog doesn't have it.
            "/blog/trip/?",
            "/docs/",
            "/docs/other-name/",
            "/elsewhere/x/",
            "/fr/",
            "/fr/blog/first/",
        ]
    );
}

#[test]
fn new_pages_have_what_their_section_sorts_by() {
    let io = site();
    let config = derived(&io);
    let start = |path: &str| {
        let values = serde_json::json!({ "title": "New" });
        let entry = NewEntry {
            root: "/site",
            config: &config,
            collection: match_entry(&config, "/site", &format!("/site/{path}")),
            path,
            values: values.as_object().unwrap(),
            format: FrontmatterFormat::Toml,
            now: DateTime::parse_from_rfc3339("2026-03-04T05:06:07+00:00").unwrap(),
        };
        let started = ZOLA_ADAPTER.starting_content(&entry, &io).unwrap();
        started.unwrap().content
    };
    let title = "title = \"New\"\n";
    assert_eq!(
        start("content/blog/new/index.md"),
        format!("+++\n{title}date = 2026-03-04\n+++\n")
    );
    let dated = start("content/blog/2026-03-04-new.md");
    assert_eq!(dated, format!("+++\n{title}+++\n"));
    let weighted = start("content/docs/new.md");
    assert_eq!(weighted, format!("+++\n{title}weight = 8\n+++\n"));
    assert_eq!(start("content/new.md"), format!("+++\n{title}+++\n"));

    let renamed = |path: &str| ZOLA_ADAPTER.entry_name(path, "new.md");
    assert_eq!(
        renamed("content/blog/2024-01-05-first.md"),
        "2024-01-05-new.md"
    );
    assert_eq!(renamed("content/blog/My Second.md"), "new.md");
}
