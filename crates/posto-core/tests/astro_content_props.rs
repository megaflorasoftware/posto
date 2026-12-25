//! Port of the `mdx`/`propFields` cases in
//! `packages/core/test/astro-content-props.test.ts`. The loader-detection
//! cases there belong to `astro::collections` and are tested with it; the
//! custom-id case builds its context by hand instead.

use posto_core::mdx::*;
use posto_core::{
    Collection, CollectionSchema, EntryType, Field, ListOption, MediaLibrary, MetadataExtension,
};
use serde_json::Value;

fn field(name: &str, kind: &str) -> Field {
    Field {
        name: name.into(),
        kind: kind.into(),
        ..Field::default()
    }
}

fn required(mut field: Field) -> Field {
    field.required = Some(true);
    field
}

fn posts() -> Collection {
    Collection {
        name: "posts".into(),
        label: Some("Posts".into()),
        kind: EntryType::Collection,
        path: "src/content/posts".into(),
        fields: vec![
            required(field("title", "string")),
            Field {
                fields: Some(vec![required(field("name", "string"))]),
                ..field("author", "object")
            },
        ],
        ..Collection::default()
    }
}

fn authors() -> Collection {
    Collection {
        name: "authors".into(),
        kind: EntryType::Collection,
        path: "src/content/authors".into(),
        fields: vec![field("name", "string")],
        ..Collection::default()
    }
}

fn context() -> AstroPropTypeContext {
    let entries = vec![posts(), authors()];
    AstroPropTypeContext {
        collections: entries
            .iter()
            .map(|entry| CollectionSchema {
                name: entry.name.clone(),
                fields: entry.fields.clone(),
            })
            .collect(),
        editable_collections: Some(entries),
        media_libraries: None,
    }
}

const DEFS_SOURCE: &str = r#"---
import type {
  CollectionEntry as Entry,
  CollectionKey as Key,
  SchemaContext as Context,
} from 'astro:content';
import type * as Content from 'astro:content';

type Post = Entry<'posts'>;
type PostData = Post['data'];

interface Props {
  entry: Post;
  data: PostData;
  title: Entry<'posts'>['data']['title'];
  authorName: Content.CollectionEntry<'posts'>['data']['author']['name'];
  id: Entry<'posts'>['id'];
  filePath?: Entry<'posts'>['filePath'];
  collection: Entry<'posts'>['collection'];
  body?: Entry<'posts'>['body'];
  rendered?: Entry<'posts'>['rendered'];
  collectionKey: Key;
  context: Context;
  inlineKey: import('astro:content').CollectionKey;
}
---
<slot />"#;

fn prop<'a>(defs: &'a [AstroPropDef], name: &str) -> &'a AstroPropDef {
    defs.iter()
        .find(|def| def.name == name)
        .unwrap_or_else(|| panic!("missing prop {name}"))
}

fn resolve(name: &str) -> Option<Field> {
    let defs = parse_astro_props(DEFS_SOURCE, &[]);
    astro_prop_field(prop(&defs, name), Some(&context()))
}

fn option(field: &Field, key: &str) -> Option<Value> {
    serde_json::to_value(&field.options)
        .unwrap()
        .get(key)
        .cloned()
}

fn names(fields: &Option<Vec<Field>>) -> String {
    fields
        .iter()
        .flatten()
        .map(|f| f.name.as_str())
        .collect::<Vec<_>>()
        .join(",")
}

#[test]
fn resolves_aliased_collection_entry_types() {
    let defs = parse_astro_props(DEFS_SOURCE, &[]);
    assert_eq!(prop(&defs, "entry").kind, "CollectionEntry<'posts'>");
    assert_eq!(prop(&defs, "data").kind, "CollectionEntry<'posts'>['data']");
    assert_eq!(resolve("entry"), None, "full entries stay raw expressions");
}

