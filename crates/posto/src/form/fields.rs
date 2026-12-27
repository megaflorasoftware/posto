//! A form's fields: their labels, actions, errors and controls.

use super::controls::{Control as ControlState, Range, Slot};
use super::image::{image_button, takes_image};
use super::number::number_field;
use crate::media::MediaDrag;
use crate::site::{SiteEvent, SiteSession};
use crate::spelling;
use crate::theme::{ActiveColors as _, Token};
use crate::ui::{ThemedField as _, Thumbnail};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState, Textarea};
use gpui_kit::component::select::Select;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _,
};
use gpui_kit::{prelude::*, *};
use posto_core::media::paths::media_output_path;
use posto_core::{CdnSource, MediaEntry, MediaLibrary, PathSegment, ValuePath};
use posto_engine::form::{
    first_unsaved, Control, DateGranularity, FieldAction, FieldRow, Form, FormChange, FormContext,
    ImageControl, Unsaved,
};
use posto_engine::media::files::page_media;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

actions!(posto, [NextSuggestion, PreviousSuggestion]);

/// A field whose suggestions are shown.
const SUGGESTIONS: &str = "Suggestions";

pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", NextSuggestion, Some(SUGGESTIONS)),
        KeyBinding::new("shift-tab", PreviousSuggestion, Some(SUGGESTIONS)),
    ]);
}

pub enum FormEvent {
    Changed(FormChange),
    PickImage(Box<ImageRequest>),
    /// Show an image where it is in its library.
    OpenMedia(MediaReference),
    /// Developer mode: edit the template that fills this field.
    EditTemplate(Vec<String>),
    /// Developer mode: set how many rows this field has.
    EditRows(Vec<String>),
}

/// An image of a library, as fields refer to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaReference {
    /// The library's collection.
    pub library: String,
    /// The image's entry in it.
    pub entry: String,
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
    /// Names and values, for the props on a component.
    Card,
}

/// How a field differs from others of its kind, for props edited as source.
#[derive(Clone, Default)]
pub struct Hint {
    pub placeholder: Option<String>,
    /// The text is a JavaScript expression.
    pub expression: bool,
    pub read_only: bool,
    /// The component needs it, though the form has no control of its own for
    /// its type and so doesn't check it.
    pub required: bool,
}

pub struct FieldForm {
    pub(super) site: Entity<SiteSession>,
    pub(super) form: Form,
    /// The form as it's drawn, worked out again after each change.
    rows: Rc<[FieldRow]>,
    layout: FormLayout,
    hints: HashMap<String, Hint>,
    /// Leave out the fields that Posto fills in itself.
    only_editable: bool,
    /// Whether images can be shown in their library from here.
    opens_media: bool,
    /// A field to scroll to once it's drawn, by its key, and what scrolls.
    showing: Option<(String, ScrollHandle)>,
    pub(super) controls: HashMap<String, ControlState>,
    /// Last frame's controls, until this frame claims them.
    pub(super) previous: HashMap<String, ControlState>,
    /// The props a component is given, for [`FormLayout::Card`].
    given: HashSet<String>,
    /// Optional props shown though they're empty, in [`FormLayout::Card`].
    revealed: HashSet<String>,
    _site: Subscription,
}

