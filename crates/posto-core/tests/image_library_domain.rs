//! Port of `packages/core/test/image-library-domain.test.ts`.

mod project_support;

use posto_core::project::media_library::{
    discover_image_library_assets, plan_media_import, resolve_image_library_location,
    ImageLibraryHealth, ImageLibraryMetadataFile, PlanMediaImportInput,
};
use posto_core::{Field, MediaLibrary, MetadataExtension};
use project_support::{field, strings};
use serde_json::{json, Value};

fn library() -> MediaLibrary {
    MediaLibrary {
        collection: "images".into(),
        base: "src/data/images".into(),
        patterns: strings(&["**/*.{yml,yaml}", "!videos/**/*.{yml,yaml}"]),
        metadata_extensions: vec![MetadataExtension::Yml, MetadataExtension::Yaml],
        image_field_path: strings(&["asset", "image"]),
        fields: vec![
            Field {
                required: Some(true),
                fields: Some(vec![
                    Field {
                        required: Some(true),
                        ..field("image", "image")
                    },
                    Field {
                        required: Some(true),
                        ..field("alt", "string")
                    },
                ]),
                ..field("asset", "object")
            },
            Field {
                default: Some(json!("staff")),
                ..field("credit", "string")
            },
        ],
        media_source: None,
    }
}

#[test]
fn resolves_and_rejects_image_library_locations() {
    let libraries = [library()];
    assert_eq!(
        resolve_image_library_location(&libraries, "src/data/images")
            .unwrap()
            .subset,
        ""
    );
    assert_eq!(
        resolve_image_library_location(&libraries, "src/data/images/blog")
            .unwrap()
            .subset,
        "blog"
    );
    assert_eq!(
        resolve_image_library_location(&libraries, "src/data/images/{fields.section}")
            .unwrap()
            .library,
        &libraries[0]
    );
    assert_eq!(
        resolve_image_library_location(&libraries, "src/data/images/videos"),
        None
    );
    assert_eq!(
        resolve_image_library_location(&libraries, "public/images"),
        None
    );
}

fn file(path: &str, content: &str) -> ImageLibraryMetadataFile {
    ImageLibraryMetadataFile {
        path: path.into(),
        content: content.into(),
    }
}

#[test]
fn discovers_assets_and_flags_their_health() {
    let discovered = discover_image_library_assets(
        &library(),
        "/site",
        &[
            file(
                "/site/src/data/images/sunrise.yml",
                "asset:\n  image: ./sunrise.jpg\n  alt: Sunrise\n",
            ),
            file(
                "/site/src/data/images/nested/missing.yaml",
                "asset:\n  image: ./missing.webp\n  alt: Missing\n",
            ),
            file(
                "/site/src/data/images/external.yml",
                "asset:\n  image: ../../../secret.png\n  alt: No\n",
            ),
            file(
                "/site/src/data/images/shared.yml",
                "asset:\n  image: ./sunrise.jpg\n  alt: Shared\n",
            ),
            file(
                "/site/src/data/images/videos/clip.yml",
                "video: ./clip.mp4\n",
            ),
        ],
        &["/site/src/data/images/sunrise.jpg"],
    );
    assert_eq!(discovered[0].entry_id, "sunrise");
    assert!(discovered[0]
        .health
        .contains(&ImageLibraryHealth::SharedImage));
    assert!(discovered[1]
        .health
        .contains(&ImageLibraryHealth::MissingImage));
    assert!(discovered[2]
        .health
        .contains(&ImageLibraryHealth::ExternalImage));
    assert!(discovered
        .iter()
        .all(|asset| !asset.metadata_path.contains("/videos/")));
}

#[test]
fn plans_a_media_import_with_normalized_paths_and_schema_defaults() {
    let plan = plan_media_import(&PlanMediaImportInput {
        library: library(),
        repository_root: "/site".into(),
        source_image_path: "/tmp/Forest Photo.JPG".into(),
        folder: Some("landscapes".into()),
        filename: Some("Forest Photo.JPG".into()),
        metadata_extension: Some(MetadataExtension::Yml),
        metadata: json!({ "asset": { "alt": "Pines" } }).as_object().cloned(),
        ..PlanMediaImportInput::default()
    })
    .unwrap();
    assert!(plan
        .destination_image_path
        .ends_with("/landscapes/Forest-Photo.JPG"));
    assert!(plan
        .destination_metadata_path
        .ends_with("/landscapes/Forest-Photo.yml"));
    assert_eq!(plan.entry_id, "landscapes/forest-photo");
    assert_eq!(
        plan.metadata["asset"]["image"],
        Value::from("./Forest-Photo.JPG")
    );
    assert_eq!(plan.metadata["credit"], Value::from("staff"));
    assert!(
        plan.serialized_metadata.contains("alt: Pines"),
        "{}",
        plan.serialized_metadata
    );
}

#[test]
fn rejects_unsafe_media_imports() {
    let inputs = [
        PlanMediaImportInput {
            folder: Some("../outside".into()),
            ..PlanMediaImportInput::default()
        },
        PlanMediaImportInput {
            folder: Some("ok".into()),
            existing_paths: strings(&["/site/src/data/images/ok/photo.jpg"]),
            ..PlanMediaImportInput::default()
        },
        PlanMediaImportInput {
            folder: Some("videos".into()),
            ..PlanMediaImportInput::default()
        },
    ];
    for input in inputs {
        let input = PlanMediaImportInput {
            library: library(),
            repository_root: "/site".into(),
            source_image_path: "/tmp/photo.jpg".into(),
            metadata: json!({ "asset": { "alt": "Photo" } }).as_object().cloned(),
            metadata_extension: Some(MetadataExtension::Yml),
            ..input
        };
        assert!(
            plan_media_import(&input).is_err(),
            "{:?} rejected",
            input.folder
        );
    }
}
