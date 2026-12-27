//! What the views in `components` need of the editor: moving components, and
//! which of them are open.

use super::{AddComponent, RichText, RichTextEvent};
use crate::rich_text::components::{self, Act, ComponentView, Density, Spot};
use crate::rich_text::keys::Press;
use crate::rich_text::node_ids::NodeId;
use gpui_kit::*;
use posto_core::project::adapter::ComponentRef;
use posto_richtext::commands::media::body_node_move_transaction;
use posto_richtext::model::{Node, NodeKind, ResolvedPos};
use posto_richtext::state::{EditorState, Selection};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

/// Covered by the inspector of [`ComponentView::Page`].
pub const INSPECTOR: Pixels = px(320.);

#[derive(Default)]
pub struct Views {
    /// Cards that show their props.
    pub unfolded: HashSet<NodeId>,
    /// The one component shown, and where the page was scrolled to before.
    opened: Option<(NodeId, Pixels)>,
    /// How components place what they hold.
    pub densities: RefCell<HashMap<NodeId, Density>>,
    /// The component being dragged.
    dragging: Option<NodeId>,
    /// Keep this component at this height on the screen, once it's drawn.
    anchor: Option<(NodeId, Pixels)>,
    /// Space above the page that the anchor needs.
    above: Pixels,
    /// Scroll to this one if the inspector or an edge hides it.
    reveal: Option<NodeId>,
    /// Was just added, so it still grows as its props and slots are read.
    added: Option<NodeId>,
    /// Scroll back to here.
    restore: Option<Pixels>,
}

