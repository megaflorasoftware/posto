//! The media library, picker and manage behaviours the TypeScript tests
//! check (packages/editor/test), against real folders and git repositories.

mod media_common;

use media_common::{FakeMedia, Site};
use posto_backend::{AppDirs, Backend};
use posto_core::media::sources::ImageDimensions;
use posto_core::project::media_library::{ImageDetails, ImageLibraryAsset};
use posto_core::{CdnSource, FileEntry, FileGroup, MediaEntry, MediaLibrary, SiteConfig};
use posto_engine::form::Form;
use posto_engine::media::image_library_assets::{load_library, LibraryStores};
use posto_engine::media::image_library_import::{
    default_metadata_extension, draft_problems, ImageLibraryImport,
};
use posto_engine::media::image_library_metadata::image_library_metadata_fields;
use posto_engine::media::image_library_selection::{
    all_items_selected, select_all_items, selected_library_assets, visible_library_items,
    LibraryItems, LibrarySelection,
};
use posto_engine::media::image_library_validation::{
    not_applicable_text, validate_image_library_assets, validation_sources, validation_summary,
    ValidationCredentials,
};
use posto_engine::media::media_browser::{
    accepts_media_drop, asset_card_click, credential_form, credential_from_form, file_card_click,
    file_card_label, file_media_view, image_picker_files, image_picker_output, library_view,
    media_library_tabs, show_card_actions, thumbnail_source, CardAction, CardModes,
    CdnObjectBrowser, CredentialPurpose, MarkdownMediaPick, MediaDragItem, MediaDragSelection,
    MediaDropCategory, RichTextImagePicker, RichTextPickerGrid, ThumbnailSource, PUBLIC_MEDIA_TAB,
    SOURCE_MEDIA_TAB,
};
use posto_engine::media::media_io::{MediaCredential, MediaListing, MediaObject, RemoteDerived};
use posto_engine::media::media_manage::{
    create_media_folder, delete_file_media_items, delete_library_asset, delete_library_items,
    library_filename_error, rename_file_media_item, save_library_edit, CdnDeleteContext,
    LibraryEdit,
};
use posto_engine::media::media_moves::{
    prepare_file_media_move, prepare_image_library_move, FileMediaMoveInput, ImageLibraryMoveInput,
};
use posto_engine::media::public_media_files::{
    directories_containing_files, import_public_media, is_public_media_file, public_media_files,
    source_image_files,
};
use posto_richtext::markdown::media::MediaKind;
use serde_json::{json, Map, Value};

fn from(value: &str, locked: bool) -> Value {
    json!({ "defaultFrom": { "field": ["image"], "value": value, "locked": locked } })
}

fn library(fields: Value) -> MediaLibrary {
    let mut all = vec![json!({ "name": "image", "type": "image" })];
    all.extend(fields.as_array().cloned().unwrap_or_default());
    serde_json::from_value(json!({
        "collection": "photos",
        "base": "src/media/photos",
        "patterns": ["**/*.yml"],
        "metadataExtensions": ["yml"],
        "imageFieldPath": ["image"],
        "fields": all,
    }))
    .expect("library")
}

fn locked() -> MediaLibrary {
    library(json!([
        { "name": "taken_at", "type": "date", "options": from("capture-date", false) },
        { "name": "width", "type": "number", "options": from("width", true) },
        { "name": "height", "type": "number", "options": from("height", true) },
    ]))
}

fn yaml(source: &str) -> Map<String, Value> {
    posto_core::project::data_document::parse_data_document(
        source,
        posto_core::project::data_document::DocumentFormat::Yaml,
    )
    .current_value()
    .and_then(|value| value.as_object().cloned())
    .unwrap_or_default()
}

/// An entry of `library()` in `site`, with its metadata written there.
fn asset(site: &Site, name: &str, source: &str, extra: Value) -> ImageLibraryAsset {
    let root = site.abs("src/media/photos");
    site.write(&format!("src/media/photos/{name}.yml"), source);
    let mut value = json!({
        "libraryId": "photos",
        "entryId": name,
        "metadataPath": format!("{root}/{name}.yml"),
        "imagePath": format!("{root}/{name}.jpg"),
        "metadata": yaml(source),
        "metadataSource": source,
        "health": ["valid"],
    });
    for (key, field) in extra.as_object().cloned().unwrap_or_default() {
        value[key] = field;
    }
    serde_json::from_value(value).expect("asset")
}

fn details(date: Option<&str>, width: u32, height: u32) -> ImageDetails {
    ImageDetails {
        capture_date: date.map(str::to_string),
        dimensions: Some(ImageDimensions { width, height }),
        ..ImageDetails::default()
    }
}

fn local_media(site: &Site, names: &[&str]) -> FakeMedia {
    let mut media = FakeMedia::default();
    for name in names {
        media.details.insert(
            site.abs(&format!("src/media/photos/{name}.jpg")),
            details(Some("2026-10-07T13:26:04"), 1600, 900),
        );
    }
    media
}

fn validate(
    library: &MediaLibrary,
    assets: &[ImageLibraryAsset],
    sources: &[CdnSource],
    media: &FakeMedia,
) -> posto_engine::media::image_library_validation::ImageLibraryValidation {
    validate_image_library_assets(library, assets, sources, media, &mut |_, _| {})
}

#[test]
fn validating_sets_locked_fields_and_leaves_editable_ones_alone() {
    let site = Site::new();
    let wrong = asset(
        &site,
        "harbor",
        "# Dawn\nimage: ./harbor.jpg\ntaken_at: 2020-01-01\nwidth: 10\n",
        json!({}),
    );
    let result = validate(&locked(), &[wrong], &[], &local_media(&site, &["harbor"]));
    assert_eq!(result.updated, ["harbor"]);
    assert_eq!((result.unchanged, result.failed.len()), (0, 0));
    let written = site.read("src/media/photos/harbor.yml");
    for expected in [
        "# Dawn",
        "taken_at: 2020-01-01",
        "width: 1600",
        "height: 900",
    ] {
        assert!(written.contains(expected), "{written}");
    }
}

#[test]
fn validating_fills_missing_initial_fields_but_not_empty_ones() {
    let site = Site::new();
    let missing = asset(
        &site,
        "harbor",
        "image: ./harbor.jpg\nwidth: 1600\nheight: 900\n",
        json!({}),
    );
    let cleared = asset(
        &site,
        "dock",
        "image: ./dock.jpg\ntaken_at:\nwidth: 1600\nheight: 900\n",
        json!({}),
    );
    let result = validate(
        &locked(),
        &[missing, cleared],
        &[],
        &local_media(&site, &["harbor", "dock"]),
    );
    assert_eq!(result.updated, ["harbor"]);
    assert_eq!(result.unchanged, 1);
    assert_eq!(
        site.read("src/media/photos/harbor.yml"),
        "image: ./harbor.jpg\nwidth: 1600\nheight: 900\ntaken_at: 2026-10-07T13:26:04\n"
    );
    assert_eq!(
        site.read("src/media/photos/dock.yml"),
        "image: ./dock.jpg\ntaken_at:\nwidth: 1600\nheight: 900\n"
    );
}

