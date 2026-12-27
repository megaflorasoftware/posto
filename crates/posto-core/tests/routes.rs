//! Which pages files make. The expected routes are what the frameworks
//! themselves serve or list for sites like these.

mod project_support;

use posto_core::frontmatter::scalar_frontmatter;
use posto_core::project::detect::{detect_project, ProjectType};
use posto_core::project::routes::{routes_equal, FileRoute, RouteIndex, SiteFiles};
use posto_core::project::Project;
use posto_core::{
    Collection, DataEntryRef, DataFile, DataFormat, Field, FileEntry, FileGroup, SiteConfig,
};
use project_support::MemoryIo;

type Files<'a> = &'a [(&'a str, &'a str)];

/// The site's pages, for the collections of its own config.
fn routes_of_config(files: Files) -> Vec<FileRoute> {
    routes_in(files, |io| {
        let kind = detect_project("/site", io).unwrap().kind;
        let mut errors = Vec::new();
        let derived = Project::from(kind).derive("/site", io, None, &mut errors);
        assert_eq!(errors, [""; 0]);
        derived.config.unwrap()
    })
}

/// The site's pages, for collections in these folders.
fn routes_with(files: Files, collections: &[(&str, &str)]) -> Vec<FileRoute> {
    let content = collections.iter().map(|(name, path)| Collection {
        name: name.to_string(),
        path: path.to_string(),
        unresolved: path.is_empty().then_some(true),
        fields: vec![Field {
            name: "title".into(),
            kind: "string".into(),
            ..Field::default()
        }],
        ..Collection::default()
    });
    let config = SiteConfig {
        content: content.collect(),
        ..SiteConfig::default()
    };
    routes_in(files, |_| config)
}

fn routes_in(files: Files, config: impl FnOnce(&MemoryIo) -> SiteConfig) -> Vec<FileRoute> {
    let files: Vec<_> = files
        .iter()
        .map(|(path, source)| (format!("/site/{path}"), *source))
        .collect();
    let io = MemoryIo::new(files.iter().map(|(path, source)| (&**path, *source)));
    let kind = detect_project("/site", &io).unwrap().kind;
    let entries = files.iter().map(|(path, source)| FileEntry {
        name: path.rsplit('/').next().unwrap().into(),
        path: path.clone(),
        frontmatter: scalar_frontmatter(source).map(|fields| fields.into_iter().collect()),
        ..FileEntry::default()
    });
    let groups = [FileGroup {
        files: entries.collect(),
        ..FileGroup::default()
    }];
    let config = config(&io);
    Project::from(kind).file_routes(&SiteFiles {
        root: "/site",
        config: &config,
        groups: &groups,
        io: &io,
    })
}

/// `file -> route`, with `?` after one that isn't certain.
fn shown(routes: &[FileRoute]) -> Vec<String> {
    let mut shown: Vec<_> = routes
        .iter()
        .map(|page| {
            let sure = if page.certain { "" } else { "?" };
            format!("{} -> {}{sure}", &page.file["/site/".len()..], page.route)
        })
        .collect();
    shown.sort();
    shown
}

fn routes(files: Files) -> Vec<String> {
    shown(&routes_with(files, &[]))
}

/// The pages of the entries in `src/content`, for a dynamic page there.
fn entry_routes(page: &str, source: &str, entries: Files) -> Vec<String> {
    let page = format!("src/pages/{page}");
    let source = format!("---\n{source}\n---\n<p>Don't</p>");
    let mut files = vec![("astro.config.mjs", ""), (&*page, &*source)];
    files.extend(entries);
    routes(&files)
}

#[test]
fn astro_pages_are_where_their_files_are() {
    assert_eq!(
        routes(&[
            ("astro.config.mjs", ""),
            ("src/pages/index.astro", ""),
            ("src/pages/about.md", ""),
            ("src/pages/blog/index.astro", ""),
            ("src/pages/blog/a.b.mdx", ""),
            ("src/pages/héllo wörld.md", ""),
            ("src/pages/_draft.md", ""),
            ("src/pages/_parts/a.astro", ""),
            ("src/pages/rss.xml.js", ""),
        ]),
        [
            "src/pages/about.md -> /about",
            "src/pages/blog/a.b.mdx -> /blog/a.b",
            "src/pages/blog/index.astro -> /blog",
            "src/pages/héllo wörld.md -> /h%C3%A9llo%20w%C3%B6rld",
            "src/pages/index.astro -> /",
        ]
    );
}

#[test]
fn astro_settings_move_pages() {
    let config = "const pages = './app';\nexport default defineConfig({ srcDir: pages, \
                  trailingSlash: 'always', i18n: { defaultLocale: 'en', \
                  locales: ['en', 'fr', { path: 'spanish', codes: ['es'] }], \
                  fallback: { fr: 'en' } } });";
    assert_eq!(
        routes(&[
            ("astro.config.mjs", config),
            ("app/pages/index.astro", ""),
            ("app/pages/about.astro", ""),
            ("app/pages/spanish/about.astro", ""),
            ("src/pages/old.astro", ""),
        ]),
        [
            "app/pages/about.astro -> /about/",
            "app/pages/about.astro -> /fr/about/?",
            "app/pages/index.astro -> /",
            "app/pages/index.astro -> /fr/?",
            "app/pages/spanish/about.astro -> /spanish/about/",
        ]
    );
}

#[test]
fn an_astro_source_folder_that_cant_be_read_has_no_pages() {
    let config = "export default { srcDir: process.env.SOURCE };";
    let files = [("astro.config.mjs", config), ("src/pages/a.astro", "")];
    assert_eq!(routes(&files), [""; 0]);
}

const POSTS: Files = &[
    ("src/content/blog/First Post.md", "---\ntitle: One\n---\n"),
    ("src/content/blog/2024/index.mdx", "---\ntitle: Two\n---\n"),
    (
        "src/content/blog/c.md",
        "---\nslug: été\npath: /x/c/\n---\n",
    ),
];

