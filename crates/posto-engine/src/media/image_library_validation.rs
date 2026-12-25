//! Bringing image library entries up to date with their images
//! (`packages/editor/src/imageLibraryValidation.ts`).
//!
//! The TypeScript checks four entries at once; this checks them in turn, which
//! writes the same files and reports in the same order.

use crate::media::image_library_metadata::value_at_path;
use crate::media::media_io::{DerivedSizes, MediaCredential, MediaIo, RemoteDeriveRequest};
use posto_backend::save::{save_text_file, SaveOutcome};
use posto_core::frontmatter::SetOptions;
use posto_core::media::sources::{cdn_object_for_url, derived_image_sizes, srcset_for};
use posto_core::posto::annotations::{image_fields, AnnotatedField, FieldDefault};
use posto_core::project::data_document::{
    data_document_format, parse_data_document, serialize_data_document, set_data_value,
};
use posto_core::project::media_library::{
    image_detail_targets, image_detail_updates, ImageDetails, ImageLibraryAsset, InitialFill,
};
use posto_core::schema::plain_date_field;
use posto_core::{CdnSource, MediaLibrary, PathSegment};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidationFailure {
    pub entry_id: String,
    pub message: String,
}

/// What validating some entries did, in the order they were chosen.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageLibraryValidation {
    pub updated: Vec<String>,
    pub unchanged: usize,
    pub failed: Vec<ValidationFailure>,
}

/// Whether the library has fields that take a value from the image.
pub fn has_image_detail_fields(library: &MediaLibrary) -> bool {
    !image_fields(&library.fields, &library.image_field_path).is_empty()
}

fn content_type_of(key: &str) -> &'static str {
    match key.rsplit('.').next().unwrap_or("").to_lowercase().as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "tif" | "tiff" => "image/tiff",
        "bmp" => "image/bmp",
        _ => "",
    }
}

fn wants(targets: &[AnnotatedField], value: FieldDefault) -> bool {
    targets.iter().any(|target| target.source.value == value)
}

/// Sizes and placeholders of CDN images are made by uploading to the CDN.
fn needs_cdn(targets: &[AnnotatedField]) -> bool {
    wants(targets, FieldDefault::Srcset) || wants(targets, FieldDefault::Placeholder)
}

/// The CDN sources validating these entries will upload to, which need a
/// saved password first.
pub fn validation_sources(
    library: &MediaLibrary,
    assets: &[ImageLibraryAsset],
    sources: &[CdnSource],
) -> Vec<CdnSource> {
    let mut used: Vec<CdnSource> = Vec::new();
    for asset in assets {
        let Some(url) = &asset.image_url else {
            continue;
        };
        if !needs_cdn(&image_detail_targets(
            library,
            &asset.metadata,
            InitialFill::WhenMissing,
        )) {
            continue;
        }
        if let Some(object) = cdn_object_for_url(sources, url) {
            // A Map keyed by name: a later entry replaces the value in place.
            match used
                .iter_mut()
                .find(|source| source.name == object.source.name)
            {
                Some(existing) => *existing = object.source.clone(),
                None => used.push(object.source.clone()),
            }
        }
    }
    used
}

fn details_for(
    asset: &ImageLibraryAsset,
    targets: &[AnnotatedField],
    sources: &[CdnSource],
    media: &dyn MediaIo,
) -> Result<ImageDetails, String> {
    if let Some(path) = &asset.image_path {
        let details = media.image_details(path)?;
        // Sizes are made when the image is uploaded, so a local one only gets
        // its placeholder.
        let placeholder = if wants(targets, FieldDefault::Placeholder) {
            Some(media.placeholder(path)?)
        } else {
            None
        };
        return Ok(ImageDetails {
            placeholder,
            ..details
        });
    }
    let url = asset
        .image_url
        .as_ref()
        .ok_or_else(|| "This entry has no image.".to_string())?;
    let details = media.remote_image_details(url, wants(targets, FieldDefault::CaptureDate))?;
    if !needs_cdn(targets) {
        return Ok(details);
    }
    let object = cdn_object_for_url(sources, url)
        .ok_or_else(|| "Its image isn't on one of this site's CDN sources.".to_string())?;
    let source = object.source.clone();
    let sizes = if wants(targets, FieldDefault::Srcset) {
        derived_image_sizes(
            source.images.as_ref(),
            &object.key,
            content_type_of(&object.key),
            details.dimensions,
        )
    } else {
        Vec::new()
    };
    let derived = source
        .images
        .as_ref()
        .filter(|_| !sizes.is_empty())
        .map(|images| DerivedSizes {
            format: images.format,
            quality: images.quality,
            sizes: sizes.clone(),
        });
    let made = media.derive_remote(&RemoteDeriveRequest {
        source: source.clone(),
        key: object.key.clone(),
        url: url.clone(),
        derived,
        placeholder: wants(targets, FieldDefault::Placeholder),
    })?;
    Ok(ImageDetails {
        srcset: (!sizes.is_empty()).then(|| srcset_for(&source.public_url, &sizes)),
        placeholder: made.placeholder,
        ..details
    })
}

