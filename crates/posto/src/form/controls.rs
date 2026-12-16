//! The controls behind a form's fields, which keep their own text, caret and
//! menus between frames.

use super::fields::FieldForm;
use super::library::LibraryField;
use crate::spelling;
use gpui_kit::component::date_picker::{DatePickerEvent, DatePickerState, DateTime};
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::searchable_list::{SearchableListItem, SearchableVec};
use gpui_kit::component::select::{SelectEvent, SelectState};
use gpui_kit::component::time_field::TimePrecision;
use gpui_kit::{prelude::*, *};
use jiff::civil;
use posto_core::{MediaLibrary, ValuePath};
use posto_engine::form_model::SelectValue;

#[derive(Clone)]
pub struct Choice(SelectValue);

impl SearchableListItem for Choice {
    type Value = String;

    fn title(&self) -> SharedString {
        self.0.label.clone().into()
    }

    fn value(&self) -> &String {
        &self.0.value
    }
}

pub type Choices = SelectState<SearchableVec<Choice>>;

pub struct Control {
    /// Where the value is now. Moving an item in a list changes it.
    path: ValuePath,
    /// The value the form last had here. The control's own text only gives
    /// way when this changes: between a key press and the form hearing of it,
    /// the two differ.
    shown: String,
    kind: Kind,
}

enum Kind {
    Text(Entity<InputState>),
    Number(Entity<InputState>, Range),
    /// With a set number of rows, or growing with its text.
    Area(Entity<TextareaState>, Option<u32>),
    Date {
        picker: Entity<DatePickerState>,
        time: bool,
    },
    Select {
        state: Entity<Choices>,
        options: Vec<SelectValue>,
    },
    Library(Entity<LibraryField>),
}

#[derive(Clone, Copy, PartialEq)]
pub struct Range {
    pub min: Option<f64>,
    pub max: Option<f64>,
}

/// Where a control belongs: its stable name in the form, and the path of the
/// value it edits.
#[derive(Clone, Copy)]
pub struct Slot<'a> {
    pub id: &'a str,
    pub path: &'a ValuePath,
    /// The field holds prose, so its spelling is checked.
    pub prose: bool,
}

impl FieldForm {
    /// The control drawn in this place last frame, and the value it had.
    fn previous(&mut self, slot: Slot) -> Option<(Kind, String)> {
        self.previous
            .remove(slot.id)
            .map(|control| (control.kind, control.shown))
    }

    fn keep(&mut self, slot: Slot, kind: Kind, value: &str) {
        let (path, shown) = (slot.path.clone(), value.to_string());
        self.controls
            .insert(slot.id.to_string(), Control { path, shown, kind });
    }

    fn path_of(&self, id: &str) -> Option<ValuePath> {
        self.controls.get(id).map(|control| control.path.clone())
    }

    pub(super) fn text(
        &mut self,
        slot: Slot,
        value: &str,
        placeholder: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let (input, shown) = match self.previous(slot) {
            Some((Kind::Text(input), shown)) => (input, shown),
            _ => {
                let input = cx.new(|cx| {
                    let mut input = InputState::new(window, cx)
                        .placeholder(placeholder.unwrap_or_default())
                        .default_value(value.to_string());
                    if slot.prose {
                        spelling::check_field(&mut input, cx);
                    }
                    input
                });
                let id = slot.id.to_string();
                cx.subscribe(&input, move |this, input, event, cx| {
                    if let InputEvent::Change = event {
                        let text = input.read(cx).value();
                        this.change(&id, cx, |form, path| form.set_text(path, &text));
                    }
                })
                .detach();
                (input, value.to_string())
            }
        };
        if shown != value && input.read(cx).value() != value {
            input.update(cx, |input, cx| {
                input.set_value(value.to_string(), window, cx)
            });
        }
        self.keep(slot, Kind::Text(input.clone()), value);
        input
    }