#[test]
fn astro_entries_are_where_a_dynamic_page_puts_them() {
    let by_id = [
        "src/content/blog/2024/index.mdx -> /posts/2024?",
        "src/content/blog/First Post.md -> /posts/first-post?",
        "src/content/blog/c.md -> /posts/%C3%A9t%C3%A9?",
    ];
    for source in [
        "export async function getStaticPaths() {\n  const posts = await getCollection('blog');\n  \
         return posts.map((post) => ({ params: { id: post.id }, props: { post } }));\n}\n\
         const others = await getCollection('others');",
        "export const getStaticPaths = (async () => (await getCollection(\"blog\", \
         ({ data }) => !data.draft)).map(({ id, data }) => ({ params: { id } }))) \
         satisfies GetStaticPaths;",
        "export async function getStaticPaths() {\n  const paths = [];\n  \
         for (const post of await getCollection('blog')) {\n    const { id } = post;\n    \
         paths.push({ params: { id: getPath(id, post.filePath) } });\n  }\n  return paths;\n}",
        "export async function getStaticPaths() {\n  const posts = await getCollection('blog');\n  \
         if (import.meta.env.DEV) {\n    console.log(posts);\n  }\n  \
         return Promise.all(posts.map(async (post) => {\n    \
         return { params: { id: String(post.id) } };\n  }));\n}",
        "export async function getStaticPaths() {\n  \
         return (await getCollection('blog')).reduce((paths, { id, data }) => {\n    \
         if (data.show) {\n      const path = { params: { id } };\n      paths.push(path);\n    }\n    \
         return paths;\n  }, []);\n}",
        "import { byWhim } from 'a-package';\nexport const getStaticPaths = byWhim('blog');",
        // Rendered on request.
        "const { id } = Astro.params;\nconst post = await getEntry('blog', id);",
    ] {
        assert_eq!(entry_routes("posts/[id].astro", source, POSTS), by_id, "{source}");
    }
}

#[test]
fn astro_parameters_can_come_from_fields() {
    let source = "export async function getStaticPaths() {\n  \
                  const posts = await getCollection('blog');\n  \
                  return posts.map((post) => ({ params: { slug: post.data.path.replace(/^\\//, '') } }));\n}";
    let expected = ["src/content/blog/c.md -> /x/c?"];
    assert_eq!(entry_routes("[...slug].astro", source, POSTS), expected);
    // Its folders don't fit in one.
    assert_eq!(entry_routes("[slug].astro", source, POSTS), [""; 0]);
}

#[test]
fn astro_parameters_can_name_an_entry_together() {
    let source = |params: &str| {
        format!(
            "export const getStaticPaths = (async () => {{\n  \
             const all = await getCollection('weeks');\n  \
             return all.filter((post) => post.data.public)\n    \
             .map((post) => ({{ params: {{ {params} }} }}));\n}}) satisfies GetStaticPaths;"
        )
    };
    let dates = source("year: post.data.year.toString(), week: post.data.week.toString()");
    let weeks: Files = &[
        (
            "src/content/weeks/2026-3.md",
            "---\nyear: 2026\nweek: 3\n---\n",
        ),
        (
            "src/content/weeks/2026-4.md",
            "---\nyear: 2026\nweek: 4\n---\n",
        ),
    ];
    assert_eq!(
        entry_routes("[year]/[week].astro", &dates, weeks),
        [
            "src/content/weeks/2026-3.md -> /2026/3?",
            "src/content/weeks/2026-4.md -> /2026/4?"
        ]
    );
    // Two entries on one page: it's a list of those.
    let shared: Files = &[
        weeks[0],
        ("src/content/weeks/more.md", weeks[0].1),
        weeks[1],
    ];
    assert_eq!(
        entry_routes("[year]/[week].astro", &dates, shared),
        Vec::<String>::new()
    );
    // One value alone is more likely to be a year's page than the only entry's.
    let years = source("year: post.data.year");
    let one_each: Files = &[
        weeks[0],
        ("src/content/weeks/b.md", "---\nyear: 2027\nweek: 1\n---\n"),
    ];
    assert_eq!(
        entry_routes("[year].astro", &years, one_each),
        Vec::<String>::new()
    );
}

#[test]
fn astro_parameters_can_share_an_id() {
    let source = "export async function getStaticPaths() {\n  \
                  const pages = await getCollection('blog');\n  return pages.map((page) => {\n    \
                  const [lang, ...slug] = page.id.split('/');\n    \
                  return { params: { lang, slug: slug.join('/') || undefined }, props: page };\n  \
                  });\n}";
    let entries: Files = &[
        ("src/content/blog/en/a/b.md", ""),
        ("src/content/blog/en/index.md", ""),
    ];
    assert_eq!(
        entry_routes("[lang]/blog/[...slug].astro", source, entries),
        [
            "src/content/blog/en/a/b.md -> /en/blog/a/b?",
            "src/content/blog/en/index.md -> /en/blog?",
        ]
    );
}

#[test]
fn astro_pages_of_several_entries_belong_to_none() {
    for source in [
        "export async function getStaticPaths({ paginate }) {\n  \
         return paginate(await getCollection('blog'), { pageSize: 2 });\n}",
        "export async function getStaticPaths() {\n  const posts = await getCollection('blog');\n  \
         const tags = new Set(posts.flatMap((post) => post.data.tags));\n  \
         return [...tags].map((id) => ({ params: { id } }));\n}",
        "export async function getStaticPaths() {\n  const posts = await getCollection('blog');\n  \
         return posts.map((post) => ({ params: { id: post.data.title } }));\n}",
        "export function getStaticPaths() {\n  return [{ params: { id: 'c' } }];\n}\n\
         const posts = await getCollection('blog');",
    ] {
        assert_eq!(entry_routes("tags/[id].astro", source, POSTS), [""; 0], "{source}");
    }
}

