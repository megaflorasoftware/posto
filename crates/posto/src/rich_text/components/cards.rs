//! View A: today's cards, refined. A card says what it is and shows its text
//! and picture. Its props stay behind the header until they're wanted.

use super::parts::Part;
use super::{components_in, is_container, is_pill, Arrange};
use crate::rich_text::document::{Frame, TextStyle};
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{prelude::*, *};
use posto_richtext::model::Node;

const PICTURE: Size<Pixels> = Size {
    width: px(96.),
    height: px(64.),
};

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
        if is_pill(node) && part.facts.title.is_none() {
            return self.pill(&part, style, window, cx);
        }
        let container = is_container(node);
        let tile = matches!(self.arrangement_around(position), Some(Arrange::Grid(_)));
        let header = self.card_a_header(&part, container, tile, cx);
        let open = !self.small && self.unfolded.contains(&part.target.id);
        let form = open
            .then(|| (self.host).card_form(part.target.clone(), node, window, cx))
            .flatten()
            .map(|form| {
                // Its clicks and menus are its own.
                div()
                    .w_full()
                    .cursor_default()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .p_3()
                    .bg(cx.theme().muted.opacity(0.5))
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(form)
            });
        let theme = cx.theme();
        let (ring, border, radius) = (theme.ring, theme.border, theme.radius);
        let shell = v_flex()
            .id(part.key("card"))
            .group("component")
            .relative()
            .w_full()
            .child(self.nodes.record(position, false))
            .when(part.dragged, |card| card.opacity(0.4));
        if container {
            // Not another box: a rail beside what it holds.
            let children = self.arranged(&part, style, px(8.), window, cx);
            let shell = shell
                .child(header)
                .children(form)
                .child(
                    v_flex()
                        .ml(px(7.))
                        .pl_3()
                        .py_1()
                        .border_l_1()
                        .border_color(if part.selected { ring } else { border })
                        .child(children),
                )
                .child(h_flex().pl_3().children(part.add(cx)));
            return self.pressable(&part, shell).into_any_element();
        }
        let body = (!self.small).then(|| {
            let text =
                (!node.content.is_empty()).then(|| self.arranged(&part, style, px(8.), window, cx));
            let picture = match tile {
                true => part.picture(relative(1.).into(), px(110.), true, cx),
                false => part.picture(PICTURE.width.into(), PICTURE.height, true, cx),
            };
            let subtitle = part.facts.subtitle.clone().filter(|_| tile);
            let subtitle = subtitle.map(|subtitle| {
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(subtitle)
            });
            let facts = [part.entries(cx), part.links(cx)];
            let empty = text.is_none() && facts.iter().all(Option::is_none) && picture.is_none();
            (!empty).then(|| {
                div()
                    .w_full()
                    .flex()
                    .when(tile, |body| body.flex_col())
                    .items_start()
                    .gap_3()
                    .px_3()
                    .pb_3()
                    .children(picture)
                    .child(
                        v_flex()
                            .when(tile, |words| words.w_full())
                            .when(!tile, |words| words.flex_1().min_w_0())
                            .gap_2()
                            .children(subtitle)
                            .children(text)
                            .children(facts.into_iter().flatten()),
                    )
            })
        });
        let shell = shell
            .border_1()
            .border_color(if part.selected { ring } else { border })
            .rounded(radius)
            .bg(cx.theme().background)
            .child(header)
            .children(body.flatten())
            .children(form);
        self.pressable(&part, shell).into_any_element()
    }

    fn card_a_header(&self, part: &Part, container: bool, tile: bool, cx: &App) -> Stateful<Div> {
        let theme = cx.theme();
        let (muted, hover) = (theme.muted_foreground, theme.muted);
        let id = part.target.id;
        let open = self.unfolded.contains(&id);
        let editor = self.editor.clone();
        let count = container.then(|| components_in(&part.node).count());
        let title = match container {
            true => part.type_name(cx),
            false => div()
                .min_w_0()
                .truncate()
                .text_size(px(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(part.label()),
        };
        let named = part.label() != part.facts.name;
        let chevron = match open {
            true => IconName::ChevronDown,
            false => IconName::ChevronRight,
        };
        let has_props = part.facts.has_props;
        h_flex()
            .id(part.key("header"))
            .relative()
            .w_full()
            .min_h(if container { px(28.) } else { px(40.) })
            .gap_1p5()
            .when(!container, |header| header.px_2())
            .rounded(theme.radius)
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
                            .aria_label(format!("{verb} props of {}", part.label()))
                            .hover(|title| title.bg(hover))
                            .on_click(move |_, _, cx| {
                                editor
                                    .update(cx, |editor, cx| editor.toggle_unfolded(id, cx))
                                    .ok();
                            })
                    })
                    .children(part.icon(px(16.)))
                    .child(title)
                    .children(
                        part.facts
                            .subtitle
                            .clone()
                            .filter(|_| !tile)
                            .map(|subtitle| {
                                div()
                                    .flex_none()
                                    .text_sm()
                                    .text_color(muted)
                                    .child(subtitle)
                            }),
                    )
                    .children(count.map(|count| {
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(format!("{count} items"))
                    }))
                    .child(div().flex_1())
                    .when(named && !container && !tile, |title| {
                        title.child(part.type_name(cx))
                    })
                    .when(has_props, |title| {
                        title.child(Icon::new(chevron).xsmall().text_color(muted))
                    }),
            )
            .child(part.menu())
    }
}
