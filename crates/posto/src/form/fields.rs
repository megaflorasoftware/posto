//! A form's fields: their labels, actions, errors and controls.

use super::controls::{Control as ControlState, Range, Slot};
use crate::site::{SiteEvent, SiteSession};
use crate::ui::Thumbnail;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::date_picker::DatePicker;
use gpui_kit::component::input::{Input, Textarea};
use gpui_kit::component::select::Select;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _,
};
use gpui_kit::{prelude::*, *};
use posto_core::{CdnSource, FileEntry, MediaEntry, MediaLibrary, PathSegment, ValuePath};
use posto_engine::form::{
    reference_listings, Control, DateGranularity, FieldAction, FieldRow, Form, FormChange,
    FormContext, ImageControl,
};
use std::collections::HashMap;
use std::rc::Rc;

pub enum FormEvent {
    Changed(FormChange),
    PickImage(ImageRequest),
    /// Developer mode: edit the template that fills this field.
    EditTemplate(String),
    /// Developer mode: set how many rows this field has.
    EditRows(String),
}

/// A field asking for an image from the site.
#[derive(Clone)]
pub struct ImageRequest {
    /// The form to give the image to, with [`FieldForm::set_image`].
    pub form: WeakEntity<FieldForm>,
    pub path: ValuePath,
    pub target: ImageTarget,
    /// Whether there is an image to remove.
    pub clearable: bool,
}

#[derive(Clone)]
pub enum ImageTarget {
    /// `source` is the storage picked images belong to, when they aren't
    /// local.
    Media {
        media: MediaEntry,
        source: Option<CdnSource>,
    },
    Library(MediaLibrary),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FormLayout {
    /// One field under another.
    Page,
    /// As many columns as fit, for the props on a component's card.
    Card,
}

/// How a field differs from others of its kind, for props edited as source.
#[derive(Clone, Default)]
pub struct Hint {
    pub placeholder: Option<String>,
    /// The text is a JavaScript expression.
    pub expression: bool,
    pub read_only: bool,
}

pub struct FieldForm {
    pub(super) site: Entity<SiteSession>,
    pub(super) form: Form,
    /// The form as it's drawn, worked out again after each change.
    rows: Rc<[FieldRow]>,
    layout: FormLayout,
    hints: HashMap<String, Hint>,
    pub(super) controls: HashMap<String, ControlState>,
    /// Last frame's controls, until this frame claims them.
    pub(super) previous: HashMap<String, ControlState>,
    /// The files in each collection that a reference can point to.
    pub(super) listings: HashMap<String, Vec<FileEntry>>,
    _listing: Task<()>,
    _site: Subscription,
}

impl EventEmitter<FormEvent> for FieldForm {}

impl FieldForm {
    pub fn new(
        site: Entity<SiteSession>,
        form: Form,
        layout: FormLayout,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.subscribe(&site, |this, _, event, cx| {
            if matches!(event, SiteEvent::Refreshed) {
                this.refresh(cx);
                this.list_references(cx);
            }
        });
        let mut this = Self {
            site,
            form,
            rows: Rc::new([]),
            layout,
            hints: HashMap::new(),
            controls: HashMap::new(),
            previous: HashMap::new(),
            listings: HashMap::new(),
            _listing: Task::ready(()),
            _site: subscription,
        };
        this.refresh(cx);
        this.list_references(cx);
        this
    }

    pub fn form(&self) -> &Form {
        &self.form
    }

    /// Changes the form because of something other than its own controls, and
    /// draws it again.
    pub fn update_form<T>(
        &mut self,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut Form) -> T,
    ) -> T {
        let result = update(&mut self.form);
        self.refresh(cx);
        result
    }

    /// Shows another form in this one's place. Fields they share keep their
    /// caret.
    pub fn replace_form(
        &mut self,
        form: Form,
        hints: HashMap<String, Hint>,
        cx: &mut Context<Self>,
    ) {
        self.form = form;
        self.hints = hints;
        self.refresh(cx);
        self.list_references(cx);
    }