#[test]
fn astro_collections_can_be_read_in_another_file() {
    let page = "---\nimport { published } from '@/lib/posts';\n\
                export async function getStaticPaths() {\n  const posts = await published();\n  \
                return posts.map((post) => ({ params: { id: post.id } }));\n}\n---\n";
    let lib = "export const everyone = () => getCollection('people');\n\
               export async function published() {\n  \
               return (await getCollection('posts')).filter(({ data }) => !data.draft);\n}";
    let tsconfig =
        "{ // aliases\n \"compilerOptions\": { \"paths\": { \"@/*\": [\"./src/*\"] } } }";
    let found = routes_with(
        &[
            ("astro.config.mjs", ""),
            ("tsconfig.json", tsconfig),
            ("src/lib/posts.ts", lib),
            ("src/pages/writing/[id].astro", page),
            ("writing/a.md", ""),
            ("people/ada.md", ""),
        ],
        &[("posts", "writing"), ("people", "people")],
    );
    assert_eq!(shown(&found), ["writing/a.md -> /writing/a?"]);
}

#[test]
fn astro_entries_can_be_in_several_collections() {
    let page = |collection: &str| {
        format!(
            "---\nexport async function getStaticPaths() {{\n  \
             return (await getCollection('{collection}')).map((a) => ({{ params: {{ id: a.id }} }}));\n\
             }}\n---\n"
        )
    };
    let found = routes_with(
        &[
            ("astro.config.mjs", ""),
            ("src/pages/all/[id].astro", &page("all")),
            ("src/pages/news/[id].astro", &page("news")),
            ("src/pages/gone/[id].astro", &page("gone")),
            ("content/news/a.md", ""),
        ],
        &[("all", "content"), ("news", "content/news"), ("gone", "")],
    );
    // In `all` it's `news/a`, which doesn't fit in `[id]`.
    assert_eq!(shown(&found), ["content/news/a.md -> /news/a?"]);
}

#[test]
fn astro_entries_in_a_data_file_have_pages_of_their_own() {
    let page = "---\nexport const getStaticPaths = async () => (await getCollection('people'))\n  \
                .map((person) => ({ params: { name: person.id } }));\n---\n";
    let io = MemoryIo::new([
        ("/site/astro.config.mjs", ""),
        ("/site/src/pages/team/[name].astro", page),
    ]);
    let entry = |id: &str| FileEntry {
        path: "/site/src/data/people.json".into(),
        key: Some(format!("/site/src/data/people.json#people:{id}")),
        data_entry: Some(DataEntryRef {
            collection: "people".into(),
            id: id.into(),
            path: Vec::new(),
            format: DataFormat::Json,
            identity: Default::default(),
        }),
        ..FileEntry::default()
    };
    let groups = [FileGroup {
        files: vec![entry("ada"), entry("Bob B")],
        data_collection: Some("people".into()),
        ..FileGroup::default()
    }];
    let config = SiteConfig {
        content: vec![Collection {
            name: "people".into(),
            data_file: Some(DataFile {
                format: DataFormat::Json,
                path: "src/data/people.json".into(),
                positional: None,
            }),
            ..Collection::default()
        }],
        ..SiteConfig::default()
    };
    let routes = Project::from(ProjectType::Astro).file_routes(&SiteFiles {
        root: "/site",
        config: &config,
        groups: &groups,
        io: &io,
    });
    assert_eq!(
        shown(&routes),
        [
            "src/data/people.json#people:Bob B -> /team/Bob%20B?",
            "src/data/people.json#people:ada -> /team/ada?",
        ]
    );
}

#[test]
fn starlight_serves_docs_at_the_top() {
    let config = "import starlight from '@astrojs/starlight';\nexport default { integrations: [starlight({ title: 'D' })] };";
    assert_eq!(
        routes(&[
            ("astro.config.mjs", config),
            ("src/content/docs/index.mdx", ""),
            ("src/content/docs/getting-started.md", ""),
            ("src/content/docs/guides/One Two.md", ""),
            ("src/content/docs/fr/index.md", ""),
        ]),
        [
            "src/content/docs/fr/index.md -> /fr",
            "src/content/docs/getting-started.md -> /getting-started",
            "src/content/docs/guides/One Two.md -> /guides/one-two",
            "src/content/docs/index.mdx -> /",
        ]
    );
}

#[test]
fn eleventy_pages_are_below_the_input_folder() {
    let config = "export default function (config) {\n  return { dir: { input: 'src', output: 'public' } };\n}";
    assert_eq!(
        routes(&[
            ("eleventy.config.js", config),
            ("README.md", "# Site"),
            ("src/index.njk", ""),
            ("src/about.njk", "---\npermalink: /about-us/\n---\n"),
            ("src/hidden.md", "---\npermalink: false\n---\n"),
            (
                "src/tags.njk",
                "---\npermalink: \"/tags/{{ tag }}/\"\n---\n"
            ),
            ("src/feed.njk", "---\npermalink: /feed.xml\n---\n"),
            ("src/_includes/base.njk", ""),
            (
                "src/posts/posts.json",
                r#"{"permalink":"/writing/{{ page.fileSlug }}/"}"#
            ),
            ("src/posts/2024-02-01-hello.md", "Hello"),
            ("src/notes/2024-02-03-note.md", "Note"),
            ("src/notes/trip/trip.md", "Trip"),
            ("src/notes/page.html", "<p>"),
        ]),
        [
            "src/about.njk -> /about-us/?",
            "src/index.njk -> /?",
            "src/notes/2024-02-03-note.md -> /notes/2024-02-03-note/?",
            "src/notes/page.html -> /notes/page/?",
            "src/notes/trip/trip.md -> /notes/trip/?",
            "src/posts/2024-02-01-hello.md -> /writing/hello/?",
        ]
    );
}

