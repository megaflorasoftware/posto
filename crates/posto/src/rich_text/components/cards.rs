//! View A: today's cards, refined. A card says which component it is, what
//! it's given, and shows its text. Its props are edited behind the header.

use super::components_in;
use super::parts::Part;
use crate::rich_text::document::{Frame, TextStyle};
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{prelude::*, *};
use posto_richtext::model::Node;

impl Frame<'_> {
    pub(in crate::rich_text) fn card_a(
        &self,
        node: &Node,
        position: usize,
        style: &TextStyle,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let part = self.part(node, position, window, cx);
        let container = part.is_container();
        let open = !self.small && self.unfolded.contains(&part.target.id);
        let form = open
            .then(|| (self.host).card_form(part.target.clone(), node, window, cx))
            .flatten();
        let theme = cx.theme();
        let (ring, border, radius) = (theme.ring, theme.border, theme.radius);
        let form = form.map(|form| {
            // Its clicks and menus are its own.
            div()
                .w_full()
                .cursor_default()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .p_3()
                .bg(cx.theme().muted.opacity(0.5))
                .border_y_1()
                .border_color(border)
                .child(form)
        });
        let shell = v_flex()
            .id(part.key("card"))
            .relative()
            .w_full()
            .child(self.nodes.record(position, false))
            .when(part.dragged, |card| card.opacity(0.4))
            .child(self.card_a_header(&part, cx))
            .children(form);
        // Room for the line that adds something in between.
        let gap = if self.small { px(6.) } else { px(16.) };
        // A container keeps what it holds in sight while something is dragged.
        let content = (container || !self.small && part.takes_content())
            .then(|| self.slots(&part, style, gap, container || open, window, cx));
        if container {
            // Not another box: a rail beside what it holds.
            let shell = shell.child(
                v_flex()
                    .ml(px(7.))
                    .pl_3()
                    .py_1()
                    .border_l_1()
                    .border_color(if part.selected { ring } else { border })
                    .children(content),
            );
            return self.pressable(&part, shell).into_any_element();
        }
        let picture = part.picture(px(96.).into(), px(64.), cx);
        let values = part.values(cx).filter(|_| !open);
        let bare = content.is_none() && picture.is_none() && values.is_none();
        let shell = shell
            .border_1()
            .border_color(if part.selected { ring } else { border })
            .rounded(radius)
            .overflow_hidden()
            .bg(cx.theme().background)
            .when(!self.small && !bare, |card| {
                card.child(
                    div()
                        .w_full()
                        .flex()
                        .items_start()
                        .gap_3()
                        .px_3()
                        .pb_3()
                        .when(open, |body| body.pt_3())
                        .children(picture)
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_2()
                                .children(content)
                                .children(values),
                        ),
                )
            });
        self.pressable(&part, shell).into_any_element()
    }

    fn card_a_header(&self, part: &Part, cx: &App) -> Stateful<Div> {
        let theme = cx.theme();
        let (muted, hover) = (theme.muted_foreground, theme.muted);
        let id = part.target.id;
        let open = self.unfolded.contains(&id);
        let editor = self.editor.clone();
        let container = part.is_container();
        let count = components_in(&part.node).count();
        let chevron = match open {
            true => IconName::ChevronDown,
            false => IconName::ChevronRight,
        };
        let has_props = part.facts.has_props;
        h_flex()
            .id(part.key("header"))
            .relative()
            .w_full()
            .min_h(if container { px(28.) } else { px(38.) })
            .gap_1p5()
            .when(!container, |header| header.px_2())
            .child(self.nodes.record(part.position, true))
            .child(part.grip(cx))
            .child(
                h_flex()
                    .id(part.key("title"))
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .px_1()
                    .py_0p5()
                    .rounded(theme.radius)
                    .on_drag(part.drag(), |dragged, _, _, cx| cx.new(|_| dragged.clone()))
                    .when(has_props, |title| {
                        let verb = if open { "Hide" } else { "Edit" };
                        title
                            .cursor_pointer()
                            .role(Role::Button)
                            .aria_label(format!("{verb} props of {}", part.title()))
                            .hover(|title| title.bg(hover))
                            .on_click(move |_, _, cx| {
                                editor
                                    .update(cx, |editor, cx| editor.toggle_unfolded(id, cx))
                                    .ok();
                            })
                    })
                    .child(part.heading(cx))
                    .when(count > 0, |title| {
                        title.child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child(format!("{count} inside")),
                        )
                    })
                    .child(div().flex_1())
                    .when(has_props, |title| {
                        title.child(Icon::new(chevron).xsmall().text_color(muted))
                    }),
            )
            .child(part.menu())
    }
}
