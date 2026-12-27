//! Port of `packages/core/test/image-library-discovery.test.ts`.

mod project_support;

use posto_core::project::astro::collections::build_astro_config;
use posto_core::project::astro::load_astro_derived_config;
use posto_core::project::schemas::content_config::ContentConfig;
use posto_core::{Field, IdScheme, ListOption, SiteConfig};
use project_support::{content_config, field, schemas, MemoryIo};

fn site() -> ContentConfig {
    content_config(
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
  schema: ({ image }) => z.object({ image: image(), caption: z.string().optional() }),
});
const gallery = defineCollection({
  loader: glob({ pattern: "**/*.yml", base: "./src/data/gallery" }),
  schema: ({ image }) => z.object({ before: image(), after: image() }),
});
const imageList = defineCollection({
  loader: glob({ pattern: "**/*.yml", base: "./src/data/image-list" }),
  schema: ({ image }) => z.object({ images: z.array(image()) }),
});
const generatedImages = defineCollection({
  loader: glob({ pattern: "**/*.yml", base: "./src/data/generated", generateId: ({ data }) => data.key }),
  schema: ({ image }) => z.object({ image: image() }),
});
const blog = defineCollection({
  loader: glob({ pattern: "**/*.md", base: "./src/blog" }),
  schema: ({ image }) => z.object({
    hero: reference("images"),
    heroImage: z.optional(image()),
    cards: z.array(z.object({ art: reference("images") })),
  }),
});
export const collections = { images, jsonImages, gallery, imageList, generatedImages, blog };
"#,
    )
}

#[test]
fn parses_image_schema_paths_from_loader_config() {
    let collections = site().collections;
    assert_eq!(
        collections["images"].images[0].path.join("."),
        "asset.source"
    );
    assert_eq!(collections["gallery"].images.len(), 2);
    assert!(!collections["imageList"].images[0].writable);
}

fn required(field: Field) -> Field {
    Field {
        required: Some(true),
        ..field
    }
}

fn config() -> SiteConfig {
    let nested = Field {
        fields: Some(vec![
            required(field("source", "string")),
            required(field("alt", "string")),
        ]),
        ..field("asset", "object")
    };
    build_astro_config(
        &schemas([
            ("images", vec![nested]),
            (
                "jsonImages",
                vec![field("image", "string"), field("caption", "string")],
            ),
            (
                "gallery",
                vec![field("before", "string"), field("after", "string")],
            ),
            (
                "imageList",
                vec![Field {
                    list: Some(ListOption::Enabled(true)),
                    ..field("images", "string")
                }],
            ),
            ("generatedImages", vec![field("image", "string")]),
            (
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
        ]),
        &site(),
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
    let id_scheme = |field: &Field| field.options.id_scheme;
    assert_eq!(
        id_scheme(&blog.fields[0]),
        Some(IdScheme::Framework),
        "top-level reference keeps Astro ID semantics"
    );
    assert_eq!(
        blog.fields[1].kind, "image",
        "wrapped image() field is restored"
    );
    assert_eq!(
        id_scheme(&blog.fields[2].fields.as_ref().unwrap()[0]),
        Some(IdScheme::Framework),
        "nested reference keeps Astro ID semantics"
    );
}

/// Both have a file each with an image, and only the files say which of them
/// are photos.
#[test]
fn authors_with_a_portrait_are_no_image_library() {
    let config = r#"import { defineCollection, z } from 'astro:content';
import { glob } from 'astro/loaders';
const people = defineCollection({
  loader: glob({ pattern: '**/*.{yml,json}', base: './src/people' }),
  schema: ({ image }) => z.object({ name: z.string(), avatar: image().optional() }),
});
export const collections = { people };"#;
    let is_library = |entries: &[(&str, &str)]| {
        let site = [
            ("/site/astro.config.mjs", "export default {}"),
            ("/site/src/content.config.ts", config),
        ];
        let io = MemoryIo::new(site.into_iter().chain(entries.iter().copied()));
        let derived = load_astro_derived_config("/site", &io).unwrap().unwrap();
        let listed = derived.config.content.iter().any(|it| it.name == "people");
        let library = derived.config.media_libraries.iter().flatten().count() == 1;
        // It's one or the other, and nothing to complain about.
        assert!(listed != library && derived.diagnostics.is_empty());
        library
    };
    let ada = |avatar: &'static str| ("/site/src/people/ada.yml", avatar);
    let bob = |avatar: &'static str| ("/site/src/people/more/bob.json", avatar);
    // Photos: beside their file, or published to a CDN.
    assert!(is_library(&[ada("name: A\navatar: ./ada.jpg\n")]));
    assert!(is_library(&[
        ada("name: A\navatar: https://cdn.example.com/x.jpg\n"),
        bob(r#"{"name": "B", "avatar": "bob.png"}"#),
    ]));
    // Portraits: elsewhere, by another name, or not even there.
    assert!(!is_library(&[ada("name: A\navatar: ../assets/ada.jpg\n")]));
    assert!(!is_library(&[ada("name: A\navatar: ./portrait.jpg\n")]));
    assert!(!is_library(&[ada("name: A\n"), bob(r#"{"name": "B"}"#)]));
    // Most of them decide, and a new collection has nothing to go by.
    let photo = bob(r#"{"name": "B", "avatar": "./bob.png"}"#);
    let third = ("/site/src/people/c.yml", "name: C\navatar: ./c.webp\n");
    assert!(is_library(&[ada("name: A\n"), photo, third]));
    assert!(is_library(&[]));
}
