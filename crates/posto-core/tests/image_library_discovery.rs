//! Port of `packages/core/test/image-library-discovery.test.ts`.

mod project_support;

use posto_core::astro::collections::{build_astro_config, parse_loader_config, Loaders};
use posto_core::{CollectionSchema, Field, ListOption, PagesConfig};
use project_support::field;

fn loaders() -> Loaders {
    parse_loader_config(
        r#"
export const imageSchema = ({ image }) => z.object({
  asset: z.object({ source: image(), alt: z.string() }),
});
const images = defineCollection({
  loader: glob({ pattern: ["**/*.{yml,yaml}", "!videos/**/*.{yml,yaml}"], base: "./src/data/images" }),
  schema: imageSchema,
});
const jsonImages = defineCollection({
  loader: glob({ pattern: "**/*.json", base: "./src/data/json-images" }),
  schema: z.object({ image: image(), caption: z.string().optional() }),
});
const gallery = defineCollection({
  loader: glob({ pattern: "**/*.yml", base: "./src/data/gallery" }),
  schema: z.object({ before: image(), after: image() }),
});
const imageList = defineCollection({
  loader: glob({ pattern: "**/*.yml", base: "./src/data/image-list" }),
  schema: z.object({ images: z.array(image()) }),
});
const generatedImages = defineCollection({
  loader: glob({ pattern: "**/*.yml", base: "./src/data/generated", generateId: ({ data }) => data.key }),
  schema: z.object({ image: image() }),
});
const blog = defineCollection({
  loader: glob({ pattern: "**/*.md", base: "./src/blog" }),
  schema: z.object({
    hero: reference("images"),
    heroImage: z.optional(image()),
    cards: z.array(z.object({ art: reference("images") })),
  }),
});
export const collections = { images, jsonImages, gallery, imageList, generatedImages, blog };
"#,
    )
    .loaders
}

#[test]
fn parses_image_schema_paths_from_loader_config() {
    let loaders = loaders();
    assert_eq!(
        loaders["images"].images.as_ref().unwrap()[0].path.join("."),
        "asset.source"
    );
    assert_eq!(loaders["gallery"].images.as_ref().unwrap().len(), 2);
    assert!(!loaders["imageList"].images.as_ref().unwrap()[0].writable);
}

fn schema(name: &str, fields: Vec<Field>) -> CollectionSchema {
    CollectionSchema {
        name: name.into(),
        fields,
    }
}

fn required(field: Field) -> Field {
    Field {
        required: Some(true),
        ..field
    }
}

fn config() -> PagesConfig {
    let nested = Field {
        fields: Some(vec![
            required(field("source", "string")),
            required(field("alt", "string")),
        ]),
        ..field("asset", "object")
    };
    build_astro_config(
        &[
            schema("images", vec![nested]),
            schema(
                "jsonImages",
                vec![field("image", "string"), field("caption", "string")],
            ),
            schema(
                "gallery",
                vec![field("before", "string"), field("after", "string")],
            ),
            schema(
                "imageList",
                vec![Field {
                    list: Some(ListOption::Enabled(true)),
                    ..field("images", "string")
                }],
            ),
            schema("generatedImages", vec![field("image", "string")]),
            schema(
                "blog",
                vec![
                    field("hero", "reference"),
                    field("heroImage", "string"),
                    Field {
                        list: Some(ListOption::Enabled(true)),
                        fields: Some(vec![field("art", "reference")]),
                        ..field("cards", "object")
                    },
                ],
            ),
        ],
        &loaders(),
        &[],
    )
}

#[test]
fn discovers_image_libraries_and_their_diagnostics() {
    let config = config();
    let libraries = config.media_libraries.as_ref().unwrap();
    assert_eq!(libraries.len(), 2, "yaml and json libraries discovered");
    assert_eq!(libraries[0].image_field_path.join("."), "asset.source");
    assert_eq!(
        libraries[0].fields[0].fields.as_ref().unwrap()[0].kind,
        "image",
        "only nested field upgraded"
    );
    let diagnostics = config.diagnostics.as_ref().unwrap();
    for code in [
        "multiple-image-fields",
        "unsupported-image-shape",
        "custom-entry-ids",
    ] {
        assert!(
            diagnostics.iter().any(|item| item.code == code),
            "{code} diagnosed"
        );
    }
    let blog = config
        .content
        .iter()
        .find(|entry| entry.name == "blog")
        .unwrap();
    let id_scheme = |field: &Field| {
        field
            .options
            .as_ref()
            .and_then(|options| options.get("idScheme"))
            .cloned()
    };
    assert_eq!(
        id_scheme(&blog.fields[0]),
        Some("framework".into()),
        "top-level reference keeps Astro ID semantics"
    );
    assert_eq!(
        blog.fields[1].kind, "image",
        "wrapped image() field is restored"
    );
    assert_eq!(
        id_scheme(&blog.fields[2].fields.as_ref().unwrap()[0]),
        Some("framework".into()),
        "nested reference keeps Astro ID semantics"
    );
}
