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
use crate::file_actions::{find_data_entry, folder_on_disk};
use crate::file_groups::data_group;
use crate::form::FormContext;
use crate::form_model::{can_name_positional, reference_template, root_relative};
use crate::new_file::{build_filled_file, collection_format, NewFileSite};
use posto_backend::NativeIo;
use posto_core::project::adapter::ProjectAdapter;
use posto_core::project::data_document::is_positional;
use posto_core::schema::matching::{new_entry_folder, path_in_collection};
use posto_core::{Collection, Field, FileEntry, IdScheme};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// An entry made for a reference field.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedReference {
    /// What the field stores for it.
    pub value: String,
    /// What to tell the user about it.
    pub notices: Vec<String>,
}

impl From<String> for CreatedReference {
    fn from(value: String) -> Self {
        Self {
            value,
            notices: Vec::new(),
        }
    }
}

/// Creates the drafted entry and returns the value the reference field
/// stores for it. Blocks.
pub fn create_reference_entry(
    collection: &Collection,
    field: &Field,
    values: &Map<String, Value>,
    context: &FormContext,
    adapter: &dyn ProjectAdapter,
) -> Result<CreatedReference, String> {
    if let Some(data_file) = &collection.data_file {
        let template = field.options.value.as_ref();
        let template = template.filter(|_| field.options.id_scheme != Some(IdScheme::Framework));
        if is_positional(collection) && !can_name_positional(template) {
            let name = collection.label.as_ref().unwrap_or(&collection.name);
            return Err(format!("Entries of {name} have no ID to refer to."));
        }
        let path = format!("{}/{}", context.root, data_file.path);
        let created = create_data_document_entry(&path, collection, Some(values))?;
        let Some(template) = template else {
            return Ok(created.id.into());
        };
        // The same as the field offers for it.
        let source = posto_backend::fs::read_text_file(path)?;
        let group = data_group(context.root, collection, &source);
        let file = find_data_entry(group.as_slice(), &created);
        let file = file.ok_or("The new entry changed right away. Choose it from the list.")?;
        return Ok(reference_template(template, context.root, &file).into());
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
    Ok(CreatedReference {
        value: reference_value(collection, field, &created.path, values, context),
        notices: created.notices,
    })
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
    value_of_file(collection, field, &created, context)
}

/// The value a reference field stores for a file.
pub(crate) fn value_of_file(
    collection: &Collection,
    field: &Field,
    file: &FileEntry,
    context: &FormContext,
) -> String {
    match (field.options.id_scheme, context.entry_ids) {
        (Some(IdScheme::Framework), Some(ids)) => {
            let relative = path_in_collection(collection, context.root, &file.path);
            let slug = file
                .frontmatter
                .as_ref()
                .and_then(|frontmatter| frontmatter.get("slug"))
                .map(String::as_str);
            ids.derive(relative.unwrap_or(&file.path), slug)
        }
        _ => match &field.options.value {
            Some(template) => reference_template(template, context.root, file),
            None => root_relative(context.root, &file.path),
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
        assert_eq!(value.value, "src/content/authors/ada-lovelace.md");
        let written = std::fs::read_to_string(dir.path().join(&value.value)).expect("new entry");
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
        assert_eq!(again.value, "src/content/authors/ada-lovelace-2.md");
    }

    /// A place in a list is another entry's once the list changes.
    #[test]
    fn refers_to_a_data_entry_by_what_names_it() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().to_text();
        std::fs::write(dir.path().join("nav.yml"), "- name: Home\n").expect("data");
        let config: SiteConfig = serde_json::from_value(serde_json::json!({
            "content": [{
                "name": "nav", "path": "nav.yml", "fields": [{"name": "name", "type": "string"}],
                "dataFile": {"path": "nav.yml", "format": "yaml", "positional": true}
            }]
        }))
        .expect("config");
        let collection = &config.content[0];
        let field = |options: serde_json::Value| -> Field {
            let field =
                serde_json::json!({"name": "link", "type": "reference", "options": options});
            serde_json::from_value(field).expect("field")
        };
        let by_place = field(serde_json::json!({"collection": "nav"}));
        let by_name = field(serde_json::json!({"collection": "nav", "value": "{primary}"}));
        let values = serde_json::json!({"name": "About"});
        let values = values.as_object().expect("values");
        let groups = [data_group(&root, collection, "- name: Home\n").expect("group")];
        let context = FormContext {
            config: &config,
            root: &root,
            groups: &groups,
            entry_ids: None,
            developer_mode: false,
            choices: None,
        };
        let create =
            |field| create_reference_entry(collection, field, values, &context, &GENERIC_ADAPTER);
        assert!(create(&by_place).is_err());
        assert_eq!(create(&by_name), Ok("About".to_string().into()));
        let read = std::fs::read_to_string(dir.path().join("nav.yml")).expect("data");
        assert_eq!(read, "- name: Home\n- name: \"About\"\n");
        let options = |field| {
            let files = &groups[0].files;
            crate::form_model::reference_options(files, field, Some(collection), &root, None)
        };
        assert_eq!(options(&by_place), []);
        assert_eq!(options(&by_name)[0].value, "Home");
    }
}
