//! Port of `packages/core/test/media-resolution.test.ts`.

mod project_support;

use posto_core::media::paths::{
    media_input_path, media_output_path, relative_media_path, resolve_media_for_value,
    resolve_relative_media_path,
};
use posto_core::{Collection, EntryType, FieldOptions, MediaEntry, SiteConfig};
use project_support::field;
use serde_json::{json, Map};

fn media(name: &str, input: &str, output: &str) -> MediaEntry {
    MediaEntry {
        name: name.into(),
        input: input.into(),
        output: output.into(),
        ..MediaEntry::default()
    }
}

fn config() -> SiteConfig {
    SiteConfig {
        media: vec![
            media("default", "public", "/"),
            media("projects", "src/assets/projects", "/projects"),
            media("avatars", "src/assets/avatars", "/people/avatars"),
        ],
        ..SiteConfig::default()
    }
}

#[test]
fn resolves_the_owning_media_folder_for_a_value() {
    let src = field("src", "string");
    let empty = Map::new();
    let owner = |field, path| {
        resolve_media_for_value(&config(), field, path, None, &empty).map(|media| media.name)
    };
    assert_eq!(
        owner(&src, "/projects/posto.jpg").as_deref(),
        Some("projects")
    );
    assert_eq!(owner(&src, "/other/photo.jpg").as_deref(), Some("default"));
    let explicit = posto_core::Field {
        options: FieldOptions {
            media: Some("avatars".into()),
            ..FieldOptions::default()
        },
        ..src.clone()
    };
    assert_eq!(
        owner(&explicit, "/projects/posto.jpg").as_deref(),
        Some("avatars")
    );
}

#[test]
fn round_trips_astro_image_paths_relative_to_the_content_document() {
    let root = "/repo";
    let document = "/repo/src/content/blog/first-post.md";
    let image = "/repo/src/assets/blog-placeholder-3.jpg";
    let relative = MediaEntry {
        relative: Some(true),
        ..media("src", "src", "src")
    };

    assert_eq!(
        relative_media_path(document, image),
        "../../assets/blog-placeholder-3.jpg"
    );
    assert_eq!(
        resolve_relative_media_path(document, "../../assets/blog-placeholder-3.jpg").as_deref(),
        Some(image)
    );
    let output = media_output_path(root, &relative, image, Some(document)).unwrap();
    assert_eq!(output, "../../assets/blog-placeholder-3.jpg");
    assert_eq!(
        media_input_path(root, &relative, &output, Some(document)).as_deref(),
        Some(image)
    );
    assert_eq!(
        media_input_path(
            root,
            &media("default", "public", "/"),
            "../../assets/blog-placeholder-3.jpg",
            None
        ),
        None,
        "public media cannot claim a relative path that escapes public"
    );
}

#[test]
fn expands_collection_scoped_media_sources() {
    let entry = Collection {
        name: "blog".into(),
        kind: EntryType::Collection,
        path: "src/blog".into(),
        media: Some(media(
            "post",
            "src/blog/{slug}/images",
            "/blog/{slug}/images",
        )),
        ..Collection::default()
    };
    let values = json!({ "slug": "hello" }).as_object().unwrap().clone();
    let scoped = resolve_media_for_value(
        &config(),
        &field("src", "string"),
        "/blog/hello/images/hero.jpg",
        Some(&entry),
        &values,
    )
    .unwrap();
    assert_eq!(scoped.name, "post");
    assert_eq!(scoped.input, "src/blog/hello/images");
}
