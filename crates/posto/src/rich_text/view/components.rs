//! What the editor does with components: moving, adding and deleting them, and
//! which of them show their props.

use super::{AddComponent, RichText, RichTextEvent};
use crate::rich_text::components::{self, Act, Spot};
use crate::rich_text::keys::Press;
use crate::rich_text::node_ids::NodeId;
use gpui_kit::*;
use posto_core::project::adapter::ComponentRef;
use posto_richtext::commands::media::body_node_move_transaction;
use posto_richtext::model::{Node, NodeKind};
use posto_richtext::state::Selection;
use serde_json::Value;
use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;

#[derive(Default)]
pub struct Cards {
    /// Those that show their props.
    pub unfolded: HashSet<NodeId>,
    /// The component being dragged. All are drawn small then.
    dragging: Option<NodeId>,
    /// Keep this component at this height on the screen, once it's drawn.
    anchor: Option<(NodeId, Pixels)>,
    /// Space above the page that the anchor needs.
    above: Pixels,
    /// Scroll to this one if it's out of sight.
    reveal: Option<NodeId>,
    /// Was just added, so it still grows as its props and slots are read.
    added: Option<NodeId>,
}

impl Cards {
    pub fn are_small(&self) -> bool {
        self.dragging.is_some()
    }

    pub fn padding(&self) -> Option<(Pixels, Pixels)> {
        self.dragging.map(|_| (self.above, px(600.)))
    }
}

