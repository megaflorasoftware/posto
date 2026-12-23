//! What the media browsers and pickers show, and what picking does
//! (`PublicMediaBrowser`, `ImageLibraryBrowser`, `CdnObjectBrowser`,
//! `CdnCredentialForm`, `CachedImage`, `MediaLibraryTabs`, `ImagePicker`,
//! `ImageLibraryPickerDialog`, `RichTextImagePickerDialog` and
//! `MediaDragDrop`, without their markup).

use super::image_library_items::{folder_items_in, image_library_items_in, FolderItem};
use super::media_io::{MediaCredential, MediaIo, MediaListing};
use super::paths::normalize_directory;
use posto_core::js::locale_compare;
use posto_core::media::sources::{cdn_object_url, is_remote_media_url};
use posto_core::pagescms::config::{expand_media_entry, media_output_path};
use posto_core::project::media_library::{
    image_library_contains_asset, resolve_image_library_location, ImageLibraryAsset,
    ImageLibraryHealth,
};
use posto_core::{CdnProvider, CdnSource, FileEntry, MediaEntry, MediaLibrary, PagesConfig};
use posto_richtext::markdown::media::{media_kind, public_media_output_path, MediaKind, MediaPick};
use serde_json::{Map, Value};

/// The tab value of `public`, which no collection can be named.
pub const PUBLIC_MEDIA_TAB: &str = "__posto_public__";
/// The tab value of `src`.
pub const SOURCE_MEDIA_TAB: &str = "__posto_src__";

/// A media library tab: its value and label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaTab {
    pub value: String,
    pub label: String,
}

/// Libraries first, then `src` when shown, and `public` last.
pub fn media_library_tabs(libraries: &[MediaLibrary], show_source: bool) -> Vec<MediaTab> {
    let mut tabs: Vec<MediaTab> = libraries
        .iter()
        .map(|library| MediaTab {
            value: library.collection.clone(),
            label: library.collection.clone(),
        })
        .collect();
    if show_source {
        tabs.push(MediaTab {
            value: SOURCE_MEDIA_TAB.to_string(),
            label: "src".to_string(),
        });
    }
    tabs.push(MediaTab {
        value: PUBLIC_MEDIA_TAB.to_string(),
        label: "public".to_string(),
    });
    tabs
}

fn parent(path: &str) -> &str {
    path.rfind('/').map_or("", |index| &path[..index])
}

fn dirname(path: &str) -> String {
    let normalized = normalize_directory(path);
    normalized[..normalized.rfind('/').unwrap_or(0)].to_string()
}

fn inside(directory: &str, folder: &str) -> bool {
    directory == folder || directory.starts_with(&format!("{folder}/"))
}

/// The `..` card of a browser below its root: the folder it opens, relative
/// to the root, and its absolute path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParentCard {
    pub directory: String,
    pub path: String,
}

fn parent_card(root: &str, current_directory: &str) -> Option<ParentCard> {
    if current_directory.is_empty() {
        return None;
    }
    let directory = parent(current_directory).to_string();
    let path = [root, directory.as_str()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("/");
    Some(ParentCard { directory, path })
}

/// A folder card, with up to four images from inside it as its preview.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderCard {
    pub name: String,
    pub path: String,
    /// The folder it opens, relative to the root.
    pub directory: String,
    pub previews: Vec<String>,
}

fn folder_cards(
    current_directory: &str,
    folders: Vec<FolderItem>,
    previews: impl Fn(&str) -> Vec<String>,
) -> Vec<FolderCard> {
    folders
        .into_iter()
        .map(|folder| FolderCard {
            previews: previews(&folder.path),
            directory: if current_directory.is_empty() {
                folder.name.clone()
            } else {
                format!("{current_directory}/{}", folder.name)
            },
            name: folder.name,
            path: folder.path,
        })
        .collect()
}

/// One folder of a file media browser (`public`, `src` or another root).
#[derive(Clone, Debug, PartialEq)]
pub struct FileMediaView {
    pub parent: Option<ParentCard>,
    pub folders: Vec<FolderCard>,
    pub files: Vec<FileEntry>,
    /// "No media files or directories here.", at the root only.
    pub empty: Option<&'static str>,
}

