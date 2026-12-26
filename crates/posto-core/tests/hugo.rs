//! What the Hugo adapter makes of a site's files, without any `.posto/`.

mod project_support;

use posto_core::frontmatter::FrontmatterFormat;
use posto_core::project::content_source::{ContentSource as _, NewEntry, StartingContent};
use posto_core::project::entry_ids::EntryFile;
use posto_core::project::hugo::HUGO_ADAPTER;
use posto_core::schema::filename::entry_filename_pattern;
use posto_core::schema::matching::{belongs, bundle_folder, match_entry, new_entry_folder};
use posto_core::{Collection, Field, ProjectIo, SiteConfig};
use project_support::MemoryIo;
use serde_json::Map;

const PAGE: &str = "---\ntitle: A\n---\n";

fn site(files: &[(&str, &str)]) -> (SiteConfig, MemoryIo) {
    let io = MemoryIo {
        files: files
            .iter()
            .map(|(path, text)| (format!("/site/{path}"), text.to_string()))
            .collect(),
    };
    let derived = HUGO_ADAPTER.load_derived_config("/site", &io).unwrap();
    (derived.expect("Hugo always says").config, io)
}

fn names(config: &SiteConfig) -> Vec<&str> {
    let mut names: Vec<_> = config.content.iter().map(|entry| &*entry.name).collect();
    names.sort_unstable();
    names
}

fn collection<'a>(config: &'a SiteConfig, name: &str) -> &'a Collection {
    let mut content = config.content.iter();
    content
        .find(|entry| entry.name == name)
        .unwrap_or_else(|| panic!("no {name}"))
}

fn owner<'a>(config: &'a SiteConfig, path: &str) -> Option<&'a str> {
    match_entry(config, "/site", &format!("/site/{path}")).map(|entry| &*entry.name)
}

fn field<'a>(config: &'a SiteConfig, collection_name: &str, name: &str) -> &'a Field {
    let mut fields = collection(config, collection_name).fields.iter();
    fields
        .find(|field| field.name == name)
        .unwrap_or_else(|| panic!("no {name} in {collection_name}"))
}

#[test]
fn a_section_is_a_collection_and_its_own_page_is_not_in_it() {
    let (config, _) = site(&[
        ("hugo.toml", ""),
        ("content/_index.md", PAGE),
        ("content/about.md", PAGE),
        ("content/contact/index.md", PAGE),
        ("content/contact/map.md", PAGE),
        ("content/posts/_index.md", PAGE),
        ("content/posts/first.md", PAGE),
        ("content/posts/2024/second.md", PAGE),
        ("content/posts/2024/_index.md", PAGE),
        ("content/posts/trip/index.md", PAGE),
        ("content/posts/trip/notes.md", PAGE),
        ("content/tags/go/_index.md", PAGE),
        ("content/tags/_index.md", PAGE),
        ("content/pages/[odd] (one).md", PAGE),
    ]);
    assert_eq!(
        names(&config),
        ["_index", "_pages", "pages", "posts", "tags"]
    );
    for (path, expected) in [
        ("content/_index.md", Some("_index")),
        ("content/posts/_index.md", Some("_index")),
        ("content/posts/2024/_index.md", Some("_index")),
        ("content/tags/_index.md", Some("_index")),
        ("content/tags/go/_index.md", Some("tags")),
        ("content/about.md", Some("_pages")),
        ("content/contact/index.md", Some("_pages")),
        ("content/posts/first.md", Some("posts")),
        ("content/posts/2024/second.md", Some("posts")),
        ("content/posts/trip/index.md", Some("posts")),
        // Text beside a page is edited like any other.
        ("content/posts/trip/notes.md", Some("posts")),
        ("content/pages/[odd] (one).md", Some("pages")),
        ("content/posts/trip/cover.jpg", None),
        ("README.md", None),
    ] {
        assert_eq!(owner(&config, path), expected, "{path}");
    }
    assert_eq!(
        collection(&config, "_pages").label.as_deref(),
        Some("Other pages")
    );
    let trip = "content/posts/trip/index.md";
    assert_eq!(
        bundle_folder(collection(&config, "posts"), trip),
        Some("content/posts/trip")
    );
}

