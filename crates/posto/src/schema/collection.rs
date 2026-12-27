//! A collection's `.posto` settings: its display name, entry labels, sort
//! and pinned files. Ported from `CollectionSettingsDialog.tsx`.

use super::{labeled, save_error, OnSaved};
use crate::backend::run;
use crate::theme::{ActiveColors as _, Token};
use crate::ui::ThemedField as _;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::searchable_list::{SearchableListItem, SearchableVec};
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Icon, Sizable as _, WindowExt as _};
use gpui_kit::{prelude::*, *};
use posto_core::{Collection, FileEntry, SortDirection};
use posto_engine::collection_settings::CollectionSettings;
use posto_engine::field_templates::collection_settings_path;
use posto_engine::form_model::SelectValue;

#[derive(Clone)]
struct Choice(SelectValue);

impl SearchableListItem for Choice {
    type Value = String;

    fn title(&self) -> SharedString {
        self.0.label.clone().into()
    }

    fn value(&self) -> &String {
        &self.0.value
    }
}

type Choices = SelectState<SearchableVec<Choice>>;

fn choices(values: Vec<SelectValue>) -> SearchableVec<Choice> {
    SearchableVec::new(values.into_iter().map(Choice).collect::<Vec<_>>())
}

fn directions() -> Vec<SelectValue> {
    [("desc", "Descending"), ("asc", "Ascending")]
        .into_iter()
        .map(|(value, label)| SelectValue {
            value: value.to_string(),
            label: label.to_string(),
        })
        .collect()
}

pub struct CollectionSettingsDialog {
    root: String,
    collection: Collection,
    /// The collection's files, offered for pinning.
    files: Vec<FileEntry>,
    /// `None` until the settings file has been read.
    settings: Option<CollectionSettings>,
    display_name: Entity<InputState>,
    entry_name: Entity<InputState>,
    sort_by: Entity<Choices>,
    direction: Entity<Choices>,
    pin: Entity<Choices>,
    saving: bool,
    error: Option<SharedString>,
    on_saved: OnSaved,
}

impl CollectionSettingsDialog {
    pub fn open(
        root: String,
        collection: Collection,
        files: Vec<FileEntry>,
        on_saved: OnSaved,
        window: &mut Window,
        cx: &mut App,
    ) {
        let title = CollectionSettings::title(&collection);
        let dialog = cx.new(|cx| Self::new(root, collection, files, on_saved, window, cx));
        window.open_dialog(cx, {
            let dialog = dialog.clone();
            move |modal, _, _| modal.title(title.clone()).w(px(440.)).child(dialog.clone())
        });
        dialog.update(cx, |dialog, cx| dialog.load(window, cx));
    }

    fn new(
        root: String,
        collection: Collection,
        files: Vec<FileEntry>,
        on_saved: OnSaved,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let text = |placeholder: String, window: &mut Window, cx: &mut Context<Self>| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
            cx.subscribe(&input, |this, _, event, cx| {
                if let InputEvent::Change = event {
                    this.take_text(cx);
                }
            })
            .detach();
            input
        };
        let display_name = text(collection.name.clone(), window, cx);
        let entry_name = text("{fields.title}".to_string(), window, cx);

        let sort_fields = CollectionSettings::sort_fields(&collection);
        let sort_by = cx.new(|cx| SelectState::new(choices(sort_fields), None, window, cx));
        cx.subscribe(&sort_by, |this, _, SelectEvent::Confirm(value), cx| {
            if let Some(settings) = &mut this.settings {
                settings.sort_by = value.clone();
                cx.notify();
            }
        })
        .detach();
        let direction = cx.new(|cx| SelectState::new(choices(directions()), None, window, cx));
        cx.subscribe(&direction, |this, _, SelectEvent::Confirm(value), cx| {
            if let Some(settings) = &mut this.settings {
                settings.sort_direction = match value.as_deref() {
                    Some("asc") => SortDirection::Asc,
                    _ => SortDirection::Desc,
                };
                cx.notify();
            }
        })
        .detach();
        let pin =
            cx.new(|cx| SelectState::new(choices(Vec::new()), None, window, cx).searchable(true));
        cx.subscribe_in(
            &pin,
            window,
            |this, pin, SelectEvent::Confirm(value), window, cx| {
                let Some(name) = value.clone() else { return };
                if let Some(settings) = &mut this.settings {
                    if !settings.pinned.contains(&name) {
                        settings.pinned.push(name);
                    }
                }
                pin.update(cx, |pin, cx| pin.set_selected_index(None, window, cx));
                this.offer_pins(window, cx);
            },
        )
        .detach();