#[test]
fn expands_entry_data_into_its_schema_fields() {
    let data = resolve("data").expect("entry data is an object form");
    assert_eq!(data.kind, "object");
    assert_eq!(names(&data.fields), "title,author");
    assert_eq!(resolve("title").map(|f| f.kind).as_deref(), Some("string"));
    assert_eq!(
        resolve("authorName").map(|f| f.kind).as_deref(),
        Some("string")
    );
}

#[test]
fn maps_astro_entry_metadata_accessors_to_fields() {
    let id = resolve("id").expect("id field");
    assert_eq!(id.kind, "reference");
    assert_eq!(option(&id, "idScheme"), Some("framework".into()));
    let file_path = resolve("filePath").expect("filePath field");
    assert_eq!(file_path.kind, "reference");
    assert_eq!(option(&file_path, "idScheme"), None);
    let collection = resolve("collection").expect("collection field");
    assert_eq!(
        option(&collection, "values"),
        Some(serde_json::json!(["posts"]))
    );
    assert_eq!(resolve("body").map(|f| f.kind).as_deref(), Some("text"));
    assert_eq!(resolve("rendered"), None, "rendered content stays raw");
}

#[test]
fn turns_collection_key_types_into_selectors() {
    for name in ["collectionKey", "inlineKey"] {
        let key = resolve(name).expect("a selector");
        assert_eq!(key.kind, "select");
        assert_eq!(
            option(&key, "values"),
            Some(serde_json::json!(["posts", "authors"]))
        );
    }
    assert_eq!(resolve("context"), None, "SchemaContext stays raw");
}

#[test]
fn expands_a_whole_props_data_alias() {
    let whole = parse_astro_props_type(
        "---\nimport type { CollectionEntry } from 'astro:content';\ntype PostData = CollectionEntry<'posts'>['data'];\ntype Props = PostData;\n---",
        &[],
    );
    assert_eq!(whole.as_deref(), Some("CollectionEntry<'posts'>['data']"));
    let def = AstroPropDef {
        name: "Props".into(),
        kind: whole.unwrap_or_default(),
        optional: false,
    };
    let field = astro_prop_field(&def, Some(&context())).expect("expands");
    assert_eq!(names(&field.fields), "title,author");
}

#[test]
fn keeps_custom_generated_entry_ids_as_manual_strings() {
    let custom = Collection {
        name: "customIds".into(),
        kind: EntryType::Collection,
        path: "src/data/custom".into(),
        opaque_entry_ids: Some(true),
        fields: vec![field("title", "string")],
        ..Collection::default()
    };
    let context = AstroPropTypeContext {
        collections: vec![CollectionSchema {
            name: "customIds".into(),
            fields: vec![field("title", "string")],
        }],
        editable_collections: Some(vec![custom]),
        media_libraries: None,
    };
    let def = AstroPropDef {
        name: "customId".into(),
        kind: "CollectionEntry<'customIds'>['id']".into(),
        optional: false,
    };
    let field = astro_prop_field(&def, Some(&context)).expect("a field");
    assert_eq!(field.kind, "string");
}

fn media_context(patterns: &[&str]) -> AstroPropTypeContext {
    AstroPropTypeContext {
        collections: vec![CollectionSchema {
            name: "media".into(),
            fields: vec![field("image", "image")],
        }],
        editable_collections: Some(Vec::new()),
        media_libraries: Some(vec![MediaLibrary {
            collection: "media".into(),
            base: "src/media".into(),
            patterns: patterns.iter().map(|p| p.to_string()).collect(),
            metadata_extensions: vec![MetadataExtension::Yml, MetadataExtension::Yaml],
            image_field_path: vec!["image".into()],
            fields: vec![field("image", "image"), field("alt", "string")],
            media_source: None,
        }]),
    }
}

