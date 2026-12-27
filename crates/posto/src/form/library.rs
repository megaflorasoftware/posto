//! A field that names an image in a library: the image, and its details from
//! the library, which are edited right here.

use super::fields::{FieldForm, FormEvent, FormLayout, ImageRequest, ImageTarget, MediaReference};
use crate::media::MediaIndex;
use crate::site::SiteSession;
use crate::ui::Thumbnail;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Sizable as _, WindowExt as _};
use gpui_kit::{prelude::*, *};
use posto_core::project::media_library::ImageLibraryAsset;
use posto_core::{MediaLibrary, ValuePath};
use posto_engine::form::Unsaved;
use serde_json::{Map, Value};

pub struct LibraryField {
    site: Entity<SiteSession>,
    owner: WeakEntity<FieldForm>,
    path: ValuePath,
    library: MediaLibrary,
    /// The entry's name.
    value: String,
    details: Option<Details>,
    /// Shows what the image is, and leaves its details to the library: they
    /// belong to every page that has the image.
    pub(super) compact: bool,
}

/// The chosen entry's own fields.
struct Details {
    /// The file they're from.
    path: String,
    /// What that file was last seen to say. The fields only give way when
    /// this changes, so an older read can't undo what's being typed.
    read: Map<String, Value>,
    fields: Entity<FieldForm>,
}

impl LibraryField {
    pub fn new(
        site: Entity<SiteSession>,
        owner: WeakEntity<FieldForm>,
        library: MediaLibrary,
        cx: &mut Context<Self>,
    ) -> Self {
        let index = site.read(cx).media.clone();
        cx.observe(&index, |_, _, cx| cx.notify()).detach();
        cx.on_release(|this, cx| {
            this.flush(cx);
            this.leave(cx);
        })
        .detach();
        Self {
            site,
            owner,
            path: ValuePath::default(),
            library,
            value: String::new(),
            details: None,
            compact: false,
        }
    }

    pub fn show(
        &mut self,
        path: &ValuePath,
        library: &MediaLibrary,
        value: String,
        cx: &mut Context<Self>,
    ) {
        if self.path != *path || self.library != *library || self.value != value {
            self.path = path.clone();
            self.library = library.clone();
            self.value = value;
            cx.notify();
        }
    }

    /// What was typed about the image but couldn't be saved, and its file.
    pub(super) fn unsaved(&self, cx: &App) -> Option<(String, Vec<Unsaved>)> {
        let details = self.details.as_ref()?;
        let unsaved = details.fields.read(cx).form().unsaved();
        Some((details.path.clone(), unsaved))
    }

    /// Saves the details now, before the field names another image.
    fn flush(&self, cx: &mut App) {
        let index = self.site.read(cx).media.clone();
        index.update(cx, |index, cx| index.save_entries(cx));
    }

    /// Puts the details away. Values that couldn't be saved are kept for when
    /// they're shown again; what's returned tells the user.
    fn leave(&mut self, cx: &mut App) -> Option<String> {
        let details = self.details.take()?;
        let form = details.fields.read(cx).form().clone();
        let index = self.site.read(cx).media.clone();
        index.update(cx, |index, _| index.leave(&form))
    }

    fn show_details(
        &mut self,
        asset: Option<&ImageLibraryAsset>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown = self.details.as_ref().map(|details| &details.path);
        if shown != asset.map(|asset| &asset.metadata_path) {
            if let Some(notice) = self.leave(cx) {
                // This is while the window is drawn.
                window.defer(cx, |window, cx| {
                    window.push_notification(Notification::warning(notice), cx)
                });
            }
        }
        let Some(asset) = asset else { return };
        if let Some(details) = &mut self.details {
            if details.path == asset.metadata_path {
                let index = self.site.read(cx).media.clone();
                let editing = index.read(cx).is_editing(&details.path);
                if details.read != asset.metadata && !editing {
                    details.read = asset.metadata.clone();
                    index.update(cx, |index, _| {
                        index.read_entry(&details.path, &asset.metadata)
                    });
                    details.fields.update(cx, |fields, cx| {
                        fields.update_form(cx, |form| form.set_values(asset.metadata.clone()))
                    });
                }
                return;
            }
        }
        let index = self.site.read(cx).media.clone();
        let form = index.update(cx, |index, _| {
            index.entry_form(&asset.metadata_path, &self.library, &asset.metadata)
        });
        let site = self.site.clone();
        let fields = cx.new(|cx| FieldForm::new(site, form, FormLayout::Page, cx).only_editable());
        cx.subscribe(&fields, |this, _, event, cx| match event {
            FormEvent::Changed(_) => this.edited(cx),
            FormEvent::PickImage(request) => {
                let request = request.clone();
                this.owner
                    .update(cx, |_, cx| cx.emit(FormEvent::PickImage(request)))
                    .ok();
            }
            FormEvent::OpenMedia(_) | FormEvent::EditTemplate(_) | FormEvent::EditRows(_) => {}
        })
        .detach();
        self.details = Some(Details {
            path: asset.metadata_path.clone(),
            read: asset.metadata.clone(),
            fields,
        });
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        let Some(details) = &self.details else { return };
        let values = details.fields.read(cx).form().draft_values();
        let path = details.path.clone();
        let index = self.site.read(cx).media.clone();
        index.update(cx, |index, cx| index.edit_entry(&path, values, cx));
    }

