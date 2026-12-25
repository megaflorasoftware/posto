//! Port of the loader cases in `packages/core/test/astro-content-props.test.ts`;
//! `astro_content_props.rs` has the prop-type cases.

use posto_core::astro::collections::{
    build_astro_config, parse_loader_config, LoaderKind, Loaders,
};
use posto_core::mdx::{astro_prop_field, AstroPropTypeContext, ContentType, PropDef, PropType};
use posto_core::{CollectionSchema, Field, PagesConfig};

fn loaders() -> Loaders {
    parse_loader_config(
        r#"
const posts = defineCollection({
  loader: glob({ pattern: '**/*.md', base: './src/data/posts' }),
  schema: z.object({ author: reference('customIds') }),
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
export const collections = { posts, customIds, data, remote };
"#,
    )
    .loaders
}

fn schema(name: &str, field: &str, kind: &str) -> CollectionSchema {
    CollectionSchema {
        name: name.into(),
        fields: vec![Field {
            name: field.into(),
            kind: kind.into(),
            ..Field::default()
        }],
    }
}

fn astro_config() -> PagesConfig {
    build_astro_config(
        &[
            schema("posts", "author", "reference"),
            schema("customIds", "title", "string"),
            schema("data", "title", "string"),
            schema("remote", "title", "string"),
        ],
        &loaders(),
        &[],
    )
}

#[test]
fn detects_loader_kinds_from_an_astro_content_config() {
    let loaders = loaders();
    assert_eq!(loaders["posts"].kind, LoaderKind::Glob);
    assert_eq!(loaders["customIds"].custom_ids, Some(true));
    assert_eq!(loaders["data"].kind, LoaderKind::File);
    assert_eq!(loaders["remote"].kind, LoaderKind::Custom);
}

#[test]
fn builds_sidebar_config_and_a_type_registry_from_loaders() {
    let config = astro_config();
    let names: Vec<&str> = config
        .content
        .iter()
        .map(|entry| entry.name.as_str())
        .collect();
    assert_eq!(names, ["posts", "customIds", "data"]);
    assert_eq!(
        config.content[2].data_file.as_ref().unwrap().path,
        "src/data/items.json"
    );
    let schemas: Vec<&str> = config
        .collection_schemas
        .iter()
        .flatten()
        .map(|entry| entry.name.as_str())
        .collect();
    assert_eq!(schemas, ["posts", "customIds", "data", "remote"]);
    assert_eq!(
        config.content[0].fields[0].kind, "string",
        "custom generated reference ids stay manual strings"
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
