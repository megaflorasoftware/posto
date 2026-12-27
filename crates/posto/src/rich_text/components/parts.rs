//! What rows are made of.

use super::{Act, Facts, Spot};
use crate::rich_text::document::Frame;
use crate::rich_text::nodes::{DraggedNode, NodeRef};
use crate::theme::{ActiveColors as _, Token};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{h_flex, ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{prelude::*, *};
use posto_core::project::adapter::ComponentRef;
use posto_richtext::model::Node;

/// How many of the components it usually holds are offered by name.
const SUGGESTED: usize = 3;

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
            .text_color(cx.color(Token::TextMuted))
            .role(Role::Button)
            .aria_label(format!("Move {}", self.title()))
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
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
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

    /// The component's name, which is the one thing that's sure.
    pub fn type_name(&self, cx: &App) -> Div {
        div()
            .flex_none()
            .text_xs()
            .font_family(cx.theme().mono_font_family.clone())
            .text_color(cx.color(Token::TextMuted))
            .child(self.facts.name.clone())
    }

    /// The text that tells it from others, and its name if `named` or if there
    /// is no such text.
    pub fn heading(&self, named: bool, cx: &App) -> Div {
        let label = self.facts.label.clone();
        let named = named || label.is_none();
        h_flex()
            .min_w_0()
            .gap_2()
            .children(label.map(|label| {
                div()
                    .min_w_0()
                    .truncate()
                    .text_base()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(label)
            }))
            .when(named, |heading| heading.child(self.type_name(cx)))
    }

    /// The props it's given, by name, on one line.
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
}