enum Outcome {
    Updated,
    Unchanged,
}

fn validate_one(
    library: &MediaLibrary,
    asset: &ImageLibraryAsset,
    sources: &[CdnSource],
    media: &dyn MediaIo,
) -> Result<Outcome, String> {
    let targets = image_detail_targets(library, &asset.metadata, InitialFill::WhenMissing);
    if targets.is_empty() {
        return Ok(Outcome::Unchanged);
    }
    // Schema dates stay unquoted so Astro reads them as dates.
    let date_fields: HashSet<Vec<String>> = targets
        .iter()
        .filter(|target| plain_date_field(Some(&target.field)))
        .map(|target| target.path.clone())
        .collect();
    let details = details_for(asset, &targets, sources, media)?;
    let metadata = Value::Object(asset.metadata.clone());
    let changes: Vec<_> =
        image_detail_updates(library, &asset.metadata, &details, InitialFill::WhenMissing)
            .into_iter()
            .filter(|update| {
                let path: Vec<PathSegment> = update
                    .path
                    .iter()
                    .map(|key| PathSegment::Key(key.clone()))
                    .collect();
                value_at_path(&metadata, &path) != Some(&update.value)
            })
            .collect();
    if changes.is_empty() {
        return Ok(Outcome::Unchanged);
    }
    let format = data_document_format(&asset.metadata_path)
        .ok_or_else(|| "Its metadata format isn't supported.".to_string())?;
    // Its details may have taken a while to get.
    let source = posto_backend::fs::read_text_file(asset.metadata_path.clone())?;
    let mut parsed = parse_data_document(&source, format);
    if let Some(error) = &parsed.error {
        return Err(error.clone());
    }
    for change in &changes {
        let path: Vec<PathSegment> = change
            .path
            .iter()
            .map(|key| PathSegment::Key(key.clone()))
            .collect();
        let options = SetOptions {
            date_field: date_fields.contains(&change.path),
        };
        set_data_value(&mut parsed, &path, &change.value, options);
    }
    match save_text_file(
        &asset.metadata_path,
        &source,
        &serialize_data_document(&parsed),
    )? {
        SaveOutcome::Conflict(_) => Err("It changed in the meantime. Try again.".to_string()),
        SaveOutcome::Saved | SaveOutcome::Merged(_) => Ok(Outcome::Updated),
    }
}

/// Brings entries up to date with their schema after it changes: sets every
/// locked (`value=`) field from the image, and fills `initial=` fields whose
/// key the entry doesn't have. A key that's present but empty stays empty.
/// Entries that already match are left untouched, and failures don't stop
/// the rest. `on_progress` hears how many are done after each one.
pub fn validate_image_library_assets(
    library: &MediaLibrary,
    assets: &[ImageLibraryAsset],
    sources: &[CdnSource],
    media: &dyn MediaIo,
    on_progress: &mut dyn FnMut(usize, usize),
) -> ImageLibraryValidation {
    let mut result = ImageLibraryValidation::default();
    for (index, asset) in assets.iter().enumerate() {
        match validate_one(library, asset, sources, media) {
            Ok(Outcome::Updated) => result.updated.push(asset.entry_id.clone()),
            Ok(Outcome::Unchanged) => result.unchanged += 1,
            Err(message) => result.failed.push(ValidationFailure {
                entry_id: asset.entry_id.clone(),
                message,
            }),
        }
        on_progress(index + 1, assets.len());
    }
    result
}

