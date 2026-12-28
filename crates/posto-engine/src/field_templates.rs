//! The template and rows dialogs beside a field (and the filename): what
//! they start with, when they can save, and what they write to the
//! collection's `.posto/collections/<name>.json`. Ported from
//! `FieldTemplateActions.tsx`.
//!
//! ```ignore
//! let names = ["title".to_string()];
//! let mut draft = TemplateDraft::new(&names, field_schema(&collection, &names));
//! draft.template = "{fields.name}".into();
//! if draft.can_save() {
//!     let schema = draft.saved_schema();
//!     write_field_template(root, &collection.name, &names, Some(&schema))?; // blocks
//!     // Reload the schemas; then, for a controlled template, fill the field:
//!     if let Some(template) = draft.generate_after_save() { form.regenerate(&path, &template); }
//! }
//! ```

use crate::date_values::js_trim;
use posto_backend::save::{formatted, save_formatted, SaveOutcome};
use posto_core::posto::config::{
    posto_collection_path, update_posto_field_template_source, PostoFile, POSTO_INDEX_PATH,
};
use posto_core::schema::names::field_key;
use posto_core::{Collection, FieldTemplateSchema, TemplateEditBehavior};
use regex::Regex;
use std::sync::LazyLock;

/// The two edit behaviors, as the dialog lists them.
pub const BEHAVIORS: [(TemplateEditBehavior, &str, &str); 2] = [
    (
        TemplateEditBehavior::Controlled,
        "Controlled",
        "Read-only and controlled only by its dependencies.",
    ),
    (
        TemplateEditBehavior::Manual,
        "Manual",
        "Updated only when you use the refresh button.",
    ),
];

/// What the dialogs call the name of an entry's file, which isn't a field.
pub const FILENAME: &str = "filename";

fn is_filename(names: &[String]) -> bool {
    matches!(names, [name] if name == FILENAME)
}

/// A field's template schema in a collection. A field is known by the names of
/// the objects it's in and its own.
pub fn field_schema<'a>(
    collection: &'a Collection,
    names: &[String],
) -> Option<&'a FieldTemplateSchema> {
    let key = field_key(names);
    let mut schemas = collection.field_schemas.iter().flatten();
    schemas
        .find(|(known, _)| *known == key)
        .map(|(_, schema)| schema)
}

/// The collection's `.posto` settings file.
pub fn collection_settings_path(root: &str, collection: &str) -> String {
    format!("{root}/{}", posto_collection_path(collection))
}

/// The template dialog's state.
#[derive(Clone, Debug, PartialEq)]
pub struct TemplateDraft {
    pub names: Vec<String>,
    pub template: String,
    pub edit_behavior: TemplateEditBehavior,
    existing: Option<FieldTemplateSchema>,
}

impl TemplateDraft {
    /// Starts from the field's schema. A new filename template is
    /// controlled; other new templates are manual.
    pub fn new(names: &[String], existing: Option<&FieldTemplateSchema>) -> Self {
        let default = if is_filename(names) {
            TemplateEditBehavior::Controlled
        } else {
            TemplateEditBehavior::Manual
        };
        Self {
            names: names.to_vec(),
            template: existing
                .and_then(|schema| schema.template.clone())
                .unwrap_or_default(),
            edit_behavior: existing.map_or(default, |schema| schema.edit_behavior),
            existing: existing.cloned(),
        }
    }

    /// The dialog title, from the field's label.
    pub fn title(label: &str) -> String {
        format!("{label} template")
    }

    /// Filename templates must name an extension.
    pub fn missing_filename_extension(&self) -> bool {
        static EXTENSION: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(?i)\.[a-z0-9]+$").expect("extension"));
        let trimmed = js_trim(&self.template);
        is_filename(&self.names) && !trimmed.is_empty() && !EXTENSION.is_match(trimmed)
    }

