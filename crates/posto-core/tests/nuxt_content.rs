//! Sites with Nuxt Content 3. What's expected of files and paths is what
//! version 3.17 has in its database for the same config.

mod project_support;

use posto_core::project::detect::{detect_project, ProjectType};
use posto_core::project::routes::SiteFiles;
use posto_core::project::{Project, ProjectComponents, SiteView};
use posto_core::schema::matching::match_entry;
use posto_core::{Collection, EntryType, Field, FileEntry, FileGroup, SiteConfig};
use project_support::MemoryIo;

const PACKAGE: (&str, &str) = (
    "/site/package.json",
    r#"{"scripts": {"dev": "nuxt dev"}, "dependencies": {"nuxt": "^4.0.0", "@nuxt/content": "^3.0.0", "zod": "^4.0.0"}}"#,
);

struct Site {
    project: Project,
    config: SiteConfig,
    io: MemoryIo,
}

impl Site {
    fn new(files: &[(&str, &str)]) -> Self {
        let io = MemoryIo::new([PACKAGE].into_iter().chain(files.iter().copied()));
        let project = Project::from(detect_project("/site", &io).unwrap());
        let mut errors = Vec::new();
        let derived = project.derive("/site", &io, None, &mut errors);
        assert!(errors.is_empty() && derived.complete);
        let mut config = derived.config.unwrap();
        project.settle("/site", &mut config, &io);
        Self {
            project,
            config,
            io,
        }
    }

    /// One whose config has these collections.
    fn with(collections: &str) -> Self {
        let config = format!(
            "import {{ defineContentConfig, defineCollection, property }} from '@nuxt/content'\n\
             import {{ z }} from 'zod'\n\
             export default defineContentConfig({{ collections: {{ {collections} }} }})"
        );
        Self::new(&[("/site/content.config.ts", &config)])
    }

    fn collection(&self, name: &str) -> &Collection {
        let mut content = self.config.content.iter();
        content.find(|entry| entry.name == name).unwrap()
    }

    fn said(&self) -> Vec<(&str, &str)> {
        let said = self.config.diagnostics.iter().flatten();
        said.map(|said| {
            (
                said.code.as_str(),
                said.collection.as_deref().unwrap_or_default(),
            )
        })
        .collect()
    }

    fn id(&self, path: &str) -> String {
        let path = format!("/site/{path}");
        let collection = match_entry(&self.config, "/site", &path).unwrap();
        let ids = self.project.entry_ids("/site", &self.config, collection);
        ids.unwrap().of(&path, None)
    }
}

fn kinds(fields: &[Field]) -> Vec<(&str, &str)> {
    let kinds = fields.iter();
    kinds
        .map(|field| (field.name.as_str(), field.kind.as_str()))
        .collect()
}

const PAGE: [(&str, &str); 4] = [
    ("title", "string"),
    ("description", "string"),
    ("navigation", "boolean"),
    ("seo", "object"),
];

#[test]
fn a_site_without_a_config_has_one_collection_of_pages() {
    let site = Site::new(&[("/site/content/1.guide/2.install.md", "# Install")]);
    assert_eq!(site.project.kind(), ProjectType::Nuxt);
    assert_eq!(
        site.project.source_names().collect::<Vec<_>>(),
        ["nuxt-content"]
    );
    let content = site.collection("content");
    assert_eq!(content.path, "content");
    assert_eq!(kinds(&content.fields), PAGE);
    assert_eq!(site.id("content/1.guide/2.install.md"), "/guide/install");
    assert_eq!(site.said(), []);
}

