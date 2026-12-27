//! The template behind a field (or the filename), and how many rows a text
//! field has. Ported from `FieldTemplateActions.tsx`.

use super::{labeled, save_error, OnSaved};
use crate::backend::run;
use crate::theme::{ActiveColors as _, Token};
use crate::ui::ThemedField as _;
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, InputState, NumberInput, Textarea, TextareaState};
use gpui_kit::component::radio::Radio;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _, WindowExt as _};
use gpui_kit::{prelude::*, *};
use posto_core::{FieldTemplateSchema, TemplateEditBehavior};
use posto_engine::field_templates::{
    clamp_rows, collection_settings_path, rows_schema, write_field_template, TemplateDraft,
    BEHAVIORS,
};
use std::rc::Rc;

/// Given a template to fill the field with.
type OnGenerate = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// The most rows the rows dialog offers.
const MAX_ROWS: f64 = 50.;

/// The field a dialog is about.
#[derive(Clone)]
pub struct FieldTarget {
    pub root: String,
    pub collection: String,
    /// The names of the objects the field is in, and its own.
    pub names: Vec<String>,
    pub label: String,
}

/// A dialog that writes one field's schema.
trait Writer: Sized + 'static {
    fn target(&self) -> &FieldTarget;
    fn set_saving(&mut self, saving: bool, error: Option<SharedString>);

    /// Writes the field's schema (`None` removes it). Once written, closes
    /// the dialog and calls `then` with the file's path; a failure stays in
    /// the dialog.
    fn write(
        &mut self,
        schema: Option<FieldTemplateSchema>,
        then: impl FnOnce(String, &mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_saving(true, None);
        let target = self.target().clone();
        let path = collection_settings_path(&target.root, &target.collection);
        let written = run(cx, move |_| {
            write_field_template(
                &target.root,
                &target.collection,
                &target.names,
                schema.as_ref(),
            )
        });
        cx.spawn_in(window, async move |this, cx| {
            let written = written.await;
            this.update_in(cx, |this, window, cx| match written {
                Ok(()) => {
                    window.close_dialog(cx);
                    then(path, window, cx);
                }
                Err(error) => {
                    this.set_saving(false, Some(error.into()));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

pub struct TemplateDialog {
    target: FieldTarget,
    draft: TemplateDraft,
    input: Entity<TextareaState>,
    saving: bool,
    error: Option<SharedString>,
    on_saved: OnSaved,
    /// Called after a save with a controlled template, so the field (or the
    /// filename) follows it at once.
    on_generate: OnGenerate,
}

impl Writer for TemplateDialog {
    fn target(&self) -> &FieldTarget {
        &self.target
    }

    fn set_saving(&mut self, saving: bool, error: Option<SharedString>) {
        self.saving = saving;
        self.error = error;
    }
}

impl TemplateDialog {
    /// `schema` is the field's template as the editor uses it.
    pub fn open(
        target: FieldTarget,
        schema: Option<&FieldTemplateSchema>,
        on_saved: OnSaved,
        on_generate: impl Fn(String, &mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) {
        let draft = TemplateDraft::new(&target.names, schema);
        let title = TemplateDraft::title(&target.label);
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 12)
                .default_value(draft.template.clone())
        });
        let dialog = cx.new(|cx| {
            cx.subscribe(&input, |this: &mut Self, input, event, cx| {
                if let InputEvent::Change = event {
                    this.draft.template = input.read(cx).value().to_string();
                    cx.notify();
                }
            })
            .detach();
            Self {
                target,
                draft,
                input: input.clone(),
                saving: false,
                error: None,
                on_saved,
                on_generate: Rc::new(on_generate),
            }
        });
        window.open_dialog(cx, move |modal, _, _| {
            modal.title(title.clone()).w(px(440.)).child(dialog.clone())
        });
        input.update(cx, |input, cx| input.focus(window, cx));
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving || !self.draft.can_save() {
            return;
        }
        let (on_saved, on_generate) = (self.on_saved.clone(), self.on_generate.clone());
        let generate = self.draft.generate_after_save();
        self.write(
            Some(self.draft.saved_schema()),
            move |path, window, cx| {
                on_saved(path, window, cx);
                if let Some(template) = generate {
                    on_generate(template, window, cx);
                }
            },
            window,
            cx,
        );
    }

    fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let on_saved = self.on_saved.clone();
        self.write(
            self.draft.removed_schema(),
            move |path, window, cx| on_saved(path, window, cx),
            window,
            cx,
        );
    }

    fn render_behavior(
        &self,
        index: usize,
        behavior: TemplateEditBehavior,
        label: &'static str,
        description: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let checked = self.draft.edit_behavior == behavior;
        Radio::new(("edit-behavior", index))
            .checked(checked)
            .accessibility_label(format!("{label}: {description}"))
            .w_full()
            .p_3()
            .rounded(cx.radius())
            .border_1()
            .border_color(if checked {
                cx.color(Token::InteractiveAccent)
            } else {
                cx.color(Token::BackgroundModifierBorder)
            })
            .when(checked, |card| {
                card.bg(cx.color(Token::BackgroundModifierActiveHover))
            })
            .child(
                v_flex()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(label),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.color(Token::TextMuted))
                            .child(description),
                    ),
            )
            .on_click(cx.listener(move |this, _: &bool, _, cx| {
                this.draft.edit_behavior = behavior;
                cx.notify();
            }))
    }
}

impl Render for TemplateDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let error = self.draft.error();
        let behaviors: Vec<_> = BEHAVIORS
            .iter()
            .enumerate()
            .map(|(index, (behavior, label, description))| {
                self.render_behavior(index, *behavior, label, description, cx)
            })
            .collect();
        let can_remove = self.draft.can_remove();
        v_flex()
            .gap_3()
            .children(save_error(self.error.as_ref()))
            .child(
                labeled(
                    "Template",
                    Some("Use {fields.x} for a raw field value or {fields.x|slug} for a slug."),
                    Textarea::new(&self.input).themed(cx).aria_label("Template"),
                    cx,
                )
                .children(error.map(|error| {
                    div()
                        .text_xs()
                        .text_color(cx.color(Token::TextError))
                        .child(error)
                })),
            )
            .child(labeled(
                "Edit behavior",
                None,
                v_flex().pt_1().gap_2().children(behaviors),
                cx,
            ))
            .child(
                h_flex()
                    .when(can_remove, |row| row.justify_between())
                    .when(!can_remove, |row| row.justify_end())
                    .when(can_remove, |row| {
                        row.child(
                            Button::new("remove-template")
                                .custom(subtle_danger(cx))
                                .small()
                                .label("Remove template")
                                .disabled(self.saving)
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.remove(window, cx)),
                                ),
                        )
                    })
                    .child(
                        Button::new("save-template")
                            .primary()
                            .small()
                            .label("Save template")
                            .disabled(self.saving || !self.draft.can_save())
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
            )
    }
}