/// Up to four images inside a folder, at any depth, for its card.
pub fn directory_preview_images(directory: &str, files: &[FileEntry]) -> Vec<String> {
    let folder = normalize_directory(directory);
    files
        .iter()
        .filter(|file| {
            media_kind(&file.path) == MediaKind::Image && inside(&dirname(&file.path), &folder)
        })
        .map(|file| file.path.clone())
        .take(4)
        .collect()
}

pub fn file_media_view(
    root_directory: &str,
    current_directory: &str,
    directories: &[String],
    files: &[FileEntry],
) -> FileMediaView {
    let root = normalize_directory(root_directory);
    let current = if current_directory.is_empty() {
        root.clone()
    } else {
        format!("{root}/{current_directory}")
    };
    let folders = folder_cards(
        current_directory,
        folder_items_in(root_directory, current_directory, directories),
        |path| directory_preview_images(path, files),
    );
    let mut shown: Vec<FileEntry> = files
        .iter()
        .filter(|file| normalize_directory(&dirname(&file.path)) == normalize_directory(&current))
        .cloned()
        .collect();
    shown.sort_by(|a, b| locale_compare(&a.name, &b.name));
    let empty = (current_directory.is_empty() && folders.is_empty() && shown.is_empty())
        .then_some("No media files or directories here.");
    FileMediaView {
        parent: parent_card(&root, current_directory),
        folders,
        files: shown,
        empty,
    }
}

/// One folder of an image library browser.
#[derive(Clone, Debug, PartialEq)]
pub struct LibraryView {
    pub parent: Option<ParentCard>,
    pub folders: Vec<FolderCard>,
    pub assets: Vec<AssetCard>,
    /// "No image entries or directories here.", at the root only.
    pub empty: Option<&'static str>,
}

/// An entry's card.
#[derive(Clone, Debug, PartialEq)]
pub struct AssetCard {
    pub asset: ImageLibraryAsset,
    /// Only valid entries can be picked, selected, edited or dragged.
    pub valid: bool,
    /// The entry's filename.
    pub name: String,
    /// The image to preview, local or on a CDN.
    pub preview: Option<String>,
    /// The `alt` value, else the entry id.
    pub alt: String,
    /// What's wrong with an invalid entry, such as "missing-image".
    pub problems: Option<String>,
}

fn health_name(health: &ImageLibraryHealth) -> String {
    serde_json::to_value(health)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_default()
}

/// The filename shown for an entry.
pub fn asset_name(asset: &ImageLibraryAsset) -> String {
    asset
        .entry_id
        .rsplit('/')
        .next()
        .unwrap_or(&asset.entry_id)
        .to_string()
}

fn asset_card(asset: &ImageLibraryAsset) -> AssetCard {
    let valid = asset.health.contains(&ImageLibraryHealth::Valid);
    AssetCard {
        valid,
        name: asset_name(asset),
        preview: asset.image_path.clone().or_else(|| asset.image_url.clone()),
        alt: asset
            .metadata
            .get("alt")
            .and_then(Value::as_str)
            .map_or_else(|| asset.entry_id.clone(), str::to_string),
        problems: (!valid).then(|| {
            asset
                .health
                .iter()
                .map(health_name)
                .collect::<Vec<_>>()
                .join(", ")
        }),
        asset: asset.clone(),
    }
}

/// Up to four previews of entries inside a folder, at any depth.
pub fn library_directory_previews(directory: &str, assets: &[ImageLibraryAsset]) -> Vec<String> {
    let folder = normalize_directory(directory);
    assets
        .iter()
        .filter_map(|asset| {
            let preview = asset.image_path.as_ref().or(asset.image_url.as_ref())?;
            inside(
                &normalize_directory(&dirname(&asset.metadata_path)),
                &folder,
            )
            .then(|| preview.clone())
        })
        .take(4)
        .collect()
}