#[test]
fn sources_say_where_files_and_their_pages_are() {
    let site = Site::with(
        "docs: defineCollection({ type: 'page', source: { include: '1.docs/**', exclude: ['1.docs/secret/**'] } }),
         blog: defineCollection({ type: 'page', source: { include: 'blog/*.md', prefix: '/news' } }),
         home: defineCollection({ type: 'page', source: 'index.md' }),
         posts: defineCollection({ type: 'page', source: [{ include: 'm1/*.md', prefix: '/a', exclude: ['**/x.md'] }, { include: 'm2/*.md' }] }),
         other: defineCollection({ type: 'page', source: { include: '**/*.md', cwd: 'other' } }),
         both: defineCollection({ type: 'page', source: [{ include: 'q/*.md', cwd: 'packages/a' }, { include: 'r/*.md', cwd: 'packages/b' }] })",
    );
    assert_eq!(site.said(), []);
    for (path, name, id) in [
        ("content/1.docs/index.md", "docs", "/docs"),
        ("content/1.docs/2.a/1.b.md", "docs", "/docs/a/b"),
        ("content/blog/1.first.md", "blog", "/news/first"),
        ("content/index.md", "home", "/"),
        ("content/m1/a.md", "posts", "/a/a"),
        ("content/m2/x.md", "posts", "/m2/x"),
        ("other/o.md", "other", "/o"),
        ("packages/a/q/a.md", "both", "/q/a"),
        ("packages/b/r/a.md", "both", "/r/a"),
    ] {
        let own = match_entry(&site.config, "/site", &format!("/site/{path}"));
        assert_eq!(own.unwrap().name, name, "{path}");
        assert_eq!(site.id(path), id, "{path}");
    }
    for path in [
        "content/1.docs/secret/a.md",
        "content/m1/x.md",
        "content/a.md",
    ] {
        assert!(match_entry(&site.config, "/site", &format!("/site/{path}")).is_none());
    }
}

/// Many sites have a collection for each data file.
#[test]
fn a_source_can_be_one_file() {
    let site = Site::with(
        "index: defineCollection({ type: 'page', source: 'index.yml', schema: z.object({ hero: z.string() }) }),
         links: defineCollection({ type: 'data', source: 'links.csv' })",
    );
    let index = site.collection("index");
    assert_eq!(index.kind, EntryType::File);
    assert_eq!(index.path, "content/index.yml");
    assert!(index.data_file.is_some() && index.filename_fallback.is_none());
    assert_eq!(site.said(), [("unsupported-data", "links")]);
}

#[test]
fn schemas_are_read_with_what_nuxt_content_adds() {
    let site = Site::with(
        "blog: defineCollection({ type: 'page', source: 'blog/*.md', schema: z.object({
            date: z.date(),
            title: z.string(),
            rawbody: z.string(),
            cover: property(z.string()).editor({ input: 'media', label: 'Cover image' }),
            intro: property(z.string()).editor({ input: 'textarea', tooltip: 'Short' }).optional(),
            secret: property(z.string()).editor({ hidden: true }),
            hero: property(z.object({})).inherit('components/Hero.vue'),
         }) })",
    );
    let blog = site.collection("blog");
    assert_eq!(
        kinds(&blog.fields),
        [
            ("title", "string"),
            ("description", "string"),
            ("date", "date"),
            ("cover", "image"),
            ("intro", "text"),
            ("secret", "string"),
            ("hero", "unsupported"),
            ("navigation", "boolean"),
            ("seo", "object"),
        ]
    );
    let field = |name: &str| blog.fields.iter().find(|field| field.name == name).unwrap();
    // Nuxt Content makes a title of the first heading, or of the file's name.
    assert_eq!(field("title").required, None);
    assert_eq!(field("date").required, Some(true));
    assert_eq!(field("intro").description.as_deref(), Some("Short"));
    assert_eq!(field("secret").hidden, Some(true));
    assert_eq!(field("hero").options.unread, Some(true));
    assert_eq!(site.said(), [("unread-fields", "blog")]);
}