    /// The template field's error, if any.
    pub fn error(&self) -> Option<&'static str> {
        self.missing_filename_extension()
            .then_some("Filename templates must end with an extension, such as .mdx.")
    }

    pub fn can_save(&self) -> bool {
        !js_trim(&self.template).is_empty() && !self.missing_filename_extension()
    }

    /// "Remove template" shows while the field has one.
    pub fn can_remove(&self) -> bool {
        self.existing
            .as_ref()
            .and_then(|schema| schema.template.as_deref())
            .is_some_and(|template| !template.is_empty())
    }

    /// What "Save template" writes.
    pub fn saved_schema(&self) -> FieldTemplateSchema {
        FieldTemplateSchema {
            template: Some(js_trim(&self.template).to_string()),
            edit_behavior: self.edit_behavior,
            rows: self.existing.as_ref().and_then(|schema| schema.rows),
        }
    }

    /// What "Remove template" writes: the behavior (and rows) stay for the
    /// filename and for fields with custom rows; otherwise the entry goes.
    pub fn removed_schema(&self) -> Option<FieldTemplateSchema> {
        let rows = self.existing.as_ref().and_then(|schema| schema.rows);
        (is_filename(&self.names) || rows.is_some()).then_some(FieldTemplateSchema {
            template: None,
            edit_behavior: self.edit_behavior,
            rows,
        })
    }

    /// After saving: a controlled template fills the field at once.
    pub fn generate_after_save(&self) -> Option<String> {
        let schema = self.saved_schema();
        (schema.edit_behavior == TemplateEditBehavior::Controlled)
            .then_some(schema.template)
            .flatten()
            .filter(|template| !template.is_empty())
    }
}

/// The rows a number input means: at least one, whole.
pub fn clamp_rows(value: f64) -> u32 {
    if value.is_nan() {
        return 1;
    }
    value.floor().clamp(1.0, u32::MAX as f64) as u32
}

/// What the rows dialog writes: the template and behavior kept (manual when
/// there was none) with the new row count.
pub fn rows_schema(existing: Option<&FieldTemplateSchema>, rows: u32) -> FieldTemplateSchema {
    FieldTemplateSchema {
        template: existing
            .and_then(|schema| schema.template.clone())
            .filter(|template| !template.is_empty()),
        edit_behavior: existing.map_or(TemplateEditBehavior::Manual, |schema| schema.edit_behavior),
        rows: Some(rows),
    }
}

/// Rewrites a collection's file in `.posto/`, or the index, from what's in it
/// now, or makes it. One that `update` can't give back whole is left alone.
/// Blocks.
pub(crate) fn update_settings_file(
    root: &str,
    collection: Option<&str>,
    update: impl FnOnce(&PostoFile) -> Result<String, String>,
) -> Result<(), String> {
    let read = |path: &str| posto_backend::fs::read_text_file_optional(format!("{root}/{path}"));
    let index = read(POSTO_INDEX_PATH)?;
    let (path, source) = match collection {
        Some(name) => {
            let path = posto_collection_path(name);
            let source = read(&path)?;
            (path, source)
        }
        None => (POSTO_INDEX_PATH.to_string(), index.clone()),
    };
    let content = update(&match collection {
        Some(name) => PostoFile::collection(name, source.as_deref(), index.as_deref()),
        None => PostoFile::index(source.as_deref()),
    })?;
    let full_path = format!("{root}/{path}");
    let Some(source) = source else {
        let content = formatted(&full_path, content);
        return posto_backend::fs::create_text_file(full_path, content);
    };
    match save_formatted(&full_path, &source.into(), &content)? {
        SaveOutcome::Conflict { .. } => Err(format!("{path} changed in the meantime. Try again.")),
        _ => Ok(()),
    }
}

