//! The rich text editor: keyboard, mouse and input methods over an
//! [`EditorState`].

use super::components::ComponentView;
use super::document::{render_document, Frame};
use super::drop::{locate, locate_block, DropLocation, NodeBoxes};
use super::find::Find;
use super::input_context::InputContext;
use super::keys::{self, Press, TextFieldKey};
use super::movement::{moved, Motion};
use super::node_ids::{NodeId, NodeIds};
use super::nodes::{DraggedNode, NodeHost};
use super::rich_clipboard;
use super::spelling::{self, IgnoreSpelling, Misspellings};
use super::text_block::{TextBoxes, Vertical};
use crate::preview::WebPreview;
use crate::spelling::Spelling;
use gpui_kit::base::input::{self, CorrectSpelling, LearnSpelling};
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{prelude::*, *};
use posto_core::project::adapter::ComponentRef;
use posto_richtext::clipboard;
use posto_richtext::commands::keymap::{self, Direction, KeyView};
use posto_richtext::commands::media::body_node_move_transaction;
use posto_richtext::commands::{self, Command};
use posto_richtext::input_rules::handle_text_input;
use posto_richtext::markdown::BodySyntax;
use posto_richtext::model::{text, Node};
use posto_richtext::state::{ComponentSchemas, EditorConfig, EditorState, Selection, Transaction};
use serde_json::Value;
use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(super) mod components;
mod page;

const BLINK: Duration = Duration::from_millis(530);
/// How close to the top or bottom of the page a drag starts to scroll it.
const EDGE: Pixels = px(48.);
/// Covered by the toolbar, which stays over the top of the page.
const TOOLBAR: Pixels = px(40.);
/// Covered by the find bar below it.
const FIND_BAR: Pixels = px(40.);
/// How long spell checking may hold up a frame. A long document is checked
/// over several.
const SPELLING_BUDGET: Duration = Duration::from_millis(6);
/// About as wide as the context menu, which must stay clear of the preview
/// where the preview covers it.
const MENU_WIDTH: Pixels = px(220.);

pub enum RichTextEvent {
    /// The document changed, by the user's hand or a command.
    Changed,
    SelectionChanged,
    /// The link shortcut: open the link editor at the selection.
    EditLink,
    /// The edit button on an image.
    EditImage(NodeId),
    AddComponent(AddComponent),
}

/// A component to add in place of this range.
#[derive(Clone, Debug)]
pub struct AddComponent {
    pub range: Range<usize>,
    /// The component it goes into.
    pub inside: Option<String>,
    /// `None` asks which.
    pub component: Option<ComponentRef>,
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
    /// The component it would go into.
    into: Option<Bounds<Pixels>>,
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
    /// See [`Self::set_blur`].
    blur: Pixels,
    blink: Option<Task<()>>,
    host: Rc<dyn NodeHost>,
    ids: NodeIds,
    folded: HashSet<NodeId>,
    /// `None` where the system has no spell checker, and in tests.
    spelling: Option<Rc<Spelling>>,
    misspellings: Misspellings,
    /// Checks the blocks one frame had no time for.
    spelling_task: Option<Task<()>>,
    /// The last change was made at the caret, which hasn't moved since: the
    /// word there is still being typed.
    typing: bool,
    /// The misspelled word the context menu was opened on, and what it reads,
    /// until the document changes.
    menu_word: Option<(Range<usize>, String)>,
    views: components::Views,
}

impl EventEmitter<RichTextEvent> for RichText {}

