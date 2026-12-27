//! What the three views have in common.

use super::{Act, Arrange, Facts};
use crate::rich_text::document::{Frame, TextStyle};
use crate::rich_text::nodes::{DraggedNode, NodeRef};
use crate::ui::Thumbnail;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{prelude::*, *};
use posto_richtext::model::{Node, NodeKind};

/// The narrowest a column gets before there are fewer of them.
const MIN_COLUMN: f32 = 200.;

/// A component about to be drawn.
#[derive(Clone)]
pub struct Part {
    pub target: NodeRef,
    pub node: Node,
    pub position: usize,
    pub facts: Facts,
    pub selected: bool,
    pub dragged: bool,
}

impl Part {
    pub fn key(&self, name: &str) -> SharedString {
        format!("{name}-{}", self.target.id.0).into()
    }

    pub fn label(&self) -> SharedString {
        self.facts.label(&self.node)
    }

    pub fn drag(&self) -> DraggedNode {
        DraggedNode {
            source: self.target.clone(),
            label: self.label(),
            image: None,
        }
    }

    /// Drags this component when pulled.
    pub fn grip(&self, cx: &App) -> Stateful<Div> {
        div()
            .id(self.key("grip"))
            .flex_none()
            .cursor_grab()
            .text_color(cx.theme().muted_foreground)
            .role(Role::Button)
            .aria_label(format!("Move {}", self.label()))
            .tooltip(|window, cx| Tooltip::new("Drag to move").build(window, cx))
            .on_drag(self.drag(), |dragged, _, _, cx| cx.new(|_| dragged.clone()))
            .child(Icon::new(IconName::GripVertical).small())
    }

    /// What can be done without dragging.
    pub fn menu(&self) -> impl IntoElement {
        let target = self.target.clone();
        Button::new(self.key("more"))
            .ghost()
            .xsmall()
            .icon(IconName::Ellipsis)
            .accessibility_label(format!("Actions for {}", self.label()))
            .tab_stop(false)
            .dropdown_menu(move |menu, _, _| {
                let item = |label: &'static str, icon: IconName, act: Act| {
                    let target = target.clone();
                    PopupMenuItem::new(label)
                        .icon(icon)
                        .on_click(move |_, _, cx| target.act(act, cx))
                };
                menu.item(item("Move up", IconName::ArrowUp, Act::MoveUp))
                    .item(item("Move down", IconName::ArrowDown, Act::MoveDown))
                    .item(item("Duplicate", IconName::Copy, Act::Duplicate))
                    .separator()
                    .item(item("Delete", IconName::Trash, Act::Delete).danger())
            })
    }

    /// Adds another of what a container holds.
    pub fn add(&self, cx: &App) -> Option<Button> {
        let last = super::components_in(&self.node).last()?;
        let name = last.attrs.get("name")?.as_str()?;
        let target = self.target.clone();
        Some(
            Button::new(self.key("add"))
                .ghost()
                .xsmall()
                .icon(IconName::Plus)
                .label(format!("Add {name}"))
                .text_color(cx.theme().muted_foreground)
                .tab_stop(false)
                .on_click(move |_, _, cx| target.act(Act::AddInside, cx)),
        )
    }

    pub fn icon(&self, size: Pixels) -> Option<Icon> {
        let icon = self.facts.icon.clone()?;
        Some(Icon::default().path(icon).with_size(size))
    }

    /// The picture, whole, in a box of its own that it never outgrows.
    pub fn picture(&self, width: Length, height: Pixels, cover: bool, cx: &App) -> Option<Div> {
        let picture = self.facts.picture.as_ref()?;
        let resolution = if height > px(120.) { 960 } else { 320 };
        let thumbnail = Thumbnail::new(Some(picture.path.clone()), resolution);
        let thumbnail = if cover {
            thumbnail
        } else {
            thumbnail.contain()
        };
        Some(
            div()
                .flex_none()
                .w(width)
                .h(height)
                .overflow_hidden()
                .rounded(cx.theme().radius)
                .bg(cx.theme().muted)
                .child(thumbnail),
        )
    }

    /// The component's name, for whoever knows the code.
    pub fn type_name(&self, cx: &App) -> Div {
        div()
            .flex_none()
            .text_xs()
            .font_family(cx.theme().mono_font_family.clone())
            .text_color(cx.theme().muted_foreground)
            .child(self.facts.name.clone())
    }

    /// Lists such as the roles of a job, a line for each.
    pub fn entries(&self, cx: &App) -> Option<Div> {
        let entries = &self.facts.entries;
        let muted = cx.theme().muted_foreground;
        (!entries.is_empty()).then(|| {
            v_flex()
                .w_full()
                .gap_0p5()
                .text_sm()
                .children(entries.iter().map(|(title, rest)| {
                    h_flex()
                        .w_full()
                        .gap_2()
                        .child(div().flex_none().size(px(4.)).rounded_full().bg(muted))
                        .child(div().flex_1().min_w_0().truncate().child(title.clone()))
                        .child(
                            div()
                                .flex_none()
                                .text_xs()
                                .text_color(muted)
                                .child(rest.clone()),
                        )
                }))
        })
    }

    pub fn links(&self, cx: &App) -> Option<Div> {
        let links = &self.facts.links;
        let muted = cx.theme().muted_foreground;
        (!links.is_empty()).then(|| {
            h_flex()
                .flex_wrap()
                .gap_x_3()
                .gap_y_1()
                .text_xs()
                .text_color(muted)
                .children(links.iter().enumerate().map(|(index, (label, url))| {
                    let url = url.clone();
                    h_flex()
                        .id(SharedString::from(format!(
                            "link-{}-{index}",
                            self.target.id.0
                        )))
                        .gap_1()
                        .tooltip(move |window, cx| Tooltip::new(url.clone()).build(window, cx))
                        .child(Icon::new(IconName::Link).xsmall())
                        .child(label.clone())
                }))
        })
    }
}

