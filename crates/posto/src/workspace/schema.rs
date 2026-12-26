//! Opening the developer mode dialogs that change the site's schemas, and
//! reading the schemas again once one has saved.

use super::Workspace;
use crate::preferences::developer_mode;
use crate::schema::{
    CollectionOrderDialog, CollectionSettingsDialog, FieldTarget, OnSaved, RowsDialog,
    TemplateDialog,
};
use gpui_kit::{prelude::*, *};
use posto_core::{Collection, FileEntry, Label, PathSegment};
use posto_engine::editor_pane::filename_schema;
use posto_engine::field_templates::{field_schema, FILENAME};
use posto_engine::form_model::field_at;
use posto_engine::sidebar_tree::orderable_collections;
use std::rc::Rc;

impl Workspace {
    /// What the old app's `onPostoSaved` did: read the schemas again, which
    /// also lists the files again under their new labels and order.
    fn on_schemas_saved(&self, cx: &Context<Self>) -> OnSaved {
        let this = cx.weak_entity();
        Rc::new(move |path, _, cx| {
            this.update(cx, |this, cx| {
                if let Some(site) = &this.site {
                    site.update(cx, |site, cx| site.refresh([path], cx));
                }
            })
            .ok();
        })
    }

    /// The open file's collection and the site's root, when a dialog about
    /// it can open.
    fn open_collection(&self, cx: &App) -> Option<(String, Collection)> {
        let root = self.site.as_ref()?.read(cx).root();
        let entry = self.editor.read(cx).entry()?.clone();
        developer_mode(cx).then_some((root, entry))
    }

    pub(super) fn edit_template(
        &mut self,
        names: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((root, collection)) = self.open_collection(cx) else {
            return;
        };
        let this = cx.weak_entity();
        if names == [FILENAME] {
            let target = FieldTarget {
                root,
                collection: collection.name.clone(),
                names: names.to_vec(),
                label: "Filename".to_string(),
            };
            let schema = filename_schema(Some(&collection));
            let generate = move |template: String, window: &mut Window, cx: &mut App| {
                this.update(cx, |this, cx| {
                    this.regenerate_filename(&template, window, cx)
                })
                .ok();
            };
            let saved = self.on_schemas_saved(cx);
            return TemplateDialog::open(target, schema.as_ref(), saved, generate, window, cx);
        }
        let path = field_path(names);
        let target = field_target(root, &collection, names);
        let editor = self.editor.downgrade();
        let generate = move |template: String, _: &mut Window, cx: &mut App| {
            editor
                .update(cx, |editor, cx| {
                    editor.regenerate_field(&path, &template, cx)
                })
                .ok();
        };
        let schema = field_schema(&collection, names);
        let saved = self.on_schemas_saved(cx);
        TemplateDialog::open(target, schema, saved, generate, window, cx);
    }

    pub(super) fn edit_rows(
        &mut self,
        names: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((root, collection)) = self.open_collection(cx) else {
            return;
        };
        let target = field_target(root, &collection, names);
        let schema = field_schema(&collection, names);
        RowsDialog::open(target, schema, self.on_schemas_saved(cx), window, cx);
    }

    pub(super) fn collection_settings(
        &mut self,
        collection: &Collection,
        files: &[FileEntry],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(site) = self.site.as_ref().filter(|_| developer_mode(cx)) else {
            return;
        };
        let root = site.read(cx).root();
        let saved = self.on_schemas_saved(cx);
        CollectionSettingsDialog::open(root, collection.clone(), files.to_vec(), saved, window, cx);
    }

    pub(super) fn collection_order(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(site) = self.site.as_ref().filter(|_| developer_mode(cx)) else {
            return;
        };
        let site = site.read(cx);
        let collections = orderable_collections(Some(&site.data.schemas.config))
            .into_iter()
            .cloned()
            .collect();
        let root = site.root();
        let saved = self.on_schemas_saved(cx);
        CollectionOrderDialog::open(root, collections, saved, window, cx);
    }
}

/// A field's place in the form. Templates are only offered outside lists, so
/// every part is a key.
fn field_path(names: &[String]) -> Vec<PathSegment> {
    names.iter().cloned().map(PathSegment::Key).collect()
}

/// The dialogs name a field by its label, or by its name when it has none.
fn field_target(root: String, collection: &Collection, names: &[String]) -> FieldTarget {
    let field = field_at(&collection.fields, &field_path(names));
    let label = match field.and_then(|field| field.label.as_ref()) {
        Some(Label::Text(label)) => label.clone(),
        _ => names.last().cloned().unwrap_or_default(),
    };
    FieldTarget {
        root,
        collection: collection.name.clone(),
        names: names.to_vec(),
        label,
    }
}

#[cfg(test)]
mod tests {
    use super::{field_path, field_target};
    use posto_core::{Collection, Field, Label, PathSegment};

    fn field(name: &str, label: Option<Label>, fields: Option<Vec<Field>>) -> Field {
        let mut field: Field =
            serde_json::from_value(serde_json::json!({ "name": name, "type": "string" }))
                .expect("field");
        field.label = label;
        field.fields = fields;
        field
    }

    #[test]
    fn names_fields_by_label_then_name() {
        let collection = Collection {
            name: "posts".into(),
            fields: vec![
                field("title", Some(Label::Text("Post title".into())), None),
                field(
                    "seo",
                    None,
                    Some(vec![field("description", Some(Label::Hidden(false)), None)]),
                ),
            ],
            ..Collection::default()
        };
        let names =
            |names: &[&str]| -> Vec<String> { names.iter().map(ToString::to_string).collect() };
        let label = |path: &[&str]| field_target("/site".into(), &collection, &names(path)).label;
        assert_eq!(label(&["title"]), "Post title");
        assert_eq!(label(&["seo", "description"]), "description");
        assert_eq!(label(&["seo.description"]), "seo.description");
        assert_eq!(label(&["missing"]), "missing");
        assert_eq!(
            field_path(&names(&["seo", "description"])),
            vec![
                PathSegment::Key("seo".into()),
                PathSegment::Key("description".into())
            ]
        );
    }
}