#[test]
fn validating_leaves_matching_entries_and_skips_unneeded_reads() {
    let site = Site::new();
    let source = "image: ./harbor.jpg\ntaken_at: 2020-01-01\nwidth: 1600\nheight: 900\n";
    let right = asset(&site, "harbor", source, json!({}));
    let media = local_media(&site, &["harbor"]);
    let result = validate(&locked(), &[right], &[], &media);
    assert_eq!((result.updated.len(), result.unchanged), (0, 1));
    assert_eq!(site.read("src/media/photos/harbor.yml"), source);

    let editable =
        library(json!([{ "name": "width", "type": "number", "options": from("width", false) }]));
    let media = FakeMedia::default();
    let entry = asset(&site, "boat", "image: ./boat.jpg\nwidth: 10\n", json!({}));
    assert_eq!(validate(&editable, &[entry], &[], &media).unchanged, 1);
    assert!(media.called("image_details").is_empty());
}

#[test]
fn validating_measures_cdn_images_from_their_url() {
    let site = Site::new();
    let url = "https://www.example.com/photo/harbor-1a2b3c4d.jpg";
    let published = asset(
        &site,
        "harbor",
        &format!("image: {url}\ntaken_at: 2020-01-01\n"),
        json!({ "imagePath": null, "imageUrl": url }),
    );
    let mut media = FakeMedia::default();
    media
        .remote_details
        .insert(url.to_string(), details(None, 4128, 6192));
    validate(&locked(), &[published], &[], &media);
    assert_eq!(
        media.called("remote"),
        [format!("remote_image_details {url} false")]
    );
    assert!(site
        .read("src/media/photos/harbor.yml")
        .contains("width: 4128"));

    let dated = library(
        json!([{ "name": "taken_at", "type": "date", "options": from("capture-date", true) }]),
    );
    let media = FakeMedia::default();
    let published = asset(
        &site,
        "dock",
        &format!("image: {url}\n"),
        json!({ "imagePath": null, "imageUrl": url }),
    );
    validate(&dated, &[published], &[], &media);
    assert_eq!(
        media.called("remote"),
        [format!("remote_image_details {url} true")]
    );
}

#[test]
fn one_validation_failure_does_not_stop_the_others() {
    let site = Site::new();
    let media = local_media(&site, &["harbor"]);
    let assets = [
        asset(&site, "broken", "image: ./broken.jpg\n", json!({})),
        asset(&site, "harbor", "image: ./harbor.jpg\n", json!({})),
        asset(
            &site,
            "missing",
            "image: ./missing.jpg\n",
            json!({ "imagePath": null }),
        ),
    ];
    let mut progress = Vec::new();
    let result =
        validate_image_library_assets(&locked(), &assets, &[], &media, &mut |done, total| {
            progress.push((done, total))
        });
    assert_eq!(result.updated, ["harbor"]);
    let failed: Vec<(String, String)> = result
        .failed
        .iter()
        .map(|failure| (failure.entry_id.clone(), failure.message.clone()))
        .collect();
    assert_eq!(
        failed,
        [
            ("broken".to_string(), "Could not read the image".to_string()),
            (
                "missing".to_string(),
                "This entry has no image.".to_string()
            ),
        ]
    );
    assert_eq!(progress.last(), Some(&(3, 3)));
}

#[test]
fn the_validate_dialog_reports_and_explains() {
    let site = Site::new();
    let media = local_media(&site, &["harbor", "dock"]);
    let result = validate(
        &locked(),
        &[
            asset(&site, "harbor", "image: ./harbor.jpg\n", json!({})),
            asset(
                &site,
                "dock",
                "image: ./dock.jpg\ntaken_at: 2020-01-01\nwidth: 1600\nheight: 900\n",
                json!({}),
            ),
        ],
        &[],
        &media,
    );
    assert_eq!(
        validation_summary(&result),
        "Updated 1 item. 1 item was already correct."
    );
    let plain = library(json!([{ "name": "width", "type": "number" }]));
    assert!(!posto_engine::media::image_library_validation::has_image_detail_fields(&plain));
    assert!(not_applicable_text(&plain).contains("no fields that take a value from its image"));
}

fn photos_source() -> CdnSource {
    serde_json::from_value(json!({
        "name": "photos",
        "label": "Photos (Bunny Storage)",
        "provider": "bunny",
        "bucket": "zone",
        "prefix": "photo",
        "publicUrl": "https://www.example.com",
        "images": { "widths": [480, 1600], "format": "webp", "quality": 80 },
    }))
    .expect("source")
}

fn sized_library() -> MediaLibrary {
    library(json!([
        { "name": "srcset", "type": "string", "options": from("srcset", true) },
        { "name": "placeholder", "type": "string", "options": from("placeholder", true) },
    ]))
}

const URL: &str = "https://www.example.com/photo/harbor-1a2b3c4d.jpg";
const DATA_URI: &str = "data:image/webp;base64,UExBQ0VIT0xERVI=";

fn published(site: &Site) -> ImageLibraryAsset {
    asset(
        site,
        "harbor",
        &format!("image: {URL}\n"),
        json!({ "imagePath": null, "imageUrl": URL }),
    )
}

#[test]
fn published_images_get_their_sizes_made_and_recorded() {
    let site = Site::new();
    let mut media = FakeMedia::default();
    media
        .remote_details
        .insert(URL.to_string(), details(None, 4128, 6192));
    media.derived.insert(
        URL.to_string(),
        RemoteDerived {
            placeholder: Some(DATA_URI.to_string()),
            uploaded: 2,
        },
    );
    let result = validate(
        &sized_library(),
        &[published(&site)],
        &[photos_source()],
        &media,
    );
    assert_eq!(result.updated, ["harbor"]);
    let requests = media.derive_requests.lock().expect("lock").clone();
    assert_eq!(
        serde_json::to_value(&requests[0]).expect("json"),
        json!({
            "source": serde_json::to_value(photos_source()).expect("json"),
            "key": "photo/harbor-1a2b3c4d.jpg",
            "url": URL,
            "derived": {
                "format": "webp",
                "quality": 80,
                "sizes": [
                    { "key": "photo/harbor-1a2b3c4d-480w-q80.webp", "width": 480, "height": 720 },
                    { "key": "photo/harbor-1a2b3c4d-1600w-q80.webp", "width": 1600, "height": 2400 },
                ],
            },
            "placeholder": true,
        })
    );
    let content = site.read("src/media/photos/harbor.yml");
    assert!(content.contains("srcset: \"https://www.example.com/photo/harbor-1a2b3c4d-480w-q80.webp 480w, https://www.example.com/photo/harbor-1a2b3c4d-1600w-q80.webp 1600w\""), "{content}");
    assert!(content.contains(&format!("placeholder: \"{DATA_URI}\"")));
}

