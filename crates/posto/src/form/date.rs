//! A date field that takes a typed date as well as a picked one, as the old
//! app's native date inputs did. What it hands the form is the picker's
//! value (`YYYY-MM-DD`, or `YYYY-MM-DDTHH:MM:SS` with a time), which the form
//! writes in the document's own spelling.

use crate::theme::{ActiveColors as _, Token};
use crate::ui::ThemedField as _;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::calendar::{Calendar, CalendarEvent, CalendarState, Date};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::time_field::{TimeField, TimeFieldEvent, TimeFieldState, TimePrecision};
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit::{prelude::*, IntoElement, *};
use jiff::civil;
use posto_engine::date_values::{date_field_text, typed_date_control};

pub enum DateFieldEvent {
    /// The picker's value; empty when the field was cleared.
    Change(String),
}

pub struct DateField {
    /// It edits a time of day too.
    time: bool,
    input: Entity<InputState>,
    calendar: Entity<CalendarState>,
    clock: Option<Entity<TimeFieldState>>,
    open: bool,
    /// The picker's value the form last had, or that this last gave it.
    value: String,
    disabled: bool,
    label: SharedString,
}

impl EventEmitter<DateFieldEvent> for DateField {}

impl DateField {
    pub fn new(value: &str, time: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Select date")
                .default_value(date_field_text(value, time))
        });
        cx.subscribe_in(&input, window, Self::on_input).detach();
        let calendar = cx.new(|cx| CalendarState::new(window, cx));
        cx.subscribe_in(&calendar, window, Self::on_pick).detach();
        let clock = time.then(|| {
            let clock = cx.new(|cx| TimeFieldState::new(window, cx));
            clock.update(cx, |clock, cx| {
                clock.set_precision(TimePrecision::Second, window, cx)
            });
            cx.subscribe_in(&clock, window, Self::on_clock).detach();
            clock
        });
        let mut field = Self {
            time,
            input,
            calendar,
            clock,
            open: false,
            value: String::new(),
            disabled: false,
            label: SharedString::default(),
        };
        field.show_in_picker(value, window, cx);
        field.value = value.to_string();
        field
    }

    /// Follows the form. What's being typed stays until the field is left.
    pub fn show(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.value != value {
            self.value = value.to_string();
            self.show_in_picker(value, window, cx);
        }
        // Once the field is left, it shows the date it holds again, whatever
        // was typed. Checked here as well as on blur, which a window in the
        // background doesn't hear of.
        if !self.input.focus_handle(cx).is_focused(window) {
            self.restore_text(window, cx);
        }
    }

    /// What VoiceOver calls it, and whether it can be changed.
    pub fn set_look(&mut self, label: SharedString, disabled: bool, cx: &mut Context<Self>) {
        if self.label != label || self.disabled != disabled {
            self.label = label;
            self.disabled = disabled;
            cx.notify();
        }
    }

    fn restore_text(&self, window: &mut Window, cx: &mut Context<Self>) {
        let text = date_field_text(&self.value, self.time);
        if self.input.read(cx).value() != text {
            self.input
                .update(cx, |input, cx| input.set_value(text, window, cx));
        }
    }

    fn show_in_picker(&self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (date, time) = parse(value, self.time);
        self.calendar.update(cx, |calendar, cx| {
            calendar.set_date(Date::Single(date), window, cx)
        });
        if let Some(clock) = &self.clock {
            let time = time.unwrap_or(civil::Time::midnight());
            clock.update(cx, |clock, cx| clock.set_time(time, window, cx));
        }
    }

    fn change(&mut self, value: String, cx: &mut Context<Self>) {
        if value != self.value {
            self.value = value.clone();
            cx.emit(DateFieldEvent::Change(value));
        }
        cx.notify();
    }

    fn on_input(
        &mut self,
        input: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                let text = input.read(cx).value();
                // Text on its way to a date, or that isn't one, is left be.
                let value = match text.trim() {
                    "" => Some(String::new()),
                    text => typed_date_control(text, self.time),
                };
                if let Some(value) = value {
                    self.show_in_picker(&value, window, cx);
                    self.change(value, cx);
                }
            }
            // Leaving puts back the date the field holds.
            InputEvent::Blur => self.restore_text(window, cx),
            _ => {}
        }
    }

    fn on_pick(
        &mut self,
        _: &Entity<CalendarState>,
        CalendarEvent::Selected(date): &CalendarEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(date) = date.start() else {
            return;
        };
        let value = match &self.clock {
            Some(clock) => date.to_datetime(clock.read(cx).time()).strftime(DATE_TIME),
            None => date.strftime(DATE),
        };
        self.set_text(&value.to_string(), window, cx);
        self.change(value.to_string(), cx);
        // A time can be set next; a date alone is done.
        if !self.time {
            self.open = false;
            self.input.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    fn on_clock(
        &mut self,
        _: &Entity<TimeFieldState>,
        TimeFieldEvent::Change(time): &TimeFieldEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Without a date there's nothing to write yet, as in the picker.
        let Some(date) = parse(&self.value, true).0 else {
            return;
        };
        let value = date.to_datetime(*time).strftime(DATE_TIME).to_string();
        self.set_text(&value, window, cx);
        self.change(value, cx);
    }

    fn set_text(&self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = date_field_text(value, self.time);
        self.input
            .update(cx, |input, cx| input.set_value(text, window, cx));
    }

    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_text("", window, cx);
        self.show_in_picker("", window, cx);
        self.change(String::new(), cx);
    }
}