#[test]
fn a_new_site_has_somewhere_to_start() {
    let (config, _) = site(&[("hugo.toml", "")]);
    assert_eq!(names(&config), ["_pages"]);
    let pages = collection(&config, "_pages");
    assert_eq!(new_entry_folder(pages).as_deref(), Some("content"));
    let fields: Vec<_> = pages.fields.iter().map(|field| &*field.name).collect();
    // What Hugo's own archetype has.
    assert_eq!(fields, ["title", "date", "draft"]);
}

#[test]
fn new_entries_are_what_most_of_the_section_is() {
    let (config, _) = site(&[
        ("hugo.toml", ""),
        ("content/bundles/a/index.md", PAGE),
        ("content/bundles/b/index.md", PAGE),
        ("content/bundles/c.md", PAGE),
        ("content/files/a.markdown", PAGE),
        ("content/files/b.markdown", PAGE),
    ]);
    let pattern = |name| entry_filename_pattern(collection(&config, name));
    assert_eq!(pattern("bundles"), "{primary}/index.md");
    assert_eq!(pattern("files"), "{primary}.markdown");
}

#[test]
fn fields_are_those_of_the_archetype_and_the_pages() {
    let (config, _) = site(&[
        ("hugo.toml", "taxonomies = { tag = 'tags', series = 'series' }"),
        (
            "archetypes/posts.md",
            "+++\ntitle = '{{ .Name | title }}'\nseries = []\ncover = ''\n+++\n",
        ),
        (
            "content/posts/a.md",
            "+++\nTitle = 'A'\ndate = 2024-02-01T10:00:00Z\ntags = ['go', 'web']\nweight = 2\ncover = 'a.jpg'\nseries = ['One']\n+++\n",
        ),
        (
            "content/posts/b.md",
            "---\ntitle: B\ndate: 2024-02-01T10:00:00Z\ntags: [go]\nparams:\n  subtitle: x\n---\n",
        ),
        ("content/docs/c.md", "---\ntitle: C\ntags: [css]\n---\n"),
    ]);
    let posts = collection(&config, "posts");
    let fields: Vec<_> = posts
        .fields
        .iter()
        .map(|field| {
            format!(
                "{}:{}{}",
                field.name,
                field.kind,
                if field.is_list() { "[]" } else { "" }
            )
        })
        .collect();
    assert_eq!(
        fields,
        [
            "title:string",
            "series:string[]",
            "cover:image",
            "date:date",
            "tags:string[]",
            "weight:number",
            "params:object",
            "draft:boolean"
        ]
    );
    assert!(posts
        .fields
        .iter()
        .all(|field| { field.required.is_none() && field.options.inferred == Some(true) }));
    assert_eq!(field(&config, "posts", "date").options.time, Some(true));
    // The terms of the whole site, the most used first.
    let terms = &field(&config, "docs", "tags").options.suggestions;
    assert_eq!(
        terms.as_deref(),
        Some(&["go".to_string(), "css".into(), "web".into()][..])
    );
}

#[test]
fn languages_by_file_name() {
    let (config, _) = site(&[
        (
            "hugo.toml",
            "[languages.fr]\nweight = 1\n[languages.en]\nweight = 2\n[languages.de]\ndisabled = true\n",
        ),
        ("content/posts/a.md", PAGE),
        ("content/posts/a.fr.md", PAGE),
        ("content/posts/trip/index.md", PAGE),
        ("content/posts/trip/index.fr.md", PAGE),
        ("content/_index.fr.md", PAGE),
    ]);
    let languages: Vec<_> = config.languages.iter().map(|known| &*known.code).collect();
    assert_eq!(languages, ["en", "fr"]);
    assert_eq!(owner(&config, "content/posts/a.fr.md"), Some("posts"));
    assert_eq!(owner(&config, "content/_index.fr.md"), Some("_index"));
    assert_eq!(
        owner(&config, "content/posts/trip/index.fr.md"),
        Some("posts")
    );
    let pattern = |config: &SiteConfig| {
        let posts = collection(config, "posts");
        entry_filename_pattern(posts).to_string()
    };
    assert_eq!(pattern(&config), "{primary}.md");

    // Where the default language is named as well.
    let (named, _) = site(&[
        ("hugo.toml", "[languages.en]\n[languages.fr]\n"),
        ("content/posts/a.en.md", PAGE),
        ("content/posts/a.fr.md", PAGE),
    ]);
    assert_eq!(pattern(&named), "{primary}.en.md");
}