#[test]
fn local_images_get_a_placeholder_and_wait_for_publish_for_sizes() {
    let site = Site::new();
    let mut media = local_media(&site, &["harbor"]);
    let image = site.abs("src/media/photos/harbor.jpg");
    media
        .placeholders
        .insert(image.clone(), DATA_URI.to_string());
    validate(
        &sized_library(),
        &[asset(&site, "harbor", "image: ./harbor.jpg\n", json!({}))],
        &[photos_source()],
        &media,
    );
    assert_eq!(
        media.called("placeholder"),
        [format!("placeholder {image}")]
    );
    assert!(media.derive_requests.lock().expect("lock").is_empty());
    let content = site.read("src/media/photos/harbor.yml");
    assert!(content.contains("placeholder:") && !content.contains("srcset:"));
}

#[test]
fn only_published_images_needing_sizes_need_a_password() {
    let site = Site::new();
    let filled =
        library(json!([{ "name": "srcset", "type": "string", "options": from("srcset", false) }]));
    let done = asset(
        &site,
        "done",
        &format!("image: {URL}\nsrcset: x 480w\n"),
        json!({ "imagePath": null, "imageUrl": URL }),
    );
    assert_eq!(
        validation_sources(&sized_library(), &[published(&site)], &[photos_source()]),
        [photos_source()]
    );
    assert!(validation_sources(&filled, &[done], &[photos_source()]).is_empty());
    let local = asset(&site, "local", "image: ./a.jpg\n", json!({}));
    assert!(validation_sources(&sized_library(), &[local], &[photos_source()]).is_empty());
}

#[test]
fn the_validate_dialog_asks_for_the_storage_password_first() {
    let site = Site::new();
    let media = FakeMedia {
        accepted_secret: Some("zone-pass".to_string()),
        ..FakeMedia::default()
    };
    let assets = [published(&site)];
    let mut credentials = ValidationCredentials::new(&sized_library(), &assets, &[photos_source()]);
    let request = credentials
        .next_request(&media)
        .expect("check")
        .expect("request");
    assert_eq!(
        (request.source.name.as_str(), request.error),
        ("photos", None)
    );
    let secret = |secret: &str| MediaCredential {
        access_key_id: None,
        secret: secret.to_string(),
    };
    let retry = credentials
        .submit(Some(secret("wrong")), &media)
        .expect("check")
        .expect("again");
    assert_eq!(
        retry.error.as_deref(),
        Some("Storage refused the password.")
    );
    assert_eq!(
        credentials.submit(Some(secret("zone-pass")), &media),
        Ok(None)
    );
    assert_eq!(
        media.called("save_credential").last().map(String::as_str),
        Some("save_credential photos photo")
    );

    let mut cancelled = ValidationCredentials::new(&sized_library(), &assets, &[photos_source()]);
    let media = FakeMedia::default();
    cancelled.next_request(&media).expect("check");
    assert_eq!(
        cancelled.submit(None, &media),
        Err(
            "Validating these items needs the storage password for Photos (Bunny Storage)."
                .to_string()
        )
    );
}

#[test]
fn selecting_library_items() {
    let site = Site::new();
    let root = site.abs("src/media/photos");
    let mut boat = asset(&site, "trips/boat", "image: ./boat.jpg\n", json!({}));
    boat.metadata_path = format!("{root}/trips/boat.yml");
    let assets = [
        asset(&site, "harbor", "image: ./harbor.jpg\n", json!({})),
        asset(&site, "dock", "image: ./dock.jpg\n", json!({})),
        asset(
            &site,
            "broken",
            "image: ./broken.jpg\n",
            json!({ "health": ["missing-image"] }),
        ),
        boat,
    ];
    let directories = [format!("{root}/trips"), format!("{root}/trips/2026")];
    let visible = visible_library_items(&root, "", &directories, &assets);
    assert_eq!(
        visible.asset_ids,
        [format!("{root}/harbor.yml"), format!("{root}/dock.yml")]
    );
    assert_eq!(visible.folders, [format!("{root}/trips")]);
    let none = LibrarySelection::default();
    let all = select_all_items(&visible, &none);
    assert!(all_items_selected(&visible, &all));
    let mut one = LibrarySelection::default();
    one.toggle_asset(&format!("{root}/harbor.yml"));
    assert!(!all_items_selected(&visible, &one));
    assert!(!all_items_selected(&LibraryItems::default(), &none));

    let mut inside = LibrarySelection::default();
    inside.toggle_asset(&format!("{root}/trips/boat.yml"));
    inside.toggle_directory(&format!("{root}/trips/2026"));
    let next = select_all_items(&visible, &inside);
    let selected: Vec<&String> = next.selected.iter().collect();
    assert_eq!(
        selected,
        [&format!("{root}/dock.yml"), &format!("{root}/harbor.yml")]
    );
    assert_eq!(
        next.selected_directories.iter().collect::<Vec<_>>(),
        [&format!("{root}/trips")]
    );

    let mut chosen = LibrarySelection::default();
    chosen.toggle_asset(&format!("{root}/harbor.yml"));
    chosen.toggle_directory(&format!("{root}/trips"));
    let ids: Vec<String> = selected_library_assets(&assets, &chosen)
        .into_iter()
        .map(|asset| asset.entry_id)
        .collect();
    assert_eq!(ids, ["harbor", "trips/boat"]);
}

fn cdn_source() -> CdnSource {
    serde_json::from_value(json!({
        "name": "cdn",
        "provider": "bunny",
        "bucket": "zone",
        "prefix": "images",
        "publicUrl": "https://media.example.com",
    }))
    .expect("source")
}

#[test]
fn published_images_preview_directly_and_delete_by_their_entry() {
    let url = "https://media.example.com/images/live-11111111.jpg";
    assert_eq!(
        thumbnail_source(Some(url), None),
        ThumbnailSource::Direct(url.to_string())
    );
    assert_eq!(
        thumbnail_source(Some("/site/a.jpg"), None),
        ThumbnailSource::Thumbnail {
            path: "/site/a.jpg".to_string(),
            fallback: None
        }
    );
    assert_eq!(
        thumbnail_source(None, Some("x")),
        ThumbnailSource::Fallback(Some("x".to_string()))
    );

    let site = Site::new();
    site.write("src/media/photos/keep.jpg", "IMAGE");
    let live = asset(
        &site,
        "live",
        &format!("image: {url}\n"),
        json!({ "imagePath": null, "imageUrl": url }),
    );
    let view = library_view(
        &site.abs("src/media/photos"),
        "",
        &[],
        std::slice::from_ref(&live),
    );
    assert_eq!(view.assets[0].preview.as_deref(), Some(url));

    let _remote = site.init_git();
    let cdn = CdnDeleteContext {
        root: site.root.clone(),
        sources: vec![cdn_source()],
    };
    delete_library_asset(&site.abs("src/media/photos"), &live, Some(&cdn)).expect("delete");
    assert!(!site.exists("src/media/photos/live.yml"));
    assert!(site.exists("src/media/photos/keep.jpg"));
    let pending = posto_backend::media::media_pending_deletes(site.root.clone()).expect("pending");
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].key, "images/live-11111111.jpg");
    assert_eq!(
        pending[0].metadata_path.as_deref(),
        Some(live.metadata_path.as_str())
    );

    // A published image keeps its object's name.
    assert_eq!(library_filename_error(&live, "renamed.jpg"), None);
}