    /// Makes one of the user's edits and tells the owner.
    pub(super) fn edit(
        &mut self,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Form) -> Option<FormChange>,
    ) {
        if let Some(change) = self.update_form(cx, edit) {
            cx.emit(FormEvent::Changed(change));
        }
    }

    /// Takes the image picked for a field, or removes it.
    pub fn set_image(&mut self, path: &ValuePath, image: Option<&str>, cx: &mut Context<Self>) {
        self.edit(cx, |form| form.set_image(path, image));
    }

    /// Whether there is anything to draw.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub(super) fn refresh(&mut self, cx: &mut Context<Self>) {
        let root = self.site.read(cx).root();
        let data = &self.site.read(cx).data;
        let context = FormContext {
            config: &data.schemas.config,
            root: &root,
            groups: &data.groups,
            entry_ids: data.adapter().capabilities().entry_ids,
            developer_mode: crate::preferences::developer_mode(cx),
            reference_files: &self.listings,
        };
        self.rows = self.form.rows(&context).into();
        cx.notify();
    }

    /// Reads the folders that reference fields choose from. The sidebar only
    /// knows text files, but a reference can point at any kind.
    fn list_references(&mut self, cx: &mut Context<Self>) {
        let site = self.site.read(cx);
        let config = &site.data.schemas.config;
        let listings = reference_listings(&self.form.fields(), config, &site.root());
        if listings.is_empty() {
            return;
        }
        let listed = cx.background_executor().spawn(async move {
            let files = listings.into_iter().map(|listing| {
                let files = listing.load();
                (listing.collection, files)
            });
            files.collect::<HashMap<_, _>>()
        });
        self._listing = cx.spawn(async move |this, cx| {
            let listings = listed.await;
            this.update(cx, |this, cx| {
                this.listings = listings;
                this.refresh(cx);
            })
            .ok();
        });
    }

    /// `id` names the field's controls for as long as it's in the form, even
    /// while the list around it changes.
    pub(super) fn row(
        &mut self,
        row: &FieldRow,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let control = self.control(row, &id, window, cx);
        let actions: Vec<_> = row
            .actions
            .iter()
            .map(|action| self.action(row, &id, action, cx))
            .collect();
        let wide = matches!(row.control, Control::List(_) | Control::Object { .. });
        let theme = cx.theme();
        v_flex()
            .gap_1()
            .map(|shell| match self.layout {
                FormLayout::Card if !wide && row.path.len() == 1 => shell.flex_1().min_w(px(180.)),
                _ => shell.w_full(),
            })
            .children(row.label.clone().map(|label| {
                h_flex()
                    .gap_1()
                    .min_h(px(18.))
                    .child(
                        h_flex()
                            .flex_1()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.muted_foreground)
                            .child(label)
                            .when(row.required, |label| {
                                label.child(div().pl_0p5().text_color(theme.danger).child("*"))
                            }),
                    )
                    .children(actions)
            }))
            .child(control)
            .children(row.description.clone().map(|description| {
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(description)
            }))
            .children(
                row.error
                    .clone()
                    .map(|error| div().text_xs().text_color(theme.danger).child(error)),
            )
            .into_any_element()
    }

    fn action(
        &self,
        row: &FieldRow,
        id: &str,
        action: &FieldAction,
        cx: &mut Context<Self>,
    ) -> Button {
        let button = |name: &str, icon: IconName, title: String| {
            Button::new(SharedString::from(format!("{name}-{id}")))
                .ghost()
                .xsmall()
                .icon(icon)
                .tooltip(title.clone())
                .accessibility_label(title)
        };
        match action {
            FieldAction::PickImage { media, cdn_source } => {
                let target = ImageTarget::Media {
                    media: media.clone(),
                    source: cdn_source.clone(),
                };
                let request = self.image_request(row, target, false, cx);
                Button::new(SharedString::from(format!("pick-{id}")))
                    .link()
                    .xsmall()
                    .label("Choose image")
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(FormEvent::PickImage(request.clone()));
                    }))
            }
            FieldAction::Template {
                field_name,
                has_template,
            } => {
                let title = if *has_template {
                    "Edit template"
                } else {
                    "Add template"
                };
                let field = field_name.clone();
                button("template", IconName::Braces, title.into())
                    .selected(*has_template)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(FormEvent::EditTemplate(field.clone()));
                    }))
            }
            FieldAction::Rows {
                field_name,
                customized,
            } => {
                let field = field_name.clone();
                button("rows", IconName::Rows3, "Set rows".into())
                    .selected(*customized)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(FormEvent::EditRows(field.clone()));
                    }))
            }
            FieldAction::CreateReference { collection, title } => {
                let path = row.path.clone();
                let collection = collection.clone();
                button("create", IconName::Plus, title.clone())
                    .disabled(collection.is_none())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(collection) = &collection {
                            this.create_reference(&path, collection, window, cx);
                        }
                    }))
            }
        }
    }

    fn control(
        &mut self,
        row: &FieldRow,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let slot = Slot {
            id,
            path: &row.path,
        };
        let label = SharedString::from(row.label.clone().unwrap_or_else(|| row.name.clone()));
        match &row.control {
            Control::Text {
                value,
                rows,
                disabled,
                regenerate,
            } => {
                let regenerate = regenerate
                    .clone()
                    .map(|template| self.regenerate_button(&label, slot, template, cx));
                if *rows > 1 {
                    let area = self.area(slot, value, Some(*rows), window, cx);
                    let area = Textarea::new(&area)
                        .small()
                        .aria_label(label)
                        .disabled(*disabled);
                    return h_flex()
                        .items_start()
                        .gap_1()
                        .child(div().flex_1().child(area))
                        .children(regenerate)
                        .into_any_element();
                }
                let hint = self.hints.get(&row.key).cloned().unwrap_or_default();
                let input = self.text(slot, value, hint.placeholder, window, cx);
                Input::new(&input)
                    .small()
                    .aria_label(label)
                    .disabled(*disabled || hint.read_only)
                    .when(hint.expression, |input| {
                        input.prefix(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .font_family(cx.theme().mono_font_family.clone())
                                .child("{}"),
                        )
                    })
                    .when_some(regenerate, |input, button| input.suffix(button))
                    .into_any_element()
            }
            Control::LongText { value } => {
                let area = self.area(slot, value, None, window, cx);
                Textarea::new(&area)
                    .small()
                    .aria_label(label)
                    .into_any_element()
            }
            Control::Number {
                text,
                min,
                max,
                disabled,
                ..
            } => {
                let range = Range {
                    min: *min,
                    max: *max,
                };
                let input = self.number(slot, text, range, window, cx);
                Input::new(&input)
                    .small()
                    .aria_label(label)
                    .disabled(*disabled)
                    .into_any_element()
            }
            Control::Date {
                value,
                granularity: DateGranularity::Text,
                disabled,
            } => {
                let input = self.text(slot, value, None, window, cx);
                Input::new(&input)
                    .small()
                    .aria_label(label)
                    .disabled(*disabled)
                    .into_any_element()
            }
            Control::Date {
                value,
                granularity,
                disabled,
            } => {
                let time = *granularity == DateGranularity::DateTime;
                let picker = self.date(slot, value, time, window, cx);
                DatePicker::new(&picker)
                    .small()
                    .cleanable(!row.required)
                    .disabled(*disabled)
                    .into_any_element()
            }
            Control::Boolean { checked } => {
                let path = row.path.clone();
                h_flex()
                    .child(
                        Switch::new(SharedString::from(format!("switch-{id}")))
                            .small()
                            .checked(*checked)
                            .on_click(cx.listener(move |this, on: &bool, _, cx| {
                                this.edit(cx, |form| form.set_bool(&path, *on));
                            })),
                    )
                    .into_any_element()
            }
            Control::Select {
                value,
                options,
                clearable,
            } => self.choices(slot, label, value, options, *clearable, None, window, cx),
            Control::Reference {
                value,
                options,
                clearable,
                placeholder,
            } => {
                let placeholder = placeholder.clone();
                self.choices(
                    slot,
                    label,
                    value,
                    options,
                    *clearable,
                    placeholder,
                    window,
                    cx,
                )
            }
            Control::Image(image) => self.image(row, id, image, cx),
            Control::ImageLibraryReference { value, library } => {
                let name = posto_engine::form_model::as_string(value.as_ref());
                let target = ImageTarget::Library(library.clone());
                let request = self.image_request(row, target, false, cx);
                Button::new(SharedString::from(format!("library-{id}")))
                    .outline()
                    .small()
                    .icon(IconName::Image)
                    .label(if name.is_empty() {
                        "Choose image".into()
                    } else {
                        name
                    })
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(FormEvent::PickImage(request.clone()));
                    }))
                    .into_any_element()
            }
            Control::Object { children } => {
                let children: Vec<_> = children
                    .iter()
                    .map(|row| self.row(row, format!("{id}.{}", row.name), window, cx))
                    .collect();
                // An item in a list already has a border.
                let item = matches!(row.path.last(), Some(PathSegment::Index(_)));
                v_flex()
                    .w_full()
                    .gap_2p5()
                    .when(!item, |group| {
                        group
                            .p_2p5()
                            .border_1()
                            .border_color(cx.theme().border)
                            .rounded(cx.theme().radius)
                    })
                    .children(children)
                    .into_any_element()
            }
            Control::List(list) => self.list(row, id, list, window, cx),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn choices(
        &mut self,
        slot: Slot,
        label: SharedString,
        value: &Option<String>,
        options: &[posto_engine::form_model::SelectValue],
        clearable: bool,
        placeholder: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = self.select(slot, value.as_deref(), options, window, cx);
        Select::new(&state)
            .small()
            .accessibility_label(label)
            .placeholder(placeholder.unwrap_or_default())
            .cleanable(clearable)
            .highlight_matches(true)
            .empty(|_, cx| {
                div()
                    .p_2()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("No matches")
            })
            .into_any_element()
    }

    fn regenerate_button(
        &self,
        label: &str,
        slot: Slot,
        template: String,
        cx: &mut Context<Self>,
    ) -> Button {
        let title = format!("Regenerate {label} from its template");
        let path = slot.path.clone();
        Button::new(SharedString::from(format!("regenerate-{}", slot.id)))
            .ghost()
            .xsmall()
            .icon(IconName::RefreshCw)
            .tooltip(title.clone())
            .accessibility_label(title)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.edit(cx, |form| form.regenerate(&path, &template));
            }))
    }

    fn image_request(
        &self,
        row: &FieldRow,
        target: ImageTarget,
        clearable: bool,
        cx: &mut Context<Self>,
    ) -> ImageRequest {
        ImageRequest {
            form: cx.weak_entity(),
            path: row.path.clone(),
            target,
            clearable,
        }
    }

    fn image(
        &self,
        row: &FieldRow,
        id: &str,
        image: &ImageControl,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let empty = image.value.is_empty();
        let request = image.media.clone().map(|media| {
            let target = ImageTarget::Media {
                media,
                source: image.cdn_source.clone(),
            };
            self.image_request(row, target, !empty, cx)
        });
        let group = SharedString::from(format!("image-{id}"));
        let theme = cx.theme();
        div()
            .id(group.clone())
            .group(group.clone())
            .role(Role::Button)
            .aria_label(if empty {
                "Choose image"
            } else {
                "Change image"
            })
            .focusable()
            .tab_index(0)
            .relative()
            .size(px(128.))
            .flex_none()
            .overflow_hidden()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .bg(theme.muted)
            .focus_visible(|image| image.border_color(theme.ring))
            .child(Thumbnail::new(image.preview_path.clone(), 320))
            .when_some(request, |image, request| {
                image
                    .cursor_pointer()
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(FormEvent::PickImage(request.clone()));
                    }))
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(black().opacity(0.45))
                            .text_color(white())
                            .invisible()
                            .group_hover(group, |cover| cover.visible())
                            .child(Icon::new(IconName::Pencil)),
                    )
            })
            .into_any_element()
    }
}

impl Render for FieldForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.previous = std::mem::take(&mut self.controls);
        let rows = self.rows.clone();
        let children: Vec<_> = rows
            .iter()
            .map(|row| self.row(row, row.key.clone(), window, cx))
            .collect();
        // What nothing claimed belonged to a field that's gone.
        self.previous.clear();
        match self.layout {
            FormLayout::Page => v_flex().w_full().gap_3().children(children),
            FormLayout::Card => h_flex()
                .w_full()
                .flex_wrap()
                .items_start()
                .gap_x_3()
                .gap_y_2()
                .children(children),
        }
    }
}