/// Writes one field's template schema (`None` removes it) into the
/// collection's settings file, keeping everything else in it. Blocks.
pub fn write_field_template(
    root: &str,
    collection: &str,
    names: &[String],
    schema: Option<&FieldTemplateSchema>,
) -> Result<(), String> {
    update_settings_file(root, Some(collection), |file| {
        update_posto_field_template_source(file, names, schema)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use posto_backend::paths::PathExt as _;
    use posto_core::posto::config::POSTO_COLLECTIONS_DIR;

    fn named(name: &str) -> [String; 1] {
        [name.to_string()]
    }

    fn schema(
        template: Option<&str>,
        behavior: TemplateEditBehavior,
        rows: Option<u32>,
    ) -> FieldTemplateSchema {
        FieldTemplateSchema {
            template: template.map(str::to_string),
            edit_behavior: behavior,
            rows,
        }
    }

    #[test]
    fn a_settings_file_with_a_mistake_is_left_alone() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().to_text();
        let path = collection_settings_path(&root, "posts");
        std::fs::create_dir_all(dir.path().join(POSTO_COLLECTIONS_DIR)).expect("folder");
        for broken in [
            &b"{ \"displayName\": \"Posts\", }"[..],
            b"{\"a\": \"Caf\xe9\"}",
        ] {
            std::fs::write(&path, broken).expect("settings");
            let written = write_field_template(&root, "posts", &named("title"), None);
            assert!(written.is_err());
            assert_eq!(std::fs::read(&path).expect("settings"), broken);
        }
    }

    /// The index has the version of all of `.posto/`, also for a file that isn't
    /// there yet.
    #[test]
    fn a_newer_index_keeps_every_file_as_it_is() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().to_text();
        std::fs::create_dir_all(dir.path().join(POSTO_COLLECTIONS_DIR)).expect("folder");
        std::fs::write(dir.path().join(POSTO_INDEX_PATH), r#"{"version":99}"#).expect("index");
        let posts = collection_settings_path(&root, "posts");
        std::fs::write(&posts, "{}").expect("settings");
        for name in ["posts", "fresh"] {
            let written = write_field_template(&root, name, &named("title"), None);
            assert!(written.expect_err("refused").contains("Update Posto"));
        }
        assert_eq!(std::fs::read_to_string(&posts).expect("settings"), "{}");
        let fresh = collection_settings_path(&root, "fresh");
        assert!(!std::path::Path::new(&fresh).exists());
    }

    #[test]
    fn new_templates_default_by_field() {
        assert_eq!(
            TemplateDraft::new(&named("filename"), None).edit_behavior,
            TemplateEditBehavior::Controlled
        );
        assert_eq!(
            TemplateDraft::new(&named("title"), None).edit_behavior,
            TemplateEditBehavior::Manual
        );
    }

    #[test]
    fn filename_templates_need_an_extension() {
        let mut draft = TemplateDraft::new(&named("filename"), None);
        draft.template = " {fields.title|slug} ".into();
        assert!(draft.missing_filename_extension());
        assert!(!draft.can_save());
        draft.template = "{fields.title|slug}.mdx ".into();
        assert!(draft.can_save());
        assert_eq!(
            draft.saved_schema().template.as_deref(),
            Some("{fields.title|slug}.mdx")
        );
    }

    #[test]
    fn removing_keeps_rows_and_filename_behavior() {
        let existing = schema(Some("{x}"), TemplateEditBehavior::Manual, Some(3));
        let draft = TemplateDraft::new(&named("summary"), Some(&existing));
        assert!(draft.can_remove());
        assert_eq!(
            draft.removed_schema(),
            Some(schema(None, TemplateEditBehavior::Manual, Some(3)))
        );
        let plain = TemplateDraft::new(
            &named("summary"),
            Some(&schema(Some("{x}"), TemplateEditBehavior::Manual, None)),
        );
        assert_eq!(plain.removed_schema(), None);
        let filename = TemplateDraft::new(
            &named("filename"),
            Some(&schema(
                Some("{x}.md"),
                TemplateEditBehavior::Controlled,
                None,
            )),
        );
        assert_eq!(
            filename.removed_schema(),
            Some(schema(None, TemplateEditBehavior::Controlled, None))
        );
    }

    #[test]
    fn rows_keep_the_template() {
        let existing = schema(Some("{x}"), TemplateEditBehavior::Controlled, None);
        assert_eq!(
            rows_schema(Some(&existing), 4),
            schema(Some("{x}"), TemplateEditBehavior::Controlled, Some(4))
        );
        assert_eq!(
            rows_schema(None, 2),
            schema(None, TemplateEditBehavior::Manual, Some(2))
        );
        assert_eq!(clamp_rows(0.5), 1);
        assert_eq!(clamp_rows(3.7), 3);
    }

    #[test]
    fn writes_into_the_collection_settings_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().to_text();
        let path = collection_settings_path(&root, "posts");
        std::fs::create_dir_all(dir.path().join(".posto/collections")).expect("settings dir");
        std::fs::write(&path, "{\n  \"displayName\": \"Writing\"\n}\n").expect("settings");
        let saved = schema(
            Some("{fields.title}"),
            TemplateEditBehavior::Controlled,
            None,
        );
        write_field_template(&root, "posts", &named("summary"), Some(&saved)).expect("written");
        let written = std::fs::read_to_string(&path).expect("settings");
        assert!(
            written.contains("\"displayName\": \"Writing\""),
            "{written}"
        );
        assert!(written.contains("\"summary\""), "{written}");
        write_field_template(&root, "fresh", &named("filename"), None).expect("created");
        assert!(std::path::Path::new(&collection_settings_path(&root, "fresh")).exists());
    }
}