#[test]
fn an_entry_whose_image_is_gone_can_be_deleted() {
    let site = Site::new();
    let broken = asset(
        &site,
        "broken",
        "image: ./gone.jpg\n",
        json!({ "imagePath": site.abs("src/media/photos/gone.jpg") }),
    );
    delete_library_asset(&site.abs("src/media/photos"), &broken, None).expect("delete");
    assert!(!site.exists("src/media/photos/broken.yml"));
}

#[test]
fn deleting_a_folder_records_the_cdn_images_inside_it() {
    let site = Site::new();
    let url = "https://media.example.com/images/trips/boat-22222222.jpg";
    let mut boat = asset(
        &site,
        "trips/boat",
        &format!("image: {url}\n"),
        json!({ "imagePath": null, "imageUrl": url }),
    );
    boat.metadata_path = site.abs("src/media/photos/trips/boat.yml");
    let _remote = site.init_git();
    let cdn = CdnDeleteContext {
        root: site.root.clone(),
        sources: vec![cdn_source()],
    };
    let outcome = delete_library_items(
        &site.abs("src/media/photos"),
        &[],
        &[site.abs("src/media/photos/trips")],
        &[boat],
        Some(&cdn),
    );
    assert_eq!((outcome.deleted_any, outcome.error), (true, None));
    assert!(!site.exists("src/media/photos/trips"));
    let pending = posto_backend::media::media_pending_deletes(site.root.clone()).expect("pending");
    assert_eq!(
        pending
            .iter()
            .map(|intent| intent.key.as_str())
            .collect::<Vec<_>>(),
        ["images/trips/boat-22222222.jpg"]
    );
}

#[test]
fn saving_a_published_entry_keeps_its_url() {
    let site = Site::new();
    let url = "https://media.example.com/images/live-11111111.jpg";
    let live = asset(
        &site,
        "live",
        &format!("image: {url}\nalt: Old\n"),
        json!({ "imagePath": null, "imageUrl": url }),
    );
    let mut metadata = live.metadata.clone();
    metadata.insert("alt".to_string(), json!("New"));
    let config: SiteConfig =
        serde_json::from_value(json!({ "media": [], "content": [] })).expect("config");
    save_library_edit(LibraryEdit {
        root: &site.root,
        config: &config,
        groups: &[],
        library: &library(json!([{ "name": "alt", "type": "string" }])),
        asset: &live,
        metadata: &metadata,
        filename: "other.jpg",
    })
    .expect("save");
    assert_eq!(
        site.read("src/media/photos/live.yml"),
        format!("image: {url}\nalt: New\n")
    );
}

#[test]
fn published_images_cannot_be_moved() {
    let site = Site::new();
    let url = "https://media.example.com/images/live-11111111.jpg";
    let live = asset(
        &site,
        "live",
        &format!("image: {url}\n"),
        json!({ "imagePath": null, "imageUrl": url }),
    );
    let config: SiteConfig =
        serde_json::from_value(json!({ "media": [], "content": [] })).expect("config");
    let error = prepare_image_library_move(ImageLibraryMoveInput {
        root: site.root.clone(),
        library: library(json!([])),
        config,
        groups: Vec::new(),
        library_root: site.abs("src/media/photos"),
        directories: vec![site.abs("src/media/photos/archive")],
        assets: vec![live.clone()],
        moving_assets: vec![live],
        moving_directories: Vec::new(),
        destination_directory: site.abs("src/media/photos/archive"),
    })
    .err();
    assert_eq!(
        error.as_deref(),
        Some("Images already published to the CDN can't be moved.")
    );
}

#[test]
fn media_drops_follow_the_count_and_kind_rules() {
    let pick = |kind: MediaKind| MarkdownMediaPick {
        output_path: format!("/x.{kind:?}"),
        source_path: None,
        label: "x".to_string(),
        kind,
        alt: None,
    };
    let sidebar = MediaDragSelection {
        media: Vec::new(),
        items: vec![MediaDragItem {
            id: "/site/public/a".to_string(),
            kind: None,
        }],
        from_sidebar: true,
    };
    assert!(accepts_media_drop(
        &sidebar,
        MediaDropCategory::SidebarItems
    ));
    assert!(!accepts_media_drop(
        &MediaDragSelection {
            items: Vec::new(),
            ..sidebar.clone()
        },
        MediaDropCategory::SidebarItems
    ));
    let one = MediaDragSelection::of_media(vec![pick(MediaKind::Image)]);
    assert!(!accepts_media_drop(&one, MediaDropCategory::SidebarItems));
    assert!(accepts_media_drop(&one, MediaDropCategory::SingleImage));
    let two = MediaDragSelection::of_media(vec![pick(MediaKind::Image), pick(MediaKind::Image)]);
    assert!(!accepts_media_drop(&two, MediaDropCategory::SingleImage));
    assert!(accepts_media_drop(&two, MediaDropCategory::ImageList));
    assert!(!accepts_media_drop(&sidebar, MediaDropCategory::ImageList));
    let video = MediaDragSelection::of_media(vec![pick(MediaKind::Video)]);
    assert!(!accepts_media_drop(&video, MediaDropCategory::SingleImage));
    let incomplete = MediaDragSelection {
        media: Vec::new(),
        ..one.clone()
    };
    assert!(!accepts_media_drop(
        &incomplete,
        MediaDropCategory::ImageList
    ));
}

fn named(path: &str) -> FileEntry {
    FileEntry {
        name: path.rsplit('/').next().unwrap_or("").to_string(),
        path: path.to_string(),
        ..FileEntry::default()
    }
}

#[test]
fn tabs_put_libraries_first_then_src_then_public() {
    let mut second = library(json!([]));
    second.collection = "illustrations".to_string();
    let labels: Vec<String> = media_library_tabs(&[library(json!([])), second], true)
        .into_iter()
        .map(|tab| tab.label)
        .collect();
    assert_eq!(labels, ["photos", "illustrations", "src", "public"]);
    assert_eq!(
        directories_containing_files(
            "/repo/src",
            &[
                named("/repo/src/assets/blog/hero.jpg"),
                named("/repo/src/components/brand/logo.svg")
            ]
        ),
        [
            "/repo/src/assets",
            "/repo/src/assets/blog",
            "/repo/src/components",
            "/repo/src/components/brand"
        ]
    );
    assert!([
        "guide.pdf",
        "song.mp3",
        "movie.mp4",
        "font.woff2",
        "photo.jpg",
        "mark.svg"
    ]
    .iter()
    .all(|name| is_public_media_file(name)));
    assert!(![
        "README",
        "readme.md",
        "notes.txt",
        "page.html",
        "styles.css",
        "data.json",
        "script.ts"
    ]
    .iter()
    .any(|name| is_public_media_file(name)));
}