/// Where Tab stops at a field with suggestions.
struct SuggestionStops {
    /// All of it.
    group: FocusHandle,
    buttons: Vec<FocusHandle>,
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
            }
        });
        // Developer mode adds controls to some rows.
        cx.observe_global::<crate::preferences::Preferences>(|this, cx| this.refresh(cx))
            .detach();
        let mut this = Self {
            site,
            form,
            rows: Rc::new([]),
            layout,
            hints: HashMap::new(),
            only_editable: false,
            opens_media: false,
            showing: None,
            controls: HashMap::new(),
            previous: HashMap::new(),
            given: HashSet::new(),
            revealed: HashSet::new(),
            _site: subscription,
        };
        this.refresh(cx);
        this
    }

    /// Shows only the fields the user can change.
    pub fn only_editable(mut self) -> Self {
        self.only_editable = true;
        self
    }

    /// Offers to show images in their library, with [`FormEvent::OpenMedia`].
    pub fn opens_media(mut self) -> Self {
        self.opens_media = true;
        self
    }

    pub fn form(&self) -> &Form {
        &self.form
    }

    pub fn set_given(&mut self, given: HashSet<String>) {
        self.given = given;
    }

    /// Whether a component has this prop, whatever a control shows without it.
    pub fn is_given(&self, name: &str) -> bool {
        self.given.contains(name)
    }

    pub fn rows(&self) -> Rc<[FieldRow]> {
        self.rows.clone()
    }

    /// Whether it's a list of names and values.
    pub(super) fn is_property_list(&self) -> bool {
        self.layout == FormLayout::Card
    }

    /// The values here that couldn't be saved, by file: this form's, called
    /// `name`, and those of the library images its fields show.
    pub fn unsaved(&self, name: &str, cx: &App) -> Vec<(String, Vec<Unsaved>)> {
        let mut files = vec![(name.to_string(), self.form.unsaved())];
        files.extend(self.unsaved_details(cx));
        files
    }

    /// Those of the library images alone.
    pub fn unsaved_details(&self, cx: &App) -> Vec<(String, Vec<Unsaved>)> {
        let libraries = self.controls.values().filter_map(ControlState::library);
        libraries
            .filter_map(|library| library.read(cx).unsaved(cx))
            .collect()
    }

    /// Whether a value here can only be changed in the raw file.
    pub fn needs_raw(&self) -> bool {
        self.form.needs_raw()
    }

    /// Scrolls to the first field whose value isn't in the file.
    pub fn show_unsaved(&mut self, scroll: &ScrollHandle, cx: &mut Context<Self>) {
        self.update_form(cx, Form::open_unsaved);
        let field = first_unsaved(&self.rows).map(str::to_string);
        self.showing = field.map(|field| (field, scroll.clone()));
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

    /// Asks for another image for a field, by its name.
    pub fn pick_image(&self, name: &str, cx: &mut Context<Self>) {
        let Some(row) = self.rows.iter().find(|row| row.name == name) else {
            return;
        };
        let target = match &row.control {
            Control::Image(image) => image.media.clone().map(|media| ImageTarget::Media {
                media,
                source: image.cdn_source.clone(),
            }),
            Control::ImageLibraryReference { library, .. } => {
                Some(ImageTarget::Library(library.clone()))
            }
            _ => None,
        };
        if let Some(target) = target {
            let request = self.image_request(row, target, !is_blank(&row.control), cx);
            cx.emit(FormEvent::PickImage(Box::new(request)));
        }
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
            project: &data.project,
            developer_mode: crate::preferences::developer_mode(cx),
            choices: Some(&data.choices),
        };
        self.rows = self.form.rows(&context).into();
        cx.notify();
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
        let open = row.label.is_some().then(|| self.open_media(row, &id, cx));
        if self.is_property_list() && row.path.len() == 1 {
            let actions = open.flatten().into_iter().chain(actions).collect();
            return property(row, self.is_needed(row), control, actions, cx);
        }
        let shown = self.showing.take_if(|(key, _)| *key == row.key);
        v_flex()
            .gap_1()
            .when_some(shown, |shell, (_, scroll)| {
                shell.relative().child(scroll_here(scroll))
            })
            .w_full()
            .children(row.label.clone().map(|label| {
                h_flex()
                    .gap_1()
                    .min_h(px(18.))
                    .child(
                        h_flex()
                            .flex_1()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(cx.color(Token::TextMuted))
                            .child(label)
                            .when(row.required, |label| {
                                label.child(
                                    div()
                                        .pl_0p5()
                                        .text_color(cx.color(Token::TextError))
                                        .child("*"),
                                )
                            }),
                    )
                    .children(open.flatten())
                    .children(actions)
            }))
            .child(control)
            .children(
                [&row.inherited, &row.description]
                    .into_iter()
                    .flatten()
                    .map(|text| {
                        div()
                            .text_xs()
                            .text_color(cx.color(Token::TextMuted))
                            .child(text.clone())
                    }),
            )
            .children(error_text(row, cx))
            .children(row.hint.clone().map(|hint| {
                div()
                    .text_xs()
                    .text_color(cx.color(Token::TextWarning))
                    .child(hint)
            }))
            .into_any_element()
    }

    /// A button that shows the image this field refers to in its library.
    pub(super) fn open_media(
        &self,
        row: &FieldRow,
        id: &str,
        cx: &mut Context<Self>,
    ) -> Option<Button> {
        let Control::ImageLibraryReference { value, library } = &row.control else {
            return None;
        };
        let entry = posto_engine::form_model::as_string(value.as_ref());
        if !self.opens_media || entry.is_empty() {
            return None;
        }
        let reference = MediaReference {
            library: library.collection.clone(),
            entry,
        };
        let label = "Show in media library";
        let button = Button::new(SharedString::from(format!("open-media-{id}")))
            .ghost()
            .xsmall()
            .icon(IconName::ExternalLink)
            .tooltip(label)
            .accessibility_label(label)
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(FormEvent::OpenMedia(reference.clone()));
            }));
        Some(button)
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
                        cx.emit(FormEvent::PickImage(Box::new(request.clone())));
                    }))
            }
            FieldAction::Template {
                names,
                has_template,
            } => {
                let verb = if *has_template { "Edit" } else { "Add" };
                let title = format!("{verb} {} template", field_label(row));
                let names = names.clone();
                button("template", IconName::Braces, title)
                    .selected(*has_template)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(FormEvent::EditTemplate(names.clone()));
                    }))
            }
            FieldAction::Rows { names, customized } => {
                let names = names.clone();
                let title = format!("Configure {} rows", field_label(row));
                button("rows", IconName::Rows3, title)
                    .selected(*customized)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(FormEvent::EditRows(names.clone()));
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
        let expression = self.hints.get(&row.key).is_some_and(|hint| hint.expression);
        let slot = Slot {
            id,
            path: &row.path,
            prose: !expression && spelling::is_prose_field(&row.name, &row.kind),
        };
        let label = SharedString::from(row.label.clone().unwrap_or_else(|| row.name.clone()));
        let placeholder = row.placeholder.clone();
        match &row.control {
            Control::Text {
                value,
                rows,
                disabled,
                regenerate,
                suggestions,
            } => {
                let regenerate = regenerate
                    .clone()
                    .map(|template| self.regenerate_button(&label, slot, template, cx));
                if *rows > 1 {
                    let area = self.area(slot, value, Some(*rows), placeholder, window, cx);
                    let area = Textarea::new(&area)
                        .themed(cx)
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
                let input = self.text(slot, value, hint.placeholder.or(placeholder), window, cx);
                Input::new(&input)
                    .themed(cx)
                    .aria_label(label)
                    .disabled(*disabled || hint.read_only)
                    .when(hint.expression, |input| {
                        input.prefix(
                            div()
                                .text_xs()
                                .text_color(cx.color(Token::TextMuted))
                                .font_family(cx.theme().mono_font_family.clone())
                                .child("{}"),
                        )
                    })
                    .when_some(regenerate, |input, button| input.suffix(button))
                    .map(|field| self.suggested(slot, &input, suggestions, field, window, cx))
            }
            Control::LongText { value } => {
                let area = self.area(slot, value, None, placeholder, window, cx);
                Textarea::new(&area)
                    .themed(cx)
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
                let input = self.number(slot, text, range, placeholder, window, cx);
                number_field(&input, label, *disabled, window, cx).into_any_element()
            }
            Control::Date {
                value,
                granularity: DateGranularity::Text,
                disabled,
            } => {
                let input = self.text(slot, value, None, window, cx);
                Input::new(&input)
                    .themed(cx)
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
                let field = self.date(slot, value, time, window, cx);
                field.update(cx, |field, cx| field.set_look(label, *disabled, cx));
                field.into_any_element()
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
                self.library(slot, library, name, cx).into_any_element()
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
                            .border_color(cx.color(Token::BackgroundModifierBorder))
                            .rounded(cx.radius())
                    })
                    .children(children)
                    .into_any_element()
            }
            Control::List(list) => self.list(row, id, list, window, cx),
            Control::Unsupported { value } => {
                let lines = value.lines().map(|line| div().child(line.to_string()));
                v_flex()
                    .w_full()
                    .gap_1()
                    .text_xs()
                    .text_color(cx.color(Token::TextMuted))
                    .when(!value.is_empty(), |shown| {
                        shown.child(
                            v_flex()
                                .id(SharedString::from(format!("unsupported-{id}")))
                                .p_2()
                                .max_h(px(160.))
                                .overflow_y_scroll()
                                .bg(cx.color(Token::BackgroundPrimaryAlt))
                                .rounded(cx.radius())
                                .font_family(cx.theme().mono_font_family.clone())
                                .children(lines),
                        )
                    })
                    .child(match &row.error {
                        // The error says what it isn't.
                        Some(_) => "It's kept as it is. Edit it in the raw file.",
                        None => {
                            "Posto has no control for this kind of value. Edit it in the raw file."
                        }
                    })
                    .into_any_element()
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn choices(
        &mut self,
        slot: Slot,
        label: SharedString,
        value: &Option<String>,
        options: &Arc<Vec<posto_engine::form_model::SelectValue>>,
        clearable: bool,
        placeholder: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = self.select(slot, value.as_deref(), options, window, cx);
        Select::new(&state)
            .themed(cx)
            .accessibility_label(label)
            .placeholder(placeholder.unwrap_or_default())
            .cleanable(clearable)
            .highlight_matches(true)
            .empty(|_, cx| {
                div()
                    .p_2()
                    .text_sm()
                    .text_color(cx.color(Token::TextMuted))
                    .child("No matches")
            })
            .into_any_element()
    }

    /// A text field with the values it suggests below it, while it's being
    /// typed in.
    fn suggested(
        &mut self,
        slot: Slot,
        input: &Entity<InputState>,
        suggestions: &[String],
        field: Input,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if suggestions.is_empty() {
            return field.into_any_element();
        }
        let stops = window.use_keyed_state(
            SharedString::from(format!("suggestions-{}", slot.id)),
            cx,
            |_, cx| SuggestionStops {
                group: cx.focus_handle(),
                buttons: Vec::new(),
            },
        );
        let (group, buttons) = stops.update(cx, |stops, cx| {
            let count = suggestions.len().max(stops.buttons.len());
            stops.buttons.resize_with(count, || cx.focus_handle());
            (
                stops.group.clone(),
                stops.buttons[..suggestions.len()].to_vec(),
            )
        });
        // Tab goes on to the suggestions, which stay while one has the focus.
        let shown = group.contains_focused(window, cx);
        let focus = input.focus_handle(cx);
        let choices = suggestions.iter().zip(&buttons).enumerate();
        let choices = choices.map(|(index, (value, stop))| {
            let (path, value) = (slot.path.clone(), value.clone());
            let (label, input) = (SharedString::from(value.clone()), focus.clone());
            Button::new(SharedString::from(format!(
                "suggestion-{}-{index}",
                slot.id
            )))
            .xsmall()
            .track_focus(stop)
            .label(label.clone())
            .accessibility_label(format!("Use {label}"))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.edit(cx, |form| form.set_text(&path, &value));
                input.focus(window, cx);
            }))
        });
        // Over the page: it would move otherwise, also under a click on it,
        // which ends the suggestions.
        let menu = shown.then(|| {
            let menu = h_flex()
                .absolute()
                .top_full()
                .left_0()
                .mt_1()
                .p_1()
                .max_w_full()
                .flex_wrap()
                .gap_1()
                .occlude()
                .bg(cx.color(Token::ModalBackground))
                .border_1()
                .border_color(cx.color(Token::BackgroundModifierBorder))
                .rounded(cx.radius())
                .shadow_md()
                .children(choices);
            deferred(menu)
        });
        // What's drawn over the page comes last in it for Tab.
        let stops: Vec<_> = std::iter::once(focus.clone()).chain(buttons).collect();
        let step = move |forward: bool, window: &mut Window, cx: &mut App| {
            let at = stops.iter().position(|stop| stop.is_focused(window));
            let next = match (at, forward) {
                (Some(at), true) => stops.get(at + 1),
                (Some(at), false) => at.checked_sub(1).map(|before| &stops[before]),
                (None, _) => None,
            };
            match next {
                Some(stop) => stop.focus(window, cx),
                None => {
                    // On from the field itself.
                    stops[0].focus(window, cx);
                    cx.propagate();
                }
            }
        };
        let back = step.clone();
        div()
            .relative()
            .w_full()
            .track_focus(&group)
            .when(shown, |field| {
                field
                    .key_context(SUGGESTIONS)
                    .on_action(move |_: &NextSuggestion, window, cx| step(true, window, cx))
                    .on_action(move |_: &PreviousSuggestion, window, cx| back(false, window, cx))
            })
            .child(field)
            .children(menu)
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
        let id = SharedString::from(format!("image-{id}"));
        let button = image_button(
            id,
            Thumbnail::new(image.preview_path.clone(), 320).contain(),
            empty,
            cx,
        )
        .when_some(request, |image, request| {
            image
                .cursor_pointer()
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(FormEvent::PickImage(Box::new(request.clone())));
                }))
        });
        let (path, media) = (row.path.clone(), image.media.clone());
        let dropped = cx.listener(move |this, drag: &MediaDrag, _, cx| {
            let Some(pick) = drag.selection.media.first() else {
                return;
            };
            let output = match &pick.source_path {
                Some(source) => {
                    let site = this.site.read(cx);
                    let (root, document) = (site.root(), this.form.path());
                    let config = &site.data.schemas.config;
                    // A page's own images come before the field's folder.
                    page_media(&root, config, document)
                        .iter()
                        .chain(&media)
                        .find_map(|media| media_output_path(&root, media, source, Some(document)))
                        .or_else(|| {
                            // Media the site has elsewhere is no use to a field that
                            // only takes paths from the document.
                            let rooted = media.as_ref().is_none_or(|m| m.relative != Some(true));
                            rooted.then(|| config.layout.url_of(&root, source))?
                        })
                }
                None => Some(pick.output_path.clone()),
            };
            if let Some(output) = output {
                this.set_image(&path, Some(&output), cx);
            }
        });
        takes_image(button, |_| true, dropped, cx).into_any_element()
    }
}