pub fn library_view(
    root_directory: &str,
    current_directory: &str,
    directories: &[String],
    assets: &[ImageLibraryAsset],
) -> LibraryView {
    let root = normalize_directory(root_directory);
    let items = image_library_items_in(root_directory, current_directory, directories, assets);
    let folders = folder_cards(current_directory, items.folders, |path| {
        library_directory_previews(path, assets)
    });
    let empty = (current_directory.is_empty() && folders.is_empty() && items.assets.is_empty())
        .then_some("No image entries or directories here.");
    LibraryView {
        parent: parent_card(&root, current_directory),
        folders,
        assets: items.assets.iter().map(asset_card).collect(),
        empty,
    }
}

/// What a click on a card does. The browsers offer picking, editing or
/// selecting depending on where they're shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CardModes {
    /// Every click selects.
    pub selection_mode: bool,
    /// Shift-click selects; the card shows a select control.
    pub inline_selection: bool,
    pub can_pick: bool,
    pub can_edit: bool,
    pub can_delete: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardAction {
    ToggleSelection,
    Pick,
    Edit,
    Nothing,
}

/// What clicking a file card does.
pub fn file_card_click(modes: CardModes, shift: bool) -> CardAction {
    if modes.selection_mode || (modes.inline_selection && shift) {
        return CardAction::ToggleSelection;
    }
    if modes.can_pick {
        CardAction::Pick
    } else if modes.can_edit {
        CardAction::Edit
    } else {
        CardAction::Nothing
    }
}

/// What clicking an entry card does. Invalid entries do nothing.
pub fn asset_card_click(modes: CardModes, valid: bool, shift: bool) -> CardAction {
    if !valid {
        return CardAction::Nothing;
    }
    if modes.selection_mode || (modes.inline_selection && shift) {
        CardAction::ToggleSelection
    } else if modes.can_pick {
        CardAction::Pick
    } else if modes.can_edit {
        CardAction::Edit
    } else {
        CardAction::Nothing
    }
}

/// Edit and delete buttons hide while selecting, and while Shift is held.
pub fn show_card_actions(modes: CardModes, shift_held: bool) -> bool {
    (modes.can_edit || modes.can_delete) && !modes.selection_mode && !shift_held
}

/// A file card's accessible name: "Choose hero.jpg", "Edit hero.jpg"...
pub fn file_card_label(modes: CardModes, name: &str) -> Option<String> {
    let action = if modes.selection_mode {
        "Select"
    } else if modes.can_pick {
        "Choose"
    } else if modes.can_edit {
        "Edit"
    } else if modes.can_delete {
        "Delete"
    } else {
        return None;
    };
    Some(format!("{action} {name}"))
}

/// Where a thumbnail comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThumbnailSource {
    /// Shown as is: a CDN image loads directly.
    Direct(String),
    /// Made by the native thumbnailer from a local file, falling back to
    /// `fallback` when it can't.
    Thumbnail {
        path: String,
        fallback: Option<String>,
    },
    /// The fallback, which may be nothing.
    Fallback(Option<String>),
}

/// `CachedImage`: CDN images load directly; the thumbnailer reads only local
/// files.
pub fn thumbnail_source(path: Option<&str>, fallback: Option<&str>) -> ThumbnailSource {
    match path.filter(|path| !path.is_empty()) {
        None => ThumbnailSource::Fallback(fallback.map(str::to_string)),
        Some(path) if is_remote_media_url(path) => ThumbnailSource::Direct(path.to_string()),
        Some(path) => ThumbnailSource::Thumbnail {
            path: path.to_string(),
            fallback: fallback.map(str::to_string),
        },
    }
}

/// What the password form for a CDN source says and asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredentialPurpose {
    Upload,
    Browse,
    /// Setting up the connection, for either.
    Connect,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CredentialForm {
    pub prompt: String,
    /// S3 needs an access key ID as well as its secret; Bunny only a password.
    pub needs_key_id: bool,
    pub secret_label: &'static str,
    pub submit_label: &'static str,
}

