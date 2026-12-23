//! Port of `packages/core/test/cdn-sources.test.ts`.

mod project_support;

use posto_core::astro::collections::{
    build_astro_config, parse_collection_schema, parse_loader_config,
};
use posto_core::media::sources::{
    cdn_object_for_url, cdn_object_key, cdn_object_url, closest_size, derived_image_sizes,
    media_source_annotation, parse_cdn_sources, srcset_for, DerivedImageSize, ImageDimensions,
};
use posto_core::pagescms::config::media_input_path;
use posto_core::posto::annotations::{field_default_annotation, FieldDefault, FieldDefaultSource};
use posto_core::posto::config::{
    merge_posto_config, parse_posto_index, update_posto_index_source, PostoConfig,
};
use posto_core::project::media_library::{
    discover_image_library_assets, image_detail_updates, image_dimension_fields, image_srcset,
    with_image_details, DetailUpdate, ImageDetails, ImageDimensionFields, ImageLibraryHealth,
    ImageLibraryMetadataFile, InitialFill,
};
use posto_core::{
    CdnSource, CollectionSchema, Field, ImageFormat, MediaEntry, MediaLibrary, MetadataExtension,
    PagesConfig,
};
use project_support::{field, strings};
use serde_json::{json, Map, Value};

fn bunny() -> Value {
    json!({
        "name": "cdn",
        "label": "CDN",
        "provider": "bunny",
        "bucket": "my-site-media",
        "region": "ny",
        "prefix": "/images/",
        "publicUrl": "https://media.example.com/",
    })
}

fn with(base: Value, change: Value) -> Value {
    let mut base = base.as_object().unwrap().clone();
    for (key, value) in change.as_object().unwrap() {
        base.insert(key.clone(), value.clone());
    }
    Value::Object(base)
}

fn sources(items: Value) -> Option<Vec<CdnSource>> {
    parse_cdn_sources(Some(&items))
}