/// Its `permalink` can be anything when only running it would tell.
#[test]
fn eleventy_pages_can_have_front_matter_in_javascript() {
    assert_eq!(
        routes(&[
            ("eleventy.config.js", ""),
            ("a.md", "---js\n{ permalink: '/one/' }\n---\n"),
            ("b.md", "---js\nconst permalink = path();\n---\n"),
            ("c.md", "---js\n{ title: 'C' }\n---\n"),
            ("d.md", "---js\n{ permalink: false }\n---\n"),
        ]),
        ["a.md -> /one/?", "c.md -> /c/?"]
    );
}

#[test]
fn hugo_pages_are_below_the_content_folder() {
    assert_eq!(
        routes(&[
            ("hugo.toml", ""),
            ("content/_index.md", "---\ntitle: Home\n---\n"),
            ("content/posts/_index.md", "+++\n+++\n"),
            ("content/posts/First Post.md", "+++\ntitle = 'One'\n+++\n"),
            ("content/posts/trip/index.md", "---\nslug: journey\n---\n"),
            ("content/about.md", "---\nurl: /me/\n---\n"),
            ("archetypes/default.md", "---\n---\n"),
        ]),
        [
            "content/_index.md -> /?",
            "content/about.md -> /me/?",
            "content/posts/First Post.md -> /posts/first-post/?",
            "content/posts/_index.md -> /posts/?",
            "content/posts/trip/index.md -> /posts/journey/?",
        ]
    );
}

/// Only a language that the site has can be in a file's name.
#[test]
fn hugo_names_can_have_dots() {
    let page = "---\ntitle: A\n---\n";
    let files: Files = &[
        ("content/announcing-3.6.md", page),
        ("content/about.en.md", page),
        ("content/notes/thing.fr.md", page),
    ];
    assert_eq!(
        routes(&[&[("hugo.toml", "")], files].concat()),
        [
            "content/about.en.md -> /about/?",
            "content/announcing-3.6.md -> /announcing-3.6/?",
            "content/notes/thing.fr.md -> /notes/thing.fr/?",
        ]
    );
    let config = "[languages.en]\n[languages.fr]\n[languages.de]\ndisabled = true\n";
    let more: Files = &[
        ("hugo.toml", config),
        ("content/notes/thing.1.2.fr.md", page),
        ("content/notes/thing.de.md", page),
        ("content/notes/x.fr.b.md", page),
    ];
    assert_eq!(
        routes(&[more, files].concat()),
        [
            "content/about.en.md -> /about/?",
            "content/announcing-3.6.md -> /announcing-3.6/?",
            "content/notes/thing.1.2.fr.md -> /fr/notes/thing.1.2/?",
            "content/notes/thing.fr.md -> /fr/notes/thing/?",
            "content/notes/x.fr.b.md -> /fr/notes/x/?",
        ]
    );
}

#[test]
fn hugo_makes_pages_of_files_without_front_matter() {
    assert_eq!(
        routes(&[
            ("hugo.toml", ""),
            ("content/bare.md", "No front matter"),
            ("content/notes/_index.md", "Nor here"),
            ("content/trip/index.md", ""),
            // It's a part of the page beside it.
            ("content/trip/more.md", "More"),
            ("content/trip/deep/more.md", "---\ntitle: More\n---\n"),
        ]),
        [
            "content/bare.md -> /bare/?",
            "content/notes/_index.md -> /notes/?",
            "content/trip/index.md -> /trip/?",
        ]
    );
    // To Hugo, all of this is one page.
    let home: Files = &[
        ("hugo.toml", ""),
        ("content/index.md", ""),
        ("content/a.md", ""),
        ("content/posts/b.md", ""),
    ];
    assert_eq!(routes(home), ["content/index.md -> /?"]);
}

#[test]
fn hugo_front_matter_moves_pages_however_its_written() {
    assert_eq!(
        routes(&[
            ("hugo.toml", ""),
            ("content/n/a.md", "---\nSlug: My Slug\n---\n"),
            ("content/n/b.md", "---\nslug: 123\n---\n"),
            ("content/n/c.md", "---\nslug: 1.50\n---\n"),
            ("content/n/d.md", "---\nURL: /Foo/Bar\n---\n"),
            ("content/n/e.md", "---\nurl: rel/One.html\n---\n"),
            ("content/n/Wh a  t_é!.md", ""),
            // Whether these move what's in them depends on Hugo's version.
            ("content/n/sec/_index.md", "---\nslug: moved\n---\n"),
            ("content/n/sec/a.md", ""),
        ]),
        [
            "content/n/Wh a  t_é!.md -> /n/wh-a--t_%C3%A9/?",
            "content/n/a.md -> /n/my-slug/?",
            "content/n/b.md -> /n/123/?",
            "content/n/c.md -> /n/1.5/?",
            "content/n/d.md -> /Foo/Bar/?",
            "content/n/e.md -> /rel/One.html?",
        ]
    );
    let config =
        "removePathAccents = true\ndisablePathToLower = true\n[languages.en]\n[languages.fr]\n";
    assert_eq!(
        routes(&[
            ("hugo.toml", config),
            ("content/n/Été One.md", ""),
            ("content/n/d.fr.md", "---\nurl: /Foo/Bar\n---\n"),
            ("content/n/e.fr.md", "---\nurl: rel/One.html\n---\n"),
        ]),
        [
            "content/n/d.fr.md -> /Foo/Bar/?",
            "content/n/e.fr.md -> /fr/rel/One.html?",
            "content/n/Été One.md -> /n/Ete-One/?",
        ]
    );
}

