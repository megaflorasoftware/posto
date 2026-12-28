//! Importing images into a library: one chosen folder shared by every image,
//! and a draft (filename and values) per image the user pages through
//! (`hooks/useImageLibraryImport.ts`).

use super::image_library_metadata::image_library_metadata_fields;
use super::media_io::MediaIo;
use crate::form::{named_error, Unsaved};
use crate::form_model::field_at;
use posto_backend::fs::{ImageLibraryImportPlan, ImageLibraryImportResult};
use posto_backend::save::formatted;
use posto_backend::Backend;
use posto_core::project::entry_ids::{EntryFile, EntryIdSource};
use posto_core::project::media_library::{
    imported_metadata, matches_image_library_path, plan_media_import, uses_image_details,
    uses_placeholder, with_image_details, ImageDetails, MediaImportPlan, PlanMediaImportInput,
};
use posto_core::schema::validate::{field_label, validate_form};
use posto_core::schema::values::new_object;
use posto_core::{Field, MediaLibrary, MetadataExtension, PathSegment};
use serde_json::{Map, Value};

/// One image waiting to be imported.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageLibraryImportDraft {
    pub source_image_path: String,
    /// Without the extension, which always stays the source's.
    pub filename: String,
    pub metadata: Map<String, Value>,
    pub metadata_extension: Option<MetadataExtension>,
}

fn source_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or("")
}

fn source_stem(path: &str) -> String {
    let name = source_name(path);
    name.rfind('.')
        .map_or(name, |index| &name[..index])
        .to_string()
}

fn source_extension(path: &str) -> String {
    let name = source_name(path);
    name.rfind('.')
        .map_or(String::new(), |index| name[index + 1..].to_string())
}

/// The only format a library allows, else YAML when it's allowed.
pub fn default_metadata_extension(library: &MediaLibrary) -> Option<MetadataExtension> {
    match library.metadata_extensions.as_slice() {
        [only] => Some(*only),
        all if all.contains(&MetadataExtension::Yaml) => Some(MetadataExtension::Yaml),
        _ => None,
    }
}

/// A draft for an image, with the values any new entry starts with.
pub fn make_draft(source_image_path: &str, library: &MediaLibrary) -> ImageLibraryImportDraft {
    let entry = Field {
        fields: Some(image_library_metadata_fields(library)),
        ..Field::default()
    };
    ImageLibraryImportDraft {
        source_image_path: source_image_path.to_string(),
        filename: source_stem(source_image_path),
        metadata: new_object(&entry),
        metadata_extension: default_metadata_extension(library),
    }
}

/// What's wrong with a draft's values, each naming its field.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DraftProblems {
    /// The site's build would reject the entry until these are settled.
    pub blocking: Vec<String>,
    /// Values that can't be saved, which the entry does without.
    pub left_out: Vec<String>,
}

/// `unsaved` is what the draft's form holds but `draft` doesn't have.
pub fn draft_problems(
    library: &MediaLibrary,
    draft: &ImageLibraryImportDraft,
    unsaved: &[Unsaved],
) -> DraftProblems {
    // Any name does, as the image field isn't the user's.
    let metadata = imported_metadata(library, &draft.metadata, &draft.filename);
    let errors = validate_form(&library.fields, &metadata);
    let blocking = errors.iter().map(|(key, error)| {
        // Better what's wrong with the value typed than that there is none.
        if let Some(typed) = unsaved.iter().find(|typed| typed.key == key) {
            return named_error(&typed.label, &typed.error);
        }
        let path: Vec<PathSegment> = key
            .split('.')
            .map(|part| match part.parse::<usize>() {
                Ok(index) => index.into(),
                Err(_) => part.into(),
            })
            .collect();
        let field = field_at(&library.fields, &path);
        named_error(field.map_or(key, field_label), error)
    });
    let left_out = unsaved
        .iter()
        .filter(|typed| errors.get(&typed.key).is_none())
        .map(|typed| named_error(&typed.label, &typed.error));
    DraftProblems {
        blocking: blocking.collect(),
        left_out: left_out.collect(),
    }
}

