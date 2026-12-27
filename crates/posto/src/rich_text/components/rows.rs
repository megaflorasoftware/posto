//! Components as rows: one by itself, or a list of those that another holds.
//! A row says what tells a component from others, and opens to its props.

use super::parts::Part;
use crate::rich_text::document::Frame;
use crate::rich_text::look::{self, TextStyle};
use crate::theme::{ActiveColors as _, Token};
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{prelude::*, *};
use posto_richtext::model::{Node, NodeKind};
use serde_json::Value;

/// Of a row's title.
const LINE: Pixels = px(24.);
/// How far from a row's edge a press puts the caret beside it.
const EDGE: Pixels = px(5.);
const PICTURE: Size<Pixels> = Size {
    width: px(72.),
    height: px(48.),
};

impl Frame<'_> {
    /// A component by itself in the page.
    pub(in crate::rich_text) fn component(
        &self,
        node: &Node,
        position: usize,
        style: &TextStyle,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let part = self.part(node, position, window, cx);
        let own = style.on_page(cx);
        let row = match part.is_container() {
            // On something else than the page, it needs a page of its own.
            true if style.below.is_some() => {
                let inner = self.container(&part, &own, window, cx);
                div().p_2().child(inner).into_any_element()
            }
            true => return self.container(&part, style, window, cx),
            false => self.row(&part, true, Ends::BOTH, &own, window, cx),
        };
        list([row], cx).into_any_element()
    }

    /// One that's there for others: its name, and a list of what it holds.
    fn container(
        &self,
        part: &Part,
        style: &TextStyle,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let form = self.form(part, Ends::BOTH, window, cx);
        let slots = self.slots(part, style, window, cx);
        let (border, ring) = (
            cx.color(Token::BackgroundModifierBorder),
            cx.color(Token::BackgroundModifierBorderFocus),
        );
        let title = h_flex()
            .min_w_0()
            .gap_2()
            .child(part.heading(true, cx))
            .child(div().flex_1())
            .child(self.values(part, LINE, cx));
        let header = h_flex()
            .relative()
            .w_full()
            .min_h(px(28.))
            .gap_1p5()
            .child(self.nodes.record(part.position, true))
            .child(part.grip(cx))
            .child(self.toggle(part, "title", title.flex_1(), cx))
            .child(part.menu());
        let shell = v_flex()
            .id(part.key("container"))
            .relative()
            .w_full()
            .when(part.dragged, |shell| shell.opacity(0.4))
            .child(self.nodes.record(part.position, false))
            .child(header)
            .children(form.map(|form| list([form.into_any_element()], cx).ml(px(20.))))
            .child(
                div()
                    .ml(px(7.))
                    .pl_3()
                    .py_1()
                    .border_l_1()
                    .border_color(if part.selected { ring } else { border })
                    .child(slots),
            );
        self.pressable(part, shell).into_any_element()
    }

    /// What's in a component's slots, one after the other, each with its name
    /// if it has one.
    fn slots(&self, part: &Part, style: &TextStyle, window: &mut Window, cx: &mut App) -> Div {
        let container = part.is_container();
        let mut slots = Vec::new();
        let mut position = part.position + 1;
        for (index, slot) in part.node.content.iter().enumerate() {
            let content = self.slot(slot, position + 1, style, window, cx);
            position += slot.node_size();
            let name = slot.attrs.get("slot").and_then(Value::as_str);
            let name = name.map(|name| {
                div()
                    .text_xs()
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_color(cx.color(Token::TextMuted))
                    .child(name.to_string())
            });
            slots.push(
                v_flex()
                    .w_full()
                    .gap_1()
                    .children(name)
                    .child(content)
                    .when(container, |slot| slot.child(part.adders(index).pt_1())),
            );
        }
        v_flex().w_full().gap_2().children(slots)
    }

    /// Text as text, and components next to each other as a list.
    fn slot(
        &self,
        slot: &Node,
        start: usize,
        style: &TextStyle,
        window: &mut Window,
        cx: &mut App,
    ) -> Div {
        let is_component = |node: &Node| node.kind == NodeKind::MdxComponent;
        if !slot.content.iter().any(|node| is_component(node)) {
            return self.stacked(slot, start, style, px(8.), window, cx);
        }
        // Their names only tell them apart when they aren't all the same.
        let mut names = slot
            .content
            .iter()
            .filter_map(|node| node.attrs.get("name"));
        let first = names.next();
        let alike = names.all(|name| Some(name) == first);
        let mut position = start;
        let mut blocks = Vec::new();
        let mut rows = Vec::new();
        for (index, child) in slot.content.iter().enumerate() {
            if is_component(child) {
                let part = self.part(child, position, window, cx);
                let row = match part.is_container() {
                    true => {
                        let inner = self.container(&part, style, window, cx);
                        div().p_2().child(inner).into_any_element()
                    }
                    false => {
                        let next = slot.content.get(index + 1);
                        let ends = Ends {
                            first: rows.is_empty(),
                            last: !next.is_some_and(|next| is_component(next)),
                        };
                        self.row(&part, !alike, ends, style, window, cx)
                    }
                };
                let end = position + child.node_size();
                let last = index + 1 == slot.content.len();
                let strip = |at| self.gap_strip(at, EDGE, cx);
                let above = self.takes_gap(position).then(|| strip(position).top_0());
                let below = (last && self.takes_gap(end)).then(|| strip(end).bottom_0());
                let row = div().relative().w_full().child(row);
                rows.push(row.children(above).children(below).into_any_element());
            } else {
                if !rows.is_empty() {
                    blocks.push(list(std::mem::take(&mut rows), cx).into_any_element());
                }
                blocks.push(self.block(child, position, style, None, window, cx));
            }
            position += child.node_size();
        }
        if !rows.is_empty() {
            blocks.push(list(rows, cx).into_any_element());
        }
        v_flex().w_full().gap_2().children(blocks)
    }

    /// `named` puts the component's own name on it. With that or a label it has
    /// a line for them above its text. Otherwise its text is what it's known by.
    fn row(
        &self,
        part: &Part,
        named: bool,
        ends: Ends,
        style: &TextStyle,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let id = part.target.id;
        let open = self.unfolded.contains(&id);
        // It's below the title, so never at the top.
        let below = Ends {
            first: false,
            ..ends
        };
        let form = self.form(part, below, window, cx);
        let headed = named || part.facts.label.is_some() || !part.takes_content();
        let text = part
            .takes_content()
            .then(|| self.slots(part, style, window, cx));
        let (below, beside) = match headed {
            true => (text, None),
            false => (None, text),
        };
        // An opened one has it among its props.
        let picture = (!open).then(|| self.picture(part, cx)).flatten();
        // Themes have a solid color for what's chosen in a list, which the row's quiet
        // text and what's in it may not be readable on.
        let tint = cx.color(Token::InteractiveAccent).opacity(0.08);
        // Beside its text, the rest is level with the first line of that.
        let height = match part.node.content.first() {
            Some(slot) if !headed => look::first_line(slot, style, cx),
            _ => LINE,
        };
        let values = self.values(part, height, cx);
        // What takes drops beside the component. Its text takes them itself.
        let header = |element: Div| {
            let record = self.nodes.record(part.position, true);
            element.relative().child(record)
        };
        let line = h_flex().w_full().items_start().gap_2();
        let line = if headed { header(line) } else { line };
        let line = match beside {
            None => line.child(
                self.toggle(
                    part,
                    "title",
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .h(LINE)
                        .gap_3()
                        .child(part.heading(named, cx).flex_none().max_w(relative(0.7)))
                        .child(div().flex_1())
                        .child(values),
                    cx,
                ),
            ),
            Some(text) => line
                .child(div().flex_1().min_w_0().child(text))
                .child(self.toggle(part, "props", values.flex_none().max_w(relative(0.4)), cx)),
        };
        let row = v_flex()
            .id(part.key("row"))
            .relative()
            .w_full()
            .when(part.selected, |row| ends.round(row.bg(tint), cx))
            .when(part.dragged, |row| row.opacity(0.4))
            .child(self.nodes.record(part.position, false))
            .child(
                h_flex()
                    .w_full()
                    .items_start()
                    .gap_2()
                    .px_2()
                    .py_1p5()
                    .child({
                        let grip = h_flex().h(height).child(part.grip(cx));
                        if headed {
                            grip
                        } else {
                            header(grip)
                        }
                    })
                    .children(picture)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(line)
                            .children(below),
                    )
                    .child(h_flex().h(height).child(part.menu())),
            )
            .children(form)
            .when(part.selected, |row| {
                // Over the row, whose size stays as it is.
                let ring = div().absolute().inset_0().border_1();
                let color = cx.color(Token::BackgroundModifierBorderFocus);
                row.child(ends.round(ring.border_color(color), cx))
            });
        self.pressable(part, row).into_any_element()
    }

    /// A component's props on one line, while it's closed.
    fn values(&self, part: &Part, height: Pixels, cx: &App) -> Div {
        let open = self.unfolded.contains(&part.target.id);
        h_flex()
            .min_w_0()
            .h(height)
            .gap_1()
            .text_xs()
            .text_color(cx.color(Token::TextMuted))
            .when(!open, |values| {
                values.child(div().min_w_0().truncate().child(part.values_line()))
            })
            .when(part.facts.has_props, |values| {
                values.child(Icon::new(chevron(open)).xsmall())
            })
    }

    /// Its picture, which is changed by pressing it.
    fn picture(&self, part: &Part, cx: &App) -> Option<Stateful<Div>> {
        let (prop, path) = part.facts.picture.clone()?;
        let (host, id) = (self.host.clone(), part.target.id);
        let picture = crate::ui::Thumbnail::new(Some(path), 320).contain();
        if !part.facts.picks_picture {
            let frame = div().id(part.key("picture")).flex_none().overflow_hidden();
            let frame = frame
                .rounded(cx.radius())
                .bg(cx.color(Token::BackgroundPrimaryAlt))
                .child(picture);
            return Some(frame.w(PICTURE.width).h(PICTURE.height));
        }
        let picture = crate::form::image_button(part.key("picture"), picture, false, cx);
        Some(
            picture
                .w(PICTURE.width)
                .h(PICTURE.height)
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, _, cx| host.pick_image(id, &prop, cx)),
        )
    }

    /// Makes something show and hide a component's props, and drag it.
    fn toggle(&self, part: &Part, name: &str, element: Div, cx: &App) -> Stateful<Div> {
        let element = element
            .id(part.key(name))
            .on_drag(part.drag(), |dragged, _, _, cx| cx.new(|_| dragged.clone()));
        if !part.facts.has_props {
            return element;
        }
        let id = part.target.id;
        let open = self.unfolded.contains(&id);
        let (editor, hover) = (self.editor.clone(), cx.color(Token::TextNormal));
        element
            .cursor_pointer()
            .role(Role::Button)
            .aria_expanded(open)
            .aria_label(format!("Props of {}", part.title()))
            .hover(|element| element.text_color(hover))
            .on_click(move |_, _, cx| {
                editor
                    .update(cx, |editor, cx| editor.toggle_unfolded(id, cx))
                    .ok();
            })
    }

    /// A component's form, when it's open. Its clicks and menus are its own.
    fn form(&self, part: &Part, ends: Ends, window: &mut Window, cx: &mut App) -> Option<Div> {
        if !self.unfolded.contains(&part.target.id) {
            return None;
        }
        let form = (self.host).card_form(part.target.clone(), &part.node, window, cx)?;
        let form = div()
            .w_full()
            .cursor_default()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .p_3()
            .bg(cx.color(Token::BackgroundPrimaryAlt))
            .border_t_1()
            .border_color(cx.color(Token::BackgroundModifierBorder))
            .child(form);
        Some(ends.round(form, cx))
    }
}

