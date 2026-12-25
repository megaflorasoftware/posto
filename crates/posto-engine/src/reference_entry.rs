//! Saving the entry a reference field's "Create" dialog drafted, and the
//! value the field then stores. Ported from `ReferenceEntryDraft` in
//! `FieldEditor.tsx`.
//!
//! ```ignore
//! let draft = Form::reference_draft(collection.clone(), root);
//! // ...the user fills it in through draft.rows() and its setters...
//! let value = create_reference_entry(&collection, &field, &draft.draft_values(), &context, adapter)?;
//! // Refresh the sidebar, then store the value in the form being edited:
//! let change = if field.is_list() { form.list_append_value(&path, value.into()) }
//!              else { form.edit(&path, Some(value.into())) };
//! ```

use crate::data_entries::create_data_document_entry;
use crate::file_actions::folder_on_disk;
use crate::form::FormContext;
use crate::form_model::{reference_template, root_relative};
use crate::new_file::{build_filled_file, collection_format, NewFileSite};
use posto_backend::NativeIo;
use posto_core::project::adapter::ProjectAdapter;
use posto_core::schema::matching::{new_entry_folder, path_in_collection};
use posto_core::{Collection, Field, FileEntry, FileGroup, IdScheme};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// Creates the drafted entry and returns the value the reference field
/// stores for it. Blocks.
pub fn create_reference_entry(
    collection: &Collection,
    field: &Field,
    values: &Map<String, Value>,
    context: &FormContext,
    adapter: &dyn ProjectAdapter,
) -> Result<String, String> {
    if let Some(data_file) = &collection.data_file {
        let group = context
            .groups
            .iter()
            .find(|group| group.data_collection.as_deref() == Some(collection.name.as_str()))
            .cloned()
            .unwrap_or_else(|| FileGroup {
                label: collection
                    .label
                    .clone()
                    .unwrap_or_else(|| collection.name.clone()),
                path: format!("{}/{}", context.root, data_file.path),
                data_collection: Some(collection.name.clone()),
                ..FileGroup::default()
            });
        return create_data_document_entry(&group, collection, Some(values));
    }
    let folder = new_entry_folder(collection)
        .ok_or("Posto doesn't know where this collection's files are.")?;
    let dir = format!("{}/{folder}", context.root);
    let dir = dir.trim_end_matches('/').to_string();
    let group = folder_on_disk(dir);
    let format = collection_format(context.root, collection, context.config);
    let site = NewFileSite {
        root: context.root,
        config: context.config,
        adapter,
        io: &NativeIo,
    };
    let created = build_filled_file(site, collection, &group, values, format)?;
    created.create()?;
    Ok(reference_value(
        collection,
        field,
        &created.path,
        values,
        context,
    ))
}

/// The value a reference field stores for a file just created at `path`
/// from `values`.
pub fn reference_value(
    collection: &Collection,
    field: &Field,
    path: &str,
    values: &Map<String, Value>,
    context: &FormContext,
) -> String {
    let frontmatter: BTreeMap<String, String> = values
        .iter()
        .filter_map(|(key, value)| match value {
            Value::String(_) | Value::Number(_) | Value::Bool(_) => {
                Some((key.clone(), posto_core::js::scalar_string(value)))
            }
            _ => None,
        })
        .collect();
    let title = ["title", "name"]
        .iter()
        .find_map(|key| values.get(*key).and_then(Value::as_str).map(str::to_string));
    let created = FileEntry {
        name: path.rsplit('/').next().unwrap_or(path).to_string(),
        path: path.to_string(),
        title,
        frontmatter: Some(frontmatter),
        ..FileEntry::default()
    };
    match (field.options.id_scheme, context.entry_ids) {
        (Some(IdScheme::Framework), Some(ids)) => {
            let relative = path_in_collection(collection, context.root, path);
            let slug = created
                .frontmatter
                .as_ref()
                .and_then(|frontmatter| frontmatter.get("slug"))
                .map(String::as_str);
            ids.derive(relative.unwrap_or(path), slug)
        }
        _ => match &field.options.value {
            Some(template) => reference_template(template, context.root, &created),
            None => root_relative(context.root, path),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::form::Form;
    use posto_backend::paths::PathExt as _;
    use posto_core::project::generic::GENERIC_ADAPTER;
    use posto_core::{PathSegment, SiteConfig};

    /// Ported from `reference-entry-creation.test.tsx`: the draft is named
    /// "Untitled", renamed, saved as a new file named from the collection's
    /// pattern, and the field stores the new entry.
    #[test]
    fn creates_and_selects_a_referenced_entry() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().to_text();
        std::fs::create_dir_all(dir.path().join("src/content/authors")).expect("authors dir");
        let config: SiteConfig = serde_json::from_value(serde_json::json!({
            "content": [{
                "name": "authors", "label": "Authors", "path": "src/content/authors", "filename": "{primary}.md",
                "fields": [{"name": "title", "label": "Name", "type": "string", "required": true}]
            }]
        }))
        .expect("config");
        let collection = config.content[0].clone();
        let field: Field = serde_json::from_value(serde_json::json!({
            "name": "author", "label": "Author", "type": "reference", "options": {"collection": "authors"}
        }))
        .expect("field");

        let mut draft = Form::reference_draft(collection.clone(), &root);
        let title = [PathSegment::Key("title".into())];
        assert_eq!(draft.value(&title), Some(Value::String("Untitled".into())));
        draft.set_text(&title, "Ada Lovelace").expect("editable");

        let context = FormContext {
            config: &config,
            root: &root,
            groups: &[],
            entry_ids: None,
            developer_mode: false,
            choices: None,
        };
        let value = create_reference_entry(
            &collection,
            &field,
            &draft.draft_values(),
            &context,
            &GENERIC_ADAPTER,
        )
        .expect("created");
        assert_eq!(value, "src/content/authors/ada-lovelace.md");
        let written = std::fs::read_to_string(dir.path().join(&value)).expect("new entry");
        assert!(written.contains("title: \"Ada Lovelace\""), "{written}");
        // A second entry with the same name doesn't overwrite the first.
        let again = create_reference_entry(
            &collection,
            &field,
            &draft.draft_values(),
            &context,
            &GENERIC_ADAPTER,
        )
        .expect("created");
        assert_eq!(again, "src/content/authors/ada-lovelace-2.md");
    }
}