#[test]
fn card_clicks_select_pick_or_edit() {
    let selecting = CardModes {
        selection_mode: true,
        can_pick: true,
        ..CardModes::default()
    };
    assert_eq!(
        file_card_click(selecting, false),
        CardAction::ToggleSelection
    );
    assert_eq!(
        file_card_label(selecting, "a.jpg").as_deref(),
        Some("Select a.jpg")
    );
    let editing = CardModes {
        can_edit: true,
        can_delete: true,
        ..CardModes::default()
    };
    assert_eq!(file_card_click(editing, false), CardAction::Edit);
    assert_eq!(
        file_card_label(editing, "a.jpg").as_deref(),
        Some("Edit a.jpg")
    );
    let inline = CardModes {
        inline_selection: true,
        ..editing
    };
    assert_eq!(file_card_click(inline, true), CardAction::ToggleSelection);
    assert_eq!(
        asset_card_click(inline, true, true),
        CardAction::ToggleSelection
    );
    assert_eq!(asset_card_click(inline, false, true), CardAction::Nothing);
    let picking = CardModes {
        can_pick: true,
        inline_selection: true,
        ..CardModes::default()
    };
    assert_eq!(asset_card_click(picking, true, false), CardAction::Pick);
    assert!(show_card_actions(editing, false));
    assert!(!show_card_actions(editing, true));
    assert!(!show_card_actions(
        CardModes {
            selection_mode: true,
            ..editing
        },
        false
    ));
}

#[test]
fn browsers_list_one_folder_with_previews() {
    let root = "/site/public";
    let files = [
        named("/site/public/b.png"),
        named("/site/public/A.pdf"),
        named("/site/public/trips/one.jpg"),
        named("/site/public/trips/deep/two.jpg"),
        named("/site/public/trips/notes.mp3"),
    ];
    let directories = [
        "/site/public/trips".to_string(),
        "/site/public/trips/deep".to_string(),
    ];
    let view = file_media_view(root, "", &directories, &files);
    assert_eq!(view.parent, None);
    assert_eq!(
        view.files
            .iter()
            .map(|file| file.name.as_str())
            .collect::<Vec<_>>(),
        ["A.pdf", "b.png"]
    );
    assert_eq!(
        view.folders[0].previews,
        [
            "/site/public/trips/one.jpg",
            "/site/public/trips/deep/two.jpg"
        ]
    );
    let inside = file_media_view(root, "trips/deep", &directories, &files);
    assert_eq!(
        inside.parent.map(|card| (card.directory, card.path)),
        Some(("trips".to_string(), "/site/public/trips".to_string()))
    );
    assert_eq!(
        file_media_view(root, "", &[], &[]).empty,
        Some("No media files or directories here.")
    );
    assert_eq!(
        library_view(root, "", &[], &[]).empty,
        Some("No image entries or directories here.")
    );
}

#[test]
fn lists_public_media_and_source_images_from_disk() {
    let site = Site::new();
    site.write("public/robots.txt", "");
    site.write("public/docs/guide.pdf", "PDF");
    site.write("public/empty/.keep", "");
    site.write("src/assets/blog/hero.jpg", "IMAGE");
    site.write("src/components/Card.astro", "");
    let public = public_media_files(&site.root).expect("public");
    assert_eq!(
        public
            .files
            .iter()
            .map(|file| file.name.as_str())
            .collect::<Vec<_>>(),
        ["guide.pdf"]
    );
    assert_eq!(
        public.directories,
        [site.abs("public/docs"), site.abs("public/empty")]
    );
    let source = source_image_files(&site.root).expect("src");
    assert_eq!(
        source.directories,
        [site.abs("src/assets"), site.abs("src/assets/blog")]
    );
    let missing = Site::new();
    assert!(public_media_files(&missing.root)
        .expect("none")
        .files
        .is_empty());
}

#[test]
fn imports_only_media_into_public() {
    let site = Site::new();
    std::fs::create_dir_all(site.path("public")).expect("public");
    let outside = Site::new();
    outside.write("notes.txt", "text");
    outside.write("clip.mp4", "VIDEO");
    let app = Site::new();
    let backend = Backend::new(AppDirs::in_root(std::path::Path::new(&app.root)));
    let error = import_public_media(
        &backend,
        &site.root,
        "",
        &[outside.abs("notes.txt")],
        &mut |_| {},
    );
    assert_eq!(
        error,
        Err("Choose non-text media files to import into public.".to_string())
    );
    let mut seen = Vec::new();
    let imported = import_public_media(
        &backend,
        &site.root,
        "videos",
        &[outside.abs("notes.txt"), outside.abs("clip.mp4")],
        &mut |path| seen.push(path.to_string()),
    )
    .expect("import");
    assert_eq!(imported, seen);
    assert_eq!(site.read("public/videos/clip.mp4"), "VIDEO");
}

#[test]
fn the_image_picker_inserts_source_images_relative_to_the_document() {
    let site = Site::new();
    site.write("src/assets/hero.jpg", "IMAGE");
    site.write("src/assets/notes.txt", "");
    let media: MediaEntry = serde_json::from_value(
        json!({ "name": "src", "input": "src", "output": "src", "relative": true }),
    )
    .expect("media");
    let files = image_picker_files(&site.root, &media).expect("files");
    assert_eq!(
        files
            .iter()
            .map(|file| file.name.as_str())
            .collect::<Vec<_>>(),
        ["hero.jpg"]
    );
    assert_eq!(
        image_picker_output(
            "/repo",
            &media,
            "/repo/src/assets/hero.jpg",
            Some("/repo/src/content/blog/post.md")
        )
        .as_deref(),
        Some("../../assets/hero.jpg")
    );
    let gone: MediaEntry = serde_json::from_value(
        json!({ "name": "cdn", "input": "public/uploads", "output": "/uploads" }),
    )
    .expect("media");
    assert!(image_picker_files(&site.root, &gone)
        .expect("none")
        .is_empty());
}

