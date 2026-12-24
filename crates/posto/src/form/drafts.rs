//! Creating the entry a reference points at, without leaving the form.

use super::fields::{FieldForm, FormEvent, FormLayout};
use crate::site::SiteSession;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
};
use gpui_kit::{prelude::*, *};
use posto_core::{ContentEntry, EntryType, Field, ValuePath};
use posto_engine::form::{Form, FormContext};
use posto_engine::form_model::field_at;
use posto_engine::reference_entry::create_reference_entry;
use serde_json::Value;
use std::collections::HashMap;

struct ReferenceDraft {
    site: Entity<SiteSession>,
    collection: ContentEntry,
    /// The field the new entry is for.
    field: Field,
    path: ValuePath,
    owner: WeakEntity<FieldForm>,
    fields: Entity<FieldForm>,
    saving: bool,
    error: Option<String>,
}

impl FieldForm {
    pub(super) fn create_reference(
        &mut self,
        path: &ValuePath,
        collection: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let fields = self.form.fields();
        let content = &self.site.read(cx).data.schemas.config.content;
        let collection = content
            .iter()
            .find(|entry| entry.kind == EntryType::Collection && entry.name == collection);
        let (Some(collection), Some(field)) = (collection.cloned(), field_at(&fields, path)) else {
            return;
        };
        let title = format!(
            "New {}",
            collection.label.as_ref().unwrap_or(&collection.name)
        );
        let form = Form::reference_draft(collection.clone(), &self.site.read(cx).root());
        let site = self.site.clone();
        let fields = cx.new(|cx| FieldForm::new(site.clone(), form, FormLayout::Page, cx));
        // Whoever picks images for this form also does it for the draft.
        cx.subscribe(&fields, |_, _, event, cx| {
            if let FormEvent::PickImage(request) = event {
                cx.emit(FormEvent::PickImage(request.clone()));
            }
        })
        .detach();
        let owner = cx.weak_entity();
        let draft = cx.new(|cx| {
            cx.observe(&fields, |_, _, cx| cx.notify()).detach();
            ReferenceDraft {
                site,
                collection,
                field: field.clone(),
                path: path.clone(),
                owner,
                fields,
                saving: false,
                error: None,
            }
        });
        window.open_dialog(cx, move |dialog, _, _| {
            dialog.title(title.clone()).w(px(560.)).child(draft.clone())
        });
    }
}

impl ReferenceDraft {
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form = self.fields.read(cx).form();
        if !form.is_valid() || self.saving {
            return;
        }
        self.saving = true;
        self.error = None;
        let values = form.draft_values();
        let site = self.site.read(cx);
        let (root, data) = (site.root(), site.data.clone());
        let (collection, field) = (self.collection.clone(), self.field.clone());
        // The new entry can go into the document that's open.
        let session = site.session.clone();
        let create = move |_| {
            let context = FormContext {
                config: &data.schemas.config,
                root: &root,
                groups: &data.groups,
                entry_ids: data.adapter().capabilities().entry_ids,
                developer_mode: false,
                reference_files: &HashMap::new(),
            };
            create_reference_entry(&collection, &field, &values, &context)
        };
        let created = session.update(cx, |session, cx| session.change_files(cx, create));
        cx.spawn_in(window, async move |this, cx| {
            let created = created
                .await
                .unwrap_or_else(|| Err("The window closed.".to_string()));
            this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match created {
                    Ok(value) => this.finish(value.into(), window, cx),
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn finish(&mut self, value: Value, window: &mut Window, cx: &mut Context<Self>) {
        self.site.update(cx, |site, cx| site.refresh([], cx));
        let (path, list) = (self.path.clone(), self.field.is_list());
        self.owner
            .update(cx, |owner, cx| {
                owner.edit(cx, |form| match list {
                    true => form.list_append_value(&path, value),
                    false => form.edit(&path, Some(value)),
                })
            })
            .ok();
        window.close_dialog(cx);
    }
}

impl Render for ReferenceDraft {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let valid = self.fields.read(cx).form().is_valid();
        let error = self.error.clone();
        v_flex()
            .gap_4()
            .children(error.map(|error| div().text_sm().text_color(cx.theme().danger).child(error)))
            .child(
                div()
                    .id("draft-fields")
                    .max_h(px(520.))
                    .overflow_y_scroll()
                    .child(self.fields.clone()),
            )
            .child(
                h_flex().justify_end().child(
                    Button::new("save-draft")
                        .primary()
                        .small()
                        .label("Save")
                        .disabled(!valid)
                        .loading(self.saving)
                        .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                ),
            )
    }
}