impl RichText {
    pub(super) fn is_component(&self, position: usize) -> bool {
        let node = self.state.doc.node_at(position);
        node.is_some_and(|node| node.kind == NodeKind::MdxComponent)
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
                let next = self.beside(position, down);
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
                        if let Some(at) = self.boxes.next_to(from, down) {
                            self.select(Selection::cursor(at), cx);
                        }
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

    /// The start of the block before or after one, in the same parent.
    fn beside(&self, position: usize, after: bool) -> Option<usize> {
        let resolved = self.state.doc.resolve(position).ok()?;
        let (parent, index) = (resolved.parent(), resolved.index(resolved.depth()));
        if after {
            let size = parent.content.get(index)?.node_size();
            (index + 1 < parent.child_count()).then_some(position + size)
        } else {
            let before = parent.content.get(index.checked_sub(1)?)?;
            Some(position - before.node_size())
        }
    }

    pub fn act(&mut self, id: NodeId, act: Act, cx: &mut Context<Self>) {
        let Some((position, node)) = self.node(id) else {
            return;
        };
        match act {
            Act::Delete => self.delete_node(id, cx),
            Act::MoveUp => {
                if let Some(before) = self.beside(position, false) {
                    self.move_component(position, before, cx);
                }
            }
            Act::MoveDown => {
                if let Some(next) = self.beside(position, true) {
                    let size = self.state.doc.node_at(next).map_or(0, |n| n.node_size());
                    self.move_component(position, next + size, cx);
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

    /// Adds a component next to or in another, or asks which.
    pub fn add_beside(
        &mut self,
        id: NodeId,
        spot: Spot,
        component: Option<ComponentRef>,
        cx: &mut Context<Self>,
    ) {
        let Some((position, node)) = self.node(id) else {
            return;
        };
        let end = position + node.node_size();
        let range = match spot {
            Spot::Above => position..position,
            Spot::Below => end..end,
            Spot::Inside(index) => {
                let Some(slot) = node.content.get(index) else {
                    return;
                };
                let before: usize = node.content[..index].iter().map(|s| s.node_size()).sum();
                let start = position + 1 + before + 1;
                let end = start + slot.content_size();
                // What's only there to write in makes way.
                match components::slot_is_empty(slot) {
                    true => start..end,
                    false => end..end,
                }
            }
        };
        self.ask_to_add(range, component, cx);
    }

    /// The component that holds this position, by name.
    pub(super) fn holder(&self, position: usize) -> Option<String> {
        let resolved = self.state.doc.resolve(position).ok()?;
        let slot = (1..=resolved.depth()).rev();
        let mut slot = slot.filter(|depth| resolved.node(*depth).kind == NodeKind::MdxSlot);
        let holder = resolved.node(slot.next()?.checked_sub(1)?);
        Some(holder.attrs.get("name")?.as_str()?.to_string())
    }

    pub(super) fn ask_to_add(
        &mut self,
        range: Range<usize>,
        component: Option<ComponentRef>,
        cx: &mut Context<Self>,
    ) {
        let inside = self.holder(range.start);
        cx.emit(RichTextEvent::AddComponent(AddComponent {
            range,
            inside,
            component,
        }));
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
        let mut transaction = self.state.tr();
        if transaction.replace_with(at, range.end, vec![node]).is_err() {
            return;
        }
        if let Some(selection) = Selection::node(transaction.doc(), at) {
            transaction.set_selection(selection);
        }
        self.dispatch(transaction, cx);
        let Some(id) = self.ids.at(at) else { return };
        self.cards.reveal = Some(id);
        self.cards.added = Some(id);
        self.cards.unfolded.insert(id);
    }

    /// Moves a component with everything the editor knows about it.
    pub(super) fn move_component(&mut self, source: usize, target: usize, cx: &mut Context<Self>) {
        let Some(size) = self.state.doc.node_at(source).map(|n| n.node_size()) else {
            return;
        };
        let Some(mut transaction) = body_node_move_transaction(&self.state, source, target, true)
        else {
            return;
        };
        let order = self.ids.order_after_move(source..source + size, target);
        let now = if target > source {
            target - size
        } else {
            target
        };
        if let Some(selection) = Selection::node(transaction.doc(), now) {
            transaction.set_selection(selection);
        }
        self.dispatch(transaction, cx);
        self.ids.assign(&order);
        self.cards.reveal = self.ids.at(now);
    }

    /// Cards get small when a drag starts, and the page is moved for the one
    /// that's dragged to stay under the pointer.
    pub(super) fn begin_component_drag(&mut self, pointer: Point<Pixels>, source: Option<NodeId>) {
        let Some(id) = source.filter(|_| self.cards.dragging.is_none()) else {
            return;
        };
        if self
            .ids
            .position(id)
            .is_some_and(|at| self.is_component(at))
        {
            self.cards.dragging = Some(id);
            self.cards.anchor = Some((id, pointer.y));
        }
    }

    pub(super) fn end_component_drag(&mut self) {
        if let Some(id) = self.cards.dragging.take() {
            self.cards.above = px(0.);
            self.cards.reveal = Some(id);
        }
    }

    /// Once everything has its place, scrolls to what has to be seen.
    pub(super) fn settle_components(&mut self, cx: &mut Context<Self>) {
        let bounds = |this: &Self, id| this.nodes.bounds(this.ids.position(id)?);
        if let Some((id, y)) = self.cards.anchor.take() {
            if let Some(bounds) = bounds(self, id) {
                let offset = self.scroll.offset();
                let wanted = offset.y + y - (bounds.top() + px(20.));
                self.cards.above += wanted.max(px(0.));
                self.scroll.set_offset(point(offset.x, wanted.min(px(0.))));
                cx.notify();
            }
        }
        if self.cards.dragging.is_some() {
            self.reveal_caret = false;
            return;
        }
        let Some(bounds) = self.cards.reveal.take().and_then(|id| bounds(self, id)) else {
            return;
        };
        self.reveal_caret = false;
        let view = self.scroll.bounds();
        let top = view.top() + self.covered() + px(24.);
        let bottom = view.bottom() - px(16.);
        let shift = if bounds.top() < top || bounds.size.height > bottom - top {
            top - bounds.top()
        } else if bounds.bottom() > bottom {
            bottom - bounds.bottom()
        } else {
            return;
        };
        let offset = self.scroll.offset();
        self.scroll
            .set_offset(point(offset.x, (offset.y + shift).min(px(0.))));
        cx.notify();
    }
}