#[test]
fn languages_in_folders() {
    let files = [
        ("config/_default/hugo.toml", "defaultContentLanguage = 'fr'"),
        (
            "config/_default/languages.toml",
            "[en]\ncontentDir = 'content/en'\n[fr]\ncontentDir = 'content/fr'\n",
        ),
        ("content/en/posts/a.md", PAGE),
        ("content/fr/posts/a.md", PAGE),
        ("content/fr/posts/_index.md", PAGE),
        ("content/fr/notes/b.md", PAGE),
        ("content/en/about.md", PAGE),
    ];
    let (config, _) = site(&files);
    let folders: Vec<_> = config
        .languages
        .iter()
        .map(|known| known.folder.as_deref().unwrap_or_default())
        .collect();
    assert_eq!(folders, ["content/fr", "content/en"]);
    for (path, expected) in [
        ("content/en/posts/a.md", "posts"),
        ("content/fr/posts/a.md", "posts"),
        ("content/fr/posts/_index.md", "_index"),
        ("content/en/about.md", "_pages"),
        ("content/fr/notes/b.md", "notes"),
    ] {
        assert_eq!(owner(&config, path), Some(expected), "{path}");
    }
    // The default language's comes first.
    let posts = collection(&config, "posts");
    assert_eq!(new_entry_folder(posts).as_deref(), Some("content/fr/posts"));
    assert_eq!(collection(&config, "notes").path, "content/fr/notes");
}

#[test]
fn content_can_be_mounted_from_elsewhere() {
    let (config, _) = site(&[
        (
            "hugo.yaml",
            "module:\n  mounts:\n    - source: pages\n      target: content\n    - source: ../guide\n      target: content/guide\n    - source: manual\n      target: content/docs\n",
        ),
        ("pages/about.md", PAGE),
        ("pages/posts/a.md", PAGE),
        ("manual/intro.md", PAGE),
        ("manual/more/deep.md", PAGE),
        ("content/not-used.md", PAGE),
    ]);
    assert_eq!(names(&config), ["_pages", "docs", "posts"]);
    assert_eq!(collection(&config, "docs").path, "manual");
    assert_eq!(owner(&config, "manual/more/deep.md"), Some("docs"));
    assert_eq!(owner(&config, "pages/about.md"), Some("_pages"));
    assert_eq!(owner(&config, "content/not-used.md"), None);
}

#[test]
fn settings_decide_what_counts() {
    let (config, _) = site(&[
        (
            "hugo.toml",
            "contentDir = 'src/content'\nignoreFiles = ['README\\.md$']\ndisableKinds = ['taxonomy', 'term']\n",
        ),
        ("src/content/posts/a.md", "---\ntitle: A\ntags: [x]\n---\n"),
        ("src/content/posts/README.md", "Not a page"),
        ("data/people/ada.yaml", "name: Ada\n"),
        ("data/posts.yaml", "- title: One\n- title: Two\n"),
    ]);
    assert_eq!(
        names(&config),
        ["_pages", "data-posts", "people-ada", "posts"]
    );
    let posts = collection(&config, "posts");
    assert!(belongs(posts, "/site", "/site/src/content/posts/a.md"));
    assert_eq!(owner(&config, "src/content/posts/README.md"), None);
    // Not a taxonomy here.
    let tags = field(&config, "posts", "tags");
    assert_eq!(tags.options.suggestions, None);
}

