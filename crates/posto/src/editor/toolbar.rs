//! The formatting controls over the body editor.

use super::body::{BodyEditor, BodyEvent};
use super::column;
use crate::rich_text::components::ComponentView;
use crate::ui::icon_toggle;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::popover::Popover;
use gpui_kit::component::{
    h_flex, ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _,
};
use gpui_kit::{prelude::*, *};
use posto_richtext::commands::active::{active_state, ActiveState};
use posto_richtext::commands::Command;
use posto_richtext::model::Attrs;

pub const TOOLBAR_HEIGHT: Pixels = px(38.);

impl BodyEditor {
    pub(super) fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.rich.read(cx).state();
        let active = active_state(state);
        let (can_undo, can_redo) = (state.undo_depth() > 0, state.redo_depth() > 0);
        let headings = [
            (1, IconName::Heading1, "Heading 1"),
            (2, IconName::Heading2, "Heading 2"),
            (3, IconName::Heading3, "Heading 3"),
            (4, IconName::Heading4, "Heading 4"),
        ]
        .map(|(level, icon, label)| {
            let on = active.heading == Some(level);
            self.control(icon, label, on, Command::ToggleHeading { level }, cx)
        });
        let marks = [
            (IconName::Bold, "Bold", active.bold, Command::ToggleBold),
            (
                IconName::Italic,
                "Italic",
                active.italic,
                Command::ToggleItalic,
            ),
            (
                IconName::Strikethrough,
                "Strikethrough",
                active.strike,
                Command::ToggleStrike,
            ),
        ]
        .map(|(icon, label, on, command)| self.control(icon, label, on, command, cx));
        let code = Command::ToggleCodeBlock {
            attrs: Attrs::new(),
        };
        let blocks = [
            (
                IconName::List,
                "Bullet list",
                active.bullet_list,
                Command::ToggleBulletList,
            ),
            (
                IconName::ListOrdered,
                "Ordered list",
                active.ordered_list,
                Command::ToggleOrderedList,
            ),
            (
                IconName::TextQuote,
                "Blockquote",
                active.blockquote,
                Command::ToggleBlockquote,
            ),
            (IconName::SquareCode, "Code block", active.code_block, code),
            (
                IconName::Minus,
                "Horizontal line",
                false,
                Command::SetHorizontalRule,
            ),
        ]
        .map(|(icon, label, on, command)| self.control(icon, label, on, command, cx));
        let history = [
            (IconName::Undo2, "Undo", can_undo, Command::Undo),
            (IconName::Redo2, "Redo", can_redo, Command::Redo),
        ]
        .map(|(icon, label, can, command)| {
            self.control(icon, label, false, command, cx).disabled(!can)
        });

        let controls = column()
            .id("body-toolbar")
            .role(Role::Toolbar)
            .aria_label("Formatting")
            .flex_row()
            .items_center()
            .h_full()
            .px_3()
            .gap_3()
            .overflow_x_scroll()
            // Up and down is for the page.
            .restrict_scroll_to_axis()
            .child(group(headings))
            .child(group(marks))
            .child(group(blocks))
            .child(
                group([self.link_control(&active, cx).into_any_element()])
                    .child(
                        self.control(
                            IconName::Unlink,
                            "Remove link",
                            false,
                            Command::UnsetLink,
                            cx,
                        )
                        .disabled(!active.link),
                    )
                    .child(
                        self.insert_button(IconName::Image, "Insert media", cx)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(BodyEvent::PickMedia))),
                    )
                    .child(
                        self.insert_button(IconName::CodeXml, "Insert HTML", cx)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.insert_html(window, cx)),
                            ),
                    )
                    .when(self.component_source(cx).is_some(), |group| {
                        group.child(
                            self.insert_button(IconName::Blocks, "Insert component", cx)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.pick_component(window, cx)
                                })),
                        )
                    }),
            )
            .child(group(history));
        // Beside the controls, which scroll in a narrow pane.
        let switch = self.component_source(cx).is_some();
        let switch = switch.then(|| div().flex_none().pr_2().child(self.view_switch(cx)));
        div()
            .h(TOOLBAR_HEIGHT)
            .w_full()
            .bg(cx.theme().background)
            .border_b_1()
            .border_color(cx.theme().border)
            // Clicks here must not reach the text underneath, but scrolling must:
            // the page moves under the pointer until this is what it's on.
            .block_mouse_except_scroll()
            .flex()
            .items_center()
            .child(div().flex_1().min_w_0().h_full().child(controls))
            .children(switch)
    }

    /// Chooses between the ways to show components that are being tried.
    fn view_switch(&self, cx: &mut Context<Self>) -> Div {
        let current = ComponentView::get(cx);
        let choices = ComponentView::ALL.map(|(view, label, hint)| {
            Button::new(label)
                .ghost()
                .xsmall()
                .label(label)
                .tooltip(hint)
                .accessibility_label(hint)
                .selected(view == current)
                .tab_stop(false)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.set_global(view);
                    this.rich.update(cx, |rich, cx| rich.reset_views(cx));
                    cx.notify();
                }))
        });
        group(choices)
            .p_0p5()
            .rounded(cx.theme().radius)
            .bg(cx.theme().muted)
    }

    fn control(
        &self,
        icon: IconName,
        label: &'static str,
        on: bool,
        command: Command,
        cx: &mut Context<Self>,
    ) -> Button {
        icon_toggle(label, icon, label, on, cx)
            .tab_stop(false)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.run(std::slice::from_ref(&command), window, cx);
            }))
    }

    fn insert_button(&self, icon: IconName, label: &'static str, cx: &App) -> Button {
        icon_toggle(label, icon, label, false, cx).tab_stop(false)
    }

    fn link_control(&self, active: &ActiveState, cx: &mut Context<Self>) -> impl IntoElement {
        let editor = cx.entity().downgrade();
        let input = self.link_input.clone();
        Popover::new("link-editor")
            .open(self.editing_link)
            .on_open_change({
                let editor = editor.clone();
                move |open, window, cx| {
                    let open = *open;
                    editor
                        .update(cx, |editor, cx| match open {
                            true => editor.edit_link(window, cx),
                            false => editor.close_link_editor(window, cx),
                        })
                        .ok();
                }
            })
            .trigger(icon_toggle("link", IconName::Link, "Link", active.link, cx))
            .content(move |_, _, _| {
                let editor = editor.clone();
                h_flex()
                    .gap_2()
                    .w(px(320.))
                    .child(Input::new(&input).aria_label("Link address"))
                    .child(Button::new("save-link").primary().label("Save").on_click(
                        move |_, window, cx| {
                            editor
                                .update(cx, |editor, cx| editor.save_link(window, cx))
                                .ok();
                        },
                    ))
            })
    }
}

fn group(controls: impl IntoIterator<Item = impl IntoElement>) -> Div {
    h_flex().flex_none().gap_0p5().children(controls)
}