#[test]
fn the_rich_text_picker_opens_on_the_right_tab() {
    let config: SiteConfig = serde_json::from_value(json!({
        "media": [{ "name": "src", "input": "src", "output": "src", "relative": true }],
        "content": [],
        "mediaLibraries": [serde_json::to_value(library(json!([]))).expect("json")],
    }))
    .expect("config");
    let open = |config: &SiteConfig, importing| {
        RichTextImagePicker::new("/repo", "/repo/src/content/post.md", config, importing)
    };
    let picker = open(&config, false);
    assert_eq!(picker.selected, "photos");
    match picker.grid() {
        RichTextPickerGrid::Library {
            media, directory, ..
        } => {
            assert_eq!(
                (media.input.as_str(), media.output.as_str()),
                ("src/media/photos", "/src/media/photos")
            );
            assert_eq!(directory, "/repo/src/media/photos");
        }
        other => panic!("{other:?}"),
    }
    let without_library = SiteConfig {
        media_libraries: None,
        ..config.clone()
    };
    assert_eq!(open(&without_library, false).selected, SOURCE_MEDIA_TAB);
    let mut picker = open(&without_library, true);
    assert_eq!(picker.selected, PUBLIC_MEDIA_TAB);
    picker.select(SOURCE_MEDIA_TAB);
    assert!(matches!(picker.grid(), RichTextPickerGrid::Source { .. }));
    let pick = picker
        .pick_source(&config.media[0], "/repo/src/assets/hero.jpg", "hero.jpg")
        .expect("pick");
    assert_eq!(pick.output_path, "../assets/hero.jpg");
    let public = picker
        .pick_public("/repo/public/docs/guide.pdf", "guide.pdf")
        .expect("pick");
    assert_eq!(
        (public.output_path.as_str(), public.kind),
        ("/docs/guide.pdf", MediaKind::Link)
    );
}

#[test]
fn the_cdn_browser_asks_for_a_password_then_lists_images() {
    let mut listings = std::collections::HashMap::new();
    listings.insert(
        "images".to_string(),
        MediaListing {
            objects: vec![
                MediaObject {
                    key: "images/a-1.jpg".to_string(),
                    size: 1,
                    sha256: None,
                },
                MediaObject {
                    key: "images/notes.txt".to_string(),
                    size: 1,
                    sha256: None,
                },
            ],
            directories: vec!["images/trips".to_string()],
        },
    );
    listings.insert("images/trips".to_string(), MediaListing::default());
    let media = FakeMedia {
        listings,
        accepted_secret: Some("pw".to_string()),
        ..FakeMedia::default()
    };
    let mut browser = CdnObjectBrowser::new(cdn_source());
    browser.load(&media);
    assert!(browser.needs_credential);
    let form = credential_form(&cdn_source(), CredentialPurpose::Browse);
    assert_eq!(form.prompt, "Enter the password for the zone storage zone to browse images on cdn. It's saved in this device's keychain.");
    assert_eq!(
        (form.needs_key_id, form.secret_label, form.submit_label),
        (false, "Storage zone password", "Save and browse")
    );
    assert_eq!(credential_from_form(&cdn_source(), "", "  "), None);
    let credential = credential_from_form(&cdn_source(), "", " pw ").expect("ready");
    browser.save_credential(Some(credential), &media);
    assert_eq!(
        browser
            .images()
            .iter()
            .map(|image| image.url.as_str())
            .collect::<Vec<_>>(),
        ["https://media.example.com/images/a-1.jpg"]
    );
    assert_eq!(browser.folders()[0].name, "trips");
    assert_eq!(browser.parent_prefix(), None);
    browser.open("images/trips", &media);
    assert_eq!(browser.parent_prefix().as_deref(), Some("images"));
    assert_eq!(browser.message(), None);

    let mut dismissed = CdnObjectBrowser::new(cdn_source());
    dismissed.load(&FakeMedia::default());
    dismissed.save_credential(None, &FakeMedia::default());
    assert!(dismissed
        .message()
        .unwrap_or_default()
        .contains("appear here once this device has its storage password"));

    let mut s3 = cdn_source();
    s3.provider = posto_core::CdnProvider::S3;
    let form = credential_form(&s3, CredentialPurpose::Upload);
    assert!(
        form.needs_key_id
            && form
                .prompt
                .starts_with("Enter the access key for the zone bucket to upload images to cdn.")
    );
    assert_eq!(credential_from_form(&s3, "", "secret"), None);
    assert_eq!(
        credential_from_form(&s3, " id ", "secret")
            .and_then(|c| c.access_key_id)
            .as_deref(),
        Some("id")
    );
}

#[test]
fn imports_drafts_in_order_and_keeps_the_failed_one() {
    let site = Site::new();
    // The library's own folder must exist; folders inside it are created.
    std::fs::create_dir_all(site.path("src/media/photos")).expect("library");
    let outside = Site::new();
    outside.write("harbor.jpg", "IMAGE harbor");
    outside.write("dock.jpg", "IMAGE dock");
    outside.write("notes.txt", "not an image");
    let app = Site::new();
    let backend = Backend::new(AppDirs::in_root(std::path::Path::new(&app.root)));
    let photos = library(json!([{ "name": "alt", "type": "string" }]));
    assert_eq!(
        default_metadata_extension(&photos),
        Some(posto_core::MetadataExtension::Yml)
    );
    let media = FakeMedia::default();
    let mut import = ImageLibraryImport::new(&site.root, photos.clone(), &[], None);
    assert!(!import.execute(&backend, &media, &mut |_, _| {}));
    assert_eq!(import.error.as_deref(), Some("Choose an image to import."));

    import.set_sources(&[
        outside.abs("harbor.jpg"),
        outside.abs("notes.txt"),
        outside.abs("dock.jpg"),
    ]);
    import.folder = "trips".to_string();
    import.update_draft(0, |draft| {
        draft.metadata.insert("alt".to_string(), json!("Harbor"));
    });
    let mut landed = Vec::new();
    assert!(!import.execute(&backend, &media, &mut |result, _| landed
        .push(result.entry_id.clone())));
    assert_eq!(landed, ["trips/harbor"], "{:?}", import.error);
    assert_eq!(import.drafts.len(), 2);
    assert_eq!(
        import.error.as_deref(),
        Some("Unsupported image extension: txt")
    );
    assert_eq!(
        site.read("src/media/photos/trips/harbor.yml"),
        "alt: Harbor\nimage: ./harbor.jpg\n"
    );
    assert_eq!(
        site.read("src/media/photos/trips/harbor.jpg"),
        "IMAGE harbor"
    );
}

#[test]
fn an_import_waits_only_for_what_the_build_needs() {
    let site = Site::new();
    std::fs::create_dir_all(site.path("src/media/photos")).expect("library");
    let outside = Site::new();
    outside.write("harbor.jpg", "IMAGE harbor");
    let app = Site::new();
    let backend = Backend::new(AppDirs::in_root(std::path::Path::new(&app.root)));
    let photos = library(json!([
        { "name": "alt", "type": "string", "required": true },
        { "name": "rating", "type": "number", "required": true, "options": { "max": 5 } },
        { "name": "year", "type": "number", "options": { "integer": true } },
        { "name": "place", "type": "object", "fields": [{ "name": "name", "type": "string", "required": true }] },
    ]));
    let sources = [outside.abs("harbor.jpg")];
    let mut import = ImageLibraryImport::new(&site.root, photos.clone(), &sources, None);
    let fields = image_library_metadata_fields(&photos);
    let mut form = Form::record("", fields, &import.drafts[0].metadata);
    let mut problems = |form: &Form| {
        import.update_draft(0, |draft| draft.metadata = form.draft_values());
        let found = draft_problems(&photos, &import.drafts[0], &form.unsaved());
        (found.blocking, found.left_out)
    };
    // Text can be empty, but there's no such number.
    assert_eq!(problems(&form), (vec!["rating is required".into()], vec![]));
    form.set_number(&["rating".into()], Some(9.0));
    form.set_number(&["year".into()], Some(1999.5));
    assert_eq!(
        problems(&form),
        (
            vec!["rating: Must be at most 5".into()],
            vec!["year: Must be a whole number".into()]
        )
    );
    form.set_number(&["rating".into()], Some(4.0));
    assert_eq!(problems(&form).0, Vec::<String>::new());
    assert!(
        import.execute(&backend, &FakeMedia::default(), &mut |_, _| {}),
        "{:?}",
        import.error
    );
    let entry = yaml(&site.read("src/media/photos/harbor.yml"));
    assert_eq!(
        Value::Object(entry),
        json!({ "alt": "", "rating": 4, "image": "./harbor.jpg" })
    );
}