    fn choose(&mut self, cx: &mut Context<Self>) {
        self.flush(cx);
        let request = ImageRequest {
            form: self.owner.clone(),
            path: self.path.clone(),
            target: ImageTarget::Library(self.library.clone()),
            clearable: !self.value.is_empty(),
        };
        self.owner
            .update(cx, |_, cx| cx.emit(FormEvent::PickImage(Box::new(request))))
            .ok();
    }
}

impl LibraryField {
    fn render_compact(
        &mut self,
        asset: Option<ImageLibraryAsset>,
        missing: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let asset = asset.as_ref();
        let preview = asset.and_then(|asset| asset.image_path.clone().or(asset.image_url.clone()));
        let alt = asset.and_then(|asset| asset.metadata.get("alt")?.as_str().map(str::to_string));
        let collection = self.library.collection.clone();
        let (owner, path) = (self.owner.clone(), self.path.clone());
        let id = SharedString::from(format!("library-image-{}", self.value));
        let empty = self.value.is_empty();
        let thumbnail = Thumbnail::new(preview, 320).contain();
        let thumbnail = super::image::image_button(id, thumbnail, empty, cx)
            .w(px(112.))
            .h(px(72.))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| this.choose(cx)));
        let accepts = {
            let collection = collection.clone();
            move |drag: &crate::media::MediaDrag| {
                let entry = drag.entry.as_ref();
                entry.is_some_and(|(library, _)| *library == collection)
            }
        };
        let dropped = move |drag: &crate::media::MediaDrag, _: &mut Window, cx: &mut App| {
            if let Some((_, entry)) = &drag.entry {
                owner
                    .update(cx, |form, cx| form.set_image(&path, Some(entry), cx))
                    .ok();
            }
        };
        let thumbnail = super::image::takes_image(thumbnail, accepts, dropped, cx);
        let reference = MediaReference {
            library: collection,
            entry: self.value.clone(),
        };
        let muted = cx.theme().muted_foreground;
        let line = |text: SharedString| div().truncate().text_xs().text_color(muted).child(text);
        let status = match (missing, alt) {
            (true, _) => "This image is gone from the library.".into(),
            (_, Some(alt)) if !alt.is_empty() => alt.into(),
            _ if empty => "No image".into(),
            _ => "No alt text".into(),
        };
        div().w_full().flex().gap_3().child(thumbnail).child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .when(!empty, |words| {
                    let name = SharedString::from(self.value.clone());
                    words.child(div().truncate().text_sm().child(name))
                })
                .child(line(status))
                .child(
                    h_flex()
                        .gap_1()
                        .child(
                            Button::new("replace-image")
                                .outline()
                                .xsmall()
                                .label(if empty { "Choose…" } else { "Replace…" })
                                .on_click(cx.listener(|this, _, _, cx| this.choose(cx))),
                        )
                        .when(!empty && !missing, |actions| {
                            actions.child(
                                Button::new("edit-in-library")
                                    .ghost()
                                    .xsmall()
                                    .label("Edit in library")
                                    .tooltip("Its alt text is the same wherever the image is used")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let event = FormEvent::OpenMedia(reference.clone());
                                        this.owner.update(cx, |_, cx| cx.emit(event)).ok();
                                    })),
                            )
                        }),
                ),
        )
    }
}

impl Render for LibraryField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let index = self.site.read(cx).media.clone();
        let library = MediaIndex::library(&index, &self.library, cx);
        let asset = library
            .assets
            .iter()
            .find(|asset| asset.entry_id == self.value);
        // While the library is read again, what was found before stays.
        if !self.compact && (asset.is_some() || !library.loading) {
            self.show_details(asset, window, cx);
        }
        let missing = !self.value.is_empty() && !library.loading && asset.is_none();
        if self.compact {
            let asset = asset.cloned();
            return self.render_compact(asset, missing, cx);
        }
        let preview = asset.and_then(|asset| asset.image_path.clone().or(asset.image_url.clone()));
        let failure = self
            .details
            .as_ref()
            .and_then(|details| index.read(cx).entry_failure(&details.path).cloned());
        let (owner, path) = (self.owner.clone(), self.path.clone());
        let collection = self.library.collection.clone();
        let thumbnail = super::image::image_button(
            SharedString::from(format!("library-image-{}", self.value)),
            Thumbnail::new(preview, 320).contain(),
            self.value.is_empty(),
            cx,
        )
        .cursor_pointer()
        .on_click(cx.listener(|this, _, _, cx| this.choose(cx)));
        let thumbnail = super::image::takes_image(
            thumbnail,
            move |drag| {
                drag.entry
                    .as_ref()
                    .is_some_and(|(library, _)| *library == collection)
            },
            cx.listener(move |this, drag: &crate::media::MediaDrag, _, cx| {
                if let Some((_, entry)) = &drag.entry {
                    this.flush(cx);
                    owner
                        .update(cx, |form, cx| form.set_image(&path, Some(entry), cx))
                        .ok();
                }
            }),
            cx,
        );
        v_flex()
            .w_full()
            .gap_2()
            .children(library.error.as_ref().map(|error| {
                let message = format!("Could not read image library: {error}");
                Alert::warning("library-error", message).small()
            }))
            .when(missing, |field| {
                let message = "The selected image entry is missing.";
                field.child(Alert::warning("library-missing", message).small())
            })
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_3()
                    .child(thumbnail)
                    .children(self.details.as_ref().map(|details| {
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_2()
                            .children(failure.map(|error| {
                                let message = format!("Could not save image metadata: {error}");
                                Alert::error("library-save-error", message).small()
                            }))
                            .child(details.fields.clone())
                    })),
            )
    }
}