/// Says each problem once, with the drafts that have it, by their names: those
/// of many images are usually the same.
pub fn shared_problems(problems: &[(&str, String)]) -> Vec<String> {
    let mut shared: Vec<(&str, Vec<&str>)> = Vec::new();
    for (name, problem) in problems {
        match shared.iter_mut().find(|(known, _)| known == problem) {
            Some((_, names)) => names.push(name),
            None => shared.push((problem, vec![name])),
        }
    }
    let said = |(problem, names): (&str, Vec<&str>)| match names[..] {
        [name] => format!("{name}: {problem}"),
        _ => format!("{problem} ({} images)", names.len()),
    };
    shared.into_iter().map(said).collect()
}

/// Reads the image's details when the library's schema takes values from it.
/// A file that can't be read leaves those fields to the schema's validation.
pub fn details_for(
    library: &MediaLibrary,
    path: &str,
    media: &dyn MediaIo,
) -> Option<ImageDetails> {
    if !uses_image_details(library) {
        return None;
    }
    let details = media.image_details(path).ok();
    let placeholder = if uses_placeholder(library) {
        media.placeholder(path).ok()
    } else {
        None
    };
    if details.is_none() && placeholder.is_none() {
        return None;
    }
    Some(ImageDetails {
        placeholder,
        ..details.unwrap_or_default()
    })
}

/// The importer's state.
#[derive(Clone, Debug)]
pub struct ImageLibraryImport {
    pub root: String,
    pub library: MediaLibrary,
    /// How the framework names the library's entries.
    pub entry_ids: &'static dyn EntryIdSource,
    /// The folder inside the library every image goes to.
    pub folder: String,
    pub drafts: Vec<ImageLibraryImportDraft>,
    /// The draft shown.
    pub index: usize,
    pub error: Option<String>,
}

impl ImageLibraryImport {
    /// Starts with the chosen images. Prefill each of them: run
    /// [`details_for`] off the UI thread and pass the result to
    /// [`Self::details_read`].
    pub fn new(
        root: &str,
        library: MediaLibrary,
        entry_ids: &'static dyn EntryIdSource,
        initial_sources: &[String],
        initial_folder: Option<&str>,
    ) -> Self {
        Self {
            root: root.to_string(),
            drafts: initial_sources
                .iter()
                .map(|path| make_draft(path, &library))
                .collect(),
            library,
            entry_ids,
            folder: initial_folder.unwrap_or_default().to_string(),
            index: 0,
            error: None,
        }
    }

    /// Shows the values a photo provides in the form, where editable ones can
    /// be adjusted before importing. Values the user already typed are kept.
    /// `library` is the one the details were read for.
    pub fn details_read(&mut self, path: &str, library: &MediaLibrary, details: &ImageDetails) {
        for draft in &mut self.drafts {
            if draft.source_image_path == path {
                draft.metadata = with_image_details(library, &draft.metadata, details);
            }
        }
    }

    /// Replaces the images. Returns the paths to prefill.
    pub fn set_sources(&mut self, paths: &[String]) -> Vec<String> {
        self.drafts = paths
            .iter()
            .map(|path| make_draft(path, &self.library))
            .collect();
        self.index = 0;
        self.error = None;
        paths.to_vec()
    }

    /// Imports into another library instead. Returns the paths to prefill.
    pub fn retarget(&mut self, library: MediaLibrary) -> Vec<String> {
        self.folder.clear();
        let paths: Vec<String> = self
            .drafts
            .iter()
            .map(|draft| draft.source_image_path.clone())
            .collect();
        self.library = library;
        self.set_sources(&paths)
    }

    pub fn update_draft(&mut self, at: usize, update: impl FnOnce(&mut ImageLibraryImportDraft)) {
        if let Some(draft) = self.drafts.get_mut(at) {
            update(draft);
        }
    }