#[test]
fn library_loads_queue_one_more_pass() {
    let site = Site::new();
    site.write("src/media/photos/a.jpg", "IMAGE");
    site.write("src/media/photos/a.yml", "image: ./a.jpg\n");
    site.write("src/media/photos/trips/.keep", "");
    let photos = library(json!([]));
    let mut stores = LibraryStores::default();
    assert!(stores.request_load(&site.root, &photos));
    assert!(!stores.request_load(&site.root, &photos));
    assert!(stores.snapshot(&site.root, &photos).loading);
    let loaded = load_library(&site.root, &photos);
    assert!(stores.loaded(&site.root, &photos, loaded.clone()));
    assert!(!stores.loaded(&site.root, &photos, loaded));
    let snapshot = stores.snapshot(&site.root, &photos);
    assert_eq!(snapshot.assets.len(), 1);
    assert_eq!(snapshot.directories, [site.abs("src/media/photos/trips")]);
    assert!(!snapshot.loading);
    assert!(LibraryStores::touches(
        &site.root,
        &photos,
        &[site.abs("src/media/photos/b.yml")]
    ));
    assert!(!LibraryStores::touches(
        &site.root,
        &photos,
        &[site.abs("src/media/photosx")]
    ));
}

#[test]
fn creates_folders_and_deletes_until_a_failure() {
    let site = Site::new();
    site.write("public/a.png", "IMAGE");
    site.write("src/media/photos/.keep", "");
    assert_eq!(
        create_media_folder(&site.abs("public"), Some(&site.root), "", ".hidden"),
        Err("Enter a visible folder name without slashes.".to_string())
    );
    create_media_folder(&site.abs("public"), Some(&site.root), "", " trips ")
        .expect("public folder");
    assert!(site.path("public/trips").is_dir());
    create_media_folder(&site.abs("src/media/photos"), None, "", "archive")
        .expect("library folder");
    assert!(site.path("src/media/photos/archive").is_dir());
    let outcome = delete_file_media_items(
        &site.abs("public"),
        &[site.abs("public/a.png"), site.abs("public/missing.png")],
        &[site.abs("public/trips")],
    );
    assert!(outcome.deleted_any && outcome.error.is_some());
    assert!(!site.exists("public/a.png"));
    assert!(site.path("public/trips").is_dir());
}

/// Documents that may refer to media, in one group.
fn documents(site: &Site, paths: &[&str]) -> Vec<FileGroup> {
    let file = |path: &&str| FileEntry {
        path: site.abs(path),
        ..FileEntry::default()
    };
    vec![FileGroup {
        files: paths.iter().map(file).collect(),
        ..FileGroup::default()
    }]
}

/// Posts with an image field, and people in a data file.
fn referring_config() -> SiteConfig {
    serde_json::from_value(json!({
        "media": [{ "name": "public", "input": "public", "output": "/" }],
        "content": [
            { "name": "posts", "type": "collection", "path": "src/content/posts", "fields": [
                { "name": "title", "type": "string" },
                { "name": "cover", "type": "image" },
                { "name": "photo", "type": "reference", "options": { "collection": "photos" } },
            ] },
            { "name": "people", "type": "collection", "path": "src/data/people.json",
              "dataFile": { "path": "src/data/people.json", "format": "json" },
              "fields": [{ "name": "name", "type": "string" }, { "name": "avatar", "type": "image" }] },
        ],
    }))
    .expect("config")
}

const POST: &str = "src/content/posts/a.mdx";
const PEOPLE: &str = "src/data/people.json";

#[test]
fn moving_public_media_takes_every_reference_along() {
    let site = Site::new();
    for file in ["trips/harbor.png", "trips/new photo.png", "other.png"] {
        site.write(&format!("public/{file}"), "x");
    }
    std::fs::create_dir_all(site.path("public/archive")).unwrap();
    site.write(
        POST,
        "---\ntitle: trips/harbor.png\ncover: trips/harbor.png # keep\nseo:\n  images:\n    - /trips/new photo.png\n    - /other.png\nlead: See ![x](/trips/harbor.png).\n---\n\n![a](/trips/harbor.png?w=2) [b](/trips/new%20photo.png)\n\n<Figure image=\"/trips/harbor.png\" alt=\"trips/harbor.png\" />\n<img src='/trips/new photo.png'>\n\n```md\n![a](/trips/harbor.png)\n```\n",
    );
    site.write(
        PEOPLE,
        "[\n  { \"id\": \"ada\", \"avatar\": \"trips/harbor.png\" },\n  { \"avatar\": \"/other.png\", \"more\": [\"/trips/harbor.png\"] }\n]\n",
    );
    let listed = public_media_files(&site.root).unwrap();
    prepare_file_media_move(FileMediaMoveInput {
        root: site.root.clone(),
        config: referring_config(),
        media_root: site.abs("public"),
        groups: documents(&site, &[POST, PEOPLE]),
        directories: listed.directories,
        files: listed.files,
        moving_files: Vec::new(),
        moving_directories: vec![site.abs("public/trips")],
        destination_directory: site.abs("public/archive"),
    })
    .unwrap()
    .execute()
    .unwrap();
    assert!(site.exists("public/archive/trips/harbor.png") && !site.exists("public/trips"));
    assert_eq!(
        site.read(POST),
        "---\ntitle: trips/harbor.png\ncover: \"archive/trips/harbor.png\" # keep\nseo:\n  images:\n    - \"/archive/trips/new photo.png\"\n    - /other.png\nlead: \"See ![x](/archive/trips/harbor.png).\"\n---\n\n![a](/archive/trips/harbor.png?w=2) [b](/archive/trips/new%20photo.png)\n\n<Figure image=\"/archive/trips/harbor.png\" alt=\"trips/harbor.png\" />\n<img src='/archive/trips/new photo.png'>\n\n```md\n![a](/trips/harbor.png)\n```\n"
    );
    let people: Value = serde_json::from_str(&site.read(PEOPLE)).unwrap();
    assert_eq!(people[0]["avatar"], "archive/trips/harbor.png");
    assert_eq!(people[1]["avatar"], "/other.png");
    // Though that isn't an entry, without an ID.
    assert_eq!(people[1]["more"][0], "/archive/trips/harbor.png");
}

