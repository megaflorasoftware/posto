//! Sites with Content Collections, Velite or Fumadocs. What's expected of files, IDs
//! and pages is what Content Collections 0.15, Velite 0.4, and Next.js with Fumadocs
//! MDX 15 and 16 make of the same.

mod project_support;

use posto_core::media::paths::resolve_media;
use posto_core::project::detect::{detect_project, ProjectType};
use posto_core::project::routes::SiteFiles;
use posto_core::project::Project;
use posto_core::schema::matching::{belongs, match_entry};
use posto_core::{Collection, EntryType, Field, FileEntry, FileGroup, SiteConfig};
use project_support::MemoryIo;

struct Site {
    project: Project,
    config: SiteConfig,
    io: MemoryIo,
}

impl Site {
    /// A Next.js app with one of the libraries.
    fn new(library: &str, files: &[(&str, &str)]) -> Self {
        // A library can have its version with it.
        let (library, version) = library.split_once(' ').unwrap_or((library, "0"));
        let package = format!(
            r#"{{"scripts": {{"dev": "next dev"}}, "dependencies": {{"next": "16", "zod": "^4.0.0", "{library}": "{version}"}}}}"#
        );
        let package = [("/site/package.json", package.as_str())];
        let io = MemoryIo::new(package.into_iter().chain(files.iter().copied()));
        let project = Project::from(detect_project("/site", &io).unwrap());
        assert_eq!(project.kind(), ProjectType::Next);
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

    fn collection(&self, name: &str) -> &Collection {
        let mut content = self.config.content.iter();
        content.find(|entry| entry.name == name).unwrap()
    }

    fn said(&self) -> Vec<(&str, &str)> {
        let said = self.config.diagnostics.iter().flatten();
        said.map(|said| {
            let collection = said.collection.as_deref();
            (said.code.as_str(), collection.unwrap_or_default())
        })
        .collect()
    }

    fn id(&self, path: &str) -> String {
        let path = format!("/site/{path}");
        let collection = match_entry(&self.config, "/site", &path).unwrap();
        let ids = self.project.entry_ids("/site", &self.config, collection);
        ids.unwrap().of(&path, None)
    }

    fn has(&self, name: &str, path: &str) -> bool {
        belongs(self.collection(name), "/site", &format!("/site/{path}"))
    }
}

fn kinds(fields: &[Field]) -> Vec<(&str, &str)> {
    let kinds = fields.iter();
    kinds
        .map(|field| (field.name.as_str(), field.kind.as_str()))
        .collect()
}

const COLLECTIONS: &str = r#"
import { defineCollection, defineConfig, defineSingleton } from "@content-collections/core";
import { z } from "zod";
const posts = defineCollection({
  name: "posts", directory: "content/posts", include: ["**/*.md", "**/*.mdx"], exclude: "drafts/**",
  schema: z.object({ title: z.string(), date: z.coerce.date(), tags: z.array(z.string()).default([]), content: z.string() }),
  transform: (doc) => ({ ...doc, slug: make(doc) }),
});
const authors = defineCollection({ name: "authors", directory: "./content/authors/", include: "*.yml", parser: "yaml", schema: z.object({ name: z.string() }) });
const settings = defineSingleton({ name: "settings", filePath: "content/settings.json", parser: "json", schema: z.object({ theme: z.string() }) });
export default defineConfig({ content: [posts, authors, settings] });
"#;

#[test]
fn content_collections_have_a_folder_and_a_schema() {
    let site = Site::new(
        "@content-collections/core",
        &[("/site/content-collections.ts", COLLECTIONS)],
    );
    assert_eq!(site.said(), []);
    let posts = site.collection("posts");
    assert_eq!(posts.path, "content/posts");
    // The body isn't a field.
    assert_eq!(
        kinds(&posts.fields),
        [("title", "string"), ("date", "date"), ("tags", "string")]
    );
    assert!(site.has("posts", "content/posts/_u.md"));
    assert!(!site.has("posts", "content/posts/drafts/a.md"));
    for (path, id) in [
        ("a.md", "a"),
        ("Sub Dir/B c.mdx", "Sub Dir/B c"),
        ("x/index.md", "x"),
        ("x/index.fr.md", "x/index.fr"),
    ] {
        assert_eq!(site.id(&format!("content/posts/{path}")), id);
    }
    let settings = site.collection("settings");
    assert_eq!(settings.kind, EntryType::File);
    assert_eq!(settings.path, "content/settings.json");
    // An entry can be a data file.
    assert_eq!(
        kinds(&site.collection("authors").fields),
        [("name", "string")]
    );
    assert_eq!(site.id("content/authors/jane.yml"), "jane");
    let output = site.project.output_paths("/site", &site.io);
    assert!(output.contains(&".content-collections".to_string()));
}

#[test]
fn older_content_collections_give_the_schema_a_zod() {
    let config = r#"
        import { defineCollection, defineConfig } from "@content-collections/core";
        import { createDocSchema } from "@fumadocs/content-collections/configuration";
        const posts = defineCollection({ name: "posts", directory: "posts", include: "*.md",
          schema: (z) => ({ title: z.string(), date: z.date().optional() }) });
        const docs = defineCollection({ name: "docs", directory: "docs", include: "*.mdx",
          schema: (z) => ({ ...createDocSchema(z), order: z.number() }) });
        export default defineConfig({ collections: [posts, docs] });"#;
    let site = Site::new(
        "@content-collections/core",
        &[("/site/content-collections.ts", config)],
    );
    assert_eq!(site.said(), []);
    let posts = site.collection("posts");
    assert_eq!(
        kinds(&posts.fields),
        [("title", "string"), ("date", "date")]
    );
    assert_eq!(posts.fields[0].required, Some(true));
    assert_eq!(posts.fields[1].required, None);
    let docs = kinds(&site.collection("docs").fields).len();
    assert_eq!(docs, 5);
}

#[test]
fn what_content_collections_leaves_open_is_said() {
    let config = r#"
        import { defineCollection, defineConfig } from "@content-collections/core";
        import * as v from "valibot";
        const posts = defineCollection({ name: "posts", directory: "posts", include: "*.md", schema: v.object({ title: v.string() }) });
        const away = defineCollection({ name: "away", directory: "../posts", include: "*.md", schema: z.object({}) });
        export default defineConfig({ content: [posts, away, make()] });"#;
    let site = Site::new(
        "@content-collections/core",
        &[("/site/content-collections.ts", config)],
    );
    let mut said = site.said();
    said.sort();
    assert_eq!(
        said,
        [
            ("unread-collections", ""),
            ("unread-schema", "posts"),
            ("unresolved-collection", "away"),
        ]
    );
    // Its files are still listed.
    assert!(site.has("posts", "posts/a.md"));
}

const VELITE: &str = r#"
import { defineConfig, defineCollection, defineSchema, s } from 'velite'
const label = defineSchema(() => s.string().optional())
const posts = defineCollection({ name: 'Post', pattern: 'posts/**/*.md', schema: s.object({
  title: s.string().max(99), slug: s.slug('post'), date: s.isodate(), cover: s.image().optional(),
  banner: s.image({ absoluteRoot: 'public' }), label: label(), path: s.path(), meta: s.metadata(),
  excerpt: s.excerpt(), toc: s.toc(), body: s.markdown(), code: s.mdx(), raw: s.raw(),
}).transform(data => ({ ...data, permalink: `/blog/${data.slug}` })) })
export default defineConfig({
  root: './content',
  collections: {
    posts,
    tags: { name: 'Tag', pattern: 'tags/index.yml', schema: s.object({ name: s.string() }) },
    options: { name: 'Options', pattern: 'options/index.yml', single: true, schema: s.object({ name: s.string() }) },
    people: { name: 'Person', pattern: ['people/*.yml', '!people/x.yml'], schema: s.object({ bio: s.markdown() }) },
  },
})
"#;

fn velite() -> Site {
    Site::new(
        "velite",
        &[
            ("/site/velite.config.ts", VELITE),
            ("/site/content/tags/index.yml", "- name: One\n- name: Two\n"),
            ("/site/content/options/index.yml", "name: One\n"),
        ],
    )
}

#[test]
fn velite_has_patterns_from_its_root() {
    let site = velite();
    assert_eq!(site.said(), []);
    for (path, id) in [
        ("content/posts/a.md", "posts/a"),
        ("content/posts/_d/i.md", "posts/_d/i"),
        ("content/posts/x/index.md", "posts/x"),
    ] {
        assert_eq!(site.id(path), id);
    }
    // Velite always leaves these out.
    assert!(!site.has("posts", "content/posts/_a.md"));
    // A list has an entry for each of its items.
    let tags = site.collection("tags");
    assert!(tags.kind == EntryType::Collection && tags.data_file.is_some());
    let options = site.collection("options");
    assert!(options.kind == EntryType::File && options.data_file.is_some());
    let people = site.collection("people");
    assert!(site.has("people", "content/people/jane.yml"));
    assert!(!site.has("people", "content/people/x.yml"));
    // Without a body, it's a field like others.
    assert_eq!(kinds(&people.fields), [("bio", "text")]);
}

#[test]
fn velite_fills_in_what_it_makes_of_a_document() {
    let site = velite();
    let posts = site.collection("posts");
    assert_eq!(
        kinds(&posts.fields),
        [
            ("title", "string"),
            ("slug", "string"),
            ("date", "date"),
            ("cover", "image"),
            ("banner", "image"),
            ("label", "string"),
            ("excerpt", "text"),
        ]
    );
    let required = |name: &str| {
        let mut fields = posts.fields.iter();
        fields.find(|field| field.name == name).unwrap().required
    };
    assert_eq!(required("slug"), Some(true));
    assert_eq!(required("excerpt"), None);
}

/// `s.image()` can't have an address: Velite then leaves out the whole entry.
#[test]
fn velite_images_are_named_by_their_path() {
    let site = velite();
    let media = |name: &str| {
        let fields = &site.collection("posts").fields;
        let field = fields.iter().find(|field| field.name == name).unwrap();
        resolve_media(&site.config, field, None)
    };
    let cover = media("cover").unwrap();
    assert_eq!(
        (cover.input.as_str(), cover.relative),
        ("content", Some(true))
    );
    let banner = media("banner").unwrap();
    assert_eq!((banner.input.as_str(), banner.relative), ("public", None));
}

#[test]
fn what_velite_writes_is_not_content() {
    let site = velite();
    let output = site.project.output_paths("/site", &site.io);
    assert!(output.contains(&".velite".to_string()));
    assert!(output.contains(&"public/static".to_string()));
    // One at the top has the site's own files too.
    let config = "import { defineConfig } from 'velite'
        export default defineConfig({ output: { data: 'generated/data', assets: 'public' }, collections: {} })";
    let site = Site::new("velite", &[("/site/velite.config.ts", config)]);
    let output = site.project.output_paths("/site", &site.io);
    assert!(output.contains(&"generated/data".to_string()));
    assert!(!output.contains(&"public".to_string()));
}

const DOCS: [(&str, &str); 4] = [
    ("title", "string"),
    ("description", "string"),
    ("icon", "string"),
    ("full", "boolean"),
];

#[test]
fn fumadocs_defines_collections_in_its_config() {
    let config = r#"
        import { defineDocs, defineCollections, defineConfig, frontmatterSchema } from "fumadocs-mdx/config";
        import { z } from "zod";
        export const docs = defineDocs({ dir: "content/docs" });
        export const { docs: guides, meta: guidesMeta } = defineDocs({ dir: "content/guides", docs: { schema: frontmatterSchema.extend({ order: z.number() }) } });
        export const blog = defineCollections({ type: "doc", dir: "content/blog", files: ["*.mdx", "!draft.mdx"], schema: ({ path }) => z.object({ title: z.string(), date: z.coerce.date() }) });
        export default defineConfig({});"#;
    let loader = r#"
        import { docs } from "@/.source";
        import { loader } from "fumadocs-core/source";
        import { blog } from "fumadocs-mdx:collections/server";
        import { i18n } from "./i18n";
        import { docsRoute } from "./shared";
        export const source = loader({ baseUrl: docsRoute, source: docs.toFumadocsSource() });
        export const posts = loader({ i18n, baseUrl: "/blog", source: toFumadocsSource(blog, []) });"#;
    let site = Site::new(
        "fumadocs-mdx ^14.0.0",
        &[
            ("/site/source.config.ts", config),
            ("/site/lib/source.ts", loader),
            ("/site/lib/shared.ts", "export const docsRoute = '/docs';"),
        ],
    );
    assert_eq!(site.said(), []);
    let docs = site.collection("docs");
    assert_eq!(kinds(&docs.fields), DOCS);
    assert_eq!(docs.fields[0].required, Some(true));
    assert_eq!(docs.filename_fallback.as_deref(), Some("{primary}.mdx"));
    assert_eq!(docs.pages[0].url, "/docs");
    // Its addresses have a language, which Posto doesn't work out.
    assert!(site.collection("blog").pages.is_empty());
    assert!(site.has("blog", "content/blog/a.mdx") && !site.has("blog", "content/blog/draft.mdx"));
    assert_eq!(site.collection("guides").fields.len(), 5);
    // Files that only order the pages beside them aren't entries.
    let names = site.config.content.iter().map(|entry| entry.name.as_str());
    assert_eq!(names.collect::<Vec<_>>(), ["docs", "guides", "blog"]);
}

/// From version 15, any module can.
#[test]
fn fumadocs_defines_collections_where_they_are_used() {
    let module = r#"
        import { loader } from "fumadocs-core/source";
        import { defineDocs } from "fumadocs-mdx/macro";
        import { pageSchema } from "fumadocs-core/source/schema";
        import { z } from "zod";
        const docs = defineDocs({ docs: { schema: pageSchema.extend({ index: z.boolean().default(false) }) } });
        export const source = loader(docs.toFumadocsSource(), { baseUrl: "/docs" });"#;
    let site = Site::new(
        "fumadocs-mdx ^16.1.0",
        &[
            ("/site/source.config.ts", "export default defineConfig()"),
            ("/site/src/lib/docs.ts", module),
        ],
    );
    assert_eq!(site.said(), []);
    let docs = site.collection("docs");
    assert_eq!(docs.path, "content/docs");
    assert_eq!(docs.fields[0].required, None);
    let expected = [
        ("index.mdx", "/docs"),
        ("a.mdx", "/docs/a"),
        ("guide.mdx", "/docs/guide"),
        ("guide/index.mdx", "/docs/guide/index"),
        ("guide/1.intro.mdx", "/docs/guide/1.intro"),
        ("(group)/b.mdx", "/docs/b"),
        ("x/(y)/z.md", "/docs/x/z"),
        ("y/index.mdx", "/docs/y"),
        ("Sub Dir/B c.mdx", "/docs/Sub%20Dir/B%20c"),
        ("d.fr.mdx", "/docs/d.fr"),
        ("_u/v.mdx", "/docs/_u/v"),
        ("_w.mdx", "/docs/_w"),
    ];
    let file = |path: &str| FileEntry {
        path: format!("/site/content/docs/{path}"),
        ..FileEntry::default()
    };
    let routes = site.project.file_routes(&SiteFiles {
        root: "/site",
        config: &site.config,
        groups: &[FileGroup {
            files: expected.iter().map(|(path, _)| file(path)).collect(),
            ..FileGroup::default()
        }],
        io: &site.io,
    });
    assert!(routes.iter().all(|route| !route.certain));
    let routes: Vec<_> = routes.iter().map(|route| route.route.as_str()).collect();
    assert_eq!(routes, expected.map(|(_, page)| page));
    for path in [".dot/q.mdx", ".hid.mdx", "meta.json", "notes.txt"] {
        assert!(!site.has("docs", &format!("content/docs/{path}")), "{path}");
    }
}

/// `![](/docs/a.png)` would import `public/docs/a.png`, and the page isn't built.
#[test]
fn fumadocs_images_have_no_base_path() {
    let site = Site::new(
        "fumadocs-mdx",
        &[(
            "/site/next.config.mjs",
            "export default { basePath: '/docs' }",
        )],
    );
    let layout = site.project.layout("/site", &site.io);
    let url = layout.url_of("/site", "/site/public/a.png");
    assert_eq!(url.as_deref(), Some("/a.png"));
    // Where its collections are isn't known.
    assert_eq!(site.said(), [("unread-collections", "")]);
}