impl RichText {
    /// Draws the text out of focus by this much, from the next frame.
    pub fn set_blur(&mut self, blur: Pixels) {
        self.blur = blur;
    }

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
            this.typing = false;
            cx.notify();
        })
        .detach();
        let mut ids = NodeIds::default();
        ids.update(&doc);
        let mut editor = Self {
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
            blur: px(0.),
            blink: None,
            host,
            ids,
            folded: HashSet::new(),
            spelling: Spelling::new(),
            misspellings: Misspellings::default(),
            spelling_task: None,
            typing: false,
            menu_word: None,
            views: components::Views::default(),
        };
        editor.check_spelling(cx);
        editor
    }

    pub fn state(&self) -> &EditorState {
        &self.state
    }

    /// Shows a document that was changed outside the editor. Undo starts over.
    pub fn reset(&mut self, doc: Arc<Node>, cx: &mut Context<Self>) {
        self.state = self.state.reset_doc(doc);
        self.document_changed(cx);
        self.composing = None;
        self.typing = false;
        self.column = None;
        cx.emit(RichTextEvent::SelectionChanged);
        cx.notify();
    }

    /// [`RichText::reset`] for a document with other syntax in it.
    pub fn reset_with(&mut self, doc: Arc<Node>, syntax: BodySyntax, cx: &mut Context<Self>) {
        let config = EditorConfig {
            syntax,
            history: self.state.config.history,
            ..EditorConfig::default()
        };
        self.state = EditorState::new(doc.clone(), config);
        self.reset(doc, cx);
    }

    pub fn dispatch(&mut self, transaction: Transaction, cx: &mut Context<Self>) {
        self.reveal_caret |= transaction.meta.scroll_into_view;
        let state = self.state.apply(transaction);
        let state = self.keep_selection_visible(state, cx);
        self.set_state(state, cx);
    }

    /// Learns which slots components have, and gives the cards a section for
    /// each. That isn't an edit, so it doesn't count as a change.
    pub fn set_component_schemas(&mut self, schemas: ComponentSchemas, cx: &mut Context<Self>) {
        let mut transaction = self.state.tr();
        transaction.meta.mdx_schemas = Some(Arc::new(schemas));
        self.state = self.state.apply(transaction);
        self.document_changed(cx);
        self.settle_added();
        cx.notify();
    }

    fn document_changed(&mut self, cx: &mut Context<Self>) {
        // Its place may hold something else now.
        self.menu_word = None;
        self.ids.update(&self.state.doc);
        if let Some(find) = &mut self.find {
            find.refresh(&self.state.doc);
        }
        self.check_spelling(cx);
    }

    /// Finds the misspelled words, checking the blocks that changed now and,
    /// when there are too many for one frame, the rest over the next few.
    fn check_spelling(&mut self, cx: &mut Context<Self>) {
        if !self.check_spelling_for_a_while() || self.spelling_task.is_some() {
            return;
        }
        self.spelling_task = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(4))
                .await;
            let waiting = this.update(cx, |this, cx| {
                let waiting = this.check_spelling_for_a_while();
                if !waiting {
                    this.spelling_task = None;
                }
                cx.notify();
                waiting
            });
            if !waiting.unwrap_or(false) {
                return;
            }
        }));
    }

    /// Returns whether blocks are still waiting to be checked.
    fn check_spelling_for_a_while(&mut self) -> bool {
        let Some(spelling) = self.spelling.clone() else {
            return false;
        };
        let until = Instant::now() + SPELLING_BUDGET;
        self.misspellings.update(
            &self.state.doc,
            |text| spelling.misspelled(text),
            || Instant::now() < until,
        )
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
            self.typing = self.state.selection.empty();
            self.document_changed(cx);
        } else if moved {
            self.typing = false;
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
        if self.component_key(press, cx) {
            return;
        }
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
            TextFieldKey::Page(page) => self.page(page, cx),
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
            self.reveal_selected(cx);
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

    /// Ticks or unticks the task at `position`.
    pub(super) fn check_task(&mut self, position: usize, checked: bool, cx: &mut Context<Self>) {
        let mut transaction = self.state.tr();
        let set = transaction.set_node_attribute(position, "checked", checked.into());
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
        // A stray key must not replace a whole component.
        if selection.is_node()
            && self.is_component(selection.from())
            && ComponentView::get(cx) != ComponentView::Current
        {
            return;
        }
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

    /// A right click: the caret goes there, unless it is inside the selection,
    /// and a misspelled word there is selected. Then the menu opens.
    fn context_click(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus.focus(window, cx);
        self.dragging = None;
        let Some(position) = self.boxes.position_at(event.position) else {
            return;
        };
        let selection = self.state.selection;
        let inside =
            !selection.empty() && selection.from() <= position && position <= selection.to();
        let misspelled = self.misspellings.at(position);
        if !inside {
            let range = misspelled.clone().unwrap_or(position..position);
            self.select_range(range, cx);
        }
        let selection = self.state.selection;
        let doc = &self.state.doc;
        let misspelled = misspelled
            .filter(|range| (selection.from(), selection.to()) == (range.start, range.end))
            .and_then(|range| {
                let spelling = self.spelling.as_ref()?;
                let (text, within) = spelling::word_in_block(doc, &range)?;
                let guesses = spelling.guesses(&text, within.clone());
                Some((range, text[within].to_string(), guesses))
            });
        self.menu_word = None;
        let guesses = misspelled.map(|(range, word, guesses)| {
            self.menu_word = Some((range, word));
            guesses
        });
        let lines = context_menu(guesses, !selection.empty(), doc.content_size() <= 2);
        let menu = lines
            .into_iter()
            .fold(NativeMenu::new(), |menu, line| match line {
                Some((label, enabled, action)) => menu.menu_with_disabled(label, !enabled, action),
                None => menu.separator(),
            });
        menu.show(self.menu_position(event.position), window, cx);
    }

    /// Where the context menu opens. Where the preview covers anything drawn
    /// under it, the menu opens far enough left to stay over the editor.
    fn menu_position(&self, pointer: Point<Pixels>) -> Point<Pixels> {
        if !WebPreview::ALWAYS_ON_TOP {
            return pointer;
        }
        let editor = self.scroll.bounds().intersect(&self.bounds);
        let x = pointer
            .x
            .min(editor.right() - MENU_WIDTH)
            .max(editor.left());
        point(x, pointer.y)
    }

    fn correct_spelling(
        &mut self,
        action: &CorrectSpelling,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.focus.is_focused(window) {
            return cx.propagate();
        }
        let Some((range, word)) = self.menu_word.clone() else {
            return;
        };
        if let Some(transaction) =
            spelling::replace_word(&self.state, range, &word, &action.replacement)
        {
            self.dispatch(transaction, cx);
        }
    }

    fn learn_spelling(&mut self, _: &LearnSpelling, window: &mut Window, cx: &mut Context<Self>) {
        self.accept_word(Spelling::learn, window, cx);
    }

    fn ignore_spelling(&mut self, _: &IgnoreSpelling, window: &mut Window, cx: &mut Context<Self>) {
        self.accept_word(Spelling::ignore, window, cx);
    }

    /// Learns or ignores the menu's word, then checks again where it was wrong.
    fn accept_word(
        &mut self,
        accept: fn(&Spelling, &str),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.focus.is_focused(window) {
            return cx.propagate();
        }
        let (Some((_, word)), Some(spelling)) = (self.menu_word.take(), self.spelling.clone())
        else {
            return;
        };
        accept(&spelling, &word);
        self.misspellings.forget(&word);
        self.check_spelling(cx);
        cx.notify();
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
        self.begin_component_drag(pointer, source, cx);
        let (location, into) = self.locate(pointer, source, cx);
        self.drag_over = Some(DragOver {
            pointer,
            source,
            location,
            into,
        });
        self.scroll_near_edge(cx);
        cx.notify();
    }

    /// Where it would land, and in which component.
    fn locate(
        &self,
        pointer: Point<Pixels>,
        source: Option<NodeId>,
        cx: &App,
    ) -> (Option<DropLocation>, Option<Bounds<Pixels>>) {
        let source = source.and_then(|source| self.ids.position(source));
        let doc = &self.state.doc;
        let (nodes, boxes) = (&self.nodes, &self.boxes);
        if let Some(source) = source.filter(|source| self.is_component(*source)) {
            if ComponentView::get(cx) != ComponentView::Current {
                let holds = |node: &Node| self.is_container(node);
                return locate_block(doc, nodes, boxes, self.bounds, pointer, source, holds)
                    .map_or((None, None), |(location, into)| (Some(location), into));
            }
        }
        let location = locate(doc, nodes, boxes, self.bounds, pointer, source);
        (location, None)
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
        if ComponentView::get(cx) != ComponentView::Current && self.is_component(source) {
            self.focus.focus(window, cx);
            self.move_component(source, position, cx);
            return;
        }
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
            let (location, into) = self.locate(pointer, source, cx);
            if let Some(over) = &mut self.drag_over {
                (over.location, over.into) = (location, into);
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
            self.end_component_drag();
        }
        let over = self.drag_over.as_ref();
        let drop_caret = over.and_then(|over| over.location).map(|at| at.caret);
        let drop_into = over.and_then(|over| over.into);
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
            misspellings: &self.misspellings,
            typing_at: (self.typing && selection.empty()).then_some(selection.head),
            editor: cx.weak_entity(),
            host: self.host.clone(),
            ids: &self.ids,
            folded: &self.folded,
            blur: self.blur,
            view: ComponentView::get(cx),
            densities: &self.views.densities,
            unfolded: &self.views.unfolded,
            opened: self.opened_component(cx),
            small: self.views.is_small(cx),
        };
        let document = render_document(&frame, window, cx);
        let editor = cx.entity();
        let after_layout = canvas(
            {
                let editor = editor.clone();
                move |bounds, _, cx| {
                    editor.update(cx, |editor, cx| {
                        editor.bounds = bounds;
                        editor.settle_components(cx);
                        editor.scroll_to_caret(cx)
                    })
                }
            },
            {
                let focus = self.focus.clone();
                let selecting = self.dragging.is_some();
                let primary = cx.theme().primary;
                move |bounds, _, window, cx| {
                    if let Some(into) = drop_into {
                        let border = outline(into, primary.opacity(0.35), BorderStyle::Solid);
                        window.paint_quad(border.corner_radii(px(8.)));
                    }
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
            // Room to scroll while cards are drawn small.
            .when_some(self.views.padding(), |page, (top, bottom)| {
                page.pt(top + px(16.)).pb(bottom)
            })
            .cursor_text()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::context_click))
            .on_action(cx.listener(Self::correct_spelling))
            .on_action(cx.listener(Self::learn_spelling))
            .on_action(cx.listener(Self::ignore_spelling))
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

/// A line of the context menu: what it says, whether it can be chosen, and
/// what it does. `None` is a separator.
type MenuLine = Option<(SharedString, bool, Box<dyn Action>)>;

/// The body's context menu: what can be done about the misspelled word it
/// was opened on, given the checker's guesses for it, then the clipboard.
fn context_menu(guesses: Option<Vec<String>>, selected: bool, empty: bool) -> Vec<MenuLine> {
    let line = |label: &str, enabled: bool, action: Box<dyn Action>| {
        Some((SharedString::from(label.to_string()), enabled, action))
    };
    let mut lines = Vec::new();
    if let Some(guesses) = guesses {
        if guesses.is_empty() {
            lines.push(line("No Guesses Found", false, Box::new(LearnSpelling)));
        }
        lines.extend(guesses.into_iter().take(10).map(|guess| {
            let replacement = SharedString::from(guess);
            let correct = CorrectSpelling {
                replacement: replacement.clone(),
            };
            Some((replacement, true, Box::new(correct) as Box<dyn Action>))
        }));
        lines.extend([
            None,
            line("Ignore Spelling", true, Box::new(IgnoreSpelling)),
            line("Learn Spelling", true, Box::new(LearnSpelling)),
            None,
        ]);
    }
    lines.extend([
        line("Cut", selected, Box::new(input::Cut)),
        line("Copy", selected, Box::new(input::Copy)),
        line("Paste", true, Box::new(input::Paste)),
        None,
        line("Select All", !empty, Box::new(input::SelectAll)),
    ]);
    lines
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

#[cfg(test)]
// Single ranges are what the tests expect, not typos for arrays.
#[allow(clippy::single_range_in_vec_init)]
mod spelling_tests {
    use super::RichText;
    use crate::rich_text::components::Facts;
    use crate::rich_text::nodes::{NodeHost, NodeRef};
    use crate::rich_text::spelling::IgnoreSpelling;
    use crate::spelling::Spelling;
    use crate::ui::ImagePreview;
    use gpui_kit::base::input::{CorrectSpelling, Undo};
    use gpui_kit::{
        AnyElement, App, Entity, Modifiers, MouseButton, ScrollHandle, TestAppContext,
        VisualTestContext, Window,
    };
    use posto_core::project::adapter::ComponentRef;
    use posto_richtext::document::LoadedBody;
    use posto_richtext::markdown::BodySyntax;
    use posto_richtext::model::Node;
    use posto_richtext::state::EditorConfig;
    use std::cell::RefCell;
    use std::ops::Range;
    use std::rc::Rc;

    /// The documents here have no images or components.
    struct NoNodes;

    impl NodeHost for NoNodes {
        fn inline_component(&self, _: &str) -> Option<String> {
            None
        }

        fn image(&self, _: &str, _: &mut Window, _: &mut App) -> ImagePreview {
            unreachable!()
        }

        fn facts(&self, _: NodeRef, _: &Node, _: &mut Window, _: &mut App) -> Facts {
            unreachable!()
        }

        fn usual(&self, _: &str) -> Vec<ComponentRef> {
            unreachable!()
        }

        fn source(&self, _: &Node) -> String {
            unreachable!()
        }

        fn unknown_fields(&self, _: &str, _: &App) -> Option<gpui_kit::SharedString> {
            unreachable!()
        }

        fn card_form(
            &self,
            _: NodeRef,
            _: &Node,
            _: &mut Window,
            _: &mut App,
        ) -> Option<AnyElement> {
            unreachable!()
        }

        fn chip_form(&self, _: NodeRef, _: &Node, _: &mut Window, _: &mut App) -> AnyElement {
            unreachable!()
        }
    }

    type Accepted = Rc<RefCell<Vec<String>>>;

    fn editor<'a>(
        markdown: &str,
        cx: &'a mut TestAppContext,
    ) -> (Entity<RichText>, &'a mut VisualTestContext, Accepted) {
        cx.update(gpui_kit::init);
        let doc = LoadedBody::load(markdown, &BodySyntax::for_path("a.md")).doc;
        let accepted = Accepted::default();
        let spelling = Spelling::fake(&["wrod", "teh"], accepted.clone());
        let (editor, cx) = cx.add_window_view(|window, cx| {
            let host = Rc::new(NoNodes);
            let config = EditorConfig::default();
            let mut editor = RichText::new(doc, config, host, ScrollHandle::new(), window, cx);
            editor.spelling = Some(spelling);
            editor.check_spelling(cx);
            editor
        });
        cx.run_until_parked();
        (editor, cx, accepted)
    }

    fn text(editor: &Entity<RichText>, cx: &mut VisualTestContext) -> String {
        editor.read_with(cx, |editor, _| {
            let doc = &editor.state.doc;
            doc.text_between(0, doc.content_size(), Some("\n"), None)
        })
    }

    fn found(editor: &Entity<RichText>, cx: &mut VisualTestContext) -> Vec<Range<usize>> {
        editor.read_with(cx, |editor, _| {
            editor.misspellings.within(0, usize::MAX).to_vec()
        })
    }

    fn right_click(editor: &Entity<RichText>, position: usize, cx: &mut VisualTestContext) {
        let caret = editor.read_with(cx, |editor, _| editor.boxes.caret(position).unwrap());
        cx.simulate_mouse_down(caret.center(), MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
    }

    fn selection(editor: &Entity<RichText>, cx: &mut VisualTestContext) -> Range<usize> {
        editor.read_with(cx, |editor, _| {
            let selection = editor.state.selection;
            selection.from()..selection.to()
        })
    }

    /// Each line's label, with "(off)" after one that can't be chosen.
    fn labels(guesses: Option<Vec<String>>, selected: bool, empty: bool) -> Vec<String> {
        let lines = super::context_menu(guesses, selected, empty);
        let label = |line: super::MenuLine| match line {
            Some((label, true, _)) => label.to_string(),
            Some((label, false, _)) => format!("{label} (off)"),
            None => "-".to_string(),
        };
        lines.into_iter().map(label).collect()
    }

    #[test]
    fn menu_offers_guesses_then_the_clipboard() {
        let guesses = Some(vec!["word".to_string(), "ward".to_string()]);
        assert_eq!(
            labels(guesses, true, false),
            [
                "word",
                "ward",
                "-",
                "Ignore Spelling",
                "Learn Spelling",
                "-",
                "Cut",
                "Copy",
                "Paste",
                "-",
                "Select All"
            ]
        );
        assert_eq!(
            labels(Some(Vec::new()), false, false)[..3],
            ["No Guesses Found (off)", "-", "Ignore Spelling"]
        );
        assert_eq!(
            labels(None, false, true),
            ["Cut (off)", "Copy (off)", "Paste", "-", "Select All (off)"]
        );
    }

    #[gpui_kit::test]
    fn right_click_selects_the_word_and_corrects_it(cx: &mut TestAppContext) {
        let (editor, cx, _) = editor("A **wrod** and teh end", cx);
        let wrod = found(&editor, cx)[0].clone();
        assert_eq!(found(&editor, cx).len(), 2);
        right_click(&editor, wrod.start + 2, cx);
        assert_eq!(selection(&editor, cx), wrod);
        cx.dispatch_action(CorrectSpelling {
            replacement: "word".into(),
        });
        assert_eq!(text(&editor, cx), "A word and teh end");
        assert_eq!(selection(&editor, cx), wrod.end..wrod.end);
        assert_eq!(found(&editor, cx).len(), 1);
        cx.dispatch_action(Undo);
        assert_eq!(text(&editor, cx), "A wrod and teh end");
    }

    #[gpui_kit::test]
    fn right_click_keeps_a_selection_it_lands_in(cx: &mut TestAppContext) {
        let (editor, cx, _) = editor("One wrod two", cx);
        editor.update(cx, |editor, cx| editor.select_range(1..9, cx));
        // On the misspelled word, but inside the selection.
        right_click(&editor, 6, cx);
        assert_eq!(selection(&editor, cx), 1..9);
        // Outside it, the caret goes where the click was.
        right_click(&editor, 11, cx);
        assert_eq!(selection(&editor, cx), 11..11);
    }

    #[gpui_kit::test]
    fn ignoring_a_word_clears_its_marks(cx: &mut TestAppContext) {
        let (editor, cx, accepted) = editor("teh one\n\nand teh two\n\nwrod", cx);
        assert_eq!(found(&editor, cx).len(), 3);
        right_click(&editor, 2, cx);
        cx.dispatch_action(IgnoreSpelling);
        assert_eq!(*accepted.borrow(), ["teh"]);
        let left = found(&editor, cx);
        assert_eq!(left.len(), 1);
        let word = editor.read_with(cx, |editor, _| {
            editor
                .state
                .doc
                .text_between(left[0].start, left[0].end, None, None)
        });
        assert_eq!(word, "wrod");
    }

    #[gpui_kit::test]
    fn the_word_being_typed_is_not_marked_until_the_caret_leaves(cx: &mut TestAppContext) {
        let (editor, cx, _) = editor("Start", cx);
        editor.update(cx, |editor, cx| editor.select_range(6..6, cx));
        editor.update_in(cx, |editor, window, cx| editor.focus.focus(window, cx));
        cx.simulate_input(" wrod");
        let typing = |cx: &mut VisualTestContext| editor.read_with(cx, |editor, _| editor.typing);
        assert_eq!(found(&editor, cx), [7..11]);
        assert!(typing(cx));
        editor.update(cx, |editor, cx| editor.select_range(3..3, cx));
        assert!(!typing(cx));
    }
}