impl Frame<'_> {
    pub(super) fn part(
        &self,
        node: &Node,
        position: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> Part {
        let target = self.reference(position);
        let facts = self.host.facts(target.clone(), node, window, cx);
        Part {
            selected: self.selection.is_node() && self.selection.from() == position,
            dragged: self.dragged == Some(target.id),
            target,
            node: node.clone(),
            position,
            facts,
        }
    }

    /// Selects a component when it's pressed anywhere but on its text.
    pub(super) fn pressable(&self, part: &Part, element: Stateful<Div>) -> Stateful<Div> {
        let (editor, position) = (self.editor.clone(), part.position);
        let boxes = self.boxes.clone();
        element
            .cursor_default()
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                if boxes.contains(event.position) {
                    return;
                }
                cx.stop_propagation();
                editor
                    .update(cx, |editor, cx| editor.select_node(position, window, cx))
                    .ok();
            })
    }

    /// What a component holds, placed the way the component does.
    pub(super) fn arranged(
        &self,
        part: &Part,
        style: &TextStyle,
        gap: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) -> Div {
        let arrange = self.host.arrange(&part.facts.name);
        let mut slots = Vec::new();
        let mut position = part.position + 1;
        for slot in &part.node.content {
            let start = position + 1;
            slots.push(match arrange {
                Arrange::Stack => self.stacked(slot, start, style, gap, window, cx),
                _ => self.placed(slot, start, arrange, style, gap, window, cx),
            });
            position += slot.node_size();
        }
        v_flex().w_full().gap(gap).children(slots)
    }

    #[allow(clippy::too_many_arguments)]
    fn placed(
        &self,
        slot: &Node,
        start: usize,
        arrange: Arrange,
        style: &TextStyle,
        gap: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) -> Div {
        let mut position = start;
        let mut items = Vec::new();
        let mut children = Vec::new();
        // Text between the components keeps a line of its own.
        let columns = match arrange {
            Arrange::Grid(columns) => {
                let fit = (self.width.as_f32() / MIN_COLUMN).floor().max(1.) as usize;
                columns.min(fit)
            }
            _ => 0,
        };
        let place = |items: &mut Vec<AnyElement>| -> Vec<AnyElement> {
            let items = std::mem::take(items);
            if items.is_empty() {
                return Vec::new();
            }
            if columns == 0 {
                let line = h_flex().w_full().flex_wrap().gap_1p5().children(items);
                return vec![line.into_any_element()];
            }
            let mut rows = Vec::new();
            let mut items = items.into_iter().peekable();
            while items.peek().is_some() {
                let row: Vec<_> = items.by_ref().take(columns).collect();
                let missing = columns - row.len();
                let cell = || div().flex_1().min_w_0();
                rows.push(
                    div()
                        .w_full()
                        .flex()
                        .items_stretch()
                        .gap(gap)
                        .children(row.into_iter().map(|item| cell().flex().child(item)))
                        .children((0..missing).map(|_| cell()))
                        .into_any_element(),
                );
            }
            rows
        };
        for child in &slot.content {
            let element = self.block(child, position, style, None, window, cx);
            if child.kind == NodeKind::MdxComponent {
                items.push(element);
            } else {
                children.extend(place(&mut items));
                children.push(element);
            }
            position += child.node_size();
        }
        children.extend(place(&mut items));
        v_flex().w_full().gap(gap).children(children)
    }

    /// A badge or the like: its text, which is edited in place, and its props
    /// behind the value beside it.
    pub(super) fn pill(
        &self,
        part: &Part,
        style: &TextStyle,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let text = self.arranged(part, style, px(0.), window, cx).w_auto();
        let theme = cx.theme();
        let value = part.facts.others.first();
        let value = value.map_or("…".into(), |(_, value)| value.clone());
        let host = self.host.clone();
        let (target, node) = (part.target.clone(), part.node.clone());
        let name = part.facts.name.clone();
        let props = part.facts.has_props.then(|| {
            Popover::new(part.key("pill-props"))
                .trigger(
                    Button::new(part.key("pill-value"))
                        .ghost()
                        .xsmall()
                        .label(value)
                        .tab_stop(false)
                        .accessibility_label(format!("Edit {}", part.label())),
                )
                .content(move |_, window, cx| {
                    v_flex()
                        .w(px(280.))
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(name.clone()),
                        )
                        .children(host.card_form(target.clone(), &node, window, cx))
                })
        });
        let border = match part.selected {
            true => theme.ring,
            false => theme.border,
        };
        let shell = h_flex()
            .id(part.key("pill"))
            .relative()
            .flex_none()
            .gap_1()
            .pl_1()
            .pr_1p5()
            .py_0p5()
            .border_1()
            .border_color(border)
            .rounded_full()
            .bg(theme.background)
            .child(self.nodes.record(part.position, false))
            .when(part.dragged, |pill| pill.opacity(0.4))
            .child(part.grip(cx))
            .child(text)
            .children(props);
        self.pressable(part, shell).into_any_element()
    }
}

/// What the file has for a component, to see exactly what an edit does.
pub fn source_block(source: String, cx: &App) -> Stateful<Div> {
    let theme = cx.theme();
    div()
        .id("component-source")
        .w_full()
        .max_h(px(220.))
        .overflow_y_scroll()
        .p_2()
        .rounded(theme.radius)
        .bg(theme.muted)
        .font_family(theme.mono_font_family.clone())
        .text_xs()
        .text_color(theme.muted_foreground)
        .children(source.lines().map(|line| {
            // An empty line still takes a line.
            let line = if line.is_empty() { " " } else { line };
            div().child(line.to_string())
        }))
}
