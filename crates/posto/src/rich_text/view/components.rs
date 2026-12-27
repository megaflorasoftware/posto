//! What the editor does with components: moving, adding and deleting them, and
//! which of them show their props.

use super::slash::notify_later;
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
    /// Scroll to this one if it's out of sight.
    reveal: Option<NodeId>,
    /// Was just added, so it still grows as its props and slots are read.
    added: Option<NodeId>,
}

impl RichText {
    pub(super) fn is_component(&self, position: usize) -> bool {
        let node = self.state.doc.node_at(position);
        node.is_some_and(|node| node.kind == NodeKind::MdxComponent)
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
                Spot::Above | Spot::Below => self.holder(position),
            });
            cx.emit(RichTextEvent::PickComponent { id, spot, inside });
            return;
        }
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
        if let Some(component) = component {
            cx.emit(RichTextEvent::AddComponent(AddComponent {
                range,
                component,
            }));
        }
    }

    /// The component that holds this position, by name.
    pub(super) fn holder(&self, position: usize) -> Option<String> {
        let resolved = self.state.doc.resolve(position).ok()?;
        let slot = (1..=resolved.depth()).rev();
        let mut slot = slot.filter(|depth| resolved.node(*depth).kind == NodeKind::MdxSlot);
        let holder = resolved.node(slot.next()?.checked_sub(1)?);
        Some(holder.attrs.get("name")?.as_str()?.to_string())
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
        let Some(mut transaction) = body_node_move_transaction(&self.state, source, target, true)
        else {
            return;
        };
        // What's left of where it was may take more or less room than before.
        let now = transaction.mapping.map(target, -1);
        // Text that was only there to write in makes way.
        let blank = transaction.doc().resolve(now).ok().and_then(|at| {
            let [a, b] = &at.parent().content[..] else {
                return None;
            };
            let slot = at.parent().kind == NodeKind::MdxSlot;
            let empty = |node: &Node| node.kind == NodeKind::Paragraph && node.content.is_empty();
            let start = at.start(at.depth());
            match (slot && empty(a), slot && empty(b)) {
                (true, false) => Some(start..start + a.node_size()),
                (false, true) => Some(start + a.node_size()..start + a.node_size() + b.node_size()),
                _ => None,
            }
        });
        let now = match blank {
            Some(blank) if transaction.delete(blank.start, blank.end).is_ok() => {
                now.min(blank.start)
            }
            _ => now,
        };
        if let Some(selection) = Selection::node(transaction.doc(), now) {
            transaction.set_selection(selection);
        }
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