#[test]
fn values_of_an_unusual_kind_stay_what_they_are() {
    let odd = "---\ntitle: C\ntags: one\ndate: soon\ncover:\n  - 1\n  - a: 2\n---\n";
    let common = "---\ntitle: A\ntags: [a]\ndate: 2024-02-01\ncover: a.jpg\n---\n";
    let (config, io) = site(&[
        ("hugo.toml", ""),
        ("content/posts/a.md", common),
        ("content/posts/b.md", common),
        ("content/posts/c.md", odd),
    ]);
    let posts = collection(&config, "posts");
    let front = io.front_matter("/site/content/posts/c.md").unwrap();
    let shown = posto_core::schema::usage::fields_in(&posts.fields, &front.values);
    let kind = |name: &str| {
        let field = shown.iter().find(|field| field.name == name).unwrap();
        (field.kind.as_str(), field.is_list())
    };
    // One tag is as good as a list of it.
    assert_eq!(kind("tags"), ("string", true));
    assert_eq!(kind("date"), ("string", false));
    assert_eq!(kind("cover"), ("unsupported", false));
}

fn start(files: &[(&str, &str)], path: &str) -> StartingContent {
    let (config, io) = site(files);
    let entry = NewEntry {
        root: "/site",
        config: &config,
        collection: match_entry(&config, "/site", &format!("/site/{path}")),
        path,
        values: &Map::new(),
        format: FrontmatterFormat::Yaml,
        now: chrono::DateTime::parse_from_rfc3339("2026-12-25T02:20:01-05:00").unwrap(),
    };
    let found = HUGO_ADAPTER.starting_content(&entry, &io).unwrap();
    found.expect("Hugo always has one")
}

#[test]
fn new_entries_start_from_the_sections_archetype() {
    let files = [
        ("hugo.toml", "theme = 'plain'"),
        ("archetypes/default.md", "default {{ .Name }}"),
        ("archetypes/trips/index.md", "trip {{ .Name }}"),
        ("archetypes/trips/map.jpg", ""),
        ("themes/plain/archetypes/docs.md", "docs {{ .Type }}"),
        ("themes/plain/archetypes/default.md", "theme"),
        ("content/a.md", PAGE),
    ];
    let content = |path| start(&files, path).content;
    assert_eq!(content("content/posts/one.md"), "default one");
    assert_eq!(content("content/docs/x/y.md"), "docs docs");
    assert_eq!(content("content/about/index.md"), "default about");
    // A folder's archetype is for folders.
    assert_eq!(content("content/trips/rome.md"), "default rome");
    let trip = start(&files, "content/trips/rome/index.md");
    assert_eq!(trip.content, "trip rome");
    assert_eq!(
        trip.files,
        [(
            "archetypes/trips/map.jpg".into(),
            "content/trips/rome/map.jpg".into()
        )]
    );
    let built_in = start(&[("hugo.toml", "")], "content/posts/my-post.md");
    assert_eq!(
        built_in.content,
        "---\ntitle: \"My Post\"\ndate: 2026-12-25T02:20:01-05:00\ndraft: true\n---\n"
    );
}

#[test]
fn what_an_archetype_cannot_have_is_said() {
    let source = "---\ntitle: {{ .Name }}\nid: {{ .File.UniqueID }}\n---\n";
    let files = [("hugo.toml", ""), ("archetypes/default.md", source)];
    let started = start(&files, "content/a.md");
    assert_eq!(started.content, "---\ntitle: a\nid: \n---\n");
    assert_eq!(started.notices.len(), 1);
    assert!(started.notices[0].contains("{{ .File.UniqueID }}"));
}

/// What a file gets from elsewhere, and from which file.
fn given(config: &SiteConfig, path: &str, name: &str) -> Option<(serde_json::Value, String)> {
    let path = format!("/site/{path}");
    let entry = match_entry(config, "/site", &path)?;
    let own = posto_core::schema::inherited::for_file(entry, "/site", &path);
    let field = own.fields.into_iter().find(|field| field.name == name)?;
    let inherited = field.options.inherited?;
    Some((inherited.value?, inherited.source))
}

