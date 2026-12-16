//! The rich text editor: keyboard, mouse and input methods over an
//! [`EditorState`].

use super::document::{render_document, Frame};
use super::drop::{locate, DropLocation, NodeBoxes};
use super::find::Find;
use super::input_context::InputContext;
use super::keys::{self, Press, TextFieldKey};
use super::movement::{moved, Motion};
use super::node_ids::{NodeId, NodeIds};
use super::nodes::{DraggedNode, NodeHost};
use super::rich_clipboard;
use super::text_block::{TextBoxes, Vertical};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{prelude::*, *};
use posto_richtext::clipboard;
use posto_richtext::commands::keymap::{self, Direction, KeyView};
use posto_richtext::commands::media::body_node_move_transaction;
use posto_richtext::commands::{self, Command};
use posto_richtext::input_rules::handle_text_input;
use posto_richtext::model::{text, Node};
use posto_richtext::state::{ComponentSchemas, EditorConfig, EditorState, Selection, Transaction};
use serde_json::Value;
use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

const BLINK: Duration = Duration::from_millis(530);
/// How close to the top or bottom of the page a drag starts to scroll it.
const EDGE: Pixels = px(48.);
/// Covered by the toolbar, which stays over the top of the page.
const TOOLBAR: Pixels = px(40.);
/// Covered by the find bar below it.
const FIND_BAR: Pixels = px(40.);

pub enum RichTextEvent {
    /// The document changed, by the user's hand or a command.
    Changed,
    SelectionChanged,
    /// The link shortcut: open the link editor at the selection.
    EditLink,
    /// The edit button on an image.
    EditImage(NodeId),
}

/// What each step of a drag selects, from the number of clicks it began with.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Granularity {
    Character,
    Word,
    Block,
}

/// A node or file being dragged over the document.
struct DragOver {
    pointer: Point<Pixels>,
    /// The node, when it comes from this document.
    source: Option<NodeId>,
    location: Option<DropLocation>,
}

pub struct RichText {
    state: EditorState,
    focus: FocusHandle,
    boxes: TextBoxes,
    nodes: NodeBoxes,
    /// Where the document was drawn.
    bounds: Bounds<Pixels>,
    /// The page around the editor, scrolled to keep the caret in sight.
    scroll: ScrollHandle,
    reveal_caret: bool,
    find: Option<Find>,
    reveal_match: bool,
    /// Where repeated Up and Down keep to.
    column: Option<Pixels>,
    /// The drag in progress, with the range its first click selected.
    dragging: Option<(Granularity, Range<usize>)>,
    /// Where the pointer is while selecting.
    pointer: Point<Pixels>,
    drag_over: Option<DragOver>,
    /// Scrolls for as long as a drag stays near an edge.
    edge_scroll: Option<Task<()>>,
    /// What an input method is still composing.
    composing: Option<Range<usize>>,
    composition: u64,
    caret_shown: bool,
    blink: Option<Task<()>>,
    host: Rc<dyn NodeHost>,
    ids: NodeIds,
    folded: HashSet<NodeId>,
}

impl EventEmitter<RichTextEvent> for RichText {}

impl RichText {
    pub fn new(
        doc: Arc<Node>,
        config: EditorConfig,
        host: Rc<dyn NodeHost>,
        scroll: ScrollHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        cx.on_focus(&focus, window, |this, _, cx| this.restart_blink(cx))
            .detach();
        cx.on_blur(&focus, window, |this, _, cx| {
            this.blink = None;
            this.composing = None;
            cx.notify();
        })
        .detach();
        let mut ids = NodeIds::default();
        ids.update(&doc);
        Self {
            state: EditorState::new(doc, config),
            focus,
            boxes: TextBoxes::default(),
            nodes: NodeBoxes::default(),
            bounds: Bounds::default(),
            scroll,
            reveal_caret: false,
            find: None,
            reveal_match: false,
            column: None,
            dragging: None,
            pointer: Point::default(),
            drag_over: None,
            edge_scroll: None,
            composing: None,
            composition: 0,
            caret_shown: true,
            blink: None,
            host,
            ids,
            folded: HashSet::new(),
        }
    }

    pub fn state(&self) -> &EditorState {
        &self.state
    }

    /// Shows a document that was changed outside the editor. Undo starts over.
    pub fn reset(&mut self, doc: Arc<Node>, cx: &mut Context<Self>) {
        self.state = self.state.reset_doc(doc);
        self.document_changed();
        self.composing = None;
        self.column = None;
        cx.emit(RichTextEvent::SelectionChanged);
        cx.notify();
    }