impl Render for FieldForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.previous = std::mem::take(&mut self.controls);
        let rows = self.rows.clone();
        if self.is_property_list() {
            return self.property_list(&rows, window, cx);
        }
        let children: Vec<_> = rows
            .iter()
            .filter(|row| !self.only_editable || !is_fixed(row))
            .collect();
        let children: Vec<_> = children
            .into_iter()
            .map(|row| self.row(row, row.key.clone(), window, cx))
            .collect();
        // What nothing claimed belonged to a field that's gone.
        self.previous.clear();
        v_flex().w_full().gap_3().children(children)
    }
}

impl FieldForm {
    fn is_needed(&self, row: &FieldRow) -> bool {
        row.required || self.hints.get(&row.key).is_some_and(|hint| hint.required)
    }

    /// Each prop on a line, pictures first. Optional ones without a value are
    /// only named, and added with a click.
    fn property_list(
        &mut self,
        rows: &Rc<[FieldRow]>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let (shown, hidden): (Vec<_>, Vec<_>) = rows.iter().partition(|row| {
            let needed = self.is_needed(row) || row.error.is_some();
            let given = match row.control {
                Control::Boolean { .. } => self.is_given(&row.name),
                _ => !is_blank(&row.control),
            };
            let wanted = needed || given;
            wanted || self.revealed.contains(&row.key)
        });
        // One that's emptied while it's edited doesn't go away.
        self.revealed
            .extend(shown.iter().map(|row| row.key.clone()));
        let picture = |row: &&FieldRow| {
            matches!(
                row.control,
                Control::Image(_) | Control::ImageLibraryReference { .. }
            )
        };
        let (pictures, rest): (Vec<_>, Vec<_>) = shown.into_iter().partition(picture);
        let children: Vec<_> = (pictures.into_iter().chain(rest))
            .map(|row| self.row(row, row.key.clone(), window, cx))
            .collect();
        self.previous.clear();
        let muted = cx.color(Token::TextMuted);
        let add = (!hidden.is_empty()).then(|| {
            h_flex()
                .flex_wrap()
                .gap_1()
                .child(div().w(LABEL).text_xs().text_color(muted).child("Add"))
                .children(hidden.into_iter().map(|row| {
                    let key = row.key.clone();
                    let label = field_label(row).to_string();
                    Button::new(SharedString::from(format!("reveal-{key}")))
                        .xsmall()
                        .icon(IconName::Plus)
                        .accessibility_label(format!("Add {label}"))
                        .label(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.revealed.insert(key.clone());
                            cx.notify();
                        }))
                }))
        });
        v_flex().w_full().gap_2().children(children).children(add)
    }
}