#[test]
fn the_seo_modules_add_their_fields() {
    let config = "
        import { defineContentConfig, defineCollection, z } from '@nuxt/content'
        import { asSeoCollection, defineSitemapSchema } from '@nuxtjs/seo/content'
        export default defineContentConfig({ collections: {
            a: defineCollection(asSeoCollection({ type: 'page', source: 'a/*.md', schema: z.object({ tag: z.string() }) })),
            b: defineCollection({ type: 'page', source: 'b/*.md', schema: z.object({ sitemap: defineSitemapSchema() }) }),
        } })";
    let site = Site::new(&[("/site/content.config.ts", config)]);
    let names = |name: &str| {
        let fields = site.collection(name).fields.iter();
        fields.map(|field| field.name.clone()).collect::<Vec<_>>()
    };
    let own = names("a");
    for name in ["tag", "ogImage", "robots", "sitemap", "schemaOrg", "seo"] {
        assert!(own.iter().any(|own| own == name), "{name}");
    }
    assert!(names("b").contains(&"sitemap".to_string()));
    let sitemap = &site.collection("b").fields[2];
    assert_eq!((sitemap.kind.as_str(), sitemap.required), ("object", None));
}

#[test]
fn what_cannot_be_read_is_said() {
    let site = Site::with(
        "remote: defineCollection({ type: 'page', source: { repository: 'https://example.com/a/b', include: '**' } }),
         made: defineCollection({ type: 'data', source: defineCollectionSource({ getKeys, getItem }) }),
         picked: defineCollection({ type: 'page', source: globs() }),
         drafts: defineCollection({ type: 'page', source: { include: 'd/*.md', exclude: drafts() } }),
         'bad-name': defineCollection({ type: 'page', source: 'bad/**' }),
         typed: defineCollection({ type: 'page', source: 't/*.md', schema: v.object({}) })",
    );
    let mut said = site.said();
    said.sort_by_key(|(_, name)| *name);
    assert_eq!(
        said,
        [
            ("invalid-name", "bad-name"),
            ("unread-exclude", "drafts"),
            ("unresolved-collection", "made"),
            ("unresolved-collection", "picked"),
            ("unresolved-collection", "remote"),
            ("unread-schema", "typed"),
        ]
    );
    // The fields of every page are still known.
    assert_eq!(kinds(&site.collection("typed").fields), PAGE);
    assert_eq!(site.collection("remote").unresolved, Some(true));

    let site = Site::new(&[(
        "/site/content.config.ts",
        "export default defineContentConfig({ collections: make() })",
    )]);
    assert_eq!(site.said(), [("unread-collections", "")]);
    assert!(site.config.content.is_empty());
}

#[test]
fn layers_have_collections_of_their_own() {
    let layer = |name: &str| {
        format!("export const collections = {{ {name}: defineCollection({{ type: 'page', source: '{name}/*.md' }}), same: defineCollection({{ type: 'page', source: '{name}-same/*.md' }}) }}")
    };
    let (own, base, shop) = (layer("own"), layer("base"), layer("shop"));
    let site = Site::new(&[
        (
            "/site/nuxt.config.ts",
            "export default defineNuxtConfig({ extends: ['./base'] })",
        ),
        ("/site/content.config.ts", &own),
        ("/site/base/content.config.ts", &base),
        ("/site/layers/shop/content.config.ts", &shop),
    ]);
    assert_eq!(site.said(), []);
    let has = |name: &str, glob: &str| {
        let entry = site.collection(name);
        (entry.path.clone(), entry.include.clone().unwrap())
            == (glob.into(), vec![format!("{name}/*.md")])
    };
    assert!(has("own", "content") && has("base", "base/content"));
    assert!(has("shop", "layers/shop/content"));
    // The site's own counts.
    assert_eq!(
        site.collection("same").include.clone().unwrap(),
        ["own-same/*.md"]
    );

    let site = Site::new(&[(
        "/site/nuxt.config.ts",
        "export default defineNuxtConfig({ extends: ['docus'] })",
    )]);
    assert_eq!(site.said(), [("unread-collections", "")]);
}

#[test]
fn version_2_is_not_read_as_version_3() {
    let io = MemoryIo::new([(
        "/site/package.json",
        r#"{"dependencies": {"@nuxt/content": "^2.13.0"}}"#,
    )]);
    let project = Project::from(detect_project("/site", &io).unwrap());
    let config = project.derive("/site", &io, None, &mut Vec::new()).config;
    let config = config.unwrap();
    assert!(config.content.is_empty());
    let said = config.diagnostics.unwrap();
    assert!(said[0].message.contains("Nuxt Content 2"));
}