    pub fn dispatch(&mut self, transaction: Transaction, cx: &mut Context<Self>) {
        self.reveal_caret |= transaction.meta.scroll_into_view;
        let state = self.state.apply(transaction);
        self.set_state(state, cx);
    }

    /// Learns which slots components have, and gives the cards a section for
    /// each. That isn't an edit, so it doesn't count as a change.
    pub fn set_component_schemas(&mut self, schemas: ComponentSchemas, cx: &mut Context<Self>) {
        let mut transaction = self.state.tr();
        transaction.meta.mdx_schemas = Some(Arc::new(schemas));
        self.state = self.state.apply(transaction);
        self.document_changed();
        cx.notify();
    }

    fn document_changed(&mut self) {
        self.ids.update(&self.state.doc);
        if let Some(find) = &mut self.find {
            find.refresh(&self.state.doc);
        }
    }

    /// Marks every match of `query` and shows the first from the caret on.
    pub fn find(&mut self, query: &str, cx: &mut Context<Self>) {
        let from = self.state.selection.from();
        self.find = Some(Find::new(query, &self.state.doc, from));
        self.reveal_match = true;
        cx.notify();
    }

    pub fn find_next(&mut self, forward: bool, cx: &mut Context<Self>) {
        if let Some(find) = &mut self.find {
            find.step(forward);
            self.reveal_match = true;
            cx.notify();
        }
    }

    /// Which match is in view, and how many there are.
    pub fn find_status(&self) -> (Option<usize>, usize) {
        let find = self.find.as_ref();
        find.map_or((None, 0), |find| (find.current, find.matches.len()))
    }

    /// Ends the search, selecting the match in view if `select`.
    pub fn close_find(&mut self, select: bool, cx: &mut Context<Self>) {
        let found = self.find.take().and_then(|find| find.current_match());
        if let Some(range) = found.filter(|_| select) {
            self.select_range(range, cx);
        }
        cx.notify();
    }

    fn set_state(&mut self, state: EditorState, cx: &mut Context<Self>) {
        let changed = !Arc::ptr_eq(&state.doc, &self.state.doc) && state.doc != self.state.doc;
        let moved = state.selection != self.state.selection;
        self.state = state;
        if changed {
            self.document_changed();
        }
        if changed || moved {
            self.column = None;
        }
        self.reveal_caret |= changed;
        self.restart_blink(cx);
        if changed {
            cx.emit(RichTextEvent::Changed);
        }
        // Bold and the like can change without the caret moving.
        cx.emit(RichTextEvent::SelectionChanged);
        cx.notify();
    }

    pub fn press_key(&mut self, press: &Press, cx: &mut Context<Self>) {
        let result = keymap::handle_key_in(&self.state, press.key, &self.boxes);
        let before = self.state.selection;
        self.set_state(result.state, cx);
        if result.edit_link {
            cx.emit(RichTextEvent::EditLink);
        }
        if result.handled {
            self.reveal_caret |= self.state.selection != before;
            return;
        }
        match press.otherwise {
            TextFieldKey::Nothing => cx.propagate(),
            TextFieldKey::Move(motion) => self.move_caret(motion, false, cx),
            TextFieldKey::Extend(motion) => self.move_caret(motion, true, cx),
            TextFieldKey::Delete(motion) => self.delete_to(motion, cx),
        }
    }

    pub fn copy(&mut self, cx: &mut Context<Self>) {
        if let Some(data) = clipboard::copy(&self.state) {
            rich_clipboard::write(data, cx);
        }
    }

    pub fn cut(&mut self, cx: &mut Context<Self>) {
        if let Some((data, transaction)) = clipboard::cut(&self.state) {
            rich_clipboard::write(data, cx);
            self.dispatch(transaction, cx);
        }
    }

    pub fn paste(&mut self, plain: bool, cx: &mut Context<Self>) {
        let input = rich_clipboard::read(plain, cx);
        if let (_, Some(transaction)) = clipboard::paste(&self.state, &input) {
            self.dispatch(transaction, cx);
        }
    }

    /// Runs one command, returning whether it applied.
    pub fn run(&mut self, command: &Command, cx: &mut Context<Self>) -> bool {
        let (applied, transaction) = commands::run(&self.state, command);
        if let Some(transaction) = transaction {
            self.dispatch(transaction, cx);
        }
        applied
    }

