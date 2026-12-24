use gpui_kit::component::input::{Escape, Input, InputEvent, InputState};
use gpui_kit::component::Sizable as _;
use gpui_kit::{prelude::*, *};
use posto_engine::editor_pane::{filename_commit, FilenameCommit};

/// The user wants this name for the file.
pub struct Renamed(pub String);

/// The open file's name, which renames it once the user is done typing.
pub struct Filename {
    current: String,
    /// What the field was last given, so typing isn't overwritten.
    stale: bool,
    /// The name last asked for, so leaving the field after Enter doesn't ask
    /// again while the file is being renamed.
    asked: Option<String>,
    input: Entity<InputState>,
}

impl EventEmitter<Renamed> for Filename {}

impl Filename {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => {
                this.commit(cx);
                window.blur(cx);
            }
            InputEvent::Blur => this.commit(cx),
            InputEvent::Change | InputEvent::Focus => this.asked = None,
        })
        .detach();
        Self {
            current: String::new(),
            stale: false,
            asked: None,
            input,
        }
    }

    /// Shows the file's name, unless it's the one already here.
    pub fn show(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.current != name || self.stale {
            self.current = name.to_string();
            self.stale = false;
            self.input.update(cx, |input, cx| {
                input.set_value(name.to_string(), window, cx)
            });
        }
    }

    /// Goes back to the file's real name.
    pub fn reset(&mut self, cx: &mut Context<Self>) {
        self.stale = true;
        cx.notify();
    }

    fn commit(&mut self, cx: &mut Context<Self>) {
        match filename_commit(&self.input.read(cx).value(), &self.current) {
            FilenameCommit::Unchanged => {}
            FilenameCommit::Reset => self.reset(cx),
            FilenameCommit::Rename(name) if self.asked.as_ref() == Some(&name) => {}
            FilenameCommit::Rename(name) => {
                self.asked = Some(name.clone());
                cx.emit(Renamed(name));
            }
        }
    }
}

impl Render for Filename {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.stale {
            let current = self.current.clone();
            self.show(&current, window, cx);
        }
        div()
            .on_action(cx.listener(|this, _: &Escape, window, cx| {
                this.reset(cx);
                window.blur(cx);
            }))
            .child(
                Input::new(&self.input)
                    .small()
                    .appearance(false)
                    .text_align(TextAlign::Center)
                    .font_weight(FontWeight::BOLD)
                    .aria_label("Filename"),
            )
    }
}