/// `ProseImg` adds `app.baseURL` to an image, unless it's there already.
#[test]
fn documents_have_addresses_without_the_base() {
    let site = Site::new(&[(
        "/site/nuxt.config.ts",
        "export default defineNuxtConfig({ app: { baseURL: '/docs/' } })",
    )]);
    let layout = site.project.layout("/site", &site.io);
    assert_eq!(
        layout.url_of("/site", "/site/public/img/a.png").as_deref(),
        Some("/img/a.png")
    );
    let files = layout.files_at("/site", "/img/a.png");
    assert_eq!(files[0], "/site/public/img/a.png");
    // The pages of the preview have it.
    let server = site.project.dev_server("/site", &site.io).unwrap();
    assert_eq!(server.base_path, "/docs");
    // Nuxt itself doesn't.
    let nuxt = Project::from(ProjectType::Nuxt).layout("/site", &site.io);
    assert_eq!(
        nuxt.url_of("/site", "/site/public/a.png").as_deref(),
        Some("/docs/a.png")
    );
}

#[test]
fn pages_are_at_their_path_or_the_one_they_name() {
    let site = Site::new(&[
        ("/site/content/1.a.md", "# A"),
        ("/site/content/b.md", "---\npath: /custom\n---\n"),
        ("/site/content/2.d.yml", "title: D"),
        ("/site/content/e.json", "{\"path\": \"/own\"}"),
    ]);
    let file = |path: &str| FileEntry {
        path: format!("/site/{path}"),
        ..FileEntry::default()
    };
    let routes = site.project.file_routes(&SiteFiles {
        root: "/site",
        config: &site.config,
        groups: &[FileGroup {
            files: vec![
                file("content/1.a.md"),
                file("content/b.md"),
                file("content/2.d.yml"),
                file("content/e.json"),
                file("c.md"),
            ],
            ..FileGroup::default()
        }],
        io: &site.io,
    });
    // Whether the site shows them there is up to its components.
    assert!(routes.iter().all(|route| !route.certain));
    let routes: Vec<_> = routes.iter().map(|route| route.route.as_str()).collect();
    assert_eq!(routes, ["/a", "/custom", "/d", "/own"]);
}

#[test]
fn names_keep_their_number_and_code_names_pages() {
    let site = Site::with("blog: defineCollection({ type: 'page', source: 'blog/*.md' })");
    let name = |path: &str, wanted: &str| {
        let own = ("/site", &site.config);
        site.project
            .entry_name(own, &format!("/site/content/blog/{path}"), wanted)
    };
    assert_eq!(name("2.intro.md", "start.md"), "2.start.md");
    assert_eq!(name("2.intro.md", "3.start.md"), "3.start.md");
    assert_eq!(name("intro.md", "start.md"), "start.md");
    let code = "queryCollection('blog').path('/blog/a').first()\n\
                queryCollection(event, \"blog\")\n  .path(`/blog/b`)";
    let calls = site.project.entry_calls(&site.config, code).into_iter();
    let calls: Vec<_> = calls.map(|(name, id)| (name, &code[id])).collect();
    assert_eq!(
        calls,
        [("blog".into(), "/blog/a"), ("blog".into(), "/blog/b")]
    );
}

/// Also where `.posto/` has the collection, or none has the file.
#[test]
fn components_in_markdown_are_never_text() {
    let site = Site::with("blog: defineCollection({ type: 'page', source: 'blog/*.md' })");
    let view = SiteView {
        root: "/site",
        config: &site.config,
        io: &site.io,
    };
    for path in ["/site/content/blog/a.md", "/site/content/other.md"] {
        let syntax = site
            .project
            .body_syntax(&view, path, &ProjectComponents::default());
        assert!(
            syntax.unknown.is_some() && syntax.templates.output,
            "{path}"
        );
    }
    let output = site.project.output_paths("/site", &site.io);
    assert!(output.contains(&".data/content".to_string()));
}
