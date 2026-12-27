//! Components as rows: one by itself, or a list of those that another holds.
//! A row says what tells a component from others, and opens to its props.

use super::components_in;
use super::parts::Part;
use crate::rich_text::document::{Frame, TextStyle};
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{prelude::*, *};
use posto_richtext::model::{Node, NodeKind};
use serde_json::Value;

const LINE: Pixels = px(24.);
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
        if part.is_container() {
            return self.container(&part, style, window, cx);
        }
        let row = self.row(&part, true, style, window, cx);
        list(vec![row], cx).into_any_element()
    }

    /// One that's there for others: its name, and a list of what it holds.
    fn container(
        &self,
        part: &Part,
        style: &TextStyle,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let form = self.form(part, window, cx);
        let slots = self.slots(part, style, window, cx);
        let theme = cx.theme();
        let (border, muted, ring) = (theme.border, theme.muted_foreground, theme.ring);
        let title = h_flex()
            .min_w_0()
            .gap_2()
            .child(part.heading(true, cx))
            .children(
                what_is_inside(&part.node)
                    .map(|inside| div().flex_none().text_xs().text_color(muted).child(inside)),
            )
            .child(div().flex_1())
            .child(self.values(part, cx));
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
            .children(form.map(|form| list(vec![form.into_any_element()], cx).ml(px(20.))))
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
                    .text_color(cx.theme().muted_foreground)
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
        // They go without their names when those are all the same, which the
        // header says.
        let mut names = slot
            .content
            .iter()
            .filter_map(|node| node.attrs.get("name"));
        let first = names.next();
        let alike = names.all(|name| Some(name) == first);
        let mut position = start;
        let mut blocks = Vec::new();
        let mut rows = Vec::new();
        for child in &slot.content {
            if is_component(child) {
                let part = self.part(child, position, window, cx);
                rows.push(match part.is_container() {
                    true => {
                        let inner = self.container(&part, style, window, cx);
                        div().p_2().child(inner).into_any_element()
                    }
                    false => self.row(&part, !alike, style, window, cx),
                });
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
        style: &TextStyle,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let id = part.target.id;
        let open = !self.small && self.unfolded.contains(&id);
        let form = self.form(part, window, cx);
        let headed = named || part.facts.label.is_some() || !part.takes_content();
        let text = (part.takes_content() && !(self.small && headed))
            .then(|| self.slots(part, style, window, cx));
        let (below, beside) = match headed {
            true => (text, None),
            false => (None, text),
        };
        // An opened one has it among its props.
        let picture = (!open && !self.small)
            .then(|| self.picture(part, cx))
            .flatten();
        let theme = cx.theme();
        let tint = theme.primary.opacity(0.08);
        let values = self.values(part, cx);
        let line = h_flex().w_full().items_start().gap_2();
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
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .when(self.small, |text| text.h(LINE).overflow_hidden())
                        .child(text),
                )
                .child(self.toggle(part, "props", values.flex_none().max_w(relative(0.4)), cx)),
        };
        let row = v_flex()
            .id(part.key("row"))
            .relative()
            .w_full()
            .when(part.selected, |row| row.bg(tint))
            .when(part.dragged, |row| row.opacity(0.4))
            .child(self.nodes.record(part.position, false))
            .child(
                h_flex()
                    .relative()
                    .w_full()
                    .items_start()
                    .gap_2()
                    .px_2()
                    .py_1p5()
                    .child(self.nodes.record(part.position, true))
                    .child(h_flex().h(LINE).child(part.grip(cx)))
                    .children(picture)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(line)
                            .children(below),
                    )
                    .child(h_flex().h(LINE).child(part.menu())),
            )
            .children(form);
        self.pressable(part, row).into_any_element()
    }

    /// A component's props on one line, while it's closed.
    fn values(&self, part: &Part, cx: &App) -> Div {
        let open = self.unfolded.contains(&part.target.id);
        h_flex()
            .min_w_0()
            .h(LINE)
            .gap_1()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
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
        let (editor, hover) = (self.editor.clone(), cx.theme().foreground);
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
    fn form(&self, part: &Part, window: &mut Window, cx: &mut App) -> Option<Div> {
        if self.small || !self.unfolded.contains(&part.target.id) {
            return None;
        }
        let form = (self.host).card_form(part.target.clone(), &part.node, window, cx)?;
        let theme = cx.theme();
        Some(
            div()
                .w_full()
                .cursor_default()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .p_3()
                .bg(theme.muted.opacity(0.5))
                .border_t_1()
                .border_color(theme.border)
                .child(form),
        )
    }
}

fn chevron(open: bool) -> IconName {
    match open {
        true => IconName::ChevronDown,
        false => IconName::ChevronRight,
    }
}

fn list(rows: Vec<AnyElement>, cx: &App) -> Div {
    let theme = cx.theme();
    let border = theme.border;
    v_flex()
        .w_full()
        .overflow_hidden()
        .border_1()
        .border_color(border)
        .rounded(theme.radius)
        .bg(theme.background)
        .children(rows.into_iter().enumerate().map(|(index, row)| {
            div()
                .w_full()
                .when(index > 0, |row| row.border_t_1().border_color(border))
                .child(row)
        }))
}

/// "4 × Card", or "4 inside" when they aren't all the same.
fn what_is_inside(node: &Node) -> Option<String> {
    let name = |node: &Node| node.attrs.get("name")?.as_str().map(str::to_string);
    let names: Vec<_> = components_in(node).map(name).collect();
    let first = names.first()?.clone()?;
    let alike = names.iter().all(|name| name.as_deref() == Some(&first));
    Some(match alike {
        true => format!("{} × {first}", names.len()),
        false => format!("{} inside", names.len()),
    })
}