pub fn credential_form(source: &CdnSource, purpose: CredentialPurpose) -> CredentialForm {
    let needs_key_id = source.provider == CdnProvider::S3;
    let name = source.label.as_deref().unwrap_or(&source.name);
    let action = match purpose {
        CredentialPurpose::Upload => "upload images to",
        CredentialPurpose::Browse => "browse images on",
        CredentialPurpose::Connect => "use",
    };
    let ask = if source.provider == CdnProvider::Bunny {
        format!(
            "Enter the password for the {} storage zone to {action} {name}.",
            source.bucket
        )
    } else {
        format!(
            "Enter the access key for the {} bucket to {action} {name}.",
            source.bucket
        )
    };
    CredentialForm {
        prompt: format!("{ask} It's saved in this device's keychain."),
        needs_key_id,
        secret_label: if needs_key_id {
            "Secret access key"
        } else {
            "Storage zone password"
        },
        submit_label: match purpose {
            CredentialPurpose::Upload => "Save and continue",
            CredentialPurpose::Browse => "Save and browse",
            CredentialPurpose::Connect => "Save",
        },
    }
}

/// The credential to submit, or `None` until the form is filled in.
pub fn credential_from_form(
    source: &CdnSource,
    access_key_id: &str,
    secret: &str,
) -> Option<MediaCredential> {
    let needs_key_id = source.provider == CdnProvider::S3;
    let ready = !secret.trim().is_empty() && (!needs_key_id || !access_key_id.trim().is_empty());
    ready.then(|| MediaCredential {
        access_key_id: needs_key_id.then(|| access_key_id.trim().to_string()),
        secret: secret.trim().to_string(),
    })
}

/// Browsing images already on a CDN source.
#[derive(Clone, Debug, PartialEq)]
pub struct CdnObjectBrowser {
    pub source: CdnSource,
    /// The folder shown; never above the source's prefix.
    pub prefix: String,
    pub listing: Option<MediaListing>,
    pub error: Option<String>,
    pub needs_credential: bool,
    pub credential_error: Option<String>,
    /// The password form was dismissed.
    pub dismissed: bool,
}

/// A CDN folder card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CdnFolderCard {
    pub name: String,
    pub prefix: String,
}

/// A CDN image card, picked by its public URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CdnImageCard {
    pub name: String,
    pub url: String,
}

fn key_name(key: &str) -> String {
    key.rsplit('/').next().unwrap_or(key).to_string()
}

impl CdnObjectBrowser {
    pub fn new(source: CdnSource) -> Self {
        Self {
            prefix: source.prefix.clone().unwrap_or_default(),
            source,
            listing: None,
            error: None,
            needs_credential: false,
            credential_error: None,
            dismissed: false,
        }
    }

    fn root(&self) -> String {
        self.source.prefix.clone().unwrap_or_default()
    }

    /// Lists the folder shown, unless this device has no password for the
    /// source yet.
    pub fn load(&mut self, media: &dyn MediaIo) {
        self.listing = None;
        self.error = None;
        match media.credential_exists(&self.source) {
            Ok(false) => self.needs_credential = true,
            Ok(true) => {
                self.needs_credential = false;
                match media.list_objects(&self.source, &self.prefix) {
                    Ok(listing) => self.listing = Some(listing),
                    Err(error) => self.error = Some(error),
                }
            }
            Err(error) => self.error = Some(error),
        }
    }

    /// Answers the password form; `None` dismisses it.
    pub fn save_credential(&mut self, credential: Option<MediaCredential>, media: &dyn MediaIo) {
        let Some(credential) = credential else {
            self.dismissed = true;
            return;
        };
        self.credential_error = None;
        match media.save_credential(&self.source, &credential, &self.root()) {
            Ok(()) => self.load(media),
            Err(error) => self.credential_error = Some(error),
        }
    }

    pub fn open(&mut self, prefix: &str, media: &dyn MediaIo) {
        self.prefix = prefix.to_string();
        self.load(media);
    }

    /// The `..` card's target, below the root only.
    pub fn parent_prefix(&self) -> Option<String> {
        let root = self.root();
        (self.prefix != root).then(|| {
            let parent = parent(&self.prefix).to_string();
            if parent.len() >= root.len() {
                parent
            } else {
                root
            }
        })
    }

    pub fn folders(&self) -> Vec<CdnFolderCard> {
        self.listing
            .iter()
            .flat_map(|listing| &listing.directories)
            .map(|directory| CdnFolderCard {
                name: key_name(directory),
                prefix: directory.clone(),
            })
            .collect()
    }

