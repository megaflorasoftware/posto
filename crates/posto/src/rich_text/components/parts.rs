//! What the three views have in common.

use super::{slot_is_empty, Act, ComponentView, Density, Facts, Spot};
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
use posto_core::project::adapter::ComponentRef;
use posto_richtext::model::{Node, NodeKind};
use serde_json::Value;

/// How many of the components it usually holds are offered by name.
const SUGGESTED: usize = 3;

/// How many props a card names.
const SHOWN: usize = 3;

/// A component about to be drawn.
#[derive(Clone)]
pub struct Part {
    pub target: NodeRef,
    pub node: Node,
    pub position: usize,
    pub facts: Facts,
    /// What it holds elsewhere on the site, the most frequent first.
    pub usual: Vec<ComponentRef>,
    pub selected: bool,
    pub dragged: bool,
}

impl Part {
    pub fn key(&self, name: &str) -> SharedString {
        format!("{name}-{}", self.target.id.0).into()
    }

    /// What to call it in a menu, or while it's dragged: its label, or the
    /// start of its text.
    pub fn title(&self) -> SharedString {
        const LONGEST: usize = 40;
        let text = super::text_of(&self.node);
        if self.facts.label.is_some() || text.is_empty() || self.is_container() {
            return self.facts.title();
        }
        match text.char_indices().nth(LONGEST) {
            Some((end, _)) => format!("{}…", &text[..end]).into(),
            None => text.into(),
        }
    }

    pub fn takes_content(&self) -> bool {
        !self.node.content.is_empty()
    }

    /// Whether it's there to hold others: it does, or is empty and does so
    /// elsewhere.
    pub fn is_container(&self) -> bool {
        super::is_container(&self.node, !self.usual.is_empty())
    }

