//! View C: every component is a row, and rows are all one height. Opening one
//! shows it alone, with room for its picture, props and text.

use super::parts::Part;
use super::text_of;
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
        if !part.is_container() {
            return self.row(&part, cx);
        }
        let content = self.slots(&part, style, px(6.), true, window, cx);
        let count = super::components_in(node).count();
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.border);
        let target = part.target.clone();
        let shell = v_flex()
            .id(part.key("list"))
            .relative()
            .w_full()
            .border_1()
            .border_color(if part.selected { theme.ring } else { border })
            .rounded(px(8.))
            .overflow_hidden()
            .child(self.nodes.record(position, false))
            .when(part.dragged, |list| list.opacity(0.4))
            .child(
                h_flex()
                    .relative()
                    .w_full()
                    .h(px(32.))
                    .gap_1p5()
                    .px_2()
                    .bg(theme.muted.opacity(0.6))
                    .border_b_1()
                    .border_color(border)
                    .child(self.nodes.record(position, true))
                    .child(part.grip(cx))
                    .child(
                        h_flex()
                            .id(part.key("open-list"))
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .gap_2()
                            .cursor_pointer()
                            .role(Role::Button)
                            .aria_label(format!("Open {}", part.title()))
                            .on_drag(part.drag(), |dragged, _, _, cx| cx.new(|_| dragged.clone()))
                            .on_click(move |_, window, cx| open(&target, window, cx))
                            .child(part.heading(cx))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(format!("{count} inside")),
                            )
                            .child(div().flex_1())
                            .child(Icon::new(IconName::ChevronRight).xsmall().text_color(muted)),
                    )
                    .child(part.menu()),
            )
            .child(content.p_2());
        self.pressable(&part, shell).into_any_element()
    }

    fn row(&self, part: &Part, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let (muted, hover) = (theme.muted_foreground, theme.muted.opacity(0.6));
        let text = match text_of(&part.node) {
            text if text.is_empty() => part.values_line(),
            text => text,
        };
        let target = part.target.clone();
        let row = h_flex()
            .id(part.key("row"))
            .relative()
            .w_full()
            .h(ROW)
            .gap_2()
            .px_2()
            .border_1()
            .border_color(if part.selected {
                theme.ring
            } else {
                theme.border
            })
            .rounded(theme.radius)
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
                    .aria_label(format!("Open {}", part.title()))
                    .on_drag(part.drag(), |dragged, _, _, cx| cx.new(|_| dragged.clone()))
                    .on_click(move |_, window, cx| open(&target, window, cx))
                    .children(part.picture(px(52.).into(), px(34.), cx))
                    .child(v_flex().flex_1().min_w_0().child(part.heading(cx)).when(
                        !text.is_empty(),
                        |words| {
                            words.child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(SharedString::from(text)),
                            )
                        },
                    ))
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
        let text = part
            .takes_content()
            .then(|| self.slots(&part, style, px(10.), true, window, cx));
        let source = self.host.source(&node);
        let siblings = self.siblings(position);
        let around = self.around(position);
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
            .children(around.into_iter().map(|(target, name)| {
                let key = SharedString::from(format!("around-{}", target.id.0));
                h_flex()
                    .text_color(muted)
                    .child(
                        Button::new(key)
                            .ghost()
                            .xsmall()
                            .label(name)
                            .on_click(move |_, window, cx| open(&target, window, cx)),
                    )
                    .child(Icon::new(IconName::ChevronRight).xsmall())
            }))
            .child(part.heading(cx))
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
                .children(part.picture(relative(1.).into(), px(220.), cx))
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

    /// The components around one, from the outside in.
    fn around(&self, position: usize) -> Vec<(NodeRef, SharedString)> {
        let Ok(resolved) = self.doc.resolve(position) else {
            return Vec::new();
        };
        let depths = 1..=resolved.depth();
        let names = depths.filter_map(|depth| {
            let name = resolved.node(depth).attrs.get("name")?.as_str()?;
            let target = self.reference(resolved.before(depth));
            Some((target, name.to_string().into()))
        });
        names.collect()
    }

    /// Where the components beside one are, and itself.
    fn siblings(&self, position: usize) -> Vec<usize> {
        let Ok(resolved) = self.doc.resolve(position) else {
            return vec![position];
        };
        let mut at = resolved.start(resolved.depth());
        let mut siblings = Vec::new();
        for child in &resolved.parent().content {
            if child.kind == NodeKind::MdxComponent {
                siblings.push(at);
            }
            at += child.node_size();
        }
        siblings
    }
}

fn open(target: &NodeRef, window: &mut Window, cx: &mut App) {
    let id = target.id;
    target
        .editor
        .update(cx, |editor, cx| editor.open_component(id, window, cx))
        .ok();
}