    pub fn images(&self) -> Vec<CdnImageCard> {
        self.listing
            .iter()
            .flat_map(|listing| &listing.objects)
            .filter(|object| media_kind(&object.key) == MediaKind::Image)
            .map(|object| CdnImageCard {
                name: key_name(&object.key),
                url: cdn_object_url(&self.source.public_url, &object.key),
            })
            .collect()
    }

    /// What to say instead of a grid, if anything.
    pub fn message(&self) -> Option<String> {
        if self.needs_credential && self.dismissed {
            return Some(format!(
                "Images already on {} appear here once this device has its storage password.",
                self.source.label.as_deref().unwrap_or(&self.source.name)
            ));
        }
        if let Some(error) = &self.error {
            return Some(format!("Could not list CDN images: {error}"));
        }
        let listing = self.listing.as_ref()?;
        (self.prefix == self.root() && self.images().is_empty() && listing.directories.is_empty())
            .then(|| "No images on the CDN yet.".to_string())
    }
}

/// The images `ImagePicker` offers.
pub const IMAGE_PICKER_EXTENSIONS: [&str; 8] =
    ["png", "jpg", "jpeg", "gif", "webp", "svg", "avif", "ico"];

/// The images of a field's media folder. Once a CDN source's images are
/// uploaded its local folder may be gone, which lists as none.
pub fn image_picker_files(root: &str, media: &MediaEntry) -> Result<Vec<FileEntry>, String> {
    posto_backend::fs::list_dir_files_optional(
        format!("{root}/{}", media.input),
        IMAGE_PICKER_EXTENSIONS
            .iter()
            .map(|extension| extension.to_string())
            .collect(),
    )
    .map(Option::unwrap_or_default)
    .map_err(|error| format!("Could not read {}: {error}", media.input))
}

/// What a field stores when an image is picked; `None` disables the card.
pub fn image_picker_output(
    root: &str,
    media: &MediaEntry,
    file_path: &str,
    document_path: Option<&str>,
) -> Option<String> {
    media_output_path(root, media, file_path, document_path)
}

/// The image picker's title, and what it says without images.
pub fn image_picker_title(media: &MediaEntry) -> String {
    media
        .label
        .clone()
        .unwrap_or_else(|| "Choose image".to_string())
}

pub fn image_picker_empty(media: &MediaEntry, cdn_source: Option<&CdnSource>) -> Option<String> {
    cdn_source
        .is_none()
        .then(|| format!("No images in {}", media.input))
}

/// The library picker's title.
pub fn library_picker_title(library: &MediaLibrary) -> String {
    format!("Choose from {}", library.collection)
}

/// A file picked for a Markdown body, with the file it came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkdownMediaPick {
    pub output_path: String,
    /// The absolute source, for deriving a document-relative path at drop
    /// time.
    pub source_path: Option<String>,
    pub label: String,
    pub kind: MediaKind,
    pub alt: Option<String>,
}

impl MarkdownMediaPick {
    /// The pick posto-richtext inserts.
    pub fn to_media_pick(&self) -> MediaPick {
        MediaPick {
            output_path: self.output_path.clone(),
            label: self.label.clone(),
            kind: self.kind,
            alt: self.alt.clone(),
        }
    }
}

fn last_segment(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_string()
}

/// The media source a library's own folder implies.
pub fn default_library_media(library: &MediaLibrary) -> MediaEntry {
    let base = library.base.strip_prefix("./").unwrap_or(&library.base);
    let input = base.trim_matches('/').to_string();
    MediaEntry {
        name: format!("astro:{}", library.collection),
        output: format!("/{input}"),
        input,
        ..MediaEntry::default()
    }
}

/// What the rich text picker shows.
#[derive(Clone, Debug, PartialEq)]
pub enum RichTextPickerGrid {
    /// A library, limited to `subset` when the field's media folder is
    /// inside it, inserting paths as `media` writes them.
    Library {
        library: Box<MediaLibrary>,
        subset: String,
        media: MediaEntry,
        /// Where the picker and Open Media Library point.
        directory: String,
    },
    Source {
        media: MediaEntry,
    },
    Public,
}