    pub fn drag(&self) -> DraggedNode {
        DraggedNode {
            source: self.target.clone(),
            label: self.title(),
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
            .aria_label(format!("Move {}", self.title()))
            .tooltip(|window, cx| Tooltip::new("Drag to move").build(window, cx))
            .on_drag(self.drag(), |dragged, _, _, cx| cx.new(|_| dragged.clone()))
            .child(Icon::new(IconName::GripVertical).small())
    }

    /// What can be done without dragging.
    pub fn menu(&self) -> impl IntoElement {
        let target = self.target.clone();
        let takes_content = self.takes_content();
        Button::new(self.key("more"))
            .ghost()
            .xsmall()
            .icon(IconName::Ellipsis)
            .accessibility_label(format!("Actions for {}", self.title()))
            .tab_stop(false)
            .dropdown_menu(move |menu, _, _| {
                let act = |label: &'static str, icon: IconName, act: Act| {
                    let target = target.clone();
                    PopupMenuItem::new(label)
                        .icon(icon)
                        .on_click(move |_, _, cx| target.act(act, cx))
                };
                let add = |label: &'static str, icon: IconName, spot: Spot| {
                    let target = target.clone();
                    PopupMenuItem::new(label)
                        .icon(icon)
                        .on_click(move |_, _, cx| target.add(spot, None, cx))
                };
                menu.item(add("Add above…", IconName::ArrowUpToLine, Spot::Above))
                    .when(takes_content, |menu| {
                        menu.item(add("Add inside…", IconName::Plus, Spot::Inside(0)))
                    })
                    .item(add("Add below…", IconName::ArrowDownToLine, Spot::Below))
                    .separator()
                    .item(act("Move up", IconName::ArrowUp, Act::MoveUp))
                    .item(act("Move down", IconName::ArrowDown, Act::MoveDown))
                    .item(act("Duplicate", IconName::Copy, Act::Duplicate))
                    .separator()
                    .item(act("Delete", IconName::Trash, Act::Delete).danger())
            })
    }

    /// Adds to the end of a slot: what's usual there, or any component.
    pub fn adders(&self, slot: usize) -> Div {
        let button = |id: String, label: String, component: Option<ComponentRef>| {
            let target = self.target.clone();
            Button::new(SharedString::from(id))
                .outline()
                .xsmall()
                .icon(IconName::Plus)
                .label(label)
                .tab_stop(false)
                .on_click(move |_, _, cx| target.add(Spot::Inside(slot), component.clone(), cx))
        };
        let id = self.target.id.0;
        let usual = self.usual.iter().take(SUGGESTED).enumerate();
        h_flex()
            .flex_wrap()
            .gap_1()
            .children(usual.map(|(index, component)| {
                button(
                    format!("add-{id}-{slot}-{index}"),
                    component.name.clone(),
                    Some(component.clone()),
                )
            }))
            .child(button(
                format!("add-{id}-{slot}"),
                "Component…".to_string(),
                None,
            ))
    }

    /// The whole picture, in a box that it never outgrows.
    pub fn picture(&self, width: Length, height: Pixels, cx: &App) -> Option<Div> {
        let resolution = if height > px(120.) { 960 } else { 320 };
        let picture = Thumbnail::new(Some(self.facts.picture.clone()?), resolution);
        Some(
            div()
                .flex_none()
                .w(width)
                .h(height)
                .overflow_hidden()
                .rounded(cx.theme().radius)
                .bg(cx.theme().muted)
                .child(picture.contain()),
        )
    }

    /// The component's name, which is the one thing that's sure.
    pub fn type_name(&self, cx: &App) -> Div {
        div()
            .flex_none()
            .text_xs()
            .font_family(cx.theme().mono_font_family.clone())
            .text_color(cx.theme().muted_foreground)
            .child(self.facts.name.clone())
    }

    /// Its name, after the text that tells it from others.
    pub fn heading(&self, cx: &App) -> Div {
        let label = self.facts.label.clone();
        h_flex()
            .min_w_0()
            .gap_2()
            .children(label.map(|label| {
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(label)
            }))
            .child(self.type_name(cx))
    }

    /// The props it's given, by name.
    pub fn values(&self, cx: &App) -> Option<Div> {
        let values = &self.facts.values;
        let muted = cx.theme().muted_foreground;
        // The first few give an idea. All of them are behind the header.
        let rest = values.len().saturating_sub(SHOWN);
        let shown = if rest == 1 { values.len() } else { SHOWN };
        let more = (rest > 1).then(|| div().text_color(muted).child(format!("+{rest} more")));
        (!values.is_empty()).then(|| {
            h_flex()
                .w_full()
                .flex_wrap()
                .gap_x_3()
                .gap_y_0p5()
                .text_xs()
                .children(values.iter().take(shown).map(|(name, value)| {
                    h_flex()
                        .max_w_full()
                        .min_w_0()
                        .gap_1()
                        .child(div().flex_none().text_color(muted).child(name.clone()))
                        .child(
                            div()
                                .min_w_0()
                                .max_w(px(240.))
                                .truncate()
                                .child(value.clone()),
                        )
                }))
                .children(more)
        })
    }

    /// [`Self::values`] as text, for where there's one line.
    pub fn values_line(&self) -> String {
        let values = self.facts.values.iter();
        let values = values.map(|(name, value)| format!("{name} {value}"));
        values.collect::<Vec<_>>().join(" · ")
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
            usual: self.host.usual(&facts.name),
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

    /// How to place what a component holds. It doesn't change while something
    /// in there is being edited.
    pub(super) fn density(&self, part: &Part) -> Density {
        let range = part.position..part.position + part.node.node_size();
        let editing = range.contains(&self.selection.head) && !part.selected;
        let mut known = self.densities.borrow_mut();
        let density = match known.get(&part.target.id) {
            // A list that was empty takes the shape of its first item.
            Some(density) if editing && super::components_in(&part.node).count() > 1 => *density,
            _ => Density::of(&part.node),
        };
        known.insert(part.target.id, density);
        match density {
            Density::Rows if self.view != ComponentView::Cards => Density::Cards,
            density => density,
        }
    }

    /// What's in a component's slots, one after the other, each with its name
    /// if it has one. `add` ends them with a way to add more.
    pub(super) fn slots(
        &self,
        part: &Part,
        style: &TextStyle,
        gap: Pixels,
        add: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Div {
        let muted = cx.theme().muted_foreground;
        let density = self.density(part);
        let mut slots = Vec::new();
        let mut position = part.position + 1;
        for (index, slot) in part.node.content.iter().enumerate() {
            let start = position + 1;
            position += slot.node_size();
            let empty = slot_is_empty(slot);
            let content = match density {
                Density::Pills => self.compact_slot(slot, start, style, window, cx),
                Density::Rows if !empty => self.rows(slot, start, style, window, cx),
                _ => self.stacked(slot, start, style, gap, window, cx),
            };
            let name = slot.attrs.get("slot").and_then(Value::as_str);
            let name = name.map(|name| SharedString::from(name.to_string()));
            slots.push(
                v_flex()
                    .w_full()
                    .gap_1()
                    .children(name.map(|name| {
                        div()
                            .text_xs()
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_color(muted)
                            .child(name)
                    }))
                    .child(content)
                    .when(add || part.is_container() && slot_is_empty(slot), |slot| {
                        slot.child(part.adders(index).pt_1())
                    }),
            );
        }
        v_flex().w_full().gap(gap).children(slots)
    }

    fn compact_slot(
        &self,
        slot: &Node,
        start: usize,
        style: &TextStyle,
        window: &mut Window,
        cx: &mut App,
    ) -> Div {
        let mut position = start;
        let mut items = Vec::new();
        for child in &slot.content {
            items.push(match child.kind {
                NodeKind::MdxComponent => {
                    let part = self.part(child, position, window, cx);
                    self.pill(&part, style, window, cx)
                }
                _ => self.block(child, position, style, None, window, cx),
            });
            position += child.node_size();
        }
        h_flex().w_full().flex_wrap().gap_1p5().children(items)
    }

    /// A component of a few words: those, which are edited in place, and its
    /// props behind what they are.
    fn pill(
        &self,
        part: &Part,
        style: &TextStyle,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let text = self.slots(part, style, px(0.), false, window, cx).w_auto();
        // Room for the placeholder, which takes none itself.
        let text = text.when(super::is_empty(&part.node), |text| text.w(px(44.)));
        let theme = cx.theme();
        let value = match part.facts.label.clone() {
            Some(label) => label.to_string(),
            None => part.values_line(),
        };
        let value = if value.is_empty() {
            "Set props".into()
        } else {
            value
        };
        let (muted, border) = (theme.muted_foreground, theme.border);
        let host = self.host.clone();
        let (target, node) = (part.target.clone(), part.node.clone());
        let name = part.facts.name.clone();
        let menu = part.clone();
        let props = Popover::new(part.key("pill-props"))
            .trigger(
                Button::new(part.key("pill-value"))
                    .ghost()
                    .xsmall()
                    .text_color(muted)
                    .label(value)
                    .tab_stop(false)
                    .accessibility_label(format!("Edit {}", part.facts.name)),
            )
            .content(move |_, window, cx| {
                v_flex()
                    .w(px(300.))
                    .gap_2()
                    .child(
                        h_flex()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .child(name.clone()),
                            )
                            .child(menu.menu()),
                    )
                    .children(host.card_form(target.clone(), &node, window, cx))
            });
        let shell = h_flex()
            .id(part.key("pill"))
            .relative()
            .flex_none()
            .gap_0p5()
            .pl_1()
            .pr_1()
            .py_0p5()
            .border_1()
            .border_color(if part.selected { theme.ring } else { border })
            .rounded(px(8.))
            .bg(theme.background)
            .child(self.nodes.record(part.position, false))
            .when(part.dragged, |pill| pill.opacity(0.4))
            .child(part.grip(cx))
            .child(text)
            .child(props);
        self.pressable(part, shell).into_any_element()
    }

    /// A line between two blocks that adds a component there. It shows when
    /// it's pointed at.
    pub(in crate::rich_text) fn insert_line(&self, position: usize, cx: &App) -> Stateful<Div> {
        let editor = self.editor.clone();
        let theme = cx.theme();
        let group = SharedString::from(format!("insert-{position}"));
        let line = || div().flex_1().h(px(1.)).bg(theme.primary.opacity(0.5));
        div()
            .id(("insert-line", position))
            .group(group.clone())
            .absolute()
            .left_0()
            .right_0()
            .top(relative(0.5))
            .mt(px(-7.))
            .h(px(14.))
            .child(
                h_flex()
                    .size_full()
                    .gap_1()
                    .invisible()
                    .group_hover(group, |line| line.visible())
                    .child(line())
                    .child(
                        h_flex()
                            .id(("insert-button", position))
                            .flex_none()
                            .gap_0p5()
                            .px_1p5()
                            .h(px(14.))
                            .rounded_full()
                            .cursor_pointer()
                            .bg(theme.primary)
                            .text_color(theme.primary_foreground)
                            .text_size(px(10.))
                            .role(Role::Button)
                            .aria_label("Add a component here")
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(move |_, _, cx| {
                                editor
                                    .update(cx, |editor, cx| editor.add_at(position, cx))
                                    .ok();
                            })
                            .child(Icon::new(IconName::Plus).with_size(px(10.)))
                            .child("Component"),
                    )
                    .child(line()),
            )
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