    /// Runs commands as a single step for undo.
    pub fn run_chain(&mut self, chain: &[Command], cx: &mut Context<Self>) -> bool {
        let (applied, transaction) = commands::run_chain(&self.state, chain);
        if let Some(transaction) = transaction {
            self.dispatch(transaction, cx);
        }
        applied
    }

    pub fn select(&mut self, selection: Selection, cx: &mut Context<Self>) {
        let mut transaction = self.state.tr();
        transaction.set_selection(selection).scroll_into_view();
        self.dispatch(transaction, cx);
    }

    pub(super) fn select_node(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        if let Some(selection) = Selection::node(&self.state.doc, at) {
            let mut transaction = self.state.tr();
            transaction.set_selection(selection);
            self.dispatch(transaction, cx);
        }
    }

    pub(super) fn toggle_fold(&mut self, id: NodeId, cx: &mut Context<Self>) {
        if !self.folded.remove(&id) {
            self.folded.insert(id);
        }
        cx.notify();
    }

    /// The node with this name, unless it has been deleted since.
    pub fn node(&self, id: NodeId) -> Option<(usize, Arc<Node>)> {
        let position = self.ids.position(id)?;
        Some((position, self.state.doc.node_at(position)?.clone()))
    }

    pub fn set_node_attrs(
        &mut self,
        id: NodeId,
        attrs: Vec<(&'static str, Value)>,
        cx: &mut Context<Self>,
    ) {
        let Some((position, _)) = self.node(id) else {
            return;
        };
        let mut transaction = self.state.tr();
        let set = attrs.into_iter().try_for_each(|(name, value)| {
            transaction
                .set_node_attribute(position, name, value)
                .map(drop)
        });
        if set.is_ok() {
            self.dispatch(transaction, cx);
        }
    }

    pub(super) fn delete_node(&mut self, id: NodeId, cx: &mut Context<Self>) {
        let Some((position, node)) = self.node(id) else {
            return;
        };
        let mut transaction = self.state.tr();
        if transaction
            .delete(position, position + node.node_size())
            .is_ok()
        {
            self.dispatch(transaction, cx);
        }
    }

    pub fn move_caret(&mut self, motion: Motion, extend: bool, cx: &mut Context<Self>) {
        let mut column = self.column;
        let state = &self.state;
        let selection = moved(
            &state.doc,
            state.selection,
            motion,
            extend,
            &mut column,
            &self.boxes,
        );
        self.select(selection, cx);
        self.column = column;
    }

    /// Deletes up to where `motion` would take the caret.
    pub fn delete_to(&mut self, motion: Motion, cx: &mut Context<Self>) {
        let Selection { anchor, .. } = self.state.selection;
        let state = &self.state;
        let target = moved(
            &state.doc,
            state.selection,
            motion,
            true,
            &mut None,
            &self.boxes,
        );
        let range = anchor.min(target.head)..anchor.max(target.head);
        if range.is_empty() {
            return;
        }
        let mut transaction = state.tr();
        if transaction.delete(range.start, range.end).is_ok() {
            transaction.scroll_into_view();
            self.dispatch(transaction, cx);
        }
    }

    /// Types `text` over `range`, or over the selection. Input rules turn what
    /// was typed (`# `, `**bold**`) into formatting.
    fn type_text(&mut self, range: Option<Range<usize>>, text: &str, cx: &mut Context<Self>) {
        let selection = self.state.selection;
        let Range {
            start: from,
            end: to,
        } = range.clone().unwrap_or(selection.from()..selection.to());
        if selection.is_text() {
            if let Some(mut transaction) = handle_text_input(&self.state, from, to, text) {
                transaction.scroll_into_view();
                return self.dispatch(transaction, cx);
            }
        }
        let mut transaction = self.state.tr();
        let range = range.map(|range| (range.start, range.end));
        if transaction.insert_text(text, range).is_ok() {
            transaction.scroll_into_view();
            self.dispatch(transaction, cx);
        }
    }

    fn input_context(&self) -> Option<InputContext> {
        InputContext::at(&self.state.doc, self.state.selection.head)
    }

    fn restart_blink(&mut self, cx: &mut Context<Self>) {
        self.caret_shown = true;
        self.blink = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(BLINK).await;
            let blinked = this.update(cx, |this, cx| {
                this.caret_shown = !this.caret_shown;
                cx.notify();
            });
            if blinked.is_err() {
                return;
            }
        }));
    }

    fn unit_at(&self, position: usize, granularity: Granularity) -> Range<usize> {
        let doc = &self.state.doc;
        match granularity {
            Granularity::Character => position..position,
            Granularity::Word => {
                text::word_at(doc, position).map_or(position..position, |(from, to)| from..to)
            }
            Granularity::Block => doc
                .resolve(position)
                .map_or(position..position, |position| {
                    let depth = position.depth();
                    position.start(depth)..position.end(depth)
                }),
        }
    }

    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        let Some(position) = self.boxes.position_at(event.position) else {
            return;
        };
        let granularity = match event.click_count {
            0 | 1 => Granularity::Character,
            2 => Granularity::Word,
            _ => Granularity::Block,
        };
        let selection = self.state.selection;
        let (selected, anchor) = if event.modifiers.shift && !selection.is_node() {
            (
                selection.anchor..position,
                selection.anchor..selection.anchor,
            )
        } else {
            let unit = self.unit_at(position, granularity);
            (unit.clone(), unit)
        };
        self.dragging = Some((granularity, anchor));
        self.select_range(selected, cx);
    }

    /// Follows the pointer, which may have left the editor.
    fn drag(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if event.pressed_button != Some(MouseButton::Left) {
            self.dragging = None;
            return;
        }
        self.pointer = event.position;
        self.select_to_pointer(cx);
        self.scroll_near_edge(cx);
    }

    fn select_to_pointer(&mut self, cx: &mut Context<Self>) {
        let Some((granularity, anchor)) = self.dragging.clone() else {
            return;
        };
        let Some(position) = self.boxes.position_at(self.pointer) else {
            return;
        };
        // Grow from the far side of what the first click selected.
        let unit = self.unit_at(position, granularity);
        let selected = if position < anchor.start {
            anchor.end..unit.start
        } else {
            anchor.start..unit.end.max(anchor.end)
        };
        self.select_range(selected, cx);
    }

    /// Shows where something dragged to `pointer` would land. `source` is the
    /// node, when it comes from this document.
    pub fn drag_over(
        &mut self,
        pointer: Point<Pixels>,
        source: Option<NodeId>,
        cx: &mut Context<Self>,
    ) {
        let page = self.scroll.bounds().intersect(&self.bounds);
        if !page.contains(&pointer) {
            if self.drag_over.take().is_some() {
                cx.notify();
            }
            return;
        }
        let location = self.locate(pointer, source);
        self.drag_over = Some(DragOver {
            pointer,
            source,
            location,
        });
        self.scroll_near_edge(cx);
        cx.notify();
    }

    fn locate(&self, pointer: Point<Pixels>, source: Option<NodeId>) -> Option<DropLocation> {
        let source = source.and_then(|source| self.ids.position(source));
        let doc = &self.state.doc;
        locate(doc, &self.nodes, &self.boxes, self.bounds, pointer, source)
    }

    /// Ends a drag over the document, returning where it was dropped.
    pub fn take_drop(&mut self, cx: &mut Context<Self>) -> Option<DropLocation> {
        cx.notify();
        self.drag_over.take()?.location
    }

    fn move_node(&mut self, dragged: &DraggedNode, window: &mut Window, cx: &mut Context<Self>) {
        let Some(location) = self.take_drop(cx) else {
            return;
        };
        let Some(source) = self.ids.position(dragged.source.id) else {
            return;
        };
        let DropLocation {
            position,
            block_boundary,
            ..
        } = location;
        let moved = body_node_move_transaction(&self.state, source, position, block_boundary);
        if let Some(transaction) = moved {
            self.dispatch(transaction, cx);
            self.focus.focus(window, cx);
        }
    }

    /// How far to scroll per frame for a drag at `pointer`, which starts within
    /// `margin` of the page's edge; negative is up.
    fn edge_speed(&self, pointer: Point<Pixels>, margin: Pixels) -> Pixels {
        let page = self.scroll.bounds();
        let above = page.top() + self.covered() + margin - pointer.y;
        let below = pointer.y - (page.bottom() - margin);
        let speed = |past: Pixels| (past / 4.).min(px(24.));
        if above > px(0.) {
            -speed(above)
        } else if below > px(0.) {
            speed(below)
        } else {
            px(0.)
        }
    }

    /// How much of the page's top the toolbar and find bar cover.
    fn covered(&self) -> Pixels {
        match self.find {
            Some(_) => TOOLBAR + FIND_BAR,
            None => TOOLBAR,
        }
    }

    fn scroll_near_edge(&mut self, cx: &mut Context<Self>) {
        if self.edge_scroll.is_some() {
            return;
        }
        self.edge_scroll = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(16))
                .await;
            let scrolled = this.update(cx, |this, cx| {
                let scrolled = this.edge_scroll_step(cx);
                if !scrolled {
                    this.edge_scroll = None;
                }
                scrolled
            });
            if !scrolled.unwrap_or(false) {
                return;
            }
        }));
    }

    /// Scrolls a little, returning whether to go on.
    fn edge_scroll_step(&mut self, cx: &mut Context<Self>) -> bool {
        let over = self.drag_over.as_ref().filter(|_| cx.has_active_drag());
        let (pointer, margin) = match over {
            Some(over) => (over.pointer, EDGE),
            // Text can be selected right up to the edge.
            None if self.dragging.is_some() => (self.pointer, px(0.)),
            None => return false,
        };
        let offset = self.scroll.offset();
        let lowest = -self.scroll.max_offset().y;
        let y = (offset.y - self.edge_speed(pointer, margin))
            .max(lowest)
            .min(px(0.));
        if y == offset.y {
            return false;
        }
        self.scroll.set_offset(point(offset.x, y));
        let source = over.and_then(|over| over.source);
        if over.is_some() {
            let location = self.locate(pointer, source);
            if let Some(over) = &mut self.drag_over {
                over.location = location;
            }
        } else {
            self.select_to_pointer(cx);
        }
        cx.notify();
        true
    }

    /// Replaces the state with what `edit` makes of it, as one change.
    pub fn edit(&mut self, edit: impl FnOnce(&EditorState) -> EditorState, cx: &mut Context<Self>) {
        let state = edit(&self.state);
        self.set_state(state, cx);
    }

    /// Selects from `start` to `end`, which may come before it.
    fn select_range(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let selection = Selection::text(&self.state.doc, range.start, range.end);
        if selection != self.state.selection {
            let mut transaction = self.state.tr();
            transaction.set_selection(selection);
            self.dispatch(transaction, cx);
        }
    }

    /// Scrolls the page just enough to show the caret or a match. Runs once the frame's
    /// text has its final place.
    fn scroll_to_caret(&mut self, cx: &mut Context<Self>) {
        let caret = std::mem::take(&mut self.reveal_caret).then_some(self.state.selection.head);
        let found = std::mem::take(&mut self.reveal_match)
            .then(|| self.find.as_ref()?.position())
            .flatten();
        let Some(caret) = found
            .or(caret)
            .and_then(|position| self.boxes.caret(position))
        else {
            return;
        };
        let view = self.scroll.bounds();
        // Clear of the toolbar, which stays over the top of the page.
        let (top, bottom) = (
            view.top() + self.covered() + px(16.),
            view.bottom() - px(16.),
        );
        let shift = if caret.top() < top {
            top - caret.top()
        } else if caret.bottom() > bottom {
            bottom - caret.bottom()
        } else {
            return;
        };
        let offset = self.scroll.offset();
        self.scroll
            .set_offset(point(offset.x, (offset.y + shift).min(px(0.))));
        cx.notify();
    }
}