/// The rich text picker's choices for one document.
#[derive(Clone, Debug)]
pub struct RichTextImagePicker {
    pub root: String,
    pub document_path: String,
    pub libraries: Vec<MediaLibrary>,
    /// The relative `src` media entry, when the site has one.
    pub source_media: Option<MediaEntry>,
    /// The field's media folder with its `{field}` templates filled.
    expanded_media: Option<MediaEntry>,
    /// The tab chosen.
    pub selected: String,
}

impl RichTextImagePicker {
    pub fn new(
        root: &str,
        document_path: &str,
        config: &PagesConfig,
        configured_media: Option<&MediaEntry>,
        template_values: &Map<String, Value>,
        importing: bool,
    ) -> Self {
        let libraries = config.media_libraries.clone().unwrap_or_default();
        let source_media = config
            .media
            .iter()
            .find(|media| media.relative == Some(true) && media.input == "src")
            .cloned();
        let expanded_media =
            configured_media.and_then(|media| expand_media_entry(media, template_values));
        let configured = expanded_media
            .as_ref()
            .and_then(|media| resolve_image_library_location(&libraries, &media.input))
            .map(|location| location.library.collection.clone());
        let first = libraries.first().map(|library| library.collection.clone());
        let selected = configured.unwrap_or_else(|| {
            if importing {
                first.unwrap_or_else(|| PUBLIC_MEDIA_TAB.to_string())
            } else if configured_media.is_some() {
                PUBLIC_MEDIA_TAB.to_string()
            } else {
                first.unwrap_or_else(|| {
                    if source_media.is_some() {
                        SOURCE_MEDIA_TAB.to_string()
                    } else {
                        PUBLIC_MEDIA_TAB.to_string()
                    }
                })
            }
        });
        Self {
            root: root.to_string(),
            document_path: document_path.to_string(),
            libraries,
            source_media,
            expanded_media,
            selected,
        }
    }

    pub fn tabs(&self) -> Vec<MediaTab> {
        media_library_tabs(&self.libraries, self.source_media.is_some())
    }

    pub fn select(&mut self, tab: &str) {
        self.selected = tab.to_string();
    }

    /// The tab shown as selected, which falls back to `public`.
    pub fn effective_selection(&self) -> String {
        if self
            .libraries
            .iter()
            .any(|library| library.collection == self.selected)
        {
            self.selected.clone()
        } else if self.selected == SOURCE_MEDIA_TAB && self.source_media.is_some() {
            SOURCE_MEDIA_TAB.to_string()
        } else {
            PUBLIC_MEDIA_TAB.to_string()
        }
    }

    pub fn grid(&self) -> RichTextPickerGrid {
        if let Some(library) = self
            .libraries
            .iter()
            .find(|library| library.collection == self.selected)
        {
            let configured = self.expanded_media.as_ref().and_then(|media| {
                let location = resolve_image_library_location(&self.libraries, &media.input)?;
                (location.library.collection == library.collection)
                    .then(|| (location.subset, media.clone()))
            });
            let (subset, media) =
                configured.unwrap_or_else(|| (String::new(), default_library_media(library)));
            let directory = if subset.is_empty() {
                format!("{}/{}", self.root, library.base)
            } else {
                format!("{}/{}/{subset}", self.root, library.base)
            };
            return RichTextPickerGrid::Library {
                library: Box::new(library.clone()),
                subset,
                media,
                directory,
            };
        }
        match &self.source_media {
            Some(media) if self.effective_selection() == SOURCE_MEDIA_TAB => {
                RichTextPickerGrid::Source {
                    media: media.clone(),
                }
            }
            _ => RichTextPickerGrid::Public,
        }
    }

    /// The entries a library grid offers: those inside its subset.
    pub fn library_assets(
        &self,
        library: &MediaLibrary,
        subset: &str,
        assets: &[ImageLibraryAsset],
    ) -> Vec<ImageLibraryAsset> {
        assets
            .iter()
            .filter(|asset| image_library_contains_asset(library, &self.root, asset, subset))
            .cloned()
            .collect()
    }

