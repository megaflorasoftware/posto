//! The media work that reads images, talks to storage or touches the keychain:
//! [`MediaIo`], with [`BackendMediaIo`] doing it through `posto-backend`.
//! Files and git are used directly; this is the part tests replace, since it
//! needs real photos, a storage server or saved passwords.
//!
//! The types here are the TypeScript's `@posto/ipc` shapes and serialize to
//! the same JSON, which is also how they convert to the backend's own types.

use posto_core::media::sources::{DerivedImageSize, ImageDimensions};
use posto_core::project::media_library::ImageDetails;
use posto_core::{CdnSource, ImageFormat};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;

/// A local file's hash, size, type and display size.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaInspection {
    pub sha256: String,
    pub size: u64,
    pub content_type: String,
    pub dimensions: Option<ImageDimensions>,
}

/// Smaller copies made beside an original on the CDN.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DerivedSizes {
    pub format: ImageFormat,
    pub quality: u32,
    pub sizes: Vec<DerivedImageSize>,
}

/// One image Publish uploads.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CdnUpload {
    pub source_name: String,
    /// Absolute path of the local image.
    pub path: String,
    pub key: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    pub content_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub derived: Option<DerivedSizes>,
}

/// Makes what an image already on a CDN is missing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDeriveRequest {
    pub source: CdnSource,
    pub key: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub derived: Option<DerivedSizes>,
    pub placeholder: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDerived {
    pub placeholder: Option<String>,
    pub uploaded: usize,
}

/// A storage secret the user typed. Bunny uses only `secret`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaCredential {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_key_id: Option<String>,
    pub secret: String,
}

impl std::fmt::Debug for MediaCredential {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("MediaCredential")
            .field("access_key_id", &self.access_key_id)
            .field("secret", &"…")
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaObject {
    pub key: String,
    pub size: u64,
    #[serde(default)]
    pub sha256: Option<String>,
}

/// Objects and immediate subfolders under a prefix.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaListing {
    pub objects: Vec<MediaObject>,
    /// Full keys of child folders, without a trailing slash.
    pub directories: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublishWrite {
    pub path: String,
    pub previous: String,
    pub content: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishDelete {
    pub source_name: String,
    pub key: String,
}

/// Everything the media publish transaction needs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaPublishRequest {
    pub root: String,
    pub message: String,
    pub sources: Vec<CdnSource>,
    pub uploads: Vec<CdnUpload>,
    pub writes: Vec<PublishWrite>,
    pub removals: Vec<String>,
    pub deletes: Vec<PublishDelete>,
}

/// Where a running media publish is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "stage")]
pub enum MediaPublishProgress {
    Uploading { completed: usize, total: usize },
    Applying,
    Committing,
    Pushing,
    Finishing,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaPublishSummary {
    pub message: String,
    /// Local images left in place because git ignores them.
    pub kept: Vec<String>,
    /// CDN objects that couldn't be deleted. They're retried next publish.
    pub failed_deletes: Vec<String>,
}

pub type ProgressSink = Arc<dyn Fn(MediaPublishProgress) + Send + Sync>;

/// Image reading, storage and keychain work. Every method blocks.
pub trait MediaIo: Send + Sync {
    /// Hash, size, type and dimensions of a local file.
    fn inspect(&self, path: &str) -> Result<MediaInspection, String>;
    /// A tiny `data:` URI of a local image.
    fn placeholder(&self, path: &str) -> Result<String, String>;
    /// Capture date and size of a local photo.
    fn image_details(&self, path: &str) -> Result<ImageDetails, String>;
    /// Size, and the capture date when asked, of an image already on a CDN.
    fn remote_image_details(&self, url: &str, needs_date: bool) -> Result<ImageDetails, String>;
    fn derive_remote(&self, request: &RemoteDeriveRequest) -> Result<RemoteDerived, String>;
    /// Whether this device has a saved credential for the source.
    fn credential_exists(&self, source: &CdnSource) -> Result<bool, String>;
    /// Checks a credential against storage, then saves it.
    fn save_credential(
        &self,
        source: &CdnSource,
        credential: &MediaCredential,
        prefix: &str,
    ) -> Result<(), String>;
    fn list_objects(&self, source: &CdnSource, prefix: &str) -> Result<MediaListing, String>;
    /// Uploads, rewrites, commits and pushes as one transaction, reporting
    /// each stage as it starts, from whichever thread runs it.
    fn publish(
        &self,
        request: &MediaPublishRequest,
        on_progress: ProgressSink,
    ) -> Result<MediaPublishSummary, String>;
}

/// The real thing, through `posto-backend`. HTTP work runs on its runtime
/// with `block_on`, so call these from a background thread.
#[derive(Clone, Copy, Debug, Default)]
pub struct BackendMediaIo;

impl BackendMediaIo {
    /// Forgets the credential this device has for the source.
    pub fn delete_credential(&self, source: &CdnSource) -> Result<(), String> {
        posto_backend::media::media_credential_delete(source.into())
    }
}

/// Converts through JSON, the contract the TypeScript and the backend share.
fn convert<From: Serialize, To: DeserializeOwned>(value: &From) -> Result<To, String> {
    serde_json::to_value(value)
        .and_then(serde_json::from_value)
        .map_err(|error| error.to_string())
}

fn details(details: posto_backend::media::probe::ImageDetails) -> ImageDetails {
    ImageDetails {
        capture_date: details.capture_date,
        dimensions: details.dimensions.map(|dimensions| ImageDimensions {
            width: dimensions.width,
            height: dimensions.height,
        }),
        srcset: None,
        placeholder: None,
    }
}

impl MediaIo for BackendMediaIo {
    fn inspect(&self, path: &str) -> Result<MediaInspection, String> {
        convert(&posto_backend::media::media_inspect_file(PathBuf::from(
            path,
        ))?)
    }

