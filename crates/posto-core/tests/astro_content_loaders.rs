//! What the scanner reads from a content config, and the collections that
//! come out of it. `astro_content_props.rs` has the prop-type cases.

mod project_support;

use posto_core::astro::collections::build_astro_config;
use posto_core::astro::content_config::{ContentConfig, Location, ReferenceField};
use posto_core::astro::scan::scan_content_config;
use posto_core::mdx::{astro_prop_field, AstroPropTypeContext, ContentType, PropDef, PropType};
use posto_core::SiteConfig;
use project_support::{field, read_core_fixture, schemas, strings};

fn folder(base: &str, include: &[&str], exclude: &[&str]) -> Location {
    Location::Folder {
        base: base.into(),
        include: strings(include),
        exclude: strings(exclude),
    }
}

/// The location of the only collection in a config with this loader.
fn location(loader: &str) -> Location {
    let config = scan_content_config(&format!(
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
    scan_content_config(&read_core_fixture(&format!(
        "fixtures/content-config/{name}.txt"
    )))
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
        "loader: glob({ base: './src/' + 'cat', pattern: '**/*.md' }),",
        "loader: glob({ ...options, pattern: '**/*.md' }),",
        "loader: glob({ base: './src/blog', pattern: PATTERN }),",
        "loader: glob({ base: './src/blog', pattern: ['*.md', ...more] }),",
        "loader: glob({ base: '../shared', pattern: '**/*.md' }),",
        "loader: glob(options),",
        "loader: feedLoader({ url: 'https://example.com' }),",
        "loader: withDrafts(glob({ base: './src/blog', pattern: '**/*.md' })),",
        "loader: file(PATH),",
        "loader: file('src/data/pets.json', { parser: (text) => JSON.parse(text).dogs }),",
        "loader,",
        "...shared,",
    ] {
        assert!(!reason(loader).is_empty(), "{loader}");
    }
}

#[test]
fn reads_past_comments_strings_and_regular_expressions() {
    let config = scan_content_config(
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
    assert!(!config.collections["side-notes"].has_schema);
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
    let spread = scan_content_config(
        "const blog = defineCollection({});\nexport const collections = { blog, news, ...more };",
    );
    assert!(!spread.complete);
    assert!(matches!(
        spread.collections["news"].location,
        Location::Unresolved { .. }
    ));
    let hidden = scan_content_config("export { collections } from './collections';");
    assert_eq!(hidden, ContentConfig::default());
}

#[test]
fn references_and_images_are_found_by_path() {
    let config = scan_content_config(
        r#"
const seo = z.object({ image: image().optional() });
const base = ({ image }) => z.object({ cover: image(), by: reference('people') });
const blog = defineCollection({
  loader: glob({ base: 'src/blog', pattern: '*.md' }),
  schema: (ctx: SchemaContext) => base(ctx).extend({
    author: reference('people'),
    meta: z.object({ author: reference('orgs').optional(), tags: reference("topics").array() }),
    credits: z.array(z.object({ who: z.nullable(reference(`people`)), photo: ctx.image() })),
    seo,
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
    let config = scan_content_config(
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
    build_astro_config(&schemas, &config)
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
    assert_eq!(registry, ["customIds", "data", "posts", "remote"]);

    let diagnostics: Vec<(&str, &str)> = config
        .diagnostics
        .iter()
        .flatten()
        .map(|item| (item.collection.as_deref().unwrap_or(""), item.code.as_str()))
        .collect();
    assert_eq!(
        diagnostics,
        [
            ("remote", "unresolved-collection"),
            ("pending", "missing-schema")
        ]
    );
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