    /// Where a draft would land and what it would write, checked against the
    /// library as it is now.
    pub fn plan(
        &self,
        draft: &ImageLibraryImportDraft,
        media: &dyn MediaIo,
    ) -> Result<MediaImportPlan, String> {
        let library_root = format!("{}/{}", self.root, self.library.base);
        // The backend creates a missing destination folder, and checks for
        // collisions again just before writing.
        let files =
            posto_backend::fs::list_dir_files(library_root.clone(), Vec::new()).unwrap_or_default();
        let prefix = if library_root.ends_with('/') {
            library_root.clone()
        } else {
            format!("{library_root}/")
        };
        let extensions: Vec<String> = self
            .library
            .metadata_extensions
            .iter()
            .filter_map(|extension| serde_json::to_value(extension).ok())
            .filter_map(|value| value.as_str().map(str::to_string))
            .collect();
        let existing_entry_ids = files
            .iter()
            .filter_map(|file| {
                let relative = file.path.get(prefix.len()..).unwrap_or_default();
                let extension = file.name.rsplit('.').next().unwrap_or("").to_lowercase();
                (extensions.contains(&extension)
                    && matches_image_library_path(&self.library, relative))
                .then(|| self.entry_ids.derive(&EntryFile::at(relative)))
            })
            .collect();
        // The form normally shows these values already; this covers an
        // import that starts before reading the image finished.
        let metadata = match details_for(&self.library, &draft.source_image_path, media) {
            Some(details) => with_image_details(&self.library, &draft.metadata, &details),
            None => draft.metadata.clone(),
        };
        plan_media_import(&PlanMediaImportInput {
            library: self.library.clone(),
            repository_root: self.root.clone(),
            source_image_path: draft.source_image_path.clone(),
            folder: Some(self.folder.clone()),
            filename: (!draft.filename.is_empty()).then(|| {
                format!(
                    "{}.{}",
                    draft.filename,
                    source_extension(&draft.source_image_path)
                )
            }),
            metadata: Some(metadata),
            metadata_extension: draft.metadata_extension,
            existing_paths: files.iter().map(|file| file.path.clone()).collect(),
            existing_entry_ids,
        })
        .map_err(|error| error.to_string())
    }

    /// Imports every draft in order. Each image re-reads the library first,
    /// so a name that collides with one imported moments earlier is caught.
    /// Drafts that landed are dropped, so a retry after a failure never
    /// writes one twice; the failed image is shown. Returns whether the whole
    /// batch imported.
    pub fn execute(
        &mut self,
        backend: &Backend,
        media: &dyn MediaIo,
        on_imported: &mut dyn FnMut(&ImageLibraryImportResult, &ImageLibraryImportDraft),
    ) -> bool {
        if self.drafts.is_empty() {
            self.error = Some("Choose an image to import.".to_string());
            return false;
        }
        self.error = None;
        let mut imported = 0;
        let mut result = Ok(());
        for draft in &self.drafts {
            let landed = self.plan(draft, media).and_then(|operation| {
                let metadata = formatted(
                    &operation.destination_metadata_path,
                    operation.serialized_metadata,
                );
                posto_backend::fs::import_image_library_asset(
                    backend,
                    ImageLibraryImportPlan {
                        library_root: operation.library_root,
                        source_image_path: operation.source_image_path,
                        destination_image_path: operation.destination_image_path,
                        destination_metadata_path: operation.destination_metadata_path,
                        serialized_metadata: metadata,
                        entry_id: operation.entry_id,
                    },
                )
            });
            match landed {
                Ok(landed) => {
                    on_imported(&landed, draft);
                    imported += 1;
                }
                Err(error) => {
                    result = Err(error);
                    break;
                }
            }
        }
        if imported > 0 {
            self.drafts.drain(..imported);
            self.index = 0;
        }
        match result {
            Ok(()) => true,
            Err(error) => {
                self.error = Some(error);
                false
            }
        }
    }
}
