//! What is read from a content config, and the collections that
//! come out of it. `astro_content_props.rs` has the prop-type cases.

mod project_support;

use posto_core::mdx::{astro_prop_field, AstroPropTypeContext, ContentType, PropDef, PropType};
use posto_core::project::astro::collections::{build_astro_config, settle_references};
use posto_core::project::schemas::content_config::{ContentConfig, Location, ReferenceField};
use posto_core::SiteConfig;
use project_support::{content_config, content_config_of, field, read_fixture, schemas, strings};

fn folder(base: &str, include: &[&str], exclude: &[&str]) -> Location {
    Location::Folder {
        base: base.into(),
        include: strings(include),
        exclude: strings(exclude),
    }
}

/// The location of the only collection in a config with this loader.
fn location(loader: &str) -> Location {
    let config = content_config(&format!(
        "const blog = defineCollection({{ {loader} schema: z.object({{}}) }});\nexport const collections = {{ blog }};"
    ));
    config.collections["blog"].location.clone()
}

fn reason(loader: &str) -> String {
    match location(loader) {
        Location::Unresolved { reason } => reason,
        other => panic!("{loader} resolved to {other:?}"),
    }
}

fn reference(path: &[&str], collection: &str) -> ReferenceField {
    ReferenceField {
        path: strings(path),
        collection: collection.into(),
    }
}

fn fixture(name: &str) -> ContentConfig {
    content_config(&read_fixture(&format!("content-config/{name}.txt")))
}

#[test]
fn reads_the_fixture_configs() {
    let basic = fixture("basic");
    assert!(basic.complete);
    assert_eq!(
        basic.collections["posts"].location,
        folder("src/content/posts", &["**/*.md"], &[])
    );
    assert_eq!(
        fixture("file-loader").collections["authors"].location,
        Location::File {
            path: "src/data/authors.yaml".into()
        }
    );
    let references = fixture("references").collections;
    assert_eq!(
        references["posts"].location,
        folder("src/posts", &["**/*.md"], &["drafts/**"])
    );
    assert_eq!(
        references["posts"].references,
        [reference(&["author"], "authors")]
    );
    assert!(references["authors"].custom_ids);
}

#[test]
fn a_location_that_is_not_written_out_is_unresolved() {
    for loader in [
        "loader: glob({ base: BASE, pattern: '**/*.md' }),",
        "loader: glob({ base: `${ROOT}/docs`, pattern: '**/*.md' }),",
        "loader: glob({ ...options, pattern: '**/*.md' }),",
        "loader: glob({ base: './src/blog', pattern: PATTERN }),",
        "loader: glob({ base: './src/blog', pattern: ['*.md', ...more] }),",
        "loader: glob({ base: '../shared', pattern: '**/*.md' }),",
        "loader: glob(options),",
        "loader: feedLoader({ url: 'https://example.com' }),",
        "loader: withDrafts(glob({ base: './src/blog', pattern: '**/*.md' })),",
        "loader: file(PATH),",
        "loader,",
        "...shared,",
    ] {
        assert!(!reason(loader).is_empty(), "{loader}");
    }
}