    /// Picking a library entry: a CDN image inserts its URL.
    pub fn pick_asset(
        &self,
        media: &MediaEntry,
        asset: &ImageLibraryAsset,
    ) -> Option<MarkdownMediaPick> {
        let output = asset.image_url.clone().or_else(|| {
            asset
                .image_path
                .as_ref()
                .and_then(|path| media_output_path(&self.root, media, path, None))
        })?;
        Some(MarkdownMediaPick {
            output_path: output,
            source_path: asset.image_path.clone(),
            label: asset
                .image_path
                .as_ref()
                .or(asset.image_url.as_ref())
                .map_or_else(|| asset.entry_id.clone(), |path| last_segment(path)),
            kind: MediaKind::Image,
            alt: asset
                .metadata
                .get("alt")
                .and_then(Value::as_str)
                .map(str::to_string),
        })
    }

    /// Picking an image just imported into `imported_library`, from the
    /// grid of `shown_library`.
    pub fn pick_imported(
        &self,
        shown_library: &MediaLibrary,
        shown_media: &MediaEntry,
        imported_library: &MediaLibrary,
        image_path: &str,
        metadata: &Map<String, Value>,
    ) -> Option<MarkdownMediaPick> {
        let media = if imported_library.collection == shown_library.collection {
            shown_media.clone()
        } else {
            default_library_media(imported_library)
        };
        Some(MarkdownMediaPick {
            output_path: media_output_path(&self.root, &media, image_path, None)?,
            source_path: Some(image_path.to_string()),
            label: last_segment(image_path),
            kind: MediaKind::Image,
            alt: metadata
                .get("alt")
                .and_then(Value::as_str)
                .map(str::to_string),
        })
    }

    /// Picking a file of `public`, linked from the site root.
    pub fn pick_public(&self, path: &str, name: &str) -> Option<MarkdownMediaPick> {
        Some(MarkdownMediaPick {
            output_path: public_media_output_path(&self.root, path)?,
            source_path: Some(path.to_string()),
            label: name.to_string(),
            kind: media_kind(path),
            alt: None,
        })
    }

    /// Picking an image of `src`, relative to the document.
    pub fn pick_source(
        &self,
        media: &MediaEntry,
        path: &str,
        name: &str,
    ) -> Option<MarkdownMediaPick> {
        Some(MarkdownMediaPick {
            output_path: media_output_path(&self.root, media, path, Some(&self.document_path))?,
            source_path: Some(path.to_string()),
            label: name.to_string(),
            kind: MediaKind::Image,
            alt: None,
        })
    }
}

/// What's being dragged, for media drop targets.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MediaDragSelection {
    pub media: Vec<MarkdownMediaPick>,
    /// The sidebar items dragged, or one per media pick.
    pub items: Vec<MediaDragItem>,
    /// Dragged from the media sidebar, which can move items between folders.
    pub from_sidebar: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaDragItem {
    pub id: String,
    /// `None` for a folder.
    pub kind: Option<MediaKind>,
}

impl MediaDragSelection {
    /// A drag of media picks from a body or browser.
    pub fn of_media(media: Vec<MarkdownMediaPick>) -> Self {
        Self {
            items: media
                .iter()
                .map(|pick| MediaDragItem {
                    id: pick.output_path.clone(),
                    kind: Some(pick.kind),
                })
                .collect(),
            media,
            from_sidebar: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaDropCategory {
    /// A media sidebar folder, which takes any items to move.
    SidebarItems,
    /// An image field, which takes one image.
    SingleImage,
    /// A rich text body, which takes any number of images.
    ImageList,
}

/// The item-count and item-kind rules shared by media drop targets.
pub fn accepts_media_drop(selection: &MediaDragSelection, category: MediaDropCategory) -> bool {
    if category == MediaDropCategory::SidebarItems {
        return selection.from_sidebar && !selection.items.is_empty();
    }
    let all_images = !selection.items.is_empty()
        && selection
            .items
            .iter()
            .all(|item| item.kind == Some(MediaKind::Image))
        && selection.media.len() == selection.items.len()
        && selection
            .media
            .iter()
            .all(|pick| pick.kind == MediaKind::Image);
    all_images && (category == MediaDropCategory::ImageList || selection.items.len() == 1)
}
