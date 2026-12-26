//! What `.posto/` says of a site itself: its static folders, output, address and
//! languages, and which page each entry makes.

mod project_support;

use posto_core::posto::check::check_posto_index;
use posto_core::posto::config::{load_posto_config, merge_posto_config};
use posto_core::posto::places::{check_described, check_routes};
use posto_core::project::described::without_described;
use posto_core::project::detect::ProjectType;
use posto_core::project::folders::watch_ignores;
use posto_core::project::routes::{FileRoute, RouteIndex, SiteFiles};
use posto_core::project::Project;
use posto_core::{DataEntryRef, DataFormat, FileEntry, FileGroup, SiteConfig};
use project_support::MemoryIo;
use serde_json::{json, Value};

const CONTENT_CONFIG: &str = "import { defineCollection } from 'astro:content';
import { glob } from 'astro/loaders';
export const collections = { posts: defineCollection({
  loader: glob({ pattern: '**/*.md', base: './src/posts' })
}) };";

type Files<'a> = &'a [(&'a str, &'a str)];

struct Site {
    io: MemoryIo,
    project: Project,
    config: SiteConfig,
}

impl Site {
    fn new(kind: ProjectType, index: Value, collections: &[(&str, Value)], files: Files) -> Self {
        let mut io = MemoryIo::default();
        let mut add = |path: &str, text: String| io.files.insert(format!("/site/{path}"), text);
        for (path, text) in files {
            add(path, text.to_string());
        }
        add(".posto/index.json", index.to_string());
        for (name, doc) in collections {
            add(&format!(".posto/collections/{name}.json"), doc.to_string());
        }
        let project = Project::from(kind);
        let derived = project.derive("/site", &io, None, &mut Vec::new());
        let posto = load_posto_config("/site", &io).unwrap();
        let mut config = merge_posto_config(&derived.config.unwrap_or_default(), posto.as_ref());
        config.layout = project.layout("/site", &io);
        Self {
            io,
            project,
            config,
        }
    }

    fn folders(&self) -> Vec<(String, String)> {
        let folders = self.project.layout("/site", &self.io).static_folders;
        let folders = folders.into_iter();
        folders.map(|folder| (folder.path, folder.url)).collect()
    }

    fn output(&self) -> Vec<String> {
        self.project.output_paths("/site", &self.io)
    }

    fn problems(&self) -> Vec<String> {
        let posto = load_posto_config("/site", &self.io).unwrap().unwrap();
        let mut found = posto.diagnostics.clone();
        found.extend(check_described(
            &self.project,
            "/site",
            &self.config,
            &posto,
            &self.io,
        ));
        found.extend(check_routes(
            "/site",
            &self.config,
            &posto,
            &self.routes(&[]),
        ));
        found.into_iter().map(|found| found.message).collect()
    }

    /// Those of all text files, and of the entries that are given.
    fn routes(&self, entries: &[FileEntry]) -> Vec<FileRoute> {
        let content = self
            .io
            .files
            .keys()
            .filter(|path| path.ends_with(".md") || path.ends_with(".html"));
        let content = content.map(|path| FileEntry {
            path: path.clone(),
            ..FileEntry::default()
        });
        let groups = [FileGroup {
            files: content.chain(entries.iter().cloned()).collect(),
            ..FileGroup::default()
        }];
        self.project.file_routes(&SiteFiles {
            root: "/site",
            config: &self.config,
            groups: &groups,
            io: &self.io,
        })
    }

    /// `a.md /blog/a`, with a `!` for one that's shared.
    fn pages(&self) -> Vec<String> {
        let page = |page: FileRoute| {
            assert!(!page.certain, "{}", page.route);
            let mark = if page.shared { "!" } else { "" };
            let file = page.file.trim_start_matches("/site/").to_string();
            format!("{file} {}{mark}", page.route)
        };
        self.routes(&[]).into_iter().map(page).collect()
    }
}

fn generic(site: Value) -> Site {
    let files = [
        ("public/a.png", ""),
        ("www/b.png", ""),
        ("static/c.png", ""),
    ];
    Site::new(ProjectType::Generic, json!({ "site": site }), &[], &files)
}