        Self {
            root,
            collection,
            files,
            settings: None,
            display_name,
            entry_name,
            sort_by,
            direction,
            pin,
            saving: false,
            error: None,
            on_saved,
        }
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (root, name) = (self.root.clone(), self.collection.name.clone());
        let loaded = run(cx, move |_| CollectionSettings::load(&root, &name));
        cx.spawn_in(window, async move |this, cx| {
            let settings = loaded.await;
            this.update_in(cx, |this, window, cx| this.show(settings, window, cx))
                .ok();
        })
        .detach();
    }

    /// Fills the controls from what was read. Setting a control's value
    /// doesn't report a change, so `settings` is already what they show.
    fn show(&mut self, settings: CollectionSettings, window: &mut Window, cx: &mut Context<Self>) {
        self.display_name.update(cx, |input, cx| {
            input.set_value(settings.display_name.clone(), window, cx)
        });
        self.entry_name.update(cx, |input, cx| {
            input.set_value(settings.entry_name.clone(), window, cx)
        });
        let sort_by = settings.sort_by.clone();
        self.sort_by.update(cx, |select, cx| match &sort_by {
            Some(sort_by) => select.set_selected_value(sort_by, window, cx),
            None => select.set_selected_index(None, window, cx),
        });
        let direction = match settings.sort_direction {
            SortDirection::Asc => "asc",
            SortDirection::Desc => "desc",
        };
        self.direction.update(cx, |select, cx| {
            select.set_selected_value(&direction.to_string(), window, cx)
        });
        self.settings = Some(settings);
        self.offer_pins(window, cx);
        self.display_name
            .update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    /// Offers the files that aren't pinned yet.
    fn offer_pins(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pinned = self
            .settings
            .as_ref()
            .map(|settings| settings.pinned.clone())
            .unwrap_or_default();
        let mut offered = Vec::new();
        for name in CollectionSettings::pin_suggestions(&self.files) {
            if !pinned.contains(&name)
                && !offered
                    .iter()
                    .any(|offer: &SelectValue| offer.value == name)
            {
                offered.push(SelectValue {
                    value: name.clone(),
                    label: name,
                });
            }
        }
        self.pin
            .update(cx, |pin, cx| pin.set_items(choices(offered), window, cx));
        cx.notify();
    }

    fn take_text(&mut self, cx: &mut Context<Self>) {
        let display_name = self.display_name.read(cx).value().to_string();
        let entry_name = self.entry_name.read(cx).value().to_string();
        if let Some(settings) = &mut self.settings {
            settings.display_name = display_name;
            settings.entry_name = entry_name;
        }
    }

    fn unpin(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(settings) = &mut self.settings {
            settings.pinned.retain(|pinned| pinned != name);
        }
        self.offer_pins(window, cx);
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(settings) = self.settings.clone().filter(|_| !self.saving) else {
            return;
        };
        self.saving = true;
        self.error = None;
        let (root, name) = (self.root.clone(), self.collection.name.clone());
        let path = collection_settings_path(&root, &name);
        let written = run(cx, move |_| settings.save(&root, &name));
        let on_saved = self.on_saved.clone();
        cx.spawn_in(window, async move |this, cx| {
            let written = written.await;
            this.update_in(cx, |this, window, cx| {
                match written {
                    Ok(()) => {
                        window.close_dialog(cx);
                        on_saved(path, window, cx);
                    }
                    Err(error) => {
                        this.error = Some(error.into());
                        this.saving = false;
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn render_pinned(&self, settings: &CollectionSettings, cx: &mut Context<Self>) -> Div {
        let tags = settings.pinned.iter().enumerate().map(|(index, name)| {
            let remove = format!("Remove {name}");
            h_flex()
                .gap_0p5()
                .pl_2()
                .pr_0p5()
                .h(px(22.))
                .rounded(cx.radius())
                .bg(cx.color(Token::InteractiveNormal))
                .text_xs()
                .child(name.clone())
                .child(
                    h_flex()
                        .id(("unpin", index))
                        .role(Role::Button)
                        .aria_label(remove.clone())
                        .size(px(16.))
                        .justify_center()
                        .rounded(cx.radius_small())
                        .text_color(cx.color(Token::TextMuted))
                        .hover(|style| style.text_color(cx.color(Token::TextNormal)))
                        .child(Icon::new(IconName::X).size(px(11.)))
                        .on_click(cx.listener({
                            let name = name.clone();
                            move |this, _, window, cx| this.unpin(&name, window, cx)
                        })),
                )
        });
        v_flex()
            .gap_1p5()
            .when(!settings.pinned.is_empty(), |field| {
                field.child(h_flex().flex_wrap().gap_1().children(tags))
            })
            .child(
                Select::new(&self.pin)
                    .themed(cx)
                    .accessibility_label("Pin a file")
                    .placeholder("Pin a file")
                    .empty(|_, cx| {
                        div()
                            .p_2()
                            .text_sm()
                            .text_color(cx.color(Token::TextMuted))
                            .child("No files to pin")
                    }),
            )
    }
}

impl Render for CollectionSettingsDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let error = save_error(self.error.as_ref());
        let Some(settings) = self.settings.clone() else {
            return v_flex().children(error);
        };
        v_flex()
            .gap_3()
            .children(error)
            .child(labeled(
                "Display name",
                Some("Shown as the collection's heading"),
                Input::new(&self.display_name)
                    .themed(cx)
                    .aria_label("Display name"),
                cx,
            ))
            .child(labeled(
                "Entry label",
                Some("Template over frontmatter for each entry's label"),
                Input::new(&self.entry_name)
                    .themed(cx)
                    .aria_label("Entry label"),
                cx,
            ))
            .child(labeled(
                "Sort entries by",
                None,
                Select::new(&self.sort_by)
                    .themed(cx)
                    .accessibility_label("Sort entries by")
                    .cleanable(true),
                cx,
            ))
            .when(settings.sort_by.is_some(), |form| {
                form.child(labeled(
                    "Direction",
                    None,
                    Select::new(&self.direction)
                        .themed(cx)
                        .accessibility_label("Direction"),
                    cx,
                ))
            })
            .child(labeled(
                "Pinned files",
                Some("Kept at the top, in this order"),
                self.render_pinned(&settings, cx),
                cx,
            ))
            .child(
                Button::new("save-collection-settings")
                    .primary()
                    .small()
                    .w_full()
                    .mt_1()
                    .label("Save")
                    .disabled(self.saving)
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            )
    }
}