#[test]
fn resolves_image_library_ids_without_adding_sidebar_content() {
    let def = AstroPropDef {
        name: "media".into(),
        kind: "CollectionEntry<'media'>['id']".into(),
        optional: false,
    };
    let context = media_context(&["**/*.{yml,yaml}", "!videos/**/*.{yml,yaml}"]);
    let field = astro_prop_field(&def, Some(&context)).expect("a field");
    assert_eq!(field.kind, "reference");
    assert_eq!(option(&field, "idScheme"), Some("framework".into()));
}

#[test]
fn resolves_media_ids_inside_object_and_array_shapes() {
    let defs = parse_astro_props(
        "---\nimport type { CollectionEntry } from 'astro:content';\ninterface Props {\n  mediaObject: { media: CollectionEntry<'media'>['id']; caption: string };\n  mediaIds: CollectionEntry<'media'>['id'][];\n  mediaItems: { media: CollectionEntry<'media'>['id']; caption: string }[];\n}\n---",
        &[],
    );
    let context = media_context(&["**/*.{yml,yaml}"]);
    let object = astro_prop_field(prop(&defs, "mediaObject"), Some(&context)).expect("object");
    assert_eq!(object.kind, "object");
    assert_eq!(
        object.fields.as_ref().map(|f| f[0].kind.as_str()),
        Some("reference")
    );
    let ids = astro_prop_field(prop(&defs, "mediaIds"), Some(&context)).expect("ids");
    assert_eq!(ids.kind, "reference");
    assert_eq!(ids.list, Some(ListOption::Enabled(true)));
    let items = astro_prop_field(prop(&defs, "mediaItems"), Some(&context)).expect("items");
    assert_eq!(items.kind, "object");
    assert_eq!(items.list, Some(ListOption::Enabled(true)));
    assert_eq!(
        items.fields.as_ref().map(|f| f[0].kind.as_str()),
        Some("reference")
    );
}

#[test]
fn resolves_media_ids_through_imported_component_types() {
    let exported = parse_astro_exported_type(
        "---\nimport type { CollectionEntry } from 'astro:content';\nexport interface PolaroidMediaItem {\n  media: CollectionEntry<'media'>['id'];\n  caption: string;\n}\n---",
        "PolaroidMediaItem",
    )
    .expect("exported component type resolves");
    let defs = parse_astro_props(
        "---\nimport type { PolaroidMediaItem } from './PolaroidStack.astro';\nexport interface Props { media: PolaroidMediaItem[] }\n---",
        &[("PolaroidMediaItem".to_string(), exported)],
    );
    let context = media_context(&["**/*.{yml,yaml}"]);
    let media = astro_prop_field(prop(&defs, "media"), Some(&context)).expect("media");
    assert_eq!(media.kind, "object");
    assert_eq!(media.list, Some(ListOption::Enabled(true)));
    assert_eq!(
        media.fields.as_ref().map(|f| f[0].kind.as_str()),
        Some("reference")
    );
}

#[test]
fn value_fits_checks_shapes() {
    let object = Field {
        fields: Some(vec![field("a", "number"), field("b", "string")]),
        ..field("o", "object")
    };
    let parsed = |src: &str| match prop_js_value(&MdxProp {
        name: "p".into(),
        value: src.into(),
        kind: MdxPropKind::Expression,
    }) {
        PropValue::Value(value) => value,
        PropValue::Unparsed => panic!("{src} should parse"),
    };
    assert!(value_fits(&object, &parsed("{ a: 1, b: 'x' }")));
    assert!(value_fits(&object, &parsed("{ a: 1 }")));
    assert!(!value_fits(&object, &parsed("{ a: 'one' }")));
    assert!(!value_fits(&object, &parsed("[1]")));
    let list = Field {
        list: Some(ListOption::Enabled(true)),
        ..field("l", "number")
    };
    assert!(value_fits(&list, &parsed("[1, 2, '']")));
    assert!(!value_fits(&list, &parsed("3")));
    assert!(value_fits(&list, &JsValue::Undefined));
    assert!(value_fits(&field("t", "text"), &parsed("{ any: 1 }")));
}