fn pairs(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    let pairs = pairs.iter();
    pairs.map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

#[test]
fn static_folders_replace_the_frameworks() {
    let folders = json!([{ "path": "www/" }, { "path": "./public", "url": "/img/" }]);
    let site = generic(json!({ "static": folders, "base": "/docs/" }));
    assert_eq!(site.folders(), pairs(&[("www", ""), ("public", "/img")]));
    let layout = &site.config.layout;
    let url = |path: &str| layout.url_of("/site", &format!("/site/{path}"));
    assert_eq!(url("www/b.png").as_deref(), Some("/docs/b.png"));
    assert_eq!(
        url("public/a b.png").as_deref(),
        Some("/docs/img/a%20b.png")
    );
    assert_eq!(url("static/c.png"), None);
    assert_eq!(
        layout.files_at("/site", "/docs/img/a.png")[0],
        "/site/public/a.png"
    );
    assert_eq!(generic(json!({})).folders(), pairs(&[("static", "")]));

    // The folders that images are picked from are in Astro's own config too.
    let astro = |index: Value| {
        let files = [
            ("astro.config.mjs", "export default {}"),
            ("src/content.config.ts", CONTENT_CONFIG),
            (
                ".astro/collections/posts.schema.json",
                r#"{"type":"object","properties":{"title":{"type":"string"}}}"#,
            ),
        ];
        let site = Site::new(ProjectType::Astro, index, &[], &files);
        let media = site.config.media.iter();
        media.map(|media| media.input.clone()).collect::<Vec<_>>()
    };
    assert_eq!(astro(json!({})), ["src", "public"]);
    let index = json!({ "site": { "static": [{ "path": "files" }] } });
    assert_eq!(astro(index), ["src", "files"]);
}

#[test]
fn a_framework_that_adds_the_base_itself_goes_on_doing_so() {
    let bases = |kind, files: Files| {
        let site = Site::new(kind, json!({ "site": { "base": "/docs" } }), &[], files);
        let server = site.project.dev_server("/site", &site.io).unwrap();
        (site.config.layout.base, server.base_path)
    };
    let both = ("/docs".to_string(), "/docs".to_string());
    assert_eq!(bases(ProjectType::Generic, &[]), both);
    let config = ("next.config.js", "module.exports = { basePath: '/old' };");
    assert_eq!(bases(ProjectType::Next, &[config]), both);
    let config = ("config.toml", "base_url = 'https://a.dev/old'\n");
    let zola = bases(ProjectType::Zola, &[config]);
    assert_eq!(zola, ("/docs".into(), String::new()));
    let config = "import { HtmlBasePlugin } from '@11ty/eleventy';\n\
                  export default (config) => { config.addPlugin(HtmlBasePlugin); };";
    let eleventy = bases(ProjectType::Eleventy, &[("eleventy.config.js", config)]);
    assert_eq!(eleventy, (String::new(), "/docs".into()));

    // `/` is for a site at the top, whatever the framework's config says.
    let config = ("next.config.js", "module.exports = { basePath: '/old' };");
    let index = json!({ "site": { "base": "/", "address": "https://a.dev" } });
    let site = Site::new(ProjectType::Next, index, &[], &[config]);
    assert_eq!(site.config.layout.base, "");
    let address = site.project.site_address("/site", &site.io);
    assert_eq!(address.as_deref(), Some("https://a.dev"));
}

#[test]
fn output_adds_to_the_frameworks() {
    let index = json!({ "site": { "output": ["www/", ".cache", "out"] } });
    let site = Site::new(ProjectType::Next, index, &[], &[("public/a.png", "")]);
    assert_eq!(site.output(), [".next", "out", "www", ".cache"]);
    assert_eq!(site.problems(), Vec::<String>::new());
    let ignored = watch_ignores(&site.project, "/site", &site.io);
    assert!(ignored.iter().any(|rule| rule.path == "www"));

    // A static folder can't be what the framework writes.
    let index = json!({ "site": { "static": [{ "path": "out/files" }] } });
    let site = Site::new(ProjectType::Next, index, &[], &[("out/files/a.png", "")]);
    assert_eq!(site.folders(), pairs(&[("public", "")]));
    assert_eq!(
        site.problems(),
        [
            ".posto/index.json: site.static names out/files, which the site's build writes, so it \
          isn't used"
        ]
    );

    // In a static folder, nothing is ever put there.
    let index = json!({ "site": { "output": ["public/build"] } });
    let site = Site::new(ProjectType::Next, index, &[], &[("public/a.png", "")]);
    assert_eq!(site.output(), [".next", "out", "public/build"]);
    let layout = &site.config.layout;
    assert_eq!(layout.url_of("/site", "/site/public/build/a.js"), None);
}

#[test]
fn output_with_something_of_the_site_in_it_is_not_followed() {
    let posts = |doc: Value| vec![("posts", doc)];
    let folder = json!({ "path": "content/posts" });
    let globs = json!({ "path": ".", "include": ["content/posts/*.md"] });
    let file = json!({ "file": "content/home.md" });
    let with_static =
        |output: &str| json!({ "static": [{ "path": "content/files" }], "output": [output] });
    let collection = "has the collection \"posts\" in it";
    for (site, collections, reason) in [
        (
            json!({ "output": ["content"] }),
            posts(folder.clone()),
            collection,
        ),
        (
            json!({ "output": ["content/posts"] }),
            posts(folder.clone()),
            collection,
        ),
        (json!({ "output": ["content"] }), posts(globs), collection),
        (json!({ "output": ["content"] }), posts(file), collection),
        (json!({ "output": ["."] }), vec![], "is the site itself"),
        (
            with_static("content"),
            vec![],
            "has static files in it, in content/files",
        ),
        (
            json!({ "output": [".posto"] }),
            vec![],
            "has Posto's settings in it",
        ),
    ] {
        let files = [
            ("content/posts/a.md", ""),
            ("content/home.md", ""),
            ("content/files/a.png", ""),
        ];
        let index = json!({ "site": site });
        let site = Site::new(ProjectType::Generic, index.clone(), &collections, &files);
        assert_eq!(site.output(), Vec::<String>::new(), "{index}");
        let found = site.problems();
        assert!(
            found.len() == 1 && found[0].contains(reason),
            "{index}: {found:?}"
        );
        assert!(found[0].starts_with(".posto/index.json: site.output names "));
    }
    // Beside a collection, or in one, is something else.
    let index = json!({ "site": { "output": ["content/posts/built", "content-old"] } });
    let files = [("content/posts/a.md", "")];
    let site = Site::new(ProjectType::Generic, index, &posts(folder), &files);
    assert_eq!(site.output(), ["content/posts/built", "content-old"]);

    // A framework's own collections and folders count as much.
    let hugo = [
        ("hugo.toml", ""),
        ("content/posts/a.md", "---\ntitle: A\n---\n"),
    ];
    let output = |kind, folder: &str, files: Files| {
        let index = json!({ "site": { "output": [folder] } });
        let site = Site::new(kind, index, &[], files);
        (
            site.output().contains(&folder.to_string()),
            site.problems().len(),
        )
    };
    assert_eq!(output(ProjectType::Hugo, "content", &hugo), (false, 1));
    assert_eq!(output(ProjectType::Hugo, "static", &hugo), (false, 1));
    assert_eq!(output(ProjectType::Hugo, "deploy", &hugo), (true, 0));
    let astro = [("src/content.config.ts", "export const collections = {};")];
    assert_eq!(output(ProjectType::Astro, "src", &astro), (false, 1));
}

/// Whoever asks what a change affects hears that these settings have the
/// address.
#[test]
fn the_index_says_the_address() {
    use posto_core::project::adapter::{invalidation_scopes_for_paths, InvalidationScope};
    let site = generic(json!({}));
    let paths = ["/site/.posto/index.json"];
    let scopes = invalidation_scopes_for_paths(&site.project, "/site", &paths, None);
    assert!(scopes.contains(&InvalidationScope::SiteUrl), "{scopes:?}");
}

/// Typing in a field that a route has moves the page.
#[test]
fn a_page_moves_with_its_field() {
    use posto_core::project::routes::pages_may_change;
    let posts = json!({ "path": "posts", "route": "/{fields.seo.slug}" });
    let pages = |slug: &str| {
        let text = format!("---\nseo:\n  slug: {slug}\n---\n");
        let files = [("posts/a.md", text.as_str())];
        let site = Site::new(
            ProjectType::Generic,
            json!({}),
            &[("posts", posts.clone())],
            &files,
        );
        site.routes(&[])
    };
    let (before, after) = (pages("one"), pages("two"));
    assert_eq!((&*before[0].route, &*after[0].route), ("/one", "/two"));
    assert!(pages_may_change((&[], &before), (&[], &after), &[]));
}

/// Nobody knows where a tool that Posto doesn't has its files, so what's said of
/// it counts for more than a guess.
#[test]
fn a_guessed_static_folder_can_be_output() {
    let files = [("public/index.html", "")];
    let index = json!({ "site": { "output": ["public"] } });
    let site = Site::new(ProjectType::Generic, index, &[], &files);
    assert_eq!(site.output(), ["public"]);
    assert_eq!(site.folders(), pairs(&[("static", "")]));
    assert_eq!(site.problems(), Vec::<String>::new());
}

#[test]
fn languages_replace_the_frameworks() {
    let index =
        json!({ "languages": [{ "code": "en" }, { "code": "pt-BR", "folder": "content/pt" }] });
    let hugo = ("hugo.toml", "[languages.de]\n[languages.fr]\n");
    let files = [hugo, ("content/pt/a.md", "")];
    let site = Site::new(ProjectType::Hugo, index, &[], &files);
    let languages = serde_json::to_value(&site.config.languages).unwrap();
    assert_eq!(
        languages,
        json!([{ "code": "en" }, { "code": "pt-BR", "folder": "content/pt" }])
    );
    assert_eq!(site.config.name_languages, ["en", "pt-br"]);
    let one = Site::new(ProjectType::Hugo, json!({ "languages": [] }), &[], &files);
    assert!(one.config.languages.is_empty());
}

#[test]
fn mistakes_in_the_site_are_named_and_left_out() {
    let cases = [
        (
            json!({ "site": { "static": [{ "path": "../a" }] } }),
            "site.static[0].path must be a folder in the site",
        ),
        (
            json!({ "site": { "static": [{ "path": "a", "url": "img" }] } }),
            "site.static[0].url must be a path that starts with /, such as /images",
        ),
        (json!({ "site": { "static": [] } }), "site.static is empty"),
        (
            json!({ "site": { "static": [{ "url": "/" }] } }),
            "site.static[0] needs \"path\"",
        ),
        (
            json!({ "site": { "output": ["../a"] } }),
            "site.output[0] must be a folder in the site",
        ),
        (
            json!({ "site": { "base": "docs" } }),
            "site.base must be a path that starts with /, such as /docs",
        ),
        (
            json!({ "site": { "base": "https://a.dev/docs" } }),
            "site.base must be a path that starts with /, such as /docs",
        ),
        (
            json!({ "site": { "address": "example.com" } }),
            "site.address must be a whole address, such as https://example.com",
        ),
        (
            json!({ "site": { "publicDir": "a" } }),
            "site.publicDir isn't a setting Posto knows",
        ),
        (
            json!({ "languages": [{ "code": "f r" }] }),
            "languages[0].code must be a language's code, such as fr or pt-BR",
        ),
        (
            json!({ "languages": [{ "code": "en" }, { "code": "en" }] }),
            "languages[1].code is \"en\" again, so it isn't used",
        ),
        (
            json!({ "languages": [{ "code": "en", "folder": "../en" }] }),
            "languages[0].folder must be a folder in the site",
        ),
    ];
    for (index, expected) in cases {
        let found = check_posto_index(&index.to_string());
        let found: Vec<_> = found.iter().map(|found| found.message.as_str()).collect();
        assert_eq!(found, [format!(".posto/index.json: {expected}")]);
        let site = Site::new(ProjectType::Generic, index, &[], &[("public/a", "")]);
        assert_eq!(site.folders(), pairs(&[("public", "")]));
        assert_eq!(site.output(), Vec::<String>::new());
        assert_eq!(site.config.layout.base, "");
        assert_eq!(site.project.site_address("/site", &site.io), None);
    }
    let index = json!({
        "site": { "static": [{ "path": "files" }] },
        "languages": [{ "code": "en" }, { "code": "fr", "folder": "content/fr" }]
    });
    let site = Site::new(ProjectType::Generic, index, &[], &[]);
    assert_eq!(
        site.problems(),
        [
            ".posto/index.json: site.static names files, and the site has no such folder",
            ".posto/index.json: languages names content/fr, and the site has no such folder",
        ]
    );
}

const FIELDS: &str =
    "---\ntitle: Hello World\ndate: 2024-05-01\nseo:\n  slug: Deep One\n'a.b': dotted\n---\n";

#[test]
fn a_route_is_made_of_what_an_entry_has() {
    let index = json!({ "languages": [{ "code": "en" }, { "code": "fr" }] });
    let route = |template: &str, files: Files| {
        let posts = json!({ "path": "content/posts", "route": template });
        let site = Site::new(
            ProjectType::Generic,
            index.clone(),
            &[("posts", posts)],
            files,
        );
        assert_eq!(site.problems(), Vec::<String>::new(), "{template}");
        site.pages()
    };
    let hello = [("content/posts/2024/01-hello.md", FIELDS)];
    for (template, expected) in [
        ("/blog/{path}", "/blog/2024/01-hello"),
        ("/blog/{path|unnumbered}/", "/blog/2024/hello/"),
        ("/blog/{folder}-{name}", "/blog/2024-01-hello"),
        ("/{lang}/{name}", "/01-hello"),
        ("/{fields.title}", "/Hello%20World"),
        (
            "/{fields.date|year}/{fields.date|month}/{fields.date|day}/{fields.title|slug}",
            "/2024/05/01/hello-world",
        ),
        ("/{fields.seo.slug|slug}", "/deep-one"),
        ("/{fields.a.b}", "/dotted"),
        ("/the post", "/the%20post"),
    ] {
        let expected = format!("content/posts/2024/01-hello.md {expected}");
        assert_eq!(route(template, &hello), [expected], "{template}");
    }
    let french = [
        ("content/posts/a.fr.md", FIELDS),
        ("content/posts/a.md", FIELDS),
    ];
    assert_eq!(
        route("/{lang}/blog/{path}", &french),
        [
            "content/posts/a.fr.md /fr/blog/a",
            "content/posts/a.md /blog/a"
        ]
    );
    // What isn't there gives no address, and neither does what can't be read.
    let gone = [
        ("content/posts/a.md", "---\ntitle:\n---\n"),
        ("content/posts/b.md", "Text"),
        ("content/posts/c.md", "---\ntitle: [\n---\n"),
        ("content/posts/d.md", "---\ntitle: [a, b]\n---\n"),
    ];
    assert_eq!(route("/{fields.title}", &gone), Vec::<String>::new());
}

#[test]
fn a_route_goes_over_the_frameworks() {
    let files = [
        ("hugo.toml", ""),
        ("content/posts/a.md", "---\ntitle: A\n---\n"),
        ("content/docs/b.md", "---\ntitle: B\n---\n"),
    ];
    let pages = |route: Value| {
        let posts = [("posts", json!({ "route": route }))];
        let site = Site::new(ProjectType::Hugo, json!({}), &posts, &files);
        let listed = vec![
            FileRoute::new("/site/content/posts/a.md", "/posts/a/", true),
            FileRoute::new("/site/content/docs/b.md", "/docs/b/", true),
        ];
        let listed = without_described(&site.config, "/site", listed);
        let index = RouteIndex::new(site.routes(&[]), &listed);
        let of = |file: &str| {
            let pages = index
                .routes_of(&format!("/site/content/{file}"))
                .into_iter();
            pages
                .map(|page| (page.route, page.certain))
                .collect::<Vec<_>>()
        };
        assert_eq!(of("docs/b.md"), [("/docs/b/".to_string(), true)]);
        let file = |route| index.file_at(route).map(str::to_string);
        (of("posts/a.md"), file("/posts/a"), file("/blog/a"))
    };
    let own = Some("/site/content/posts/a.md".to_string());
    assert_eq!(
        pages(json!("/blog/{path}")),
        (vec![("/blog/a".into(), false)], None, own.clone())
    );
    assert_eq!(pages(json!(false)), (Vec::new(), None, None));
    // One with a mistake says nothing.
    assert_eq!(
        pages(json!("blog/{path}")),
        (vec![("/posts/a/".into(), true)], own, None)
    );
}

#[test]
fn entries_with_one_address_are_told_once() {
    let posts = json!({ "path": "posts", "route": "/blog/{name}" });
    let files = [
        ("posts/2023/a.md", ""),
        ("posts/2024/a.md", ""),
        ("posts/2023/b.md", ""),
        ("posts/2024/b.md", ""),
        ("posts/c.md", ""),
    ];
    let site = Site::new(ProjectType::Generic, json!({}), &[("posts", posts)], &files);
    assert_eq!(
        site.pages(),
        [
            "posts/2023/a.md /blog/a!",
            "posts/2023/b.md /blog/b!",
            "posts/2024/a.md /blog/a!",
            "posts/2024/b.md /blog/b!",
            "posts/c.md /blog/c",
        ]
    );
    assert_eq!(
        site.problems(),
        [
            ".posto/collections/posts.json: route gives posts/2023/a.md and posts/2024/a.md the \
          same address, /blog/a. Posto can't tell which of them is there. Add what sets them \
          apart, such as {folder} or {lang}"
        ]
    );
    let index = RouteIndex::new(site.routes(&[]), &[]);
    assert_eq!(index.file_at("/blog/a"), None);
    assert_eq!(index.file_at("/blog/c/"), Some("/site/posts/c.md"));
    assert_eq!(index.routes_of("/site/posts/2023/a.md")[0].route, "/blog/a");
    assert_eq!(index.files_at("/blog/a").count(), 2);
}

#[test]
fn entries_of_a_data_file_have_pages() {
    let entry = |id: &str, place: usize| {
        let entry = DataEntryRef {
            collection: "team".into(),
            id: id.into(),
            path: vec![place.into()],
            format: DataFormat::Json,
            identity: Default::default(),
        };
        FileEntry {
            path: "/site/data/team.json".into(),
            key: Some(entry.key("/site/data/team.json")),
            frontmatter: Some([("name".to_string(), format!("{id} x"))].into()),
            data_entry: Some(entry),
            ..FileEntry::default()
        }
    };
    let entries = [entry("ada", 0), entry("bob", 1)];
    let of = |route: &str| {
        let team = json!({ "dataFile": "data/team.json", "route": route });
        let files = [("data/team.json", r#"[{"id":"ada"},{"id":"bob"}]"#)];
        let site = Site::new(ProjectType::Generic, json!({}), &[("team", team)], &files);
        let routes = site.routes(&entries).into_iter();
        let routes: Vec<_> = routes.map(|page| (page.file, page.route)).collect();
        (routes, site.problems())
    };
    let key = |at: usize| entries[at].key().to_string();
    assert_eq!(
        of("/team/{id}"),
        (
            vec![(key(0), "/team/ada".into()), (key(1), "/team/bob".into())],
            vec![]
        )
    );
    let (routes, _) = of("/{fields.name|slug}");
    assert_eq!(routes[0].1, "/ada-x");
    let (routes, problems) = of("/team/{name}");
    assert_eq!(routes, []);
    assert_eq!(
        problems,
        [
            ".posto/collections/team.json: route has {name}, and the entries are all in \
          data/team.json. Use {id} or a field"
        ]
    );
}

#[test]
fn an_id_is_the_one_that_references_have() {
    let astro = [
        ("src/content.config.ts", CONTENT_CONFIG),
        (
            ".astro/collections/posts.schema.json",
            r#"{"type":"object","properties":{}}"#,
        ),
        ("src/posts/A Post.md", ""),
        ("src/posts/b.md", "---\nslug: own\n---\n"),
    ];
    let posts = json!({ "route": "/blog/{id}" });
    let site = Site::new(ProjectType::Astro, json!({}), &[("posts", posts)], &astro);
    assert_eq!(site.problems(), Vec::<String>::new());
    assert_eq!(
        site.pages(),
        [
            "src/posts/A Post.md /blog/a-post",
            "src/posts/b.md /blog/own"
        ]
    );
    let posts = json!({ "path": "posts", "route": "/blog/{id}" });
    let files = [("posts/a.md", "")];
    let site = Site::new(ProjectType::Generic, json!({}), &[("posts", posts)], &files);
    assert_eq!(site.pages(), Vec::<String>::new());
    assert_eq!(
        site.problems(),
        [
            ".posto/collections/posts.json: route has {id}, and Posto knows no IDs of these \
          entries. Use {path} or a field"
        ]
    );
}