#[test]
fn pages_say_what_their_sections_cascade() {
    let (config, _) = site(&[
        ("hugo.toml", "[[cascade]]\ntype = 'plain'\n"),
        (
            "content/_index.md",
            "---\ntitle: Home\ncascade:\n  - _target: { path: '/posts/**' }\n    showDate: true\n  - _target: { lang: fr }\n    type: odd\n---\n",
        ),
        (
            "content/posts/_index.md",
            "---\ntitle: Posts\ncascade:\n  type: article\n---\n",
        ),
        ("content/posts/a.md", PAGE),
        ("content/docs/b.md", PAGE),
    ]);
    let posts = "content/posts/a.md";
    let source = |path: &str| path.to_string();
    assert_eq!(
        given(&config, posts, "type"),
        Some(("article".into(), source("content/posts/_index.md")))
    );
    assert_eq!(
        given(&config, posts, "showDate"),
        Some((true.into(), source("content/_index.md")))
    );
    let docs = "content/docs/b.md";
    assert_eq!(
        given(&config, docs, "type"),
        Some(("plain".into(), source("the site's config")))
    );
    assert_eq!(given(&config, docs, "showDate"), None);
}

#[test]
fn a_cascade_stays_in_its_language() {
    let cascade = |kind: &str| format!("---\ntitle: P\ncascade:\n  type: {kind}\n---\n");
    let (english, french) = (cascade("en-type"), cascade("fr-type"));
    let (config, _) = site(&[
        (
            "hugo.toml",
            "[languages.en]\n[languages.fr]\n[languages.de]\n",
        ),
        ("content/posts/_index.md", &english),
        ("content/posts/_index.fr.md", &french),
        ("content/posts/a.md", PAGE),
        ("content/posts/a.fr.md", PAGE),
        ("content/posts/a.de.md", PAGE),
        ("content/posts/trip/index.md", PAGE),
        ("content/posts/trip/index.fr.md", PAGE),
    ]);
    let value = |path: &str| {
        let found = given(&config, &format!("content/posts/{path}"), "type")?;
        found.0.as_str().map(str::to_string)
    };
    assert_eq!(value("a.md").as_deref(), Some("en-type"));
    assert_eq!(value("a.fr.md").as_deref(), Some("fr-type"));
    assert_eq!(value("a.de.md"), None);
    assert_eq!(value("trip/index.md").as_deref(), Some("en-type"));
    assert_eq!(value("trip/index.fr.md").as_deref(), Some("fr-type"));
}

#[test]
fn a_dot_in_a_name_is_not_a_language() {
    let ids = HUGO_ADAPTER.capabilities().entry_ids.unwrap();
    let config = SiteConfig {
        name_languages: ["en", "fr", "pt-br"].map(String::from).to_vec(),
        ..SiteConfig::default()
    };
    let collection = Collection::default();
    for (path, id, unique) in [
        ("a/first.md", "a/first", "a/first."),
        ("a/first.fr.md", "a/first", "a/first.fr"),
        ("a/first.pt-br.md", "a/first", "a/first.pt-br"),
        ("a/index.fr.md", "a", "a.fr"),
        ("news-3.6.md", "news-3.6", "news-3.6."),
        ("news-3.6.fr.md", "news-3.6", "news-3.6.fr"),
        // No language of the site's.
        ("a/node.js.md", "a/node.js", "a/node.js."),
        ("a/node.js.fr.md", "a/node.js", "a/node.js.fr"),
        ("a/first.de.md", "a/first.de", "a/first.de."),
    ] {
        let entry = EntryFile {
            site: Some((&config, &collection)),
            ..EntryFile::at(path)
        };
        assert_eq!(ids.derive(&entry), id);
        assert_eq!(ids.unique(&entry), unique);
    }
    let io = MemoryIo::new([("/site/hugo.toml", "[languages.en]\n[languages.fr]\n")]);
    let names = HUGO_ADAPTER.page_names("/site", &io).unwrap();
    assert_eq!((names.of)("a/node.js.md")[0], "/a/node.js");
    assert_eq!((names.of)("a/node.js.fr.md")[0], "/a/node.js");
    let derived = HUGO_ADAPTER.load_derived_config("/site", &io).unwrap();
    assert_eq!(derived.unwrap().config.name_languages, ["en", "fr"]);
    assert_eq!(
        (names.of)("a/news-3.6.md"),
        [
            "/a/news-3.6",
            "a/news-3.6",
            "news-3.6",
            "/a/news-3.6.md",
            "a/news-3.6.md",
            "news-3.6.md"
        ]
    );
}