/// How wide the names of props are.
const LABEL: Pixels = px(84.);

fn is_blank(control: &Control) -> bool {
    match control {
        Control::Text { value, .. }
        | Control::LongText { value }
        | Control::Date { value, .. }
        | Control::Unsupported { value } => value.is_empty(),
        Control::Number { text, .. } => text.is_empty(),
        Control::Select { value, .. } | Control::Reference { value, .. } => value.is_none(),
        Control::Image(image) => image.value.is_empty(),
        Control::ImageLibraryReference { value, .. } => value.is_none(),
        Control::List(list) => list.items.is_empty(),
        Control::Boolean { checked } => !checked,
        Control::Object { children } => children.iter().all(|row| is_blank(&row.control)),
    }
}

/// What's wrong with a field's value, and whether that keeps it out of the file.
fn error_text(row: &FieldRow, cx: &App) -> Option<Div> {
    let error = row.error.clone()?;
    let error = match row.unsaved {
        true => format!("Not saved: {error}"),
        false => error,
    };
    let danger = cx.color(Token::TextError);
    Some(div().text_xs().text_color(danger).child(error))
}

/// A prop's name beside its value, and what's wrong with it below.
fn property(
    row: &FieldRow,
    needed: bool,
    control: AnyElement,
    actions: Vec<Button>,
    cx: &App,
) -> AnyElement {
    let notes = [
        (&row.inherited, cx.color(Token::TextMuted)),
        (&row.description, cx.color(Token::TextMuted)),
        (&row.hint, cx.color(Token::TextWarning)),
    ];
    let notes = notes.into_iter().filter_map(|(note, color)| {
        let note = note.clone()?;
        Some(div().text_xs().text_color(color).child(note))
    });
    h_flex()
        .w_full()
        .items_start()
        .gap_1()
        .child(
            h_flex()
                .flex_none()
                .w(LABEL)
                .min_h(px(32.))
                .text_xs()
                .text_color(cx.color(Token::TextMuted))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(field_label(row).to_string()),
                )
                .when(needed, |label| {
                    label.child(
                        div()
                            .pl_0p5()
                            .text_color(cx.color(Token::TextError))
                            .child("*"),
                    )
                }),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(control)
                .children(notes)
                .children(error_text(row, cx)),
        )
        .children(actions)
        .into_any_element()
}

/// Scrolls to where it's drawn, a little below the top.
fn scroll_here(scroll: ScrollHandle) -> impl IntoElement {
    const ABOVE: Pixels = px(12.);
    let measure = move |bounds: Bounds<Pixels>, window: &mut Window, _: &mut App| {
        let mut offset = scroll.offset();
        offset.y -= bounds.top() - scroll.bounds().top() - ABOVE;
        offset.y = offset.y.clamp(-scroll.max_offset().y, px(0.));
        scroll.set_offset(offset);
        window.request_animation_frame();
    };
    canvas(measure, |_, _, _, _| {}).absolute().size_full()
}

/// Whether a field can't be changed, unless something is wrong with it, which
/// has to be seen.
fn is_fixed(row: &FieldRow) -> bool {
    let disabled = match &row.control {
        Control::Text { disabled, .. }
        | Control::Number { disabled, .. }
        | Control::Date { disabled, .. } => *disabled,
        Control::Unsupported { .. } => true,
        _ => false,
    };
    disabled && row.error.is_none()
}

/// What a field's buttons call it: its label, else its name.
fn field_label(row: &FieldRow) -> &str {
    row.label.as_deref().unwrap_or(&row.name)
}