    fn placeholder(&self, path: &str) -> Result<String, String> {
        posto_backend::media::media_placeholder(PathBuf::from(path))
    }

    fn image_details(&self, path: &str) -> Result<ImageDetails, String> {
        let read = |path: &str| {
            posto_backend::media::media_image_details(PathBuf::from(path)).map(details)
        };
        let image = read(path)?;
        let Some(original) = posto_backend::heif::converted_from(path) else {
            return Ok(image);
        };
        Ok(ImageDetails {
            capture_date: read(&original)?.capture_date.or(image.capture_date),
            ..image
        })
    }

    fn remote_image_details(&self, url: &str, needs_date: bool) -> Result<ImageDetails, String> {
        posto_backend::block_on(posto_backend::media::media_remote_image_details(
            url.to_string(),
            needs_date,
        ))
        .map(details)
    }

    fn derive_remote(&self, request: &RemoteDeriveRequest) -> Result<RemoteDerived, String> {
        let request = convert(request)?;
        let derived = posto_backend::block_on(posto_backend::media::media_derive_remote(request))?;
        convert(&derived)
    }

    fn credential_exists(&self, source: &CdnSource) -> Result<bool, String> {
        posto_backend::media::media_credential_exists(source.into())
    }

    fn save_credential(
        &self,
        source: &CdnSource,
        credential: &MediaCredential,
        prefix: &str,
    ) -> Result<(), String> {
        posto_backend::block_on(posto_backend::media::media_credential_save(
            source.into(),
            convert(credential)?,
            prefix.to_string(),
        ))
    }

    fn list_objects(&self, source: &CdnSource, prefix: &str) -> Result<MediaListing, String> {
        let listing = posto_backend::block_on(posto_backend::media::media_list_objects(
            source.into(),
            prefix.to_string(),
        ))?;
        convert(&listing)
    }

    fn publish(
        &self,
        request: &MediaPublishRequest,
        on_progress: ProgressSink,
    ) -> Result<MediaPublishSummary, String> {
        let request = convert(request)?;
        let summary = posto_backend::block_on(posto_backend::media::media_publish(
            request,
            move |progress| {
                if let Ok(stage) = convert(&progress) {
                    on_progress(stage);
                }
            },
        ))?;
        convert(&summary)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use posto_core::CdnProvider;

    #[test]
    fn requests_convert_to_the_backend_shapes() {
        let source = CdnSource {
            name: "cdn".to_string(),
            label: Some("Media".to_string()),
            bucket: "zone".to_string(),
            region: None,
            prefix: Some("images".to_string()),
            public_url: "https://media.example.com".to_string(),
            images: None,
            provider: CdnProvider::Bunny,
            endpoint: None,
            path_style: None,
        };
        let request = MediaPublishRequest {
            root: "/site".to_string(),
            message: "ship".to_string(),
            sources: vec![source.clone()],
            uploads: vec![CdnUpload {
                source_name: "cdn".to_string(),
                path: "/site/a.jpg".to_string(),
                key: "images/a-1a2b3c4d.jpg".to_string(),
                url: "https://media.example.com/images/a-1a2b3c4d.jpg".to_string(),
                sha256: "1a2b3c4d".repeat(8),
                size: 3,
                content_type: "image/jpeg".to_string(),
                derived: Some(DerivedSizes {
                    format: ImageFormat::Webp,
                    quality: 80,
                    sizes: vec![DerivedImageSize {
                        key: "images/a-1a2b3c4d-480w-q80.webp".to_string(),
                        width: 480,
                        height: 270,
                    }],
                }),
            }],
            writes: vec![],
            removals: vec!["/site/a.jpg".to_string()],
            deletes: vec![PublishDelete {
                source_name: "cdn".to_string(),
                key: "images/old.jpg".to_string(),
            }],
        };
        let backend: posto_backend::media::publish::PublishRequest =
            convert(&request).expect("publish request");
        assert_eq!(backend.sources[0].name, "cdn");
        assert_eq!(
            backend.uploads[0].derived.as_ref().map(|set| set.quality),
            Some(80)
        );
        assert_eq!(backend.deletes[0].key, "images/old.jpg");
        let derive: posto_backend::media::backfill::RemoteDeriveRequest =
            convert(&RemoteDeriveRequest {
                source,
                key: "images/a.jpg".to_string(),
                url: "https://media.example.com/images/a.jpg".to_string(),
                derived: None,
                placeholder: true,
            })
            .expect("derive request");
        assert!(derive.placeholder);
        let progress: MediaPublishProgress =
            convert(&posto_backend::media::publish::PublishProgress::Uploading {
                completed: 1,
                total: 2,
            })
            .expect("progress");
        assert_eq!(
            progress,
            MediaPublishProgress::Uploading {
                completed: 1,
                total: 2
            }
        );
        let credential: posto_backend::media::provider::Credential = convert(&MediaCredential {
            access_key_id: None,
            secret: "pass".to_string(),
        })
        .expect("credential");
        assert_eq!(credential.secret, "pass");
    }
}