const DATE: &str = "%Y-%m-%d";
const DATE_TIME: &str = "%Y-%m-%dT%H:%M:%S";

/// The date and time in a picker value.
fn parse(value: &str, time: bool) -> (Option<civil::Date>, Option<civil::Time>) {
    if time {
        let parsed: Option<civil::DateTime> = value.parse().ok();
        (
            parsed.map(|parsed| parsed.date()),
            parsed.map(|parsed| parsed.time()),
        )
    } else {
        (value.parse().ok(), None)
    }
}

impl Render for DateField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let disabled = self.disabled;
        let clear = (!disabled && !self.value.is_empty()).then(|| {
            Button::new("clear")
                .ghost()
                .xsmall()
                .icon(IconName::X)
                .tab_stop(false)
                .tooltip("Clear")
                .accessibility_label(format!("Clear {}", self.label))
                .on_click(cx.listener(|this, _, window, cx| this.clear(window, cx)))
        });
        let (calendar, clock) = (self.calendar.clone(), self.clock.clone());
        let pick = format!("Choose {}", self.label);
        let picker = Popover::new("calendar")
            .anchor(Anchor::TopRight)
            .open(self.open && !disabled)
            .on_open_change(cx.listener(|this, open: &bool, _, cx| {
                this.open = *open;
                cx.notify();
            }))
            .trigger(
                Button::new("open-calendar")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Calendar)
                    .disabled(disabled)
                    .tooltip(pick.clone())
                    .accessibility_label(pick),
            )
            .content(move |_, _, cx| {
                let muted = cx.color(Token::TextMuted);
                v_flex()
                    .gap_2()
                    .child(Calendar::new(&calendar).small().w(px(196.)))
                    .children(clock.as_ref().map(|clock| {
                        h_flex()
                            .pt_2()
                            .gap_3()
                            .justify_between()
                            .border_t_1()
                            .border_color(cx.color(Token::BackgroundModifierBorder))
                            .child(div().text_xs().text_color(muted).child("Time"))
                            .child(TimeField::new(clock).small())
                    }))
            });
        Input::new(&self.input)
            .themed(cx)
            .aria_label(self.label.clone())
            .disabled(disabled)
            .suffix(h_flex().gap_0p5().children(clear).child(picker))
    }
}
