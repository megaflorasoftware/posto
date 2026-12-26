//! Which pages files make. The expected routes are what the frameworks
//! themselves serve or list for sites like these.

mod project_support;

use posto_core::frontmatter::scalar_frontmatter;
use posto_core::project::detect::{detect_project, ProjectType};
use posto_core::project::registry::project_adapter;
use posto_core::project::routes::{routes_equal, FileRoute, RouteIndex, SiteFiles};
use posto_core::{
    Collection, DataEntryRef, DataFile, DataFormat, Field, FileEntry, FileGroup, SiteConfig,
};
use project_support::MemoryIo;

type Files<'a> = &'a [(&'a str, &'a str)];

/// The site's pages, for the collections of its own config.
fn routes_of_config(files: Files) -> Vec<FileRoute> {
    routes_in(files, |io| {
        let kind = detect_project("/site", io).unwrap().kind;
        let derived = project_adapter(kind).load_derived_config("/site", io);
        derived.unwrap().unwrap().config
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
    project_adapter(kind).file_routes(&SiteFiles {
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
    let routes = project_adapter(ProjectType::Astro).file_routes(&SiteFiles {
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
        let list = project_adapter(ProjectType::Eleventy).page_list("/site", &io);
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
    let hugo = project_adapter(ProjectType::Hugo);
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
    let list = project_adapter(ProjectType::Eleventy).page_list("/site", &io);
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