#[test]
fn hugo_permalinks_move_pages() {
    let config = r#"
[languages.en]
[languages.fr.permalinks.page]
posts = "/b/:slug/"
[permalinks]
old = "/o/:06/:Jan/:weekday/:yearday/:title/"
"/" = "/top/:contentbasename/"
[permalinks.page]
posts = "/a/:slugorcontentbasename/"
notes = "/n/:sectionslugs/:filename/"
docs = "/x/:sections[last]/:sections[1:]/:contentbasename"
[permalinks.section]
docs = "/dd/:slug/"
[permalinks.term]
tags = "/t/:slug/"
"#;
    assert_eq!(
        routes(&[
            ("hugo.toml", config),
            ("content/about.md", ""),
            ("content/posts/one.md", "---\ntitle: One T\n---\n"),
            ("content/posts/one.fr.md", "---\ntitle: Un T\n---\n"),
            ("content/posts/v.1.2.md", "---\nSlug: V 1\n---\n"),
            ("content/notes/_index.md", "---\ntitle: The Notes\n---\n"),
            ("content/notes/a.b.md", ""),
            // French has rules of its own, without one for these.
            ("content/notes/a.b.fr.md", ""),
            (
                "content/notes/sub/_index.md",
                "---\ntitle: S\nslug: Sub Slug\n---\n"
            ),
            ("content/notes/sub/deep/q.md", ""),
            ("content/notes/sub/bun/index.md", ""),
            (
                "content/old/a.md",
                "---\ntitle: \"C++ / C#: What%?\"\ndate: 2024-02-03T23:30:00-05:00\n---\n"
            ),
            // A folder is only a section with a page of its own.
            ("content/docs/a/b.md", ""),
            ("content/docs/c/_index.md", "---\ntitle: The C!\n---\n"),
            ("content/docs/c/b/index.md", ""),
            ("content/tags/_index.md", "---\ntitle: TT\n---\n"),
            (
                "content/tags/Big One/_index.md",
                "---\ntitle: Big & One\n---\n"
            ),
        ]),
        [
            "content/about.md -> /top/about/?",
            "content/docs/a/b.md -> /x/docs/b/?",
            "content/docs/c/_index.md -> /dd/the-c/?",
            "content/docs/c/b/index.md -> /x/c/c/b/?",
            "content/notes/_index.md -> /notes/?",
            "content/notes/a.b.fr.md -> /fr/notes/a.b/?",
            "content/notes/a.b.md -> /n/the-notes/a.b/?",
            "content/notes/sub/bun/index.md -> /n/the-notes/sub-slug/bun/?",
            "content/notes/sub/deep/q.md -> /n/the-notes/sub-slug/q/?",
            "content/old/a.md -> /o/24/feb/6/34/c-c-what/?",
            "content/posts/one.fr.md -> /fr/b/un-t/?",
            "content/posts/one.md -> /a/one/?",
            "content/posts/v.1.2.md -> /a/v-1/?",
            "content/tags/Big One/_index.md -> /t/big-one/?",
            "content/tags/_index.md -> /tags/?",
        ]
    );
}

#[test]
fn hugo_takes_dates_for_addresses_from_where_the_site_says() {
    let files: Files = &[
        ("content/posts/2024-02-03-hi.md", "---\ntitle: A\n---\n"),
        ("content/posts/2024-02-03-bun/index.md", ""),
        (
            "content/posts/z.md",
            "---\npublishDate: 2020-05-06T23:00:00Z\n---\n",
        ),
        (
            "content/posts/q.md",
            "+++\nDate = 2020-05-07T23:00:00Z\n+++\n",
        ),
    ];
    let config = "[permalinks]\nposts = '/:year/:month/:day/:slugorfilename/'\n";
    assert_eq!(
        routes(&[&[("hugo.toml", config)], files].concat()),
        [
            "content/posts/q.md -> /2020/05/07/q/?",
            "content/posts/z.md -> /2020/05/06/z/?",
        ]
    );
    let named = format!("{config}[frontmatter]\ndate = [':filename', ':default']\n");
    assert_eq!(
        routes(&[&[("hugo.toml", &*named)], files].concat()),
        [
            "content/posts/2024-02-03-bun/index.md -> /2024/02/03/bun/?",
            "content/posts/2024-02-03-hi.md -> /2024/02/03/hi/?",
            "content/posts/q.md -> /2020/05/07/q/?",
            "content/posts/z.md -> /2020/05/06/z/?",
        ]
    );
}

/// An address that can't be told isn't guessed, as Hugo will list it.
#[test]
fn hugo_permalinks_that_cant_be_told_give_no_page() {
    let file = ("content/posts/a/one.md", "---\ntitle: One\n---\n");
    for (config, expected) in [
        ("[permalinks]\nposts = '/:year/:slug/'", None),
        ("[permalinks]\nposts = '/:sectionslug/:slug/'", None),
        ("[permalinks]\nposts = '/:whim/:slug/'", None),
        // Hugo picks one of these at random.
        ("[permalinks]\nposts = '/a/:slug/'\n'posts/a' = '/b/:slug/'", None),
        ("[[permalinks]]\npattern = '/a/:slug/'\n[permalinks.target]\npath = '/{posts,posts/**}'\nenvironment = 'production'", None),
        ("[[permalinks]]\npattern = '/n/:slug/'\n[permalinks.target]\npath = '/notes/**'\nenvironment = 'production'\n\
          [[permalinks]]\npattern = '/p/:slug/'\n[permalinks.target]\npath = '/posts/**'\nkind = '{page,section}'\n\
          [[permalinks]]\npattern = '/all/:slug/'", Some("/p/one/")),
        ("permalinks = []", Some("/posts/a/one/")),
    ] {
        let expected: Vec<_> = expected
            .map(|route| format!("{} -> {route}?", file.0))
            .into_iter()
            .collect();
        assert_eq!(routes(&[("hugo.toml", config), file]), expected, "{config}");
    }
}

