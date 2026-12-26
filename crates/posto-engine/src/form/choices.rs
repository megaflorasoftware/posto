//! What reference fields offer. A form is drawn again at every keystroke, and
//! a collection can have thousands of entries, so it's worked out once for
//! each state of the site.

use super::{reference_collection, FormContext};
use crate::collection_prefs::apply_collection_prefs;
use crate::form_model::{reference_options, SelectValue};
use posto_core::project::Project;
use posto_core::schema::matching::collection_files;
use posto_core::{Field, FileEntry, FileGroup, SiteConfig};
use std::sync::{Arc, Mutex, PoisonError};

/// The choices of the fields asked about so far. Good for as long as the
/// site's schemas and files stay the same.
#[derive(Default)]
pub struct ReferenceChoices(Mutex<Vec<(Field, Arc<Vec<SelectValue>>)>>);

/// Whether two fields offer the same.
fn alike(a: &Field, b: &Field) -> bool {
    let of = |field: &Field| {
        let options = &field.options;
        let texts = [&options.collection, &options.value, &options.label].map(Clone::clone);
        (texts, options.id_scheme)
    };
    of(a) == of(b)
}

impl ReferenceChoices {
    fn known(&self) -> Vec<(Field, Arc<Vec<SelectValue>>)> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn of(&self, field: &Field, context: &FormContext) -> Arc<Vec<SelectValue>> {
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, choices)) = known.iter().find(|(other, _)| alike(other, field)) {
            return choices.clone();
        }
        let choices = Arc::new(work_out(field, context));
        known.push((field.clone(), choices.clone()));
        choices
    }

    /// The choices of the same fields, now that the site has changed. What
    /// stayed the same is shared.
    pub fn refreshed(
        &self,
        config: &SiteConfig,
        root: &str,
        groups: &[FileGroup],
        project: &Project,
    ) -> Self {
        let context = FormContext {
            config,
            root,
            groups,
            project,
            developer_mode: false,
            choices: None,
        };
        let known = self.known().into_iter().map(|(field, before)| {
            let now = work_out(&field, &context);
            let now = if now == *before {
                before
            } else {
                Arc::new(now)
            };
            (field, now)
        });
        Self(Mutex::new(known.collect()))
    }
}

/// A field's collection's entries, labeled and in the order the sidebar has
/// them.
pub(super) fn reference_choices(field: &Field, context: &FormContext) -> Arc<Vec<SelectValue>> {
    match context.choices {
        Some(choices) => choices.of(field, context),
        None => Arc::new(work_out(field, context)),
    }
}

fn work_out(field: &Field, context: &FormContext) -> Vec<SelectValue> {
    let Some(collection) = reference_collection(context.config, field) else {
        return Vec::new();
    };
    let files: Vec<FileEntry> = collection_files(collection, context.root, context.groups)
        .cloned()
        .collect();
    reference_options(
        &apply_collection_prefs(&files, collection),
        field,
        context.root,
        (context.project).entry_ids(context.root, context.config, collection),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use posto_core::project::detect::ProjectType;
    use serde_json::json;

    fn groups(title: &str) -> Vec<FileGroup> {
        let path = "/site/authors".to_string();
        let file = FileEntry {
            name: "ada.md".into(),
            path: format!("{path}/ada.md"),
            title: Some(title.into()),
            ..FileEntry::default()
        };
        let files = vec![file];
        vec![FileGroup {
            path,
            files,
            ..FileGroup::default()
        }]
    }

    #[test]
    fn choices_are_worked_out_once_until_the_site_changes() {
        let config: SiteConfig = serde_json::from_value(json!({
            "content": [{ "name": "authors", "type": "collection", "path": "authors", "fields": [] }]
        }))
        .unwrap();
        let field = |name: &str| -> Field {
            let options = json!({ "collection": "authors" });
            let field = json!({ "name": name, "type": "reference", "options": options });
            serde_json::from_value(field).unwrap()
        };
        let choices = ReferenceChoices::default();
        let groups_before = groups("Ada");
        let context = FormContext {
            config: &config,
            root: "/site",
            groups: &groups_before,
            project: &ProjectType::Generic.into(),
            developer_mode: false,
            choices: Some(&choices),
        };
        let first = reference_choices(&field("author"), &context);
        assert_eq!(first[0].label, "Ada");
        let second = reference_choices(&field("editor"), &context);
        assert!(Arc::ptr_eq(&first, &second));

        let of = |choices: &ReferenceChoices| choices.known()[0].1.clone();
        let same = choices.refreshed(&config, "/site", &groups("Ada"), context.project);
        assert!(Arc::ptr_eq(&first, &of(&same)));
        let renamed = choices.refreshed(&config, "/site", &groups("Ada L."), context.project);
        assert_eq!(of(&renamed)[0].label, "Ada L.");
    }
}