impl Views {
    pub fn is_small(&self, cx: &App) -> bool {
        self.dragging.is_some() && ComponentView::get(cx) == ComponentView::Cards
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

    pub fn selected_component(&self) -> Option<NodeId> {
        let selection = self.state.selection;
        let at = selection.from();
        (selection.is_node() && self.is_component(at)).then(|| self.ids.at(at))?
    }

    /// The component called this and those around it, from the outside in.
    pub fn component_path(&self, id: NodeId) -> Vec<(NodeId, Arc<Node>)> {
        let doc = &self.state.doc;
        let Some(position) = self.ids.position(id) else {
            return Vec::new();
        };
        let Ok(resolved) = doc.resolve(position) else {
            return Vec::new();
        };
        let around = (1..=resolved.depth()).map(|depth| resolved.before(depth));
        around
            .chain([position])
            .filter(|at| self.is_component(*at))
            .filter_map(|at| Some((self.ids.at(at)?, doc.node_at(at)?.clone())))
            .collect()
    }

    pub fn select_component(&mut self, id: NodeId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(position) = self.ids.position(id) {
            self.select_node(position, window, cx);
        }
    }

    pub fn toggle_unfolded(&mut self, id: NodeId, cx: &mut Context<Self>) {
        if !self.views.unfolded.remove(&id) {
            self.views.unfolded.insert(id);
        }
        cx.notify();
    }

    /// What components take was read, which one just added waited for.
    pub(super) fn settle_added(&mut self) {
        self.views.reveal = self.views.added.take();
    }

    /// Another view was chosen.
    pub fn reset_views(&mut self, cx: &mut Context<Self>) {
        self.views = Views::default();
        cx.notify();
    }

    pub(super) fn opened_component(&self, cx: &App) -> Option<NodeId> {
        let (id, _) = self.views.opened?;
        let shown = ComponentView::get(cx) == ComponentView::Outline;
        (shown && self.ids.position(id).is_some()).then_some(id)
    }

    pub fn open_component(&mut self, id: NodeId, window: &mut Window, cx: &mut Context<Self>) {
        let back = match self.views.opened {
            Some((_, back)) => back,
            None => self.scroll.offset().y,
        };
        self.focus.focus(window, cx);
        self.views.opened = Some((id, back));
        if let Some(selection) =
            (self.ids.position(id)).and_then(|position| Selection::node(&self.state.doc, position))
        {
            let mut transaction = self.state.tr();
            transaction.set_selection(selection);
            self.dispatch(transaction, cx);
        }
        self.views.restore = Some(self.body_top());
        cx.notify();
    }

    pub fn close_component(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, back)) = self.views.opened.take() else {
            return;
        };
        self.views.restore = Some(back);
        self.select_component(id, window, cx);
        cx.notify();
    }

    /// Cmd-A selects only what's shown.
    pub fn select_opened(&mut self, cx: &mut Context<Self>) -> bool {
        let opened = self.opened_component(cx).and_then(|id| self.node(id));
        let Some((position, node)) = opened else {
            return false;
        };
        let inside = position + 1..position + node.node_size() - 1;
        let first = self.boxes.next_to(inside.start, true);
        let last = self.boxes.next_to(inside.end, false);
        if let (Some(first), Some(last)) = (first, last) {
            self.select_range(first..last, cx);
        }
        true
    }

    /// Keeps the caret out of text that isn't drawn, where typing would change
    /// what nobody sees.
    pub(super) fn keep_selection_visible(&mut self, state: EditorState, cx: &App) -> EditorState {
        if ComponentView::get(cx) != ComponentView::Outline || state.selection.is_node() {
            return state;
        }
        let edited = !Arc::ptr_eq(&state.doc, &self.state.doc);
        let head = state.selection.head;
        if let Some((position, _)) = self.opened_component(cx).and_then(|id| self.node(id)) {
            // As it is after the change, which may have made it longer.
            let node = state.doc.node_at(position);
            let node = node.filter(|node| node.kind == NodeKind::MdxComponent);
            let end = position + node.map_or(0, |node| node.node_size());
            if position < head && head < end {
                return state;
            }
            if !edited {
                return self.state.clone();
            }
            // Undo can reach the rest of the page, so go there with it.
            self.views.restore = self.views.opened.take().map(|(_, back)| back);
        }
        let Ok(resolved) = state.doc.resolve(head) else {
            return state;
        };
        // The component whose row stands for this text, if there's one.
        let row = (1..=resolved.depth()).find(|depth| {
            let node = resolved.node(*depth);
            node.kind == NodeKind::MdxComponent
                && !self.is_container(node)
                && !self.is_beside_others(&resolved, *depth)
        });
        let row = row.and_then(|depth| Selection::node(&state.doc, resolved.before(depth)));
        match row.filter(|_| state.selection.empty()) {
            Some(row) => {
                let mut transaction = state.tr();
                transaction.set_selection(row);
                state.apply(transaction)
            }
            None => state,
        }
    }

    /// Whether a component is drawn with its text, beside others like it.
    fn is_beside_others(&self, resolved: &ResolvedPos, depth: usize) -> bool {
        let holder = depth.checked_sub(2).filter(|depth| *depth > 0);
        let holder = holder.and_then(|depth| self.ids.at(resolved.before(depth)));
        let densities = self.views.densities.borrow();
        holder.is_some_and(|holder| densities.get(&holder) == Some(&Density::Pills))
    }

    /// Keys for the component that's selected. Returns whether that was it.
    pub(super) fn component_key(&mut self, press: &Press, cx: &mut Context<Self>) -> bool {
        let view = ComponentView::get(cx);
        if view == ComponentView::Current {
            return false;
        }
        // From its text too, the component is what's closed.
        if press.key == "Escape" && self.opened_component(cx).is_some() {
            if let Some((id, back)) = self.views.opened.take() {
                self.views.restore = Some(back);
                let selection = self.ids.position(id);
                let selection = selection.and_then(|at| Selection::node(&self.state.doc, at));
                if let Some(selection) = selection {
                    self.select(selection, cx);
                }
                cx.notify();
            }
            return true;
        }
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
                            self.views.reveal = self.ids.at(at);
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
            "Enter" if view == ComponentView::Cards => self.toggle_unfolded(id, cx),
            "Enter" if view == ComponentView::Outline => {
                let back = self.scroll.offset().y;
                self.views.opened.get_or_insert((id, back));
                self.views.restore = Some(self.body_top());
                cx.notify();
            }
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
        let range = match spot {
            Spot::Above => position..position,
            Spot::Below => position + node.node_size()..position + node.node_size(),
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

    pub fn add_at(&mut self, position: usize, cx: &mut Context<Self>) {
        self.ask_to_add(position..position, None, cx);
    }

    fn ask_to_add(
        &mut self,
        range: Range<usize>,
        component: Option<ComponentRef>,
        cx: &mut Context<Self>,
    ) {
        let Ok(resolved) = self.state.doc.resolve(range.start) else {
            return;
        };
        let holder = resolved.depth().checked_sub(1);
        let name = holder.and_then(|depth| resolved.node(depth).attrs.get("name")?.as_str());
        let inside = name.map(str::to_string);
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
        let inserted = transaction.replace_with(at, range.end, vec![node]);
        if inserted.is_err() {
            return;
        }
        if let Some(selection) = Selection::node(transaction.doc(), at) {
            transaction.set_selection(selection);
        }
        self.dispatch(transaction, cx);
        let Some(id) = self.ids.at(at) else { return };
        self.views.reveal = Some(id);
        self.views.added = Some(id);
        match ComponentView::get(cx) {
            ComponentView::Cards => {
                self.views.unfolded.insert(id);
            }
            ComponentView::Outline => {
                let back = self.scroll.offset().y;
                self.views.opened = Some((id, self.views.opened.map_or(back, |(_, back)| back)));
                self.views.restore = Some(self.body_top());
            }
            ComponentView::Page | ComponentView::Current => {}
        }
    }

    /// Where to scroll for the body to start below the toolbar.
    fn body_top(&self) -> Pixels {
        let top = self.scroll.offset().y - (self.bounds.top() - self.scroll.bounds().top());
        (top + self.covered()).min(px(0.))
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
        self.views.reveal = self.ids.at(now);
    }

    /// Cards get small when a drag starts, and the page is moved for the one
    /// that's dragged to stay under the pointer.
    pub(super) fn begin_component_drag(
        &mut self,
        pointer: Point<Pixels>,
        source: Option<NodeId>,
        cx: &App,
    ) {
        let Some(id) = source.filter(|_| self.views.dragging.is_none()) else {
            return;
        };
        let component = self
            .ids
            .position(id)
            .is_some_and(|at| self.is_component(at));
        if component && ComponentView::get(cx) != ComponentView::Current {
            self.views.dragging = Some(id);
            if self.views.is_small(cx) {
                self.views.anchor = Some((id, pointer.y));
            }
        }
    }

    pub(super) fn end_component_drag(&mut self) {
        if let Some(id) = self.views.dragging.take() {
            self.views.above = px(0.);
            self.views.reveal = Some(id);
        }
    }

    /// Once everything has its place, scrolls to what has to be seen.
    pub(super) fn settle_components(&mut self, cx: &mut Context<Self>) {
        // The one that was open is gone, so it's back to the page.
        let gone = |(id, _): &mut (NodeId, Pixels)| self.ids.position(*id).is_none();
        if let Some((_, back)) = self.views.opened.take_if(gone) {
            self.views.restore = Some(back);
        }
        if let Some(y) = self.views.restore.take() {
            self.reveal_caret = false;
            let x = self.scroll.offset().x;
            self.scroll.set_offset(point(x, y));
            cx.notify();
            return;
        }
        let bounds = |this: &Self, id| this.nodes.bounds(this.ids.position(id)?);
        if let Some((id, y)) = self.views.anchor.take() {
            if let Some(bounds) = bounds(self, id) {
                let offset = self.scroll.offset();
                let wanted = offset.y + y - (bounds.top() + px(20.));
                self.views.above += wanted.max(px(0.));
                self.scroll.set_offset(point(offset.x, wanted.min(px(0.))));
                cx.notify();
            }
        }
        if self.views.dragging.is_some() {
            self.reveal_caret = false;
            return;
        }
        if let Some(bounds) = self.views.reveal.take().and_then(|id| bounds(self, id)) {
            self.reveal_caret = false;
            let view = self.scroll.bounds();
            let top = view.top() + self.covered() + px(24.);
            let hidden = match ComponentView::get(cx) {
                ComponentView::Page => INSPECTOR,
                _ => px(0.),
            };
            let bottom = view.bottom() - hidden - px(16.);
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

    /// Selecting one opens the inspector, which may cover it.
    pub(super) fn reveal_selected(&mut self, cx: &App) {
        if ComponentView::get(cx) == ComponentView::Page {
            self.views.reveal = self.selected_component();
        }
    }
}