const JEKYLL: Files = &[
    ("Gemfile", "gem 'jekyll'"),
    ("index.html", "---\nlayout: default\n---\n"),
    ("raw.html", "<p>As it is"),
    ("raw.md", "# Not a page"),
    ("about.md", "---\npermalink: /about/\n---\n"),
    ("docs/setup.md", "---\n---\n"),
    ("docs/index.md", "---\n---\n"),
    ("_layouts/default.html", "---\n---\n"),
    (
        "_posts/2024-01-05-Welcome-home.markdown",
        "---\ncategories: News\n---\n",
    ),
    (
        "_posts/2024-01-06-second.md",
        "---\ndate: 2024-02-07\nslug: two\n---\n",
    ),
    (
        "travel/_posts/2024-01-08-far.md",
        "---\ncategories: [a, b c]\n---\n",
    ),
    ("_posts/2024-01-07-off.md", "---\npublished: false\n---\n"),
    ("_drafts/idea.md", "---\ndate: 2024-03-01\n---\n"),
    ("_recipes/soup.md", "---\ntitle: Soup\n---\n"),
    ("_notes/secret.md", "---\n---\n"),
];

fn jekyll(config: &str) -> Vec<String> {
    let mut files = vec![("_config.yml", config)];
    files.extend(JEKYLL);
    routes(&files)
}

#[test]
fn jekyll_pages_and_posts_keep_their_extension() {
    let config =
        "collections:\n  recipes:\n    output: true\n    permalink: /food/:name\n  notes: {}\n";
    assert_eq!(
        jekyll(config),
        [
            "_drafts/idea.md -> /2024/03/01/idea.html?",
            "_posts/2024-01-05-Welcome-home.markdown -> /news/2024/01/05/Welcome-home.html?",
            "_posts/2024-01-06-second.md -> /2024/02/07/two.html?",
            "_recipes/soup.md -> /food/soup?",
            "about.md -> /about/",
            "docs/index.md -> /docs/",
            "docs/setup.md -> /docs/setup.html",
            "index.html -> /",
            "raw.html -> /raw.html",
            "travel/_posts/2024-01-08-far.md -> /travel/a/b%20c/2024/01/08/far.html?",
        ]
    );
}

#[test]
fn jekyll_settings_move_pages() {
    let config = "permalink: pretty\ncollections:\n  recipes: {output: true}\ndefaults:\n  \
                  - scope: {path: '', type: posts}\n    values: {permalink: '/blog/:title/'}\n  \
                  - scope: {path: docs}\n    values: {permalink: '/help/:basename/'}\n\
                  exclude: [raw.html, _drafts]\n";
    assert_eq!(
        jekyll(config),
        [
            "_posts/2024-01-05-Welcome-home.markdown -> /blog/Welcome-home/?",
            "_posts/2024-01-06-second.md -> /blog/two/?",
            "_recipes/soup.md -> /recipes/soup/?",
            "about.md -> /about/",
            "docs/index.md -> /help/index/",
            "docs/setup.md -> /help/setup/",
            "index.html -> /",
            "travel/_posts/2024-01-08-far.md -> /blog/far/?",
        ]
    );
}

/// What Jekyll 4.4 makes of these, on a computer in any time zone.
#[test]
fn jekyll_has_dates_in_the_sites_time_zone() {
    let paths = |zone: &str| {
        let config = format!("timezone: {zone}\npermalink: /:month/:day/:hour:minute/:title/\n");
        let found = routes(&[
            ("_config.yml", &config),
            ("_posts/2024-01-05-day.md", "---\ndate: 2024-02-07\n---\n"),
            ("_posts/2024-01-05-named.md", "---\n---\n"),
            (
                "_posts/2024-01-05-off.md",
                "---\ndate: 2024-07-07 20:30:00 -0500\n---\n",
            ),
            (
                "_posts/2024-01-05-plain.md",
                "---\ndate: 2024-02-07 23:30:00\n---\n",
            ),
            (
                "_posts/2024-01-05-short.md",
                "---\ndate: 2024-02-07 23:30\n---\n",
            ),
            (
                "_posts/2024-01-05-z.md",
                "---\ndate: 2024-02-07T23:30:00Z\n---\n",
            ),
        ]);
        let paths = found
            .iter()
            .map(|page| page.split_once(" -> ").unwrap().1.to_string());
        paths.collect::<Vec<_>>()
    };
    let expected = |[off, plain, z]: [&str; 3]| {
        [
            "/02/07/0000/day/?".to_string(),
            "/01/05/0000/named/?".to_string(),
            format!("/{off}/off/?"),
            format!("/{plain}/plain/?"),
            "/02/07/2330/short/?".to_string(),
            format!("/{z}/z/?"),
        ]
    };
    for (zone, dates) in [
        ("Asia/Tokyo", ["07/08/1030", "02/08/0830", "02/08/0830"]),
        // With and without daylight saving time.
        (
            "America/New_York",
            ["07/07/2130", "02/07/1830", "02/07/1830"],
        ),
        ("EST5EDT", ["07/07/2130", "02/07/1830", "02/07/1830"]),
        ("UTC", ["07/08/0130", "02/07/2330", "02/07/2330"]),
        ("Nowhere/Land", ["07/08/0130", "02/07/2330", "02/07/2330"]),
    ] {
        assert_eq!(paths(zone), expected(dates), "{zone}");
    }
}

/// Without a Gemfile, GitHub builds the site with plugins of its own.
#[test]
fn jekyll_takes_other_types_for_markdown() {
    let page = "---\ntitle: A\n---\n";
    let config = "markdown_ext: 'md,txt'\ndefaults:\n  - scope: {path: pro}\n    \
                  values: {permalink: '/work/:basename/'}\n";
    assert_eq!(
        routes(&[
            ("_config.yml", config),
            ("Gemfile", ""),
            ("plain.txt", page),
            ("projects.md", page),
        ]),
        ["plain.txt -> /plain.html", "projects.md -> /work/projects/"]
    );
}

