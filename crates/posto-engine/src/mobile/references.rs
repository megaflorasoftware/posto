//! What reference fields offer, and entries made from one.

use crate::collection_prefs::apply_collection_prefs;
use crate::form::FormContext;
use crate::form_model::{self, SelectValue};
use crate::reference_entry::{create_reference_entry, CreatedReference};
use posto_core::project::Project;
use posto_core::schema::matching::{collection_files, takes_entries};
use posto_core::{Collection, Field, FileEntry, FileGroup, SiteConfig};
use serde_json::{Map, Value};

/// The entries of `collection` that `field` can refer to, labeled and in the
/// sidebar's order. `files` are the listed ones that may be among them.
pub fn reference_options(
    root: String,
    project: Project,
    config: SiteConfig,
    collection: Collection,
    field: Field,
    files: Vec<FileEntry>,
) -> Vec<SelectValue> {
    let group = FileGroup {
        files,
        data_collection: (collection.data_file.as_ref()).map(|_| collection.name.clone()),
        ..FileGroup::default()
    };
    let files = collection_files(&collection, &root, std::slice::from_ref(&group));
    let files: Vec<FileEntry> = files.cloned().collect();
    let ids = project.entry_ids(&root, &config, &collection);
    form_model::reference_options(
        &apply_collection_prefs(&files, &collection),
        &field,
        &root,
        ids.filter(|_| collection.opaque_entry_ids != Some(true)),
    )
}

/// Makes the entry that `field` needs in `collection`, with the values the user
/// gave it.
pub fn create_referenced_entry(
    root: String,
    project: Project,
    config: SiteConfig,
    collection: String,
    field: Field,
    values: Map<String, Value>,
) -> Result<CreatedReference, String> {
    let entry = super::collection_named(&config, &collection)?;
    if entry.data_file.is_none() && !takes_entries(entry) {
        return Err(format!("{collection} takes no new files"));
    }
    let context = FormContext {
        config: &config,
        root: &root,
        groups: &[],
        project: &project,
        developer_mode: false,
        choices: None,
    };
    create_reference_entry(entry, &field, &values, &context)
}