impl KeyView for TextBoxes {
    fn end_of_textblock(&self, state: &EditorState, direction: Direction) -> bool {
        let head = state.selection.head;
        let vertical = match direction {
            Direction::Up => Vertical::Up,
            Direction::Down => Vertical::Down,
            Direction::Left | Direction::Right => {
                return keymap::NoLayout.end_of_textblock(state, direction)
            }
        };
        self.move_within_block(head, px(0.), vertical).is_none()
    }
}

impl EntityInputHandler for RichText {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let (range, text) = self.input_context()?.text_in(range);
        *adjusted = Some(range);
        Some(text)
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let Selection { anchor, head, .. } = self.state.selection;
        let range = match self.input_context() {
            Some(context) => context.offsets(anchor.min(head)..anchor.max(head)),
            None => 0..0,
        };
        Some(UTF16Selection {
            range,
            reversed: head < anchor,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        Some(self.input_context()?.offsets(self.composing.clone()?))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.composing = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let composed = self.composing.take();
        let range = match (range, self.input_context()) {
            (Some(range), Some(context)) => Some(context.positions(range)),
            _ => composed,
        };
        self.type_text(range, text, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = match (range, self.input_context()) {
            (Some(range), Some(context)) => Some(context.positions(range)),
            _ => self.composing.clone(),
        };
        if self.composing.is_none() {
            self.composition += 1;
        }
        let mut transaction = self.state.tr();
        let inserted = match range.clone() {
            Some(range) => transaction.insert_text(text, Some((range.start, range.end))),
            None => transaction.insert_text(text, None),
        };
        if inserted.is_err() {
            return;
        }
        let end = match range {
            Some(range) => range.start + text.len(),
            None => transaction.selection().to(),
        };
        let start = end.saturating_sub(text.len());
        if let Some(selected) = selected {
            let byte = |offset: usize| {
                let mut units = 0;
                text.char_indices()
                    .find(|(_, char)| {
                        let found = units >= offset;
                        units += char.len_utf16();
                        found
                    })
                    .map_or(text.len(), |(byte, _)| byte)
            };
            let doc = transaction.doc().clone();
            let selection = Selection::text(
                &doc,
                start + byte(selected.start),
                start + byte(selected.end),
            );
            transaction.set_selection(selection);
        }
        transaction.meta.composition = Some(self.composition);
        transaction.scroll_into_view();
        self.dispatch(transaction, cx);
        self.composing = (!text.is_empty()).then_some(start..end);
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        self.boxes
            .range_bounds(self.input_context()?.positions(range))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.input_context()?.offset(self.boxes.position_at(point)?))
    }
}

impl Focusable for RichText {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for RichText {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.boxes.clear();
        self.nodes.clear();
        if !cx.has_active_drag() {
            self.drag_over = None;
        }
        let over = self.drag_over.as_ref();
        let drop_caret = over.and_then(|over| over.location).map(|at| at.caret);
        let focused = self.focus.is_focused(window);
        let selection = self.state.selection;
        let frame = Frame {
            doc: &self.state.doc,
            boxes: &self.boxes,
            nodes: &self.nodes,
            dragged: over.and_then(|over| over.source),
            selection,
            caret_visible: focused && self.caret_shown,
            composing: self.composing.clone(),
            matches: self.find.as_ref().map_or(&[], |find| &find.matches),
            current_match: self.find.as_ref().and_then(|find| find.current),
            editor: cx.weak_entity(),
            host: self.host.clone(),
            ids: &self.ids,
            folded: &self.folded,
        };
        let document = render_document(&frame, window, cx);
        let editor = cx.entity();
        let after_layout = canvas(
            {
                let editor = editor.clone();
                move |bounds, _, cx| {
                    editor.update(cx, |editor, cx| {
                        editor.bounds = bounds;
                        editor.scroll_to_caret(cx)
                    })
                }
            },
            {
                let focus = self.focus.clone();
                let selecting = self.dragging.is_some();
                let primary = cx.theme().primary;
                move |bounds, _, window, cx| {
                    if let Some(caret) = drop_caret {
                        window.paint_quad(fill(caret, primary).corner_radii(px(1.5)));
                    }
                    if selecting {
                        follow_selection(&editor, window);
                    }
                    window.handle_input(&focus, ElementInputHandler::new(bounds, editor), cx)
                }
            },
        )
        .absolute()
        .inset_0();
        keys::handlers(div().id("rich-text"), cx)
            .key_context("RichText")
            .track_focus(&self.focus)
            .relative()
            .w_full()
            .min_h_full()
            .p_4()
            .cursor_text()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<DraggedNode>, _, cx| {
                    let source = event.drag(cx).source.id;
                    this.drag_over(event.event.position, Some(source), cx);
                }),
            )
            .on_drop(cx.listener(Self::move_node))
            .child(document)
            // Last, so it runs after every textblock has its place.
            .child(after_layout)
    }
}

/// Keeps a selection following the pointer outside the editor too.
fn follow_selection(editor: &Entity<RichText>, window: &mut Window) {
    let moving = editor.downgrade();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
        if phase == DispatchPhase::Capture {
            moving.update(cx, |editor, cx| editor.drag(event, cx)).ok();
        }
    });
    let released = editor.downgrade();
    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
        if phase == DispatchPhase::Capture {
            released
                .update(cx, |editor, cx| {
                    editor.dragging = None;
                    cx.notify();
                })
                .ok();
        }
    });
}
