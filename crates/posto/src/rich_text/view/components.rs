//! What the editor does with components: moving, adding and deleting them, and
//! which of them show their props.

use super::slash::notify_later;
use super::{AddComponent, RichText, RichTextEvent};
use crate::rich_text::components::{Act, Spot};
use crate::rich_text::keys::Press;
use gpui_kit::*;
use posto_core::project::adapter::ComponentRef;
use posto_engine::body::components;
use posto_engine::body::NodeId;
use posto_richtext::model::Node;
use posto_richtext::state::Selection;
use serde_json::Value;
use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;

#[derive(Default)]
pub struct Cards {
    /// Those that show their props.
    pub unfolded: HashSet<NodeId>,
    /// Scroll to this one if it's out of sight.
    reveal: Option<NodeId>,
    /// Was just added, so it still grows as its props and slots are read.
    added: Option<NodeId>,
}

impl RichText {
    pub(super) fn is_component(&self, position: usize) -> bool {
        components::is_component(&self.state.doc, position)
    }

    /// Whether typing would replace a whole component, which it must not.
    pub(super) fn component_is_selected(&self) -> bool {
        self.selected_component().is_some()
    }

    /// The document changed by the user's hand, so it's not about what was
    /// added anymore.
    pub(super) fn forget_added(&mut self) {
        self.cards.added = None;
    }

    fn selected_component(&self) -> Option<NodeId> {
        let selection = self.state.selection;
        let at = selection.from();
        (selection.is_node() && self.is_component(at)).then(|| self.ids.at(at))?
    }

    pub fn toggle_unfolded(&mut self, id: NodeId, cx: &mut Context<Self>) {
        if !self.cards.unfolded.remove(&id) {
            self.cards.unfolded.insert(id);
        }
        cx.notify();
    }

    /// What components take was read, which one just added waited for.
    pub(super) fn settle_added(&mut self) {
        self.cards.reveal = self.cards.added.take();
    }

    /// Keys for the component that's selected. Returns whether that was it.
    pub(super) fn component_key(&mut self, press: &Press, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.selected_component() else {
            return false;
        };
        let position = self.state.selection.from();
        match press.key {
            "Alt-ArrowUp" => self.act(id, Act::MoveUp, cx),
            "Alt-ArrowDown" => self.act(id, Act::MoveDown, cx),
            "ArrowUp" | "ArrowDown" => {
                let down = press.key == "ArrowDown";
                let next = components::beside(&self.state.doc, position, down);
                match next.filter(|at| self.is_component(*at)) {
                    Some(at) => {
                        if let Some(selection) = Selection::node(&self.state.doc, at) {
                            self.cards.reveal = self.ids.at(at);
                            self.select(selection, cx);
                        }
                    }
                    None => {
                        let size = self
                            .state
                            .doc
                            .node_at(position)
                            .map_or(0, |n| n.node_size());
                        let from = if down { position + size } else { position };
                        let Some(at) = self.boxes.next_to(from, down) else {
                            return false;
                        };
                        self.select(Selection::cursor(at), cx);
                    }
                }
            }
            "Enter" => self.toggle_unfolded(id, cx),
            "Escape" => {
                if let Some(at) = self.boxes.next_to(position, false) {
                    self.select(Selection::cursor(at), cx);
                }
            }
            _ => return false,
        }
        true
    }

    pub fn act(&mut self, id: NodeId, act: Act, cx: &mut Context<Self>) {
        let Some((position, node)) = self.node(id) else {
            return;
        };
        match act {
            Act::Delete => self.delete_node(id, cx),
            Act::MoveUp | Act::MoveDown => {
                let down = act == Act::MoveDown;
                if let Some(target) = components::step(&self.state.doc, position, down) {
                    self.move_component(position, target, cx);
                }
            }
            Act::Duplicate => {
                let after = position + node.node_size();
                self.insert_component_node(after..after, node, cx)
            }
        }
    }

    pub(super) fn is_container(&self, node: &Node) -> bool {
        let name = node.attrs.get("name").and_then(Value::as_str);
        let usual = name.is_some_and(|name| !self.host.usual(name).is_empty());
        components::is_container(node, usual)
    }

    /// Adds a component next to or in another, or has the user asked which.
    pub fn add_beside(
        &mut self,
        id: NodeId,
        spot: Spot,
        component: Option<ComponentRef>,
        cx: &mut Context<Self>,
    ) {
        // Which one is asked first. What's there may change until it's chosen.
        if component.is_none() {
            let inside = self.node(id).and_then(|(position, node)| match spot {
                Spot::Inside(_) => Some(node.attrs.get("name")?.as_str()?.to_string()),
                Spot::Above | Spot::Below => components::holder(&self.state.doc, position),
            });
            cx.emit(RichTextEvent::PickComponent { id, spot, inside });
            return;
        }
        let Some((position, node)) = self.node(id) else {
            return;
        };
        let Some(range) = components::place(&node, position, spot) else {
            return;
        };
        if let Some(component) = component {
            cx.emit(RichTextEvent::AddComponent(AddComponent {
                range,
                component,
            }));
        }
    }

    /// Puts a new component there and shows it, ready to be filled in.
    pub fn add_component(
        &mut self,
        range: Range<usize>,
        node: Node,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus.focus(window, cx);
        self.insert_component_node(range, Arc::new(node), cx);
    }

    fn insert_component_node(
        &mut self,
        range: Range<usize>,
        node: Arc<Node>,
        cx: &mut Context<Self>,
    ) {
        let at = range.start;
        let Some(transaction) = components::insertion(&self.state, range, node) else {
            return;
        };
        self.dispatch(transaction, cx);
        let Some(id) = self.ids.at(at) else { return };
        self.cards.reveal = Some(id);
        self.cards.added = Some(id);
        self.cards.unfolded.insert(id);
    }

    /// Moves a component with everything the editor knows about it.
    pub(super) fn move_component(&mut self, source: usize, target: usize, cx: &mut Context<Self>) {
        let Some((transaction, now)) = components::movement(&self.state, source, target) else {
            return;
        };
        self.dispatch(transaction, cx);
        self.cards.reveal = self.ids.at(now);
    }

    /// Moves a component to where it was dropped, which is in sight.
    pub(super) fn drop_component(&mut self, source: usize, target: usize, cx: &mut Context<Self>) {
        self.move_component(source, target, cx);
        self.cards.reveal = None;
        self.reveal_caret = false;
    }

    /// Once everything has its place, scrolls to what has to be seen.
    pub(super) fn settle_components(&mut self, cx: &mut Context<Self>) {
        let bounds = |this: &Self, id| this.nodes.bounds(this.ids.position(id)?);
        let Some(bounds) = self.cards.reveal.take().and_then(|id| bounds(self, id)) else {
            return;
        };
        self.reveal_caret = false;
        let view = self.scroll.bounds();
        let top = view.top() + self.covered() + px(8.);
        let bottom = view.bottom() - px(8.);
        // No more than it takes, and not at all for what fills the view.
        let shift = if bounds.top() < top && bounds.bottom() < bottom {
            top - bounds.top()
        } else if bounds.bottom() > bottom && bounds.top() > top {
            (bottom - bounds.bottom()).max(top - bounds.top())
        } else {
            return;
        };
        let offset = self.scroll.offset();
        self.scroll
            .set_offset(point(offset.x, (offset.y + shift).min(px(0.))));
        notify_later(cx);
    }
}