/// Eleventy 3 stops with an error when it has to list those.
#[test]
fn eleventy_lists_its_pages_without_those_in_javascript() {
    let formats = |files: Files| {
        let files: Vec<_> = files
            .iter()
            .map(|(path, text)| (format!("/site/{path}"), *text))
            .collect();
        let io = MemoryIo::new(files.iter().map(|(path, text)| (path.as_str(), *text)));
        let list = Project::from(ProjectType::Eleventy).page_list("/site", &io);
        let command = list.expect("a list").command;
        let formats = command.split_once(" --formats=");
        formats.map(|(_, formats)| formats.to_string())
    };
    let script = ("feed.11ty.js", "");
    assert_eq!(formats(&[("eleventy.config.js", "")]), None);
    let usual = formats(&[("eleventy.config.js", ""), script]);
    assert_eq!(usual.as_deref(), Some("md,njk,html,liquid"));
    for config in [
        "export default () => ({ templateFormats: ['md', '11ty.js'] });",
        "export default (c) => { c.setTemplateFormats('md, 11ty.js'); };",
    ] {
        let own = formats(&[("eleventy.config.js", config), script]);
        assert_eq!(own.as_deref(), Some("md"), "{config}");
    }
    // As 11ty.dev has it: plugins add formats too.
    let webc = "import webc from '@11ty/eleventy-plugin-webc';\nexport default (c) => {\n  \
                c.addPlugin(webc);\n  c.addTemplateFormats('css, 11ty.ts');\n  \
                return { templateFormats: ['html', 'njk', 'md', '11ty.js'] };\n};";
    let own = formats(&[("eleventy.config.js", webc), script]);
    assert_eq!(own.as_deref(), Some("html,njk,md,css,webc"));
    let none = "export default (c) => { c.setTemplateFormats(['md', 'njk']); };";
    assert_eq!(formats(&[("eleventy.config.js", none), script]), None);
    // The command line's go over the config's.
    let package = r#"{"scripts":{"start":"eleventy --formats=md,11ty.js,njk"}}"#;
    let own = formats(&[
        ("eleventy.config.js", webc),
        ("package.json", package),
        script,
    ]);
    assert_eq!(own.as_deref(), Some("md,njk"));
    let all = package.replace("md,11ty.js,njk", "'*'");
    let own = formats(&[("eleventy.config.js", webc), ("package.json", &all), script]);
    assert_eq!(own.as_deref(), Some("html,njk,md,css,webc"));
}

#[test]
fn eleventy_has_pages_in_webc_with_its_plugin() {
    let site = |config: &str| {
        routes(&[
            ("eleventy.config.js", config),
            ("a.webc", "---\npermalink: /one/\n---\n<p>"),
            ("_components/b.webc", "<b>"),
            ("parts/c.webc", "<i>"),
        ])
    };
    let page = "a.webc -> /one/?".to_string();
    assert_eq!(site("export default () => {};"), [""; 0]);
    let own = "const webc = require('@11ty/eleventy-plugin-webc');\nmodule.exports = (c) => { c.addPlugin(webc); };";
    assert_eq!(
        site(own),
        [page.clone(), "parts/c.webc -> /parts/c/?".into()]
    );
    let elsewhere = "import webc from '@11ty/eleventy-plugin-webc';\n\
                     export default (c) => { c.addPlugin(webc, { components: ['./parts/**/*.webc', 'npm:x/*.webc'] }); };";
    assert_eq!(
        site(elsewhere),
        ["_components/b.webc -> /_components/b/?".to_string(), page]
    );
}

#[test]
fn jekyll_on_github_makes_pages_of_all_markdown() {
    let files: Files = &[
        (
            "_config.yml",
            "include: [_pages]\nexclude: ['*.txt.md', docs/old]\n",
        ),
        ("README.md", "# Home"),
        ("guide.md", "# Guide"),
        ("LICENSE.md", "MIT"),
        ("notes.txt.md", "Excluded"),
        ("docs/README.md", "# Docs"),
        ("docs/index.md", "---\n---\n"),
        ("docs/old/a.md", "Excluded"),
        ("_pages/about.md", "---\npermalink: /about/\n---\n"),
        ("_other/a.md", "---\n---\n"),
        ("_posts/undated.md", "---\n---\n"),
    ];
    assert_eq!(
        routes(files),
        [
            "README.md -> /?",
            "_pages/about.md -> /about/",
            "docs/index.md -> /docs/",
            "guide.md -> /guide.html?",
        ]
    );
}