    pub(super) fn area(
        &mut self,
        slot: Slot,
        value: &str,
        rows: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextareaState> {
        let (area, shown) = match self.previous(slot) {
            Some((Kind::Area(area, current), shown)) if current == rows => (area, shown),
            _ => {
                let area = cx.new(|cx| {
                    let area = TextareaState::new(window, cx);
                    let mut area = match rows {
                        Some(rows) => area.rows(rows as usize),
                        None => area.auto_grow(3, 40),
                    }
                    .default_value(value.to_string());
                    if slot.prose {
                        spelling::check_field(&mut area, cx);
                    }
                    area
                });
                let id = slot.id.to_string();
                cx.subscribe(&area, move |this, area, event, cx| {
                    if let InputEvent::Change = event {
                        let text = area.read(cx).value();
                        this.change(&id, cx, |form, path| form.set_text(path, &text));
                    }
                })
                .detach();
                (area, value.to_string())
            }
        };
        if shown != value && area.read(cx).value() != value {
            area.update(cx, |area, cx| area.set_value(value.to_string(), window, cx));
        }
        self.keep(slot, Kind::Area(area.clone(), rows), value);
        area
    }

    pub(super) fn number(
        &mut self,
        slot: Slot,
        text: &str,
        range: Range,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let (input, last) = match self.previous(slot) {
            Some((Kind::Number(input, current), last)) if current == range => (input, last),
            _ => {
                let input = cx.new(|cx| {
                    InputState::new(window, cx)
                        .validate(|text, _| is_partial_number(text))
                        .default_value(text.to_string())
                });
                let id = slot.id.to_string();
                cx.subscribe(&input, move |this, input, event, cx| {
                    let text = input.read(cx).value();
                    match event {
                        InputEvent::Change if text.is_empty() => {
                            this.change(&id, cx, |form, path| form.set_number(path, None))
                        }
                        InputEvent::Change => {
                            if let Ok(number) = text.parse() {
                                this.change(&id, cx, |form, path| {
                                    form.set_number(path, Some(number))
                                });
                            }
                        }
                        InputEvent::Blur => {
                            let Ok(number) = text.parse::<f64>() else {
                                return cx.notify();
                            };
                            let clamped = number
                                .max(range.min.unwrap_or(f64::MIN))
                                .min(range.max.unwrap_or(f64::MAX));
                            if clamped != number {
                                this.change(&id, cx, |form, path| {
                                    form.set_number(path, Some(clamped))
                                });
                            }
                        }
                        _ => {}
                    }
                })
                .detach();
                (input, text.to_string())
            }
        };
        // "1." and "-" are on their way to being numbers, so they stay while
        // the user types.
        let typed = input.read(cx).value();
        let typing = input.focus_handle(cx).is_focused(window) && last == text;
        let same = match (typed.parse::<f64>(), text.parse::<f64>()) {
            (Ok(typed), Ok(value)) => typed == value,
            _ => typed == text,
        };
        if !same && !typing {
            input.update(cx, |input, cx| {
                input.set_value(text.to_string(), window, cx)
            });
        }
        self.keep(slot, Kind::Number(input.clone(), range), text);
        input
    }

    pub(super) fn library(
        &mut self,
        slot: Slot,
        library: &MediaLibrary,
        value: String,
        cx: &mut Context<Self>,
    ) -> Entity<LibraryField> {
        let field = match self.previous(slot) {
            Some((Kind::Library(field), _)) => field,
            _ => {
                let (site, owner) = (self.site.clone(), cx.weak_entity());
                let library = library.clone();
                cx.new(|cx| LibraryField::new(site, owner, library, cx))
            }
        };
        self.keep(slot, Kind::Library(field.clone()), &value);
        field.update(cx, |field, cx| field.show(slot.path, library, value, cx));
        field
    }

    /// `value` is `YYYY-MM-DD`, with `THH:MM` or `THH:MM:SS` when it has a
    /// time.
    pub(super) fn date(
        &mut self,
        slot: Slot,
        value: &str,
        time: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<DatePickerState> {
        let date = DateTime::Single(if time {
            value.parse().ok()
        } else {
            let date: Option<civil::Date> = value.parse().ok();
            date.map(|date| date.to_datetime(civil::Time::midnight()))
        });
        let picker = match self.previous(slot) {
            Some((
                Kind::Date {
                    picker,
                    time: current,
                },
                shown,
            )) if current == time => {
                if shown != value {
                    picker.update(cx, |picker, cx| picker.set_date_time(date, window, cx));
                }
                picker
            }
            _ => {
                let picker = cx.new(|cx| {
                    let picker = DatePickerState::new(window, cx);
                    let mut picker = if time {
                        picker
                            .time_precision(TimePrecision::Second)
                            .date_format("%b %-d, %Y, %H:%M:%S")
                    } else {
                        picker.date_format("%b %-d, %Y")
                    };
                    picker.set_date_time(date, window, cx);
                    picker
                });
                let id = slot.id.to_string();
                cx.subscribe(
                    &picker,
                    move |this, _, DatePickerEvent::Change(date), cx| {
                        let format = if time {
                            "%Y-%m-%dT%H:%M:%S"
                        } else {
                            "%Y-%m-%d"
                        };
                        let date = date.start().map(|date| date.strftime(format).to_string());
                        let date = date.unwrap_or_default();
                        this.change(&id, cx, |form, path| form.set_date(path, &date));
                    },
                )
                .detach();
                picker
            }
        };
        self.keep(
            slot,
            Kind::Date {
                picker: picker.clone(),
                time,
            },
            value,
        );
        picker
    }

    pub(super) fn select(
        &mut self,
        slot: Slot,
        value: Option<&str>,
        options: &[SelectValue],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Choices> {
        let choices =
            || SearchableVec::new(options.iter().cloned().map(Choice).collect::<Vec<_>>());
        let select =
            |state: &mut Choices, window: &mut Window, cx: &mut Context<Choices>| match value {
                Some(value) => state.set_selected_value(&value.to_string(), window, cx),
                None => state.set_selected_index(None, window, cx),
            };
        let (state, options) = match self.previous(slot) {
            Some((
                Kind::Select {
                    state,
                    options: current,
                },
                shown,
            )) => {
                let stale = current != options;
                if stale || shown != value.unwrap_or_default() {
                    state.update(cx, |state, cx| {
                        if stale {
                            state.set_items(choices(), window, cx);
                        }
                        select(state, window, cx);
                    });
                }
                (state, if stale { options.to_vec() } else { current })
            }
            _ => {
                let state = cx.new(|cx| {
                    let mut state = SelectState::new(choices(), None, window, cx).searchable(true);
                    select(&mut state, window, cx);
                    state
                });
                let id = slot.id.to_string();
                cx.subscribe(&state, move |this, _, SelectEvent::Confirm(value), cx| {
                    let value = value.clone();
                    this.change(&id, cx, |form, path| {
                        form.set_choice(path, value.as_deref())
                    });
                })
                .detach();
                (state, options.to_vec())
            }
        };
        self.keep(
            slot,
            Kind::Select {
                state: state.clone(),
                options,
            },
            value.unwrap_or_default(),
        );
        state
    }

    fn change(
        &mut self,
        id: &str,
        cx: &mut Context<Self>,
        change: impl FnOnce(
            &mut posto_engine::form::Form,
            &ValuePath,
        ) -> Option<posto_engine::form::FormChange>,
    ) {
        if let Some(path) = self.path_of(id) {
            self.edit(cx, |form| change(form, &path));
        }
    }
}

fn is_partial_number(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text);
    digits
        .chars()
        .all(|char| char.is_ascii_digit() || char == '.')
        && digits.matches('.').count() <= 1
}

#[cfg(test)]
mod tests {
    use super::is_partial_number;

    #[test]
    fn numbers_are_accepted_as_they_are_typed() {
        assert!(["", "-", "-1", "1.", ".5"]
            .into_iter()
            .all(is_partial_number));
        assert!(!["1.2.3", "1e3", "--1"].into_iter().any(is_partial_number));
    }
}