/// Which rows of a list its corners are at. What's behind those is as round, since
/// a list only cuts off what's outside of it in a straight line.
#[derive(Clone, Copy)]
struct Ends {
    first: bool,
    last: bool,
}

impl Ends {
    const BOTH: Self = Self {
        first: true,
        last: true,
    };

    fn round<E: Styled>(self, element: E, cx: &App) -> E {
        // Inside of the list's border.
        let radius = (cx.radius() - px(1.)).max(px(0.));
        let element = match self.first {
            true => element.rounded_t(radius),
            false => element,
        };
        match self.last {
            true => element.rounded_b(radius),
            false => element,
        }
    }
}

fn chevron(open: bool) -> IconName {
    match open {
        true => IconName::ChevronDown,
        false => IconName::ChevronRight,
    }
}

fn list(rows: impl IntoIterator<Item = AnyElement>, cx: &App) -> Div {
    let border = cx.color(Token::BackgroundModifierBorder);
    v_flex()
        .w_full()
        .overflow_hidden()
        .border_1()
        .border_color(border)
        .rounded(cx.radius())
        .bg(cx.color(Token::BackgroundPrimary))
        .children(rows.into_iter().enumerate().map(|(index, row)| {
            div()
                .w_full()
                .when(index > 0, |row| row.border_t_1().border_color(border))
                .child(row)
        }))
}