#[test]
fn a_site_without_a_framework_is_its_html_files() {
    let pages: Files = &[
        ("index.html", ""),
        ("blog/index.html", ""),
        ("docs/a.html", ""),
        ("docs/old-index.html", ""),
        ("notes.md", ""),
    ];
    assert_eq!(
        routes(pages),
        [
            "blog/index.html -> /blog/",
            "docs/a.html -> /docs/a.html",
            "docs/old-index.html -> /docs/old-index.html",
            "index.html -> /",
        ]
    );
    // Its own server may have them elsewhere.
    let package = ("package.json", r#"{"scripts":{"dev":"vite"}}"#);
    let found = routes(&[pages, &[package]].concat());
    assert!(found.iter().all(|page| page.ends_with('?')), "{found:?}");
}

fn page(file: &str, route: &str, certain: bool) -> FileRoute {
    FileRoute {
        file: file.into(),
        route: route.into(),
        certain,
        shared: false,
    }
}

#[test]
fn a_page_leads_back_to_its_file() {
    // As macOS may write it, with the accent apart.
    let name = "/caf\u{65}\u{301} au lait.html";
    let index = RouteIndex::new(
        vec![
            FileRoute::new("home.md", "/", true),
            FileRoute::new("a.md", name, false),
            page("guess.md", "/blog/x", false),
            page("sure.md", "/blog/x/", true),
            FileRoute::new("dots.md", "/notes/v1.2", true),
        ],
        &[page("feed.njk", "/feed.xml", true)],
    );
    for route in ["/", "/index.html"] {
        assert_eq!(index.file_at(route), Some("home.md"), "{route}");
    }
    for route in [
        "/caf%C3%A9%20au%20lait.html",
        "/café au lait",
        "/caf%c3%a9%20au%20lait/",
    ] {
        assert_eq!(index.file_at(route), Some("a.md"), "{route}");
    }
    assert_eq!(index.file_at("/blog/x?draft#top"), Some("sure.md"));
    assert_eq!(index.file_at("/blog"), None);
    assert_eq!(index.file_at("/feed.xml"), None);
    assert_eq!(index.file_at("/notes/v1.2"), Some("dots.md"));
    assert_eq!(index.certain_routes(), ["/", "/blog/x/", "/notes/v1.2"]);
}

#[test]
fn what_the_framework_lists_wins() {
    let conventional = vec![
        page("a.md", "/a/", false),
        page("draft.md", "/draft/", false),
        page("feed.njk", "/feed/", false),
    ];
    let listed = [
        page("a.md", "/b/", true),
        page("feed.njk", "/feed.xml", true),
        page("tags.njk", "/tags/x/", true),
        page("tags.njk", "/tags/y/", true),
    ];
    let index = RouteIndex::new(conventional, &listed);
    let routes = |file| -> Vec<_> { index.routes_of(file).into_iter().map(|p| p.route).collect() };
    assert_eq!(routes("a.md"), ["/b/"]);
    assert_eq!(index.file_at("/a/"), None);
    assert_eq!(routes("draft.md"), ["/draft/"]);
    assert_eq!(routes("feed.njk"), [""; 0]);
    assert_eq!(routes("tags.njk"), ["/tags/x/", "/tags/y/"]);
    assert_eq!(index.file_at("/tags/y"), Some("tags.njk"));
}

#[test]
fn routes_have_several_spellings() {
    assert!(routes_equal("/blog/first-post", "/blog/first-post/"));
    assert!(routes_equal("/", "/"));
    assert!(routes_equal("/a.html", "/a"));
    assert!(routes_equal("/a/index.html", "/a/"));
    assert!(routes_equal("/h%C3%A9", "/hé"));
    assert!(!routes_equal("/blog/first-post", "/blog/second-post/"));
}

#[test]
fn listed_addresses_become_routes() {
    let hugo = &Project::from(ProjectType::Hugo);
    let list = |package: &str| {
        let io = MemoryIo::new([("/site/package.json", package)]);
        hugo.page_list("/site", &io).unwrap()
    };
    let printed = "path,slug,title,date,permalink,kind\n\
                   content/_index.md,,Home,,https://x.dev/blog/,home\n\
                   /site/content/a.md,,A,,https://x.dev/blog/h%C3%A9/,page\n\
                   content/fr/a.md,,A,,https://fr.x.dev/a/,page\n\
                   /cache/theme/content/b.md,,B,,https://x.dev/blog/b/,page\n\
                   public/c.md,,C,,https://x.dev/blog/c/,page\n";
    let routes = list("{}").routes("/site", "/blog", &["public".into()], printed);
    assert_eq!(
        shown(&routes.unwrap()),
        ["content/_index.md -> /", "content/a.md -> /h%C3%A9/"]
    );
    assert_eq!(
        list("{}").command,
        "hugo list all --environment development"
    );
    let script =
        r#"{"scripts":{"dev":"X=1 hugo server -D --config a.toml,b.toml -e staging && x -c"}}"#;
    assert_eq!(
        list(script).command,
        "hugo list all --config a.toml,b.toml -e staging"
    );

    let io = MemoryIo::new([(
        "/site/package.json",
        r#"{"scripts":{"start":"npx @11ty/eleventy --serve --config=dev.js"}}"#,
    )]);
    let list = Project::from(ProjectType::Eleventy).page_list("/site", &io);
    let list = list.unwrap();
    assert_eq!(
        list.command,
        "eleventy --to=json --quiet --output=\"{scratch}\" --config=dev.js"
    );
    let printed = r#"[{"url":"/été/","inputPath":"./src/a.md"}]"#;
    let routes = list.routes("/site", "/docs", &[], printed).unwrap();
    assert_eq!(shown(&routes), ["src/a.md -> /%C3%A9t%C3%A9/"]);
}

/// What Astro 5.18, 6.4 and 7.5 gave for these files.
#[test]
fn astro_ids_of_slugs_and_of_collections_without_a_loader() {
    let page = |id: &str| {
        format!(
            "---\nexport async function getStaticPaths() {{\n  const all = await getCollection('old');\n  \
             return all.map((post) => ({{ params: {{ path: post.{id} }} }}));\n}}\n---"
        )
    };
    let config = |loader: &str| {
        format!("export const collections = {{ old: defineCollection({{ {loader} }}) }};")
    };
    let glob = config("loader: glob({ base: './src/content/old', pattern: '**/*.md' })");
    let none = config("type: 'content'");
    let compat = "export default { legacy: { collectionsBackwardsCompat: true } };";
    let found = |version: &str, astro: &str, config: &str, id: &str| {
        let package = format!(r#"{{ "dependencies": {{ "astro": "^{version}.0.0" }} }}"#);
        let page = page(id);
        let files: Files = &[
            ("astro.config.mjs", astro),
            ("package.json", &package),
            ("src/content.config.ts", config),
            ("src/content/old/2024/one.md", "---\nslug: my-old\n---\n"),
            ("src/content/old/2024/Two Old.md", "---\ntitle: Two\n---\n"),
            ("src/pages/[...path].astro", &page),
        ];
        let routes = routes_of_config(files).into_iter();
        let mut routes: Vec<_> = routes.map(|page| page.route).collect();
        routes.sort();
        routes
    };
    let by_slug = ["/2024/two-old", "/my-old"];
    let by_file = ["/2024/Two%20Old.md", "/2024/one.md"];
    // A slug replaces the whole ID, folders included.
    for version in ["5", "6", "7"] {
        assert_eq!(found(version, "", &glob, "id"), by_slug, "Astro {version}");
    }
    assert_eq!(found("5", "", &none, "slug"), by_slug);
    assert_eq!(found("5", "", &none, "id"), by_file);
    for version in ["6", "7"] {
        assert_eq!(
            found(version, compat, &none, "id"),
            ["/2024/Two%20Old.md", "/my-old"],
            "Astro {version}"
        );
    }
}