#[test]
fn renaming_a_public_file_updates_fields_too() {
    let site = Site::new();
    site.write("public/harbor.png", "x");
    site.write(POST, "---\ncover: /harbor.png\n---\n\nText\n");
    rename_file_media_item(
        &site.root,
        &site.abs("public"),
        &referring_config(),
        &documents(&site, &[POST]),
        &site.abs("public/harbor.png"),
        "dock.png",
    )
    .unwrap();
    assert_eq!(site.read(POST), "---\ncover: \"/dock.png\"\n---\n\nText\n");
}

#[test]
fn moved_media_is_followed_in_every_frontmatter_format() {
    let site = Site::new();
    site.write("public/harbor.png", "x");
    let files = [
        (
            "src/content/posts/toml.md",
            "+++\ncover = '/harbor.png' # keep\ndate = 2024-02-01\n[[gallery]]\nsrc = '/harbor.png'\n+++\n![](/harbor.png)\n",
            "+++\ncover = \"/dock.png\" # keep\ndate = 2024-02-01\n[[gallery]]\nsrc = \"/dock.png\"\n+++\n![](/dock.png)\n",
        ),
        (
            "src/content/posts/json.md",
            "{ \"cover\": \"/harbor.png\", \"n\": 1.0 }\n\nText\n",
            "{ \"cover\": \"/dock.png\", \"n\": 1.0 }\n\nText\n",
        ),
        (
            "src/content/posts/page.njk",
            "---\ncover: /harbor.png\n---\n<p>{{ cover }}</p>\n",
            "---\ncover: \"/dock.png\"\n---\n<p>{{ cover }}</p>\n",
        ),
        // Its fields can't be read, but its text can.
        (
            "src/content/posts/script.md",
            "---js\n{ a: 1 }\n---\n![](/harbor.png)\n",
            "---js\n{ a: 1 }\n---\n![](/dock.png)\n",
        ),
        // A template that isn't valid TOML, and says nothing of the image.
        (
            "archetypes/default.md",
            "+++\ndate = {{ .Date }}\n+++\n",
            "+++\ndate = {{ .Date }}\n+++\n",
        ),
    ];
    for (path, before, _) in &files {
        site.write(path, before);
    }
    let paths: Vec<&str> = files.iter().map(|(path, ..)| *path).collect();
    rename_file_media_item(
        &site.root,
        &site.abs("public"),
        &referring_config(),
        &documents(&site, &paths),
        &site.abs("public/harbor.png"),
        "dock.png",
    )
    .unwrap();
    for (path, _, after) in &files {
        assert_eq!(site.read(path), *after, "{path}");
    }
}

#[test]
fn broken_frontmatter_that_names_the_media_stops_the_move() {
    let site = Site::new();
    site.write("public/harbor.png", "x");
    site.write(POST, "+++\ncover = /harbor.png\n+++\n");
    let renamed = rename_file_media_item(
        &site.root,
        &site.abs("public"),
        &referring_config(),
        &documents(&site, &[POST]),
        &site.abs("public/harbor.png"),
        "dock.png",
    );
    assert!(renamed.is_err());
    assert!(site.exists("public/harbor.png"));
}

#[test]
fn a_document_that_cannot_be_read_stops_the_move() {
    let site = Site::new();
    site.write("public/harbor.png", "x");
    std::fs::create_dir_all(site.path("public/archive")).unwrap();
    site.write(POST, "---\ncover: /harbor.png\n---\n");
    site.write(PEOPLE, "[{ \"avatar\": ");
    let listed = public_media_files(&site.root).unwrap();
    let moved = prepare_file_media_move(FileMediaMoveInput {
        root: site.root.clone(),
        config: referring_config(),
        media_root: site.abs("public"),
        groups: documents(&site, &[POST, PEOPLE]),
        directories: listed.directories,
        moving_files: listed.files.clone(),
        files: listed.files,
        moving_directories: Vec::new(),
        destination_directory: site.abs("public/archive"),
    })
    .unwrap()
    .execute();
    assert!(moved.unwrap_err().contains("people.json"));
    assert!(site.exists("public/harbor.png"));
    assert_eq!(site.read(POST), "---\ncover: /harbor.png\n---\n");
}

#[test]
fn moving_library_images_updates_imports_links_and_attributes() {
    let site = Site::new();
    let library = library(json!([]));
    let harbor = asset(&site, "harbor", "image: ./harbor.jpg\n", json!({}));
    site.write("src/media/photos/harbor.jpg", "x");
    std::fs::create_dir_all(site.path("src/media/photos/north")).unwrap();
    site.write(
        POST,
        "---\nphoto: harbor\ncover: ../../media/photos/harbor.jpg\nmore:\n  - '@/media/photos/harbor.jpg'\n---\nimport a from '../../media/photos/harbor.jpg';\nimport b from \"@/media/photos/harbor.jpg\";\nimport c from '@/media/photos/other.jpg';\n\n![x](../../media/photos/harbor.jpg)\n[y](../../media/photos/harbor.jpg#z)\n<img src=\"../../media/photos/harbor.jpg\">\n",
    );
    // The library's own files may be among the documents.
    let mut config = referring_config();
    config.content.push(
        serde_json::from_value(json!({
            "name": "harbor", "type": "file", "path": "src/media/photos/harbor.yml",
            "dataFile": { "path": "src/media/photos/harbor.yml", "format": "yaml" },
            "fields": [{ "name": "image", "type": "image" }],
        }))
        .unwrap(),
    );
    prepare_image_library_move(ImageLibraryMoveInput {
        root: site.root.clone(),
        library,
        config,
        groups: documents(&site, &[POST, "src/media/photos/harbor.yml"]),
        library_root: site.abs("src/media/photos"),
        directories: vec![site.abs("src/media/photos/north")],
        assets: vec![harbor.clone()],
        moving_assets: vec![harbor],
        moving_directories: Vec::new(),
        destination_directory: site.abs("src/media/photos/north"),
    })
    .unwrap()
    .execute()
    .unwrap();
    assert!(site.exists("src/media/photos/north/harbor.jpg"));
    assert!(!site.exists("src/media/photos/harbor.yml"));
    assert_eq!(
        site.read("src/media/photos/north/harbor.yml"),
        "image: ./harbor.jpg\n"
    );
    assert_eq!(
        site.read(POST),
        "---\nphoto: \"north/harbor\"\ncover: \"../../media/photos/north/harbor.jpg\"\nmore:\n  - \"@/media/photos/north/harbor.jpg\"\n---\nimport a from '../../media/photos/north/harbor.jpg';\nimport b from \"@/media/photos/north/harbor.jpg\";\nimport c from '@/media/photos/other.jpg';\n\n![x](../../media/photos/north/harbor.jpg)\n[y](../../media/photos/north/harbor.jpg#z)\n<img src=\"../../media/photos/north/harbor.jpg\">\n"
    );
}