fn count(value: usize, one: &str, many: &str) -> String {
    format!("{value} {}", if value == 1 { one } else { many })
}

/// The Validate dialog's text for a library without image-derived fields.
pub fn not_applicable_text(library: &MediaLibrary) -> String {
    let image_field = library.image_field_path.join(".");
    format!(
        "{} has no fields that take a value from its image, such as value=schema.{image_field}.width or initial=schema.{image_field}.capture-date.",
        library.collection
    )
}

/// The Validate dialog's line while it works.
pub fn validation_progress_text(done: usize, total: usize) -> String {
    format!("Checking {done} of {}…", count(total, "item", "items"))
}

/// The Validate dialog's summary once it's done.
pub fn validation_summary(result: &ImageLibraryValidation) -> String {
    let updated = if result.updated.is_empty() {
        "Nothing needed updating.".to_string()
    } else {
        format!("Updated {}.", count(result.updated.len(), "item", "items"))
    };
    if result.unchanged > 0 {
        format!(
            "{updated} {} already correct.",
            count(result.unchanged, "item was", "items were")
        )
    } else {
        updated
    }
}

/// Title of the failure list, and each line in it.
pub fn validation_failures(result: &ImageLibraryValidation) -> Option<(String, Vec<String>)> {
    (!result.failed.is_empty()).then(|| {
        (
            format!("{} failed", count(result.failed.len(), "item", "items")),
            result
                .failed
                .iter()
                .map(|failure| format!("{}: {}", failure.entry_id, failure.message))
                .collect(),
        )
    })
}

/// Why validating stopped when a storage password wasn't given.
pub fn missing_password_error(source: &CdnSource) -> String {
    format!(
        "Validating these items needs the storage password for {}.",
        source.label.as_deref().unwrap_or(&source.name)
    )
}

/// A storage password the Validate dialog asks for.
#[derive(Clone, Debug, PartialEq)]
pub struct ValidationCredentialRequest {
    pub source: CdnSource,
    /// Why the previous attempt was refused, if there was one.
    pub error: Option<String>,
}

/// The Validate dialog's password step: images already on a CDN get their
/// sizes by uploading there, so each source used needs a saved password
/// before validating starts. Save open edits before starting.
#[derive(Clone, Debug)]
pub struct ValidationCredentials {
    sources: Vec<CdnSource>,
    next: usize,
    refusal: Option<String>,
}

impl ValidationCredentials {
    pub fn new(
        library: &MediaLibrary,
        assets: &[ImageLibraryAsset],
        sources: &[CdnSource],
    ) -> Self {
        Self {
            sources: validation_sources(library, assets, sources),
            next: 0,
            refusal: None,
        }
    }

    /// The next password to ask for, or `None` once every source has one and
    /// validating can start.
    pub fn next_request(
        &mut self,
        media: &dyn MediaIo,
    ) -> Result<Option<ValidationCredentialRequest>, String> {
        while let Some(source) = self.sources.get(self.next) {
            if !media.credential_exists(source)? {
                return Ok(Some(ValidationCredentialRequest {
                    source: source.clone(),
                    error: self.refusal.clone(),
                }));
            }
            self.next += 1;
            self.refusal = None;
        }
        Ok(None)
    }

    /// Answers the request. `None` cancels, which fails with the dialog's
    /// message; a refused password asks again with the refusal.
    pub fn submit(
        &mut self,
        credential: Option<MediaCredential>,
        media: &dyn MediaIo,
    ) -> Result<Option<ValidationCredentialRequest>, String> {
        let Some(source) = self.sources.get(self.next).cloned() else {
            return Ok(None);
        };
        let Some(credential) = credential else {
            return Err(missing_password_error(&source));
        };
        let prefix = source.prefix.clone().unwrap_or_default();
        match media.save_credential(&source, &credential, &prefix) {
            Ok(()) => {
                self.next += 1;
                self.refusal = None;
            }
            Err(error) => self.refusal = Some(error),
        }
        self.next_request(media)
    }
}