#[test]
fn media_source_annotation_reads_sources() {
    for (expression, source) in [
        (r#"image().describe("value=posto.media.cdn")"#, "cdn"),
        (
            "image().describe('value=posto.media.photo_cdn-2')",
            "photo_cdn-2",
        ),
        (
            "image().optional().describe(`Hero art value=posto.media.cdn`)",
            "cdn",
        ),
        (
            "z.optional(image().describe(\"value=posto.media.cdn\tfor heroes\"))",
            "cdn",
        ),
        (
            r#"image().describe("initial=schema.image.width value=posto.media.cdn")"#,
            "cdn",
        ),
    ] {
        assert_eq!(
            media_source_annotation(expression).as_deref(),
            Some(source),
            "{expression}"
        );
    }
}

#[test]
fn media_source_annotation_ignores_others() {
    for expression in [
        "image()",
        r#"image().describe("Stored locally")"#,
        r#"image().describe("xvalue=posto.media.cdn")"#,
        r#"image().describe("value=posto.media.")"#,
        r#"image().describe("value=posto.media.cdn.extra")"#,
        r#"image().describe("initial=posto.media.cdn")"#,
        r#"image().describe("posto:media=cdn")"#,
        r#"/* .describe("value=posto.media") */ image()"#,
    ] {
        assert_eq!(media_source_annotation(expression), None, "{expression}");
    }
}

#[test]
fn normalizes_a_bunny_source() {
    let expected = with(
        bunny(),
        json!({ "prefix": "images", "publicUrl": "https://media.example.com" }),
    );
    let parsed = sources(json!([bunny()])).unwrap();
    assert_eq!(serde_json::to_value(&parsed).unwrap(), json!([expected]));
}

#[test]
fn keeps_s3_connection_settings() {
    let parsed = sources(json!([{
        "name": "r2",
        "provider": "s3",
        "bucket": "media",
        "region": "auto",
        "endpoint": "https://account.r2.cloudflarestorage.com/",
        "pathStyle": true,
        "publicUrl": "https://cdn.example.com/site",
    }]))
    .unwrap();
    assert_eq!(
        parsed[0].endpoint.as_deref(),
        Some("https://account.r2.cloudflarestorage.com")
    );
    assert_eq!(parsed[0].path_style, Some(true));
    assert_eq!(parsed[0].public_url, "https://cdn.example.com/site");
}

#[test]
fn drops_invalid_sources() {
    for (label, change) in [
        ("an unknown provider", json!({ "provider": "ftp" })),
        (
            "a name schemas cannot reference",
            json!({ "name": "my cdn" }),
        ),
        ("a missing bucket", json!({ "bucket": " " })),
        (
            "an insecure public URL",
            json!({ "publicUrl": "http://media.example.com" }),
        ),
        (
            "credentials in the public URL",
            json!({ "publicUrl": "https://user:secret@media.example.com" }),
        ),
        (
            "a query in the public URL",
            json!({ "publicUrl": "https://media.example.com?token=secret" }),
        ),
        (
            "a prefix that escapes its folder",
            json!({ "prefix": "images/../private" }),
        ),
        (
            "a Windows-style prefix",
            json!({ "prefix": "images\\private" }),
        ),
    ] {
        assert_eq!(sources(json!([with(bunny(), change)])), None, "{label}");
    }
}

#[test]
fn requires_an_https_endpoint_for_s3() {
    let source = with(bunny(), json!({ "provider": "s3" }));
    assert_eq!(sources(json!([source.clone()])), None);
    assert_eq!(
        sources(json!([with(
            source,
            json!({ "endpoint": "http://s3.example.com" })
        )])),
        None
    );
}

#[test]
fn keeps_valid_entries_and_the_first_definition_of_a_name() {
    let parsed = sources(json!([
        "invalid",
        bunny(),
        with(bunny(), json!({ "bucket": "ignored-duplicate" })),
        with(
            bunny(),
            json!({ "name": "archive", "bucket": "archive-media" })
        ),
    ]))
    .unwrap();
    let buckets: Vec<&str> = parsed.iter().map(|source| source.bucket.as_str()).collect();
    assert_eq!(buckets, ["my-site-media", "archive-media"]);
}

#[test]
fn ignores_a_value_that_is_not_a_list() {
    assert_eq!(sources(bunny()), None);
}

#[test]
fn posto_index_parses_sources_alongside_existing_settings() {
    let index = parse_posto_index(
        &json!({ "collections": { "order": ["posts"] }, "media": { "sources": [bunny()] } })
            .to_string(),
    );
    assert_eq!(index.collection_order, Some(strings(&["posts"])));
    assert_eq!(index.media_sources.unwrap()[0].name, "cdn");
}

#[test]
fn collection_order_updates_preserve_sources() {
    let source = json!({ "version": 0, "media": { "sources": [bunny()] } }).to_string();
    let updated = update_posto_index_source(Some(&source), &strings(&["posts"]));
    assert_eq!(
        parse_posto_index(&updated).media_sources.unwrap()[0].bucket,
        "my-site-media"
    );
}

fn bindings_config() -> PagesConfig {
    let loaders = parse_loader_config(
        r#"
const photos = defineCollection({
  loader: glob({ pattern: "**/*.yaml", base: "./src/data/photos" }),
  schema: ({ image }) => z.object({
    src: image().describe("value=posto.media.cdn"),
    alt: z.string(),
  }),
});
const local = defineCollection({
  loader: glob({ pattern: "**/*.yaml", base: "./src/data/local" }),
  schema: ({ image }) => z.object({ src: image() }),
});
const posts = defineCollection({
  loader: glob({ pattern: "**/*.md", base: "./src/content/posts" }),
  schema: ({ image }) => z.object({
    meta: z.object({ hero: image().optional().describe("value=posto.media.cdn") }),
  }),
});
export const collections = { photos, local, posts };
"#,
    )
    .loaders;
    build_astro_config(
        &[
            CollectionSchema {
                name: "photos".into(),
                fields: vec![field("src", "string"), field("alt", "string")],
            },
            CollectionSchema {
                name: "local".into(),
                fields: vec![field("src", "string")],
            },
            CollectionSchema {
                name: "posts".into(),
                fields: vec![Field {
                    fields: Some(vec![field("hero", "string")]),
                    ..field("meta", "object")
                }],
            },
        ],
        &loaders,
        &[],
    )
}

#[test]
fn carries_the_source_onto_libraries() {
    let config = bindings_config();
    let libraries = config.media_libraries.unwrap();
    let library = |name: &str| {
        libraries
            .iter()
            .find(|library| library.collection == name)
            .cloned()
    };
    assert_eq!(
        library("photos").unwrap().media_source.as_deref(),
        Some("cdn")
    );
    assert_eq!(library("local").unwrap().media_source, None);
}

#[test]
fn carries_the_source_onto_nested_image_fields() {
    let config = bindings_config();
    let posts = config
        .content
        .iter()
        .find(|entry| entry.name == "posts")
        .unwrap();
    let hero = &posts.fields[0].fields.as_ref().unwrap()[0];
    assert_eq!(hero.kind, "image");
    let options = hero.options.as_ref().unwrap();
    assert_eq!(options.get("mediaSource"), Some(&json!("cdn")));
    assert_eq!(options.get("media"), None);
}

#[test]
fn reports_each_collection_bound_to_an_undefined_source() {
    let merged = merge_posto_config(&bindings_config(), None);
    let mut unknown: Vec<String> = merged
        .diagnostics
        .unwrap()
        .into_iter()
        .filter(|item| item.code == "unknown-media-source")
        .filter_map(|item| item.collection)
        .collect();
    unknown.sort();
    assert_eq!(unknown, ["photos", "posts"]);
    assert_eq!(merged.cdn_sources, None);
}

#[test]
fn attaches_a_defined_source_without_diagnostics() {
    let posto = PostoConfig {
        media_sources: sources(json!([bunny()])),
        ..PostoConfig::default()
    };
    let merged = merge_posto_config(&bindings_config(), Some(&posto));
    assert_eq!(merged.cdn_sources.unwrap()[0].name, "cdn");
    assert!(!merged
        .diagnostics
        .unwrap()
        .iter()
        .any(|item| item.feature == "cdn-media"));
}

#[test]
fn cdn_object_keys() {
    let sha256 = "1a2b3c4d".repeat(8);
    for (prefix, folder, filename, key) in [
        (
            Some("images"),
            "trips",
            "harbor.jpg",
            "images/trips/harbor-1a2b3c4d.jpg",
        ),
        (None, "", "harbor.JPG", "harbor-1a2b3c4d.jpg"),
        (
            Some("images"),
            "My Trips/2026",
            "Sunset at Sea (1).jpeg",
            "images/My-Trips/2026/Sunset-at-Sea-1-1a2b3c4d.jpeg",
        ),
        (
            Some("images"),
            "../secret/./",
            "..hidden.png",
            "images/secret/hidden-1a2b3c4d.png",
        ),
        (
            Some("images"),
            "",
            "日本語.webp",
            "images/image-1a2b3c4d.webp",
        ),
        (
            Some("images"),
            "",
            "no-extension",
            "images/no-extension-1a2b3c4d",
        ),
    ] {
        assert_eq!(cdn_object_key(prefix, folder, filename, &sha256), key);
    }
}

#[test]
fn builds_public_urls_from_keys() {
    assert_eq!(
        cdn_object_url("https://media.example.com/site", "images/a-1a2b3c4d.jpg"),
        "https://media.example.com/site/images/a-1a2b3c4d.jpg"
    );
}

fn url_sources() -> Vec<CdnSource> {
    let mut second = with(
        bunny(),
        json!({ "name": "b", "publicUrl": "https://other.example.com" }),
    );
    second.as_object_mut().unwrap().remove("prefix");
    sources(json!([
        with(bunny(), json!({ "name": "a", "prefix": "images" })),
        second
    ]))
    .unwrap()
}

#[test]
fn finds_the_source_and_key_behind_a_url() {
    let sources = url_sources();
    let found = cdn_object_for_url(
        &sources,
        "https://media.example.com/images/a%20b-1a2b3c4d.jpg",
    )
    .unwrap();
    assert_eq!(found.source, &sources[0]);
    assert_eq!(found.key, "images/a b-1a2b3c4d.jpg");
    assert_eq!(
        cdn_object_for_url(&sources, "https://other.example.com/x.jpg")
            .unwrap()
            .source
            .name,
        "b"
    );
}

#[test]
fn rejects_foreign_or_unsafe_urls() {
    let sources = url_sources();
    for url in [
        "https://elsewhere.example.com/images/a.jpg",
        "https://media.example.com/private/a.jpg",
        "https://media.example.com/images/../secret.jpg",
        "https://media.example.com/images/%E0%A4%A.jpg",
        "https://media.example.com/images/",
    ] {
        assert_eq!(cdn_object_for_url(&sources, url), None, "{url}");
    }
}

fn from(value: &str, locked: bool) -> Option<Map<String, Value>> {
    json!({ "defaultFrom": { "field": ["asset", "src"], "value": value, "locked": locked } })
        .as_object()
        .cloned()
}

fn dimensions(width: u32, height: u32) -> Option<ImageDimensions> {
    Some(ImageDimensions { width, height })
}

fn details() -> ImageDetails {
    ImageDetails {
        dimensions: dimensions(40, 20),
        ..ImageDetails::default()
    }
}

fn nested_library(children: Vec<Field>) -> MediaLibrary {
    MediaLibrary {
        collection: "photos".into(),
        base: "src/data/photos".into(),
        patterns: strings(&["**/*.yaml"]),
        metadata_extensions: vec![MetadataExtension::Yaml],
        image_field_path: strings(&["asset", "src"]),
        fields: vec![Field {
            fields: Some(children),
            ..field("asset", "object")
        }],
        media_source: None,
    }
}

fn nested() -> MediaLibrary {
    nested_library(vec![
        field("src", "image"),
        Field {
            options: from("width", false),
            ..field("width", "number")
        },
        Field {
            options: from("height", false),
            ..field("height", "number")
        },
    ])
}

fn object(value: Value) -> Map<String, Value> {
    value.as_object().unwrap().clone()
}

#[test]
fn finds_annotated_dimension_fields_anywhere_in_the_entry() {
    assert_eq!(
        image_dimension_fields(&nested()),
        Some(ImageDimensionFields {
            width: vec![strings(&["asset", "width"])],
            height: vec![strings(&["asset", "height"])]
        })
    );
}

#[test]
fn ignores_fields_that_are_only_named_width_and_height() {
    let plain = nested_library(vec![
        field("src", "image"),
        field("width", "number"),
        field("height", "number"),
    ]);
    assert_eq!(image_dimension_fields(&plain), None);
    assert_eq!(
        with_image_details(&plain, &Map::new(), &details()),
        Map::new()
    );
}

#[test]
fn fills_empty_fields_without_changing_the_original_metadata() {
    let metadata = object(json!({ "asset": { "alt": "Harbor" } }));
    assert_eq!(
        Value::Object(with_image_details(&nested(), &metadata, &details())),
        json!({ "asset": { "alt": "Harbor", "width": 40, "height": 20 } })
    );
    assert_eq!(
        Value::Object(metadata),
        json!({ "asset": { "alt": "Harbor" } })
    );
}

#[test]
fn keeps_dimensions_that_are_already_set() {
    assert_eq!(
        Value::Object(with_image_details(
            &nested(),
            &object(json!({ "asset": { "width": 1200 } })),
            &details()
        )),
        json!({ "asset": { "width": 1200, "height": 20 } })
    );
}

#[test]
fn locked_fields_always_take_the_images_value() {
    let locked = nested_library(vec![
        field("src", "image"),
        Field {
            options: from("width", true),
            ..field("width", "number")
        },
    ]);
    assert_eq!(
        Value::Object(with_image_details(
            &locked,
            &object(json!({ "asset": { "width": 1200 } })),
            &details()
        )),
        json!({ "asset": { "width": 40 } })
    );
}

fn update(path: &[&str], value: Value) -> DetailUpdate {
    DetailUpdate {
        path: strings(path),
        value,
    }
}

#[test]
fn validation_fills_only_initial_fields_whose_key_is_missing() {
    let updates = |metadata: Value| {
        image_detail_updates(
            &nested(),
            &object(metadata),
            &details(),
            InitialFill::WhenMissing,
        )
    };
    assert_eq!(
        updates(json!({})),
        vec![
            update(&["asset", "width"], json!(40)),
            update(&["asset", "height"], json!(20))
        ]
    );
    assert_eq!(
        updates(json!({ "asset": { "width": null, "height": "" } })),
        vec![]
    );
    assert_eq!(
        updates(json!({ "asset": { "width": 1200 } })),
        vec![update(&["asset", "height"], json!(20))]
    );
    // Import treats empty values as unset.
    let import = image_detail_updates(
        &nested(),
        &object(json!({ "asset": { "width": null } })),
        &details(),
        InitialFill::WhenEmpty,
    );
    assert_eq!(import.len(), 2);
}

fn source(field: &[&str], value: FieldDefault, locked: bool) -> FieldDefaultSource {
    FieldDefaultSource {
        field: strings(field),
        value,
        locked,
    }
}

#[test]
fn parses_the_annotations_from_generated_schemas() {
    let fields = parse_collection_schema(
        "photos",
        &json!({
            "type": "object",
            "properties": {
                "width": { "type": "number", "description": "initial=schema.image.width" },
                "height": { "type": "number", "description": "initial=schema.image.height" },
            },
        })
        .to_string(),
    )
    .unwrap();
    let sources: Vec<Value> = fields
        .iter()
        .map(|field| field.options.as_ref().unwrap()["defaultFrom"].clone())
        .collect();
    assert_eq!(
        sources,
        [
            json!({ "field": ["image"], "value": "width", "locked": false }),
            json!({ "field": ["image"], "value": "height", "locked": false }),
        ]
    );
}

fn published_library() -> MediaLibrary {
    MediaLibrary {
        collection: "photos".into(),
        base: "src/data/photos".into(),
        patterns: strings(&["**/*.yaml"]),
        metadata_extensions: vec![MetadataExtension::Yaml],
        image_field_path: strings(&["src"]),
        fields: vec![],
        media_source: None,
    }
}

const PUBLISHED: &str = "https://media.example.com/images/harbor-1a2b3c4d.jpg";

fn entry(name: &str, src: &str) -> ImageLibraryMetadataFile {
    ImageLibraryMetadataFile {
        path: format!("/site/src/data/photos/{name}.yaml"),
        content: format!("src: {src}\nalt: Harbor\n"),
    }
}

#[test]
fn a_cdn_url_is_a_valid_library_image_with_no_local_path() {
    let assets = discover_image_library_assets::<&str>(
        &published_library(),
        "/site",
        &[entry("harbor", PUBLISHED)],
        &[],
    );
    assert_eq!(assets[0].image_path, None);
    assert_eq!(assets[0].image_url.as_deref(), Some(PUBLISHED));
    assert_eq!(assets[0].health, [ImageLibraryHealth::Valid]);
}

#[test]
fn entries_may_share_one_cdn_url() {
    let assets = discover_image_library_assets::<&str>(
        &published_library(),
        "/site",
        &[entry("one", PUBLISHED), entry("two", PUBLISHED)],
        &[],
    );
    let health: Vec<_> = assets.iter().map(|asset| asset.health.clone()).collect();
    assert_eq!(
        health,
        [
            vec![ImageLibraryHealth::Valid],
            vec![ImageLibraryHealth::Valid]
        ]
    );
}

#[test]
fn local_images_in_the_same_library_keep_their_local_path() {
    let assets = discover_image_library_assets(
        &published_library(),
        "/site",
        &[entry("local", "./local.jpg")],
        &["/site/src/data/photos/local.jpg"],
    );
    assert_eq!(
        assets[0].image_path.as_deref(),
        Some("/site/src/data/photos/local.jpg")
    );
    assert_eq!(assets[0].image_url, None);
}

#[test]
fn a_cdn_url_never_resolves_to_a_local_media_path() {
    let public = MediaEntry {
        name: "public".into(),
        input: "public".into(),
        output: "/".into(),
        ..MediaEntry::default()
    };
    assert_eq!(media_input_path("/site", &public, PUBLISHED, None), None);
}

#[test]
fn configs_without_cdn_media_pass_through_unchanged() {
    let config = PagesConfig::default();
    assert_eq!(merge_posto_config(&config, None), config);
    assert_eq!(
        merge_posto_config(&config, Some(&PostoConfig::default())),
        config
    );
}

#[test]
fn field_default_annotations() {
    let cases: [(Option<&str>, Option<FieldDefaultSource>); 11] = [
        (
            Some("initial=schema.image.capture-date"),
            Some(source(&["image"], FieldDefault::CaptureDate, false)),
        ),
        (
            Some("When it was taken. initial=schema.src.capture-date"),
            Some(source(&["src"], FieldDefault::CaptureDate, false)),
        ),
        (
            Some("initial=schema.asset.src.width"),
            Some(source(&["asset", "src"], FieldDefault::Width, false)),
        ),
        (
            Some("value=posto.media.cdn initial=schema.image.height"),
            Some(source(&["image"], FieldDefault::Height, false)),
        ),
        (
            Some("value=schema.image.width"),
            Some(source(&["image"], FieldDefault::Width, true)),
        ),
        (Some("initial=posto.image.width"), None),
        (Some("initial=schema.image.camera"), None),
        (Some("initial=schema.width"), None),
        (Some("initial=schema.2x.width"), None),
        (Some("image:default=width"), None),
        (None, None),
    ];
    for (description, expected) in cases {
        let description = description.map(|text| Value::String(text.into()));
        assert_eq!(
            field_default_annotation(description.as_ref()),
            expected,
            "{description:?}"
        );
    }
}

#[test]
fn schema_fields_carry_the_annotation_including_nested_and_optional_ones() {
    let fields = parse_collection_schema(
        "photos",
        &json!({
            "type": "object",
            "properties": {
                "taken_at": { "type": "string", "format": "date-time", "description": "initial=schema.image.capture-date" },
                "meta": {
                    "type": "object",
                    "properties": {
                        "shot": {
                            "anyOf": [{ "type": "string", "format": "date-time" }, { "type": "null" }],
                            "description": "initial=schema.image.capture-date",
                        },
                    },
                },
                "alt": { "type": "string", "description": "Shown to screen readers" },
            },
            "required": ["alt"],
        })
        .to_string(),
    )
    .unwrap();
    let by_name = |name: &str| fields.iter().find(|field| field.name == name).unwrap();
    let expected = json!({ "field": ["image"], "value": "capture-date", "locked": false });
    let taken_at = by_name("taken_at");
    assert_eq!(taken_at.kind, "date");
    assert_eq!(taken_at.options.as_ref().unwrap()["defaultFrom"], expected);
    let shot = &by_name("meta").fields.as_ref().unwrap()[0];
    assert_eq!(shot.options.as_ref().unwrap()["defaultFrom"], expected);
    assert_eq!(
        by_name("alt")
            .options
            .as_ref()
            .and_then(|options| options.get("defaultFrom")),
        None
    );
}

#[test]
fn only_annotations_naming_the_librarys_image_field_are_used() {
    let loaders = parse_loader_config(
        r#"
const photos = defineCollection({
  loader: glob({ pattern: "**/*.yaml", base: "./src/data/photos" }),
  schema: ({ image }) => z.object({ src: image(), width: z.number(), height: z.number() }),
});
export const collections = { photos };
"#,
    )
    .loaders;
    let fields = parse_collection_schema(
        "photos",
        &json!({
            "type": "object",
            "properties": {
                "src": { "type": "string" },
                "width": { "type": "number", "description": "initial=schema.src.width" },
                "height": { "type": "number", "description": "initial=schema.image.height" },
            },
        })
        .to_string(),
    )
    .unwrap();
    let config = build_astro_config(
        &[CollectionSchema {
            name: "photos".into(),
            fields,
        }],
        &loaders,
        &[],
    );
    let library = &config.media_libraries.as_ref().unwrap()[0];
    assert_eq!(
        image_dimension_fields(library),
        Some(ImageDimensionFields {
            width: vec![strings(&["width"])],
            height: vec![]
        })
    );
    let warning = config
        .diagnostics
        .unwrap()
        .into_iter()
        .find(|item| item.code == "unmatched-default-source")
        .unwrap();
    assert!(
        warning
            .message
            .contains("field height takes its initial value from \"image\""),
        "{}",
        warning.message
    );
}

fn sized(images: Value) -> CdnSource {
    sources(json!([{
        "name": "photos",
        "provider": "bunny",
        "bucket": "zone",
        "prefix": "photo",
        "publicUrl": "https://www.example.com",
        "images": images,
    }]))
    .unwrap()
    .remove(0)
}

#[test]
fn reads_widths_format_and_quality() {
    let images = sized(json!({ "widths": [1600, 480, 800, 480], "format": "jpeg", "quality": 70 }))
        .images
        .unwrap();
    assert_eq!(
        (images.widths, images.format, images.quality),
        (vec![480, 800, 1600], ImageFormat::Jpeg, 70)
    );
    let images = sized(json!({ "widths": [800] })).images.unwrap();
    assert_eq!(
        (images.widths, images.format, images.quality),
        (vec![800], ImageFormat::Webp, 80)
    );
}

#[test]
fn drops_invalid_widths_and_needs_at_least_one() {
    assert_eq!(
        sized(json!({ "widths": [0, -5, 1.5, "800", 20000, 640] }))
            .images
            .unwrap()
            .widths,
        [640]
    );
    assert_eq!(sized(json!({ "widths": [] })).images, None);
    assert_eq!(sized(json!({ "format": "webp" })).images, None);
    assert_eq!(
        sized(json!({ "widths": [800], "quality": 0 }))
            .images
            .unwrap()
            .quality,
        80
    );
}

const KEY: &str = "photo/harbor-1a2b3c4d.jpg";

fn size(key: &str, width: u32, height: u32) -> DerivedImageSize {
    DerivedImageSize {
        key: key.into(),
        width,
        height,
    }
}

#[test]
fn names_each_size_after_its_original_width_and_quality() {
    let source = sized(json!({ "widths": [480, 1600, 3200], "quality": 80 }));
    assert_eq!(
        derived_image_sizes(
            source.images.as_ref(),
            KEY,
            "image/jpeg",
            dimensions(4128, 6192)
        ),
        [
            size("photo/harbor-1a2b3c4d-480w-q80.webp", 480, 720),
            size("photo/harbor-1a2b3c4d-1600w-q80.webp", 1600, 2400),
            size("photo/harbor-1a2b3c4d-3200w-q80.webp", 3200, 4800),
        ]
    );
}

#[test]
fn never_upscales() {
    let source = sized(json!({ "widths": [480, 1600, 3200], "quality": 80 }));
    let widths = |width: u32| -> Vec<u32> {
        derived_image_sizes(
            source.images.as_ref(),
            KEY,
            "image/jpeg",
            dimensions(width, width),
        )
        .into_iter()
        .map(|size| size.width)
        .collect()
    };
    assert_eq!(widths(2000), [480, 1600]);
    assert_eq!(widths(300), [300]);
}

#[test]
fn skips_images_it_cant_resize() {
    let source = sized(json!({ "widths": [480, 1600, 3200], "quality": 80 }));
    let images = source.images.as_ref();
    assert_eq!(
        derived_image_sizes(
            images,
            "photo/a.svg",
            "image/svg+xml",
            dimensions(4000, 3000)
        ),
        []
    );
    assert_eq!(
        derived_image_sizes(images, "photo/a.gif", "image/gif", dimensions(4000, 3000)),
        []
    );
    assert_eq!(derived_image_sizes(images, KEY, "image/jpeg", None), []);
    assert_eq!(
        derived_image_sizes(None, KEY, "image/jpeg", dimensions(4000, 3000)),
        []
    );
}

#[test]
fn lists_sizes_as_a_srcset() {
    let source = sized(json!({ "widths": [480, 1600, 3200], "quality": 80 }));
    let sizes = derived_image_sizes(
        source.images.as_ref(),
        KEY,
        "image/jpeg",
        dimensions(2000, 1000),
    );
    assert_eq!(
        srcset_for(&source.public_url, &sizes),
        "https://www.example.com/photo/harbor-1a2b3c4d-480w-q80.webp 480w, \
         https://www.example.com/photo/harbor-1a2b3c4d-1600w-q80.webp 1600w"
    );
}

#[test]
fn picks_the_closest_size() {
    let sizes =
        "https://x/a-800w.webp 800w, https://x/a-480w.webp 480w, https://x/a-1600w.webp 1600w";
    let closest = |width| closest_size(sizes, width);
    assert_eq!(closest(64), Some("https://x/a-480w.webp"));
    assert_eq!(closest(480), Some("https://x/a-480w.webp"));
    assert_eq!(closest(481), Some("https://x/a-800w.webp"));
    // Nothing is wide enough.
    assert_eq!(closest(4000), Some("https://x/a-1600w.webp"));
    assert_eq!(closest_size("", 64), None);
    assert_eq!(closest_size("https://x/a.jpg 2x", 64), None);
}

#[test]
fn srcset_and_placeholder_fields_take_their_values_from_the_details() {
    let from = |value: &str| {
        json!({ "defaultFrom": { "field": ["image"], "value": value, "locked": true } })
            .as_object()
            .cloned()
    };
    let library = MediaLibrary {
        collection: "photos".into(),
        base: "src/media/photos".into(),
        patterns: strings(&["**/*.yaml"]),
        metadata_extensions: vec![MetadataExtension::Yaml],
        image_field_path: strings(&["image"]),
        fields: vec![
            field("image", "image"),
            Field {
                options: from("srcset"),
                ..field("srcset", "string")
            },
            Field {
                options: from("placeholder"),
                ..field("placeholder", "string")
            },
        ],
        media_source: None,
    };
    let recorded = json!({ "srcset": "https://x/b-480w.webp 480w" });
    assert_eq!(
        image_srcset(&library, recorded.as_object().unwrap()),
        Some("https://x/b-480w.webp 480w")
    );
    assert_eq!(image_srcset(&library, &Default::default()), None);
    let details = ImageDetails {
        srcset: Some("https://x/a-480w-q80.webp 480w".into()),
        placeholder: Some("data:image/webp;base64,AAAA".into()),
        ..ImageDetails::default()
    };
    assert_eq!(
        image_detail_updates(&library, &Map::new(), &details, InitialFill::WhenEmpty),
        [
            update(&["srcset"], json!("https://x/a-480w-q80.webp 480w")),
            update(&["placeholder"], json!("data:image/webp;base64,AAAA")),
        ]
    );
    assert_eq!(
        image_detail_updates(
            &library,
            &Map::new(),
            &ImageDetails::default(),
            InitialFill::WhenEmpty
        ),
        []
    );
    assert_eq!(
        field_default_annotation(Some(&json!("value=schema.image.srcset"))),
        Some(source(&["image"], FieldDefault::Srcset, true))
    );
}