/// Red text on no background until hovered, as Mantine's subtle red.
fn subtle_danger(cx: &App) -> ButtonCustomVariant {
    let danger = cx.color(Token::TextError);
    ButtonCustomVariant::new(cx)
        .color(transparent_black())
        .foreground(danger)
        .hover(danger.opacity(0.1))
        .active(danger.opacity(0.15))
}

pub struct RowsDialog {
    target: FieldTarget,
    existing: Option<FieldTemplateSchema>,
    rows: u32,
    input: Entity<InputState>,
    saving: bool,
    error: Option<SharedString>,
    on_saved: OnSaved,
}

impl Writer for RowsDialog {
    fn target(&self) -> &FieldTarget {
        &self.target
    }

    fn set_saving(&mut self, saving: bool, error: Option<SharedString>) {
        self.saving = saving;
        self.error = error;
    }
}

impl RowsDialog {
    pub fn open(
        target: FieldTarget,
        schema: Option<&FieldTemplateSchema>,
        on_saved: OnSaved,
        window: &mut Window,
        cx: &mut App,
    ) {
        let rows = schema.and_then(|schema| schema.rows).unwrap_or(1);
        let title = format!("{} input", target.label);
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .min(1.)
                .max(MAX_ROWS)
                .step(1.)
                .validate(|text, _| text.chars().all(|char| char.is_ascii_digit()))
                .default_value(rows.to_string())
        });
        let dialog = cx.new(|cx| {
            cx.subscribe(&input, |this: &mut Self, input, event, cx| {
                if let InputEvent::Change = event {
                    // An empty field means one row, as in the old dialog.
                    let typed = input.read(cx).value().parse::<f64>().unwrap_or(1.);
                    this.rows = clamp_rows(typed);
                    cx.notify();
                }
            })
            .detach();
            Self {
                target,
                existing: schema.cloned(),
                rows,
                input: input.clone(),
                saving: false,
                error: None,
                on_saved,
            }
        });
        window.open_dialog(cx, move |modal, _, _| {
            modal.title(title.clone()).w(px(440.)).child(dialog.clone())
        });
        input.update(cx, |input, cx| input.focus(window, cx));
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let on_saved = self.on_saved.clone();
        let schema = rows_schema(self.existing.as_ref(), self.rows);
        self.write(
            Some(schema),
            move |path, window, cx| on_saved(path, window, cx),
            window,
            cx,
        );
    }
}

impl Render for RowsDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .gap_3()
            .children(save_error(self.error.as_ref()))
            .child(labeled(
                "Rows",
                Some("Number of visible rows in this string field"),
                NumberInput::new(&self.input).accessibility_label("Rows"),
                cx,
            ))
            .child(
                Button::new("save-rows")
                    .primary()
                    .small()
                    .w_full()
                    .label("Save")
                    .disabled(self.saving)
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            )
    }
}
