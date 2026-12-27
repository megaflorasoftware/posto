//! View C: every component is a row, and rows are all one height. Opening one
//! shows it alone, with room for its picture, props and text.

use super::parts::Part;
use super::{is_container, is_pill, text_of};
use crate::rich_text::document::{Frame, TextStyle};
use crate::rich_text::nodes::NodeRef;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _};
use gpui_kit::{prelude::*, *};
use posto_richtext::model::{Node, NodeKind};

const ROW: Pixels = px(52.);

impl Frame<'_> {
    pub(in crate::rich_text) fn outline_component(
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
        if !is_container(node) {
            return self.row(&part, cx);
        }
        let pills = super::components_in(node).all(is_pill);
        let children = match pills {
            true => self.arranged(&part, style, px(0.), window, cx).p_2(),
            false => self.rows(&part, style, window, cx),
        };
        let theme = cx.theme();
        let count = super::components_in(node).count();
        let shell = v_flex()
            .id(part.key("list"))
            .relative()
            .w_full()
            .border_1()
            .border_color(if part.selected {
                theme.ring
            } else {
                theme.border
            })
            .rounded(px(8.))
            .overflow_hidden()
            .child(self.nodes.record(position, false))
            .when(part.dragged, |list| list.opacity(0.4))
            .child(
                h_flex()
                    .relative()
                    .w_full()
                    .h(px(30.))
                    .gap_1p5()
                    .px_2()
                    .bg(theme.muted.opacity(0.6))
                    .border_b_1()
                    .border_color(theme.border)
                    .child(self.nodes.record(position, true))
                    .child(part.grip(cx))
                    .child(part.type_name(cx))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(count.to_string()),
                    )
                    .child(div().flex_1())
                    .children(part.add(cx))
                    .child(part.menu()),
            )
            .child(children);
        self.pressable(&part, shell).into_any_element()
    }

    /// A container's children, whatever the page does with them.
    fn rows(&self, part: &Part, style: &TextStyle, window: &mut Window, cx: &mut App) -> Div {
        let mut children = Vec::new();
        let mut position = part.position + 1;
        for slot in &part.node.content {
            let mut start = position + 1;
            for child in &slot.content {
                let element = self.block(child, start, style, None, window, cx);
                let nested = child.kind != NodeKind::MdxComponent || is_container(child);
                children.push(
                    div()
                        .w_full()
                        .when(!children.is_empty(), |row| {
                            row.border_t_1().border_color(cx.theme().border)
                        })
                        .when(nested, |row| row.p_2())
                        .child(element),
                );
                start += child.node_size();
            }
            position += slot.node_size();
        }
        v_flex().w_full().children(children)
    }

    fn row(&self, part: &Part, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let (muted, hover) = (theme.muted_foreground, theme.muted.opacity(0.6));
        let inside = self
            .doc
            .resolve(part.position)
            .is_ok_and(|position| position.depth() > 0);
        let lead = match part.picture(px(56.).into(), px(36.), true, cx) {
            Some(picture) => picture,
            None => h_flex()
                .flex_none()
                .size(px(36.))
                .justify_center()
                .rounded(theme.radius)
                .bg(theme.muted)
                .text_color(muted)
                .child(
                    part.icon(px(16.))
                        .unwrap_or_else(|| Icon::new(IconName::Component).small()),
                ),
        };
        let titled = part.label() != part.facts.name;
        let text = match text_of(&part.node) {
            text if !text.is_empty() => text,
            _ if titled => String::new(),
            _ if part.facts.has_props => "Nothing filled in yet".to_string(),
            _ => "Drawn by your site".to_string(),
        };
        let target = part.target.clone();
        let row = h_flex()
            .id(part.key("row"))
            .group(part.key("row"))
            .relative()
            .w_full()
            .h(ROW)
            .gap_2()
            .px_2()
            .when(!inside, |row| {
                row.border_1().border_color(theme.border).rounded(px(8.))
            })
            .when(part.selected, |row| row.bg(theme.primary.opacity(0.1)))
            .when(part.dragged, |row| row.opacity(0.4))
            .hover(|row| row.bg(hover))
            .child(self.nodes.record(part.position, false))
            .child(part.grip(cx))
            .child(
                h_flex()
                    .id(part.key("open"))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .gap_3()
                    .cursor_pointer()
                    .role(Role::Button)
                    .aria_label(format!("Open {}", part.label()))
                    .on_drag(part.drag(), |dragged, _, _, cx| cx.new(|_| dragged.clone()))
                    .on_click(move |_, window, cx| open(&target, window, cx))
                    .child(lead)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(part.label()),
                            )
                            .when(!text.is_empty(), |words| {
                                words.child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(SharedString::from(text)),
                                )
                            }),
                    )
                    .children(part.facts.subtitle.clone().map(|subtitle| {
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(muted)
                            .child(subtitle)
                    }))
                    .child(Icon::new(IconName::ChevronRight).xsmall().text_color(muted)),
            )
            .child(part.menu());
        self.pressable(part, row).into_any_element()
    }

    /// The component that's open, instead of the document.
    pub(in crate::rich_text) fn opened_component(
        &self,
        style: &TextStyle,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Div> {
        let position = self.ids.position(self.opened?)?;
        let node = self.doc.node_at(position)?.clone();
        let part = self.part(&node, position, window, cx);
        let form = (self.host).card_form(part.target.clone(), &node, window, cx);
        let text =
            (!node.content.is_empty()).then(|| self.arranged(&part, style, px(14.), window, cx));
        let source = self.host.source(&node);
        let (holder, siblings) = self.siblings(position);
        let at = siblings.iter().position(|sibling| *sibling == position)?;
        let theme = cx.theme();
        let (border, muted) = (theme.border, theme.muted_foreground);
        let step = |name: &'static str, icon: IconName, to: Option<usize>| {
            let to = to.and_then(|to| siblings.get(to).copied());
            let to = to.map(|to| self.reference(to));
            Button::new(name)
                .ghost()
                .xsmall()
                .icon(icon)
                .tooltip(name)
                .accessibility_label(name)
                .disabled(to.is_none())
                .on_click(move |_, window, cx| {
                    if let Some(to) = &to {
                        open(to, window, cx);
                    }
                })
        };
        let editor = self.editor.clone();
        let crumbs = h_flex()
            .w_full()
            .gap_1p5()
            .pb_3()
            .border_b_1()
            .border_color(border)
            .text_sm()
            .child(
                Button::new("close-component")
                    .outline()
                    .small()
                    .icon(IconName::ArrowLeft)
                    .label("Page")
                    .accessibility_label("Back to the page")
                    .on_click(move |_, window, cx| {
                        editor
                            .update(cx, |editor, cx| editor.close_component(window, cx))
                            .ok();
                    }),
            )
            .children(holder.map(|holder| {
                h_flex()
                    .gap_1p5()
                    .text_color(muted)
                    .child(holder)
                    .child(Icon::new(IconName::ChevronRight).xsmall())
            }))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(part.label()),
            )
            .child(div().flex_1())
            .when(siblings.len() > 1, |crumbs| {
                crumbs
                    .child(div().text_xs().text_color(muted).child(format!(
                        "{} of {}",
                        at + 1,
                        siblings.len()
                    )))
                    .child(step("Previous", IconName::ChevronUp, at.checked_sub(1)))
                    .child(step("Next", IconName::ChevronDown, Some(at + 1)))
            })
            .child(part.menu());
        let heading = |text: &'static str| {
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(muted)
                .child(text)
        };
        let own = |element: Div| {
            element
                .cursor_default()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        };
        Some(
            v_flex()
                .w_full()
                .gap_5()
                .child(own(div()).child(crumbs))
                .children(part.picture(relative(1.).into(), px(220.), false, cx))
                .when(form.is_none() && text.is_none(), |page| {
                    page.child(heading(
                        "Your site draws this one. There's nothing to edit here.",
                    ))
                })
                .children(form.map(|form| own(div()).w_full().child(form)))
                .children(text.map(|text| {
                    v_flex().gap_2().child(heading("Content")).child(
                        div()
                            .w_full()
                            .p_3()
                            .border_1()
                            .border_color(border)
                            .rounded(px(8.))
                            .child(text),
                    )
                }))
                .child(
                    own(v_flex().gap_2())
                        .child(heading("In the file"))
                        .child(super::parts::source_block(source, cx)),
                ),
        )
    }

    /// The name of what holds a component, and where all its components are.
    fn siblings(&self, position: usize) -> (Option<SharedString>, Vec<usize>) {
        let Ok(resolved) = self.doc.resolve(position) else {
            return (None, vec![position]);
        };
        let depth = resolved.depth();
        let holder = depth.checked_sub(1).and_then(|depth| {
            let name = resolved.node(depth).attrs.get("name")?.as_str()?;
            Some(name.to_string().into())
        });
        let mut at = resolved.start(depth);
        let mut siblings = Vec::new();
        for child in &resolved.parent().content {
            if child.kind == NodeKind::MdxComponent {
                siblings.push(at);
            }
            at += child.node_size();
        }
        (holder, siblings)
    }
}

fn open(target: &NodeRef, window: &mut Window, cx: &mut App) {
    let id = target.id;
    target
        .editor
        .update(cx, |editor, cx| editor.open_component(id, window, cx))
        .ok();
}