#[test]
fn reads_past_comments_strings_and_regular_expressions() {
    let config = content_config(
        r#"
// const blog = defineCollection({ loader: glob({ base: './old', pattern: '*.md' }) });
const blog = defineCollection({
  // Don't move this folder :(
  loader: glob({ /* base: './older', */ base: './src/blog/', pattern: '**/*.md' }), // 1)
  schema: z.object({
    title: z.string().describe('smile :('),
    slug: z.string().regex(/^[^"'(/]+\/$/i),
    author: reference('people'), // author: reference('old')
  }),
});
export const collections: Record<string, any> = {
  blog, // it's the blog
  // docs,
  "side-notes": defineCollection({ loader: file("./src/data/notes.json") }),
} satisfies Record<string, any>;
"#,
    );
    assert!(config.complete);
    let names: Vec<&String> = config.collections.keys().collect();
    assert_eq!(names, ["blog", "side-notes"]);
    let blog = &config.collections["blog"];
    assert_eq!(blog.location, folder("src/blog", &["**/*.md"], &[]));
    assert_eq!(blog.references, [reference(&["author"], "people")]);
    assert_eq!(
        config
            .regex_flags
            .get(r#"^[^"'(/]+\/$"#)
            .map(String::as_str),
        Some("i")
    );
    assert_eq!(config.collections["side-notes"].schema, None);
}

#[test]
fn without_a_loader_astro_uses_the_folder_named_after_the_collection() {
    assert_eq!(
        location("type: 'content',"),
        folder("src/content/blog", &[], &["**/_*", "**/_*/**"])
    );
    // Without a base, a glob starts at the site's own folder.
    assert_eq!(
        location("loader: glob({ pattern: 'notes/**/*.md' }),"),
        folder("", &["notes/**/*.md"], &[])
    );
}

#[test]
fn names_that_cannot_all_be_read_leave_the_config_incomplete() {
    let spread = content_config(
        "const blog = defineCollection({});\nexport const collections = { blog, news, ...more };",
    );
    assert!(!spread.complete);
    assert!(matches!(
        spread.collections["news"].location,
        Location::Unresolved { .. }
    ));
    for source in [
        "export { collections } from './collections';",
        "export const collections = await load();",
        "const blog = defineCollection({ loader: glob({ base: './src",
    ] {
        let hidden = content_config(source);
        assert!(!hidden.complete && hidden.problem.is_some(), "{source}");
        assert!(hidden.collections.is_empty(), "{source}");
    }
    assert!(content_config_of([]).problem.is_some());
}

const HEADER: &str = "import { defineCollection, reference as ref } from 'astro:content';
import * as loaders from 'astro/loaders';
import { z } from 'astro/zod';
";

#[test]
fn locations_are_followed_through_constants_and_helpers() {
    let config = content_config(&format!(
        r#"{HEADER}
const ROOT = './src' as const;
const paths = {{ docs: `${{ROOT}}/docs`, md: '**/*.md' }};
const more = ['*.mdx', '!drafts/**'];
const md = (dir: string, pattern = paths.md) => loaders.glob({{ base: './src/data/' + dir, pattern }});
function section(dir, schema) {{
  const base = `${{ROOT}}/${{dir}}`;
  return defineCollection({{ loader: loaders.glob({{ base, pattern: ['*.md', ...more] }}), schema }});
}}
const options = {{ base: ROOT + '/notes', pattern: paths.md }};
const collections = {{
  docs: defineCollection({{ loader: loaders.glob({{ base: paths.docs, pattern: paths.md }}) }}),
  blog: defineCollection({{ loader: md('blog') }}),
  guides: section('guides'),
  notes: defineCollection({{ loader: loaders.glob({{ ...options, pattern: '*.md' }}) }}),
  near: defineCollection({{ loader: loaders.glob({{ base: new URL('./near', import.meta.url), pattern: '*.md' }}) }}),
}} satisfies Record<string, unknown>;
export {{ collections }};
"#
    ));
    assert!(config.complete);
    let location = |name: &str| config.collections[name].location.clone();
    assert_eq!(location("docs"), folder("src/docs", &["**/*.md"], &[]));
    assert_eq!(location("blog"), folder("src/data/blog", &["**/*.md"], &[]));
    assert_eq!(
        location("guides"),
        folder("src/guides", &["*.md", "*.mdx"], &["drafts/**"])
    );
    assert_eq!(config.collections["guides"].schema, None);
    assert_eq!(location("notes"), folder("src/notes", &["*.md"], &[]));
    assert_eq!(location("near"), folder("src/near", &["*.md"], &[]));
}

#[test]
fn what_only_running_the_config_would_tell_stays_unresolved() {
    let config = content_config(&format!(
        r#"{HEADER}
let base = './src/a';
base = './src/b';
const glob = (options) => custom(options);
const at = (dir = 'src/default') => loaders.glob({{ base: dir, pattern: '*.md' }});
const pick = (kind) => {{ if (kind) return './src/x'; return './src/y'; }};
export const collections = {{
  changed: defineCollection({{ loader: loaders.glob({{ base, pattern: '*.md' }}) }}),
  chosen: defineCollection({{ loader: loaders.glob({{ base: pick(true), pattern: '*.md' }}) }}),
  setting: defineCollection({{ loader: loaders.glob({{ base: process.env.DIR, pattern: '*.md' }}) }}),
  // Named like Astro's, but the site's own.
  own: defineCollection({{ loader: glob({{ base: './src/own', pattern: '*.md' }}) }}),
  replaced: defineCollection({{ loader: loaders.glob({{ base: './src/r', pattern: '*.md', ...settings() }}) }}),
  self: defineCollection({{ loader: loop }}),
  spread: defineCollection({{ loader: at(...args) }}),
}};
const loop = loop;
"#
    ));
    for (name, collection) in &config.collections {
        assert!(
            matches!(collection.location, Location::Unresolved { .. }),
            "{name}: {:?}",
            collection.location
        );
    }
    assert_eq!(config.collections.len(), 7);
}

#[test]
fn collections_and_schemas_come_from_other_files() {
    let config = content_config_of([
        (
            "/site/src/content.config.ts",
            "export { all as collections } from './content/collections';",
        ),
        (
            "/site/tsconfig.json",
            r#"{ "compilerOptions": { "paths": { "@/*": ["./src/*"] } } } // aliases"#,
        ),
        (
            "/site/src/content/collections/index.ts",
            r#"
import { defineCollection } from 'astro:content';
import { glob } from 'astro/loaders';
import { postSchema, SLUG } from '@/schemas';
import * as paths from '../../paths.js';
import news from './news';
const posts = defineCollection({ loader: glob({ base: paths.POSTS, pattern: '*.md' }), schema: postSchema });
export const all = { posts, news };
"#,
        ),
        (
            "/site/src/content/collections/news.ts",
            r#"
import { glob } from 'astro/loaders';
import { defineCollection } from 'astro:content';
import { postSchema } from '@/schemas';
export default defineCollection({
  loader: glob({ base: './src/news', pattern: '*.md' }),
  schema: (context) => postSchema(context).omit({ author: true }),
});
"#,
        ),
        ("/site/src/paths.ts", "export const POSTS = './src/posts';"),
        (
            "/site/src/schemas.ts",
            r#"
import { reference, z } from 'astro:content';
import { SLUG } from './patterns';
export const postSchema = ({ image }) => z.object({
  cover: image(),
  author: reference('people'),
  slug: z.string().regex(SLUG).optional(),
});
"#,
        ),
        ("/site/src/patterns.ts", "export const SLUG = /^[a-z]+$/i;"),
    ]);
    assert!(config.complete);
    let posts = &config.collections["posts"];
    assert_eq!(posts.location, folder("src/posts", &["*.md"], &[]));
    assert_eq!(posts.references, [reference(&["author"], "people")]);
    assert_eq!(posts.images[0].path, ["cover"]);
    let news = &config.collections["news"];
    assert_eq!(news.location, folder("src/news", &["*.md"], &[]));
    assert_eq!(news.references, []);
    assert_eq!(news.images.len(), 1);
    assert_eq!(
        config.regex_flags.get("^[a-z]+$").map(String::as_str),
        Some("i")
    );
}

#[test]
fn schemas_built_from_other_schemas_keep_their_references_and_images() {
    let config = content_config(&format!(
        r#"{HEADER}
const base = ({{ image: img }}) => z.object({{ cover: img(), author: ref('people') }});
const shared = (image) => ({{ hero: image(), by: ref('people') }});
const nav = z.object({{ to: ref('pages'), children: z.lazy(() => z.array(nav)) }});
const blog = defineCollection({{
  loader: loaders.glob({{ base: 'src/blog', pattern: '*.md' }}),
  schema: (ctx) => {{
    const picture = z.object({{ src: ctx.image(), alt: z.string() }});
    return base(ctx).merge(z.object({{ editor: ref('people') }})).extend({{
      ...shared(ctx.image),
      ...picture.shape,
      author: z.string(),
      gallery: picture.array(),
      link: z.discriminatedUnion('type', [z.object({{ to: ref('pages') }}), z.object({{ href: z.string() }})]).optional(),
      either: ctx.image().or(z.string().url()),
      copy: picture.shape.src,
      nav,
    }});
  }},
}});
export const collections = {{ blog }};
"#
    ));
    let blog = &config.collections["blog"];
    let has = |path: &str| {
        let path: Vec<&str> = path.split('.').collect();
        let reference = blog.references.iter().find(|field| field.path == path);
        reference.map(|field| field.collection.as_str())
    };
    assert_eq!(has("editor"), Some("people"));
    assert_eq!(has("by"), Some("people"));
    assert_eq!(has("link.to"), Some("pages"));
    assert_eq!(has("nav.to"), Some("pages"));
    assert_eq!(has("nav.children.to"), Some("pages"));
    assert_eq!(has("author"), None, "replaced by a string");
    let mut images: Vec<(String, bool)> = blog
        .images
        .iter()
        .map(|image| (image.path.join("."), image.writable))
        .collect();
    images.sort();
    let expected = [
        ("copy", true),
        ("cover", true),
        ("either", true),
        ("gallery.src", false),
        ("hero", true),
        ("src", true),
    ];
    assert_eq!(images, expected.map(|(path, own)| (path.to_string(), own)));
}

#[test]
fn a_description_names_the_cdn_source_of_an_image() {
    let config = content_config(
        r#"
const NOTE = 'Hero art value=posto.media.cdn';
const blog = defineCollection({ schema: ({ image }) => z.object({
  a: image().describe("value=posto.media.cdn"),
  b: image().optional().describe(NOTE),
  c: z.optional(image().describe(`initial=schema.image.width value=posto.media.photo_cdn-2`)),
  d: image().meta({ description: 'value=posto.media.cdn' }),
  e: image().describe("Stored locally"),
  f: image().describe("value=posto.media.cdn.extra"),
  g: /* .describe("value=posto.media.cdn") */ image(),
}) });
export const collections = { blog };
"#,
    );
    let sources: Vec<Option<&str>> = config.collections["blog"]
        .images
        .iter()
        .map(|image| image.media_source.as_deref())
        .collect();
    let cdn = Some("cdn");
    assert_eq!(
        sources,
        [cdn, cdn, Some("photo_cdn-2"), cdn, None, None, None]
    );
}

#[test]
fn finds_the_config_in_the_sites_source_folder() {
    let astro = |config: &str| {
        content_config_of([
            ("/site/astro.config.mjs", config),
            (
                "/site/app/content.config.js",
                "import { docsLoader } from '@astrojs/starlight/loaders';
export const collections = { docs: defineCollection({ loader: docsLoader() }), old: defineCollection({}) };",
            ),
        ])
    };
    for config in [
        "import { defineConfig } from 'astro/config'; export default defineConfig({ srcDir: './app' });",
        "const srcDir = new URL('./app/', import.meta.url); export default { srcDir };",
        "const config = { srcDir: 'app', integrations: [mdx({ srcDir: './wrong' })] }; export default config;",
    ] {
        let config = astro(config);
        let Location::Folder { base, .. } = &config.collections["docs"].location else {
            panic!("{config:?}");
        };
        assert_eq!(base, "app/content/docs");
        assert_eq!(
            config.collections["old"].location,
            folder("app/content/old", &[], &["**/_*", "**/_*/**"])
        );
    }
    let unknown = astro("export default { srcDir: process.env.SRC };");
    assert!(unknown.problem.unwrap().contains("srcDir"));
}

#[test]
fn references_and_images_are_found_by_path() {
    let config = content_config(
        r#"
const seo = (image) => z.object({ image: image().optional() });
const base = ({ image }) => z.object({ cover: image(), by: reference('people') });
const blog = defineCollection({
  loader: glob({ base: 'src/blog', pattern: '*.md' }),
  schema: (ctx: SchemaContext) => base(ctx).extend({
    author: reference('people'),
    meta: z.object({ author: reference('orgs').optional(), tags: reference("topics").array() }),
    credits: z.array(z.object({ who: z.nullable(reference(`people`)), photo: ctx.image() })),
    seo: seo(ctx.image),
  }),
});
export const collections = { blog };
"#,
    );
    let blog = &config.collections["blog"];
    let mut references = blog.references.clone();
    references.sort_by(|a, b| a.path.cmp(&b.path));
    assert_eq!(
        references,
        [
            reference(&["author"], "people"),
            reference(&["by"], "people"),
            reference(&["credits", "who"], "people"),
            reference(&["meta", "author"], "orgs"),
            reference(&["meta", "tags"], "topics"),
        ]
    );
    let mut images: Vec<(String, bool)> = blog
        .images
        .iter()
        .map(|image| (image.path.join("."), image.writable))
        .collect();
    images.sort();
    assert_eq!(
        images,
        [
            ("cover".to_string(), true),
            ("credits.photo".to_string(), false),
            ("seo.image".to_string(), true)
        ]
    );
}

#[test]
fn a_saved_config_reads_back_the_same() {
    let config = fixture("references");
    let saved = serde_json::to_string(&config).unwrap();
    assert_eq!(
        serde_json::from_str::<ContentConfig>(&saved).unwrap(),
        config
    );
}

fn astro_config() -> SiteConfig {
    let config = content_config(
        r#"
const posts = defineCollection({
  loader: glob({ pattern: '**/*.md', base: './src/data/posts' }),
  schema: z.object({ author: reference('customIds'), editor: reference('data') }),
});
const customIds = defineCollection({
  loader: glob({ pattern: '**/*.md', base: './src/data/custom', generateId: ({ data }) => data.key }),
  schema: z.object({ title: z.string() }),
});
const data = defineCollection({
  loader: file('src/data/items.json'),
  schema: z.object({ title: z.string() }),
});
const remote = defineCollection({
  loader: remoteLoader(),
  schema: z.object({ title: z.string() }),
});
const pending = defineCollection({
  loader: glob({ pattern: '*.md', base: './src/pending' }),
  schema: z.object({ title: z.string() }),
});
const plain = defineCollection({ loader: glob({ pattern: '*.md', base: './src/plain' }) });
export const collections = { posts, customIds, data, remote, pending, plain };
"#,
    );
    let title = || vec![field("title", "string")];
    let mut schemas = schemas([
        (
            "posts",
            vec![field("author", "reference"), field("editor", "reference")],
        ),
        ("customIds", title()),
        ("data", title()),
        ("remote", title()),
        ("renamed", title()),
    ]);
    schemas.insert("unreadable".into(), None);
    let mut config = build_astro_config(&schemas, &config);
    settle_references(&mut config);
    config
}

#[test]
fn builds_collections_and_a_type_registry() {
    let config = astro_config();
    let collection = |name: &str| {
        config
            .content
            .iter()
            .find(|entry| entry.name == name)
            .unwrap_or_else(|| panic!("no collection {name}"))
    };
    // Neither `renamed` nor `unreadable` is in the config any more.
    assert_eq!(config.content.len(), 6);
    assert_eq!(
        collection("data").data_file.as_ref().unwrap().path,
        "src/data/items.json"
    );
    let posts = collection("posts");
    assert_eq!(posts.path, "src/data/posts");
    assert_eq!(posts.include, Some(strings(&["**/*.md"])));
    assert_eq!(
        posts.fields[0].kind, "string",
        "custom generated reference ids stay manual strings"
    );
    assert_eq!(posts.fields[1].options.collection.as_deref(), Some("data"));
    let remote = collection("remote");
    assert_eq!((remote.path.as_str(), remote.unresolved), ("", Some(true)));
    assert_eq!(collection("plain").fields, []);

    let registry: Vec<&str> = config
        .collection_schemas
        .iter()
        .flatten()
        .map(|entry| entry.name.as_str())
        .collect();
    // Astro hasn't written the schema of `pending` yet, so its source counts.
    assert_eq!(
        registry,
        ["customIds", "data", "posts", "remote", "pending"]
    );
    assert_eq!(collection("pending").fields[0].name, "title");

    let diagnostics: Vec<(&str, &str)> = config
        .diagnostics
        .iter()
        .flatten()
        .map(|item| (item.collection.as_deref().unwrap_or(""), item.code.as_str()))
        .collect();
    assert_eq!(diagnostics, [("remote", "unresolved-collection")]);
}

#[test]
fn schemas_without_a_readable_config_are_unresolved_rather_than_guessed() {
    let mut schemas = schemas([("posts", vec![field("author", "reference")])]);
    schemas.insert("odd".into(), None);
    let config = build_astro_config(&schemas, &ContentConfig::default());
    assert_eq!(config.content.len(), 2);
    for entry in &config.content {
        assert_eq!((entry.path.as_str(), entry.unresolved), ("", Some(true)));
    }
    let codes: Vec<String> = config
        .diagnostics
        .into_iter()
        .flatten()
        .map(|item| item.code)
        .collect();
    assert_eq!(
        codes,
        [
            "unsupported-schema",
            "unresolved-collection",
            "unresolved-collection",
            "unresolved-reference"
        ]
    );
}

#[test]
fn keeps_custom_generated_entry_ids_as_manual_strings() {
    let config = astro_config();
    let definition = PropDef {
        name: "customId".into(),
        optional: false,
        kind: PropType::Content(ContentType::Entry {
            collection: "customIds".into(),
            path: vec!["id".into()],
        }),
        text: "CollectionEntry<'customIds'>['id']".into(),
    };
    let context = AstroPropTypeContext {
        collections: config.collection_schemas.clone().unwrap_or_default(),
        editable_collections: Some(config.content.clone()),
        media_libraries: None,
    };
    assert_eq!(
        astro_prop_field(&definition, Some(&context)).unwrap().kind,
        "string"
    );
}

#[test]
fn the_sites_own_folder_is_not_an_unknown_one() {
    let config = content_config(
        "export const collections = { all: defineCollection({ loader: glob({ pattern: '*.md' }) }), odd: defineCollection({ loader: other() }) };",
    );
    let config = build_astro_config(&schemas([]), &config);
    let places: Vec<(&str, Option<bool>)> = config
        .content
        .iter()
        .map(|entry| (entry.path.as_str(), entry.unresolved))
        .collect();
    assert_eq!(places, [("", None), ("", Some(true))]);
}

#[test]
fn references_offer_only_entries_that_can_be_listed() {
    let config = content_config(
        r#"
const at = (pattern) => glob({ base: './src/x', pattern });
const schema = z.object({ name: z.string() });
export const collections = {
  posts: defineCollection({ loader: at('*.md'), schema: z.object({
    page: reference('pages'), person: reference('people'), photo: reference('photos'), far: reference('far'), entry: reference('list'),
  }) }),
  pages: defineCollection({ loader: at('*.{md,mdx}'), schema }),
  people: defineCollection({ loader: at('*.{yml,yaml}'), schema }),
  photos: defineCollection({ loader: at('*.yaml'), schema: ({ image }) => z.object({ src: image() }) }),
  far: defineCollection({ loader: remote(), schema }),
  list: defineCollection({ loader: file('src/list.json'), schema }),
};
"#,
    );
    let posts = ["page", "person", "photo", "far", "entry"].map(|name| field(name, "reference"));
    let mut config = build_astro_config(
        &schemas([
            ("posts", posts.to_vec()),
            ("photos", vec![field("src", "string")]),
        ]),
        &config,
    );
    settle_references(&mut config);
    let posts = config.content.iter().find(|entry| entry.name == "posts");
    let kinds: Vec<&str> = posts
        .unwrap()
        .fields
        .iter()
        .map(|field| field.kind.as_str())
        .collect();
    // An ID that can't be picked is typed.
    assert_eq!(
        kinds,
        ["reference", "reference", "reference", "string", "reference"]
    );
}
