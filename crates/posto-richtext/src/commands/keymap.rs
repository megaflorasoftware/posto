//! Keyboard handling: the key bindings of every extension the body editor
//! loads, tried in TipTap's plugin order (extensions reversed, then sorted
//! by priority), as ProseMirror's `handleKeyDown` prop chain does.
//!
//! Each TipTap binding calls `editor.commands.x()`, which dispatches its
//! transaction whether or not the command succeeded; a key can therefore
//! apply several transactions before a handler claims it. Keys no handler
//! claims (plain Backspace inside text, arrows within a line) are left to
//! the view, as ProseMirror leaves them to the browser.

use super::active::is_node_active;
use super::base;
use super::{resolve, run_chain, Command, Cx};
use crate::input_rules::{run_group, RuleGroup};
use crate::model::{Attrs, MarkKind, NodeKind};
use crate::state::{find_gap_cursor_from, EditorState, Selection, Transaction};

/// A direction for [`KeyView::end_of_textblock`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

/// What only the view knows: whether the caret is on the first or last
/// visual line of its textblock.
pub trait KeyView {
    fn end_of_textblock(&self, state: &EditorState, dir: Direction) -> bool;
}

/// A view without layout: left and right are answered from the caret's
/// offset, up and down never report the end of a textblock.
pub struct NoLayout;

impl KeyView for NoLayout {
    fn end_of_textblock(&self, state: &EditorState, dir: Direction) -> bool {
        let Some(head) = resolve(&state.doc, state.selection.head) else {
            return false;
        };
        if !head.parent().is_textblock() {
            return false;
        }
        match dir {
            Direction::Left => head.parent_offset == 0,
            Direction::Right => head.parent_offset == head.parent().content_size(),
            Direction::Up | Direction::Down => false,
        }
    }
}

/// The outcome of a key press.
#[derive(Clone, Debug)]
pub struct KeyResult {
    pub state: EditorState,
    /// Whether a binding claimed the key; when false the view should apply
    /// its default (caret movement, native deletion).
    pub handled: bool,
    /// Mod-k: open the link editor (Mantine's "edit-link" event).
    pub edit_link: bool,
    /// A step failed partway (TipTap would have thrown); the state holds
    /// whatever was dispatched before.
    pub failed: bool,
}

/// A key in ProseMirror's notation ("Mod-Shift-7", "Backspace"), with Mod
/// meaning Command as on macOS.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Key {
    alt: bool,
    ctrl: bool,
    meta: bool,
    shift: bool,
    base: String,
}

fn parse_key(spec: &str) -> Key {
    let mut key = Key {
        alt: false,
        ctrl: false,
        meta: false,
        shift: false,
        base: String::new(),
    };
    let mut rest = spec;
    loop {
        // A trailing "-" is the minus key itself, not a separator.
        match rest.split_once('-') {
            Some((modifier, tail)) if !tail.is_empty() => {
                match modifier {
                    "Mod" | "Meta" | "Cmd" | "m" => key.meta = true,
                    "Ctrl" | "Control" | "c" => key.ctrl = true,
                    "Alt" | "a" => key.alt = true,
                    "Shift" | "s" => key.shift = true,
                    _ => {
                        key.base = rest.to_string();
                        return key;
                    }
                }
                rest = tail;
            }
            _ => {
                key.base = if rest == "Space" {
                    " ".to_string()
                } else {
                    rest.to_string()
                };
                return key;
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Handler {
    EditLink,
    MarkExit(MarkKind),
    Run(&'static str),
    Rules(RuleGroup),
    BranchingDelete,
    ListDelete,
    ListBackspace,
    MdxSlotArrowDown,
    GapCursor(Direction),
    CodeBlockBackspace,
    CodeBlockEnter,
    CodeBlockArrowDown,
    BlockquoteBackspace,
    CoreBackspace,
    CoreDelete,
    CoreEnter,
}

/// Which handler groups apply to which keys, in plugin order. `None` as the
/// key means "any Enter", for the input-rule plugins.
fn bindings(components: bool) -> Vec<(Option<&'static str>, Handler)> {
    use Handler::*;
    let mut list: Vec<(Option<&'static str>, Handler)> = vec![
        // Link (priority 1000): Mantine's Mod-k and the exitable mark.
        (Some("ArrowRight"), MarkExit(MarkKind::Link)),
        (Some("Mod-k"), EditLink),
        // Paragraph (priority 1000).
        (Some("Mod-Alt-0"), Run("setParagraph")),
        // The list item's branching delete keymap (priority 101).
        (Some("Delete"), BranchingDelete),
        (Some("Mod-Delete"), BranchingDelete),
    ];
    if components {
        list.push((Some("ArrowDown"), MdxSlotArrowDown));
    }
    list.extend([
        (None, Rules(RuleGroup::HtmlInline)),
        (None, Rules(RuleGroup::HtmlBlock)),
        (None, Rules(RuleGroup::Image)),
        (None, Rules(RuleGroup::BlockImage)),
        (Some("Mod-Shift-s"), Run("toggleStrike")),
        (None, Rules(RuleGroup::Strike)),
        (Some("Mod-Shift-7"), Run("toggleOrderedList")),
        (None, Rules(RuleGroup::OrderedList)),
        (Some("Delete"), ListDelete),
        (Some("Mod-Delete"), ListDelete),
        (Some("Backspace"), ListBackspace),
        (Some("Mod-Backspace"), ListBackspace),
        (Some("Enter"), Run("splitListItem")),
        (Some("Tab"), Run("sinkListItem")),
        (Some("Shift-Tab"), Run("liftListItem")),
        (Some("Mod-i"), Run("toggleItalic")),
        (Some("Mod-I"), Run("toggleItalic")),
        (None, Rules(RuleGroup::Italic)),
        (None, Rules(RuleGroup::HorizontalRule)),
        (Some("Mod-z"), Run("undo")),
        (Some("Shift-Mod-z"), Run("redo")),
        (Some("Mod-y"), Run("redo")),
        (Some("Mod-Alt-1"), Run("heading1")),
        (Some("Mod-Alt-2"), Run("heading2")),
        (Some("Mod-Alt-3"), Run("heading3")),
        (Some("Mod-Alt-4"), Run("heading4")),
        (Some("Mod-Alt-5"), Run("heading5")),
        (Some("Mod-Alt-6"), Run("heading6")),
        (None, Rules(RuleGroup::Heading)),
        (Some("Mod-Enter"), Run("setHardBreak")),
        (Some("Shift-Enter"), Run("setHardBreak")),
        (Some("ArrowLeft"), GapCursor(Direction::Left)),
        (Some("ArrowRight"), GapCursor(Direction::Right)),
        (Some("ArrowUp"), GapCursor(Direction::Up)),
        (Some("ArrowDown"), GapCursor(Direction::Down)),
        (Some("Mod-Alt-c"), Run("toggleCodeBlock")),
        (Some("Backspace"), CodeBlockBackspace),
        (Some("Enter"), CodeBlockEnter),
        (Some("ArrowDown"), CodeBlockArrowDown),
        (None, Rules(RuleGroup::CodeBlock)),
        (Some("ArrowRight"), MarkExit(MarkKind::Code)),
        (Some("Mod-e"), Run("toggleCode")),
        (None, Rules(RuleGroup::Code)),
        (Some("Mod-Shift-8"), Run("toggleBulletList")),
        (None, Rules(RuleGroup::BulletList)),
        (Some("Mod-Shift-b"), Run("toggleBlockquote")),
        (Some("Backspace"), BlockquoteBackspace),
        (None, Rules(RuleGroup::Blockquote)),
        (Some("Mod-b"), Run("toggleBold")),
        (Some("Mod-B"), Run("toggleBold")),
        (None, Rules(RuleGroup::Bold)),
        // The core keymap, with its macOS additions.
        (Some("Enter"), CoreEnter),
        (Some("Mod-Enter"), Run("exitCode")),
        (Some("Backspace"), CoreBackspace),
        (Some("Mod-Backspace"), CoreBackspace),
        (Some("Shift-Backspace"), CoreBackspace),
        (Some("Delete"), CoreDelete),
        (Some("Mod-Delete"), CoreDelete),
        (Some("Mod-a"), Run("selectAll")),
        (Some("Ctrl-h"), CoreBackspace),
        (Some("Alt-Backspace"), CoreBackspace),
        (Some("Ctrl-d"), CoreDelete),
        (Some("Ctrl-Alt-Backspace"), CoreDelete),
        (Some("Alt-Delete"), CoreDelete),
        (Some("Alt-d"), CoreDelete),
        (Some("Ctrl-a"), Run("selectTextblockStart")),
        (Some("Ctrl-e"), Run("selectTextblockEnd")),
    ]);
    list
}

fn named_command(name: &str) -> Option<Command> {
    Some(match name {
        "setParagraph" => Command::SetParagraph,
        "toggleStrike" => Command::ToggleStrike,
        "toggleOrderedList" => Command::ToggleOrderedList,
        "splitListItem" => Command::SplitListItem {
            attrs: Attrs::new(),
        },
        "sinkListItem" => Command::SinkListItem,
        "liftListItem" => Command::LiftListItem,
        "toggleItalic" => Command::ToggleItalic,
        "undo" => Command::Undo,
        "redo" => Command::Redo,
        "setHardBreak" => Command::SetHardBreak,
        "toggleCodeBlock" => Command::ToggleCodeBlock {
            attrs: Attrs::new(),
        },
        "toggleCode" => Command::ToggleCode,
        "toggleBulletList" => Command::ToggleBulletList,
        "toggleBlockquote" => Command::ToggleBlockquote,
        "toggleBold" => Command::ToggleBold,
        "exitCode" => Command::ExitCode,
        "selectAll" => Command::SelectAll,
        "selectTextblockStart" => Command::SelectTextblockStart,
        "selectTextblockEnd" => Command::SelectTextblockEnd,
        heading if heading.starts_with("heading") => Command::ToggleHeading {
            level: heading["heading".len()..].parse().ok()?,
        },
        _ => return None,
    })
}

/// The editor as a key handler sees it: the current state, which each
/// dispatched transaction replaces.
struct Session<'a> {
    state: EditorState,
    edit_link: bool,
    /// A step failed: TipTap would have thrown out of the key handler.
    failed: bool,
    view: &'a dyn KeyView,
}

impl Session<'_> {
    /// `editor.commands.x()`: runs and dispatches, whatever the result.
    fn command(&mut self, command: &Command) -> bool {
        self.chain(std::slice::from_ref(command))
    }

    /// `editor.chain()…run()`.
    fn chain(&mut self, commands: &[Command]) -> bool {
        match run_chain(&self.state, commands) {
            (result, Some(tr)) => {
                self.state = self.state.apply(tr);
                result
            }
            (_, None) => {
                self.failed = true;
                false
            }
        }
    }

    /// A TipTap command written inline (`commands.first`, `command(fn)`).
    /// Like `first`, stops at the first failed step.
    fn with_cx(&mut self, steps: &[fn(&mut Cx) -> bool]) -> bool {
        let state = self.state.clone();
        let mut tr = state.tr();
        let mut cx = Cx::new(&mut tr, true, &state);
        let mut result = false;
        for step in steps {
            if step(&mut cx) {
                result = true;
                break;
            }
            if cx.failed {
                break;
            }
        }
        if cx.failed {
            self.failed = true;
            return false;
        }
        self.state = state.apply(tr);
        result
    }

    fn dispatch(&mut self, tr: Transaction) {
        self.state = self.state.apply(tr);
    }

    fn handle(&mut self, handler: Handler, key: &Key) -> bool {
        use Handler::*;
        match handler {
            EditLink => {
                self.edit_link = true;
                true
            }
            MarkExit(kind) => self.mark_exit(kind),
            Run(name) => match named_command(name) {
                Some(command) => self.command(&command),
                None => false,
            },
            Rules(group) => {
                if key.base != "Enter" {
                    return false;
                }
                let Some(pos) = self
                    .state
                    .selection
                    .cursor_pos()
                    .filter(|_| self.state.selection.is_text())
                else {
                    return false;
                };
                match run_group(&self.state, group, pos, pos, "\n") {
                    Some(tr) => {
                        self.dispatch(tr);
                        true
                    }
                    None => false,
                }
            }
            BranchingDelete => self.branching_delete(),
            ListDelete => self.list_delete(),
            ListBackspace => self.list_backspace(),
            MdxSlotArrowDown => self.mdx_slot_arrow_down(),
            GapCursor(dir) => self.gap_cursor(dir),
            CodeBlockBackspace => self.code_block_backspace(),
            CodeBlockEnter => self.code_block_enter(),
            CodeBlockArrowDown => self.code_block_arrow_down(),
            BlockquoteBackspace => self.blockquote_backspace(),
            CoreBackspace => self.with_cx(&[
                base::undo_input_rule,
                clear_at_document_start,
                base::delete_selection,
                base::join_backward,
                base::select_node_backward,
            ]),
            CoreDelete => self.with_cx(&[
                base::delete_selection,
                super::blocks::delete_current_node,
                base::join_forward,
                base::select_node_forward,
            ]),
            CoreEnter => self.with_cx(&[
                base::newline_in_code,
                base::create_paragraph_near,
                base::lift_empty_block,
                |cx| base::split_block(cx, true),
            ]),
        }
    }

    /// TipTap's `Mark.handleExit`: ArrowRight at the end of a textblock
    /// that ends in the mark types a space outside it.
    fn mark_exit(&mut self, kind: MarkKind) -> bool {
        let Some(from) = resolve(&self.state.doc, self.state.selection.from()) else {
            return false;
        };
        if from.pos != from.end(from.depth()) {
            return false;
        }
        let marks = from.marks();
        if !marks.iter().any(|m| m.kind == kind) {
            return false;
        }
        let mut tr = self.state.tr();
        tr.remove_stored_mark(kind);
        if tr.insert_text(" ", Some((from.pos, from.pos))).is_err() {
            return false;
        }
        self.dispatch(tr);
        true
    }

    fn branching_delete(&mut self) -> bool {
        let state = &self.state;
        let selection = state.selection;
        if !selection.empty() {
            return false;
        }
        let Some(from) = resolve(&state.doc, selection.from()) else {
            return false;
        };
        if !from.parent().is_textblock() || from.parent_offset != from.parent().content_size() {
            return false;
        }
        let Some(item_depth) = (1..=from.depth())
            .rev()
            .find(|d| from.node(*d).kind == NodeKind::ListItem)
        else {
            return false;
        };
        let item = from.node(item_depth);
        let index = from.index(item_depth);
        let Some(next) = item.maybe_child(index + 1) else {
            return false;
        };
        if !next.kind.is_list() {
            return false;
        }
        let branching = next
            .content
            .iter()
            .any(|child| child.kind == NodeKind::ListItem && child.child_count() > 1);
        if !branching {
            return false;
        }
        let nested_pos = from.after(from.depth());
        let Some(nested) = resolve(&state.doc, nested_pos).and_then(|p| p.node_after()) else {
            return false;
        };
        if !nested.kind.is_list() || nested.content.is_empty() {
            return false;
        }
        let insert_pos = from.after(item_depth);
        let mut tr = state.tr();
        if tr
            .delete(nested_pos, nested_pos + nested.node_size())
            .is_err()
        {
            return false;
        }
        let mapped = tr.mapping.map(insert_pos, 1);
        if tr.insert(mapped, nested.content.clone()).is_err() {
            return false;
        }
        let doc = tr.doc().clone();
        let mapped_selection = selection.map(&doc, &tr.mapping);
        tr.set_selection(mapped_selection);
        self.dispatch(tr);
        true
    }

    fn list_delete(&mut self) -> bool {
        let state = self.state.clone();
        let none = Attrs::new();
        if !is_node_active(
            &state.doc,
            &state.selection,
            Some(NodeKind::ListItem),
            &none,
        ) {
            return false;
        }
        if !at_end_of_list_item(&state) {
            return false;
        }
        let selection = state.selection;
        let (Some(from), Some(to)) = (
            resolve(&state.doc, selection.from()),
            resolve(&state.doc, selection.to()),
        ) else {
            return false;
        };
        if !selection.empty() && from.same_parent(&to) {
            return false;
        }
        let item = find_list_item_pos(&state);
        let next_depth = next_list_depth(&state);
        if let (Some((_, item_depth)), Some(next_depth)) = (item, next_depth) {
            if next_depth > item_depth {
                return self.chain(&[
                    Command::Focus {
                        pos: Some(selection.from() + 4),
                    },
                    Command::Lift {
                        node: NodeKind::ListItem,
                        attrs: Attrs::new(),
                    },
                    Command::JoinBackward,
                ]);
            }
            if next_depth < item_depth {
                return self.chain(&[Command::JoinForward, Command::JoinBackward]);
            }
        }
        self.command(&Command::JoinItemForward)
    }

    fn list_backspace(&mut self) -> bool {
        if self.command(&Command::UndoInputRule) {
            return true;
        }
        let state = self.state.clone();
        let selection = state.selection;
        if selection.from() != selection.to() {
            return false;
        }
        let none = Attrs::new();
        let in_item = is_node_active(&state.doc, &selection, Some(NodeKind::ListItem), &none);
        let Some(anchor) = resolve(&state.doc, selection.anchor) else {
            return false;
        };
        if !in_item && has_list_before(&state) {
            if anchor.depth() == 0 {
                return false;
            }
            let Some(list_pos) =
                resolve(&state.doc, anchor.before(anchor.depth()).saturating_sub(1))
            else {
                return false;
            };
            let list = list_pos.parent().clone();
            let mut last_item: Option<usize> = None;
            list.descendants(|node, pos, _, _| {
                if node.kind == NodeKind::ListItem {
                    last_item = Some(pos);
                }
                true
            });
            let Some(last_item) = last_item else {
                return false;
            };
            let Some(last_pos) =
                resolve(&state.doc, list_pos.start(list_pos.depth()) + last_item + 1)
            else {
                return false;
            };
            return self.chain(&[
                Command::MoveRange {
                    from: anchor.start(anchor.depth()) - 1,
                    to: anchor.end(anchor.depth()) + 1,
                    target: last_pos.end(last_pos.depth()),
                },
                Command::JoinForward,
            ]);
        }
        if !in_item {
            return false;
        }
        let Some(from) = resolve(&state.doc, selection.from()) else {
            return false;
        };
        if from.parent_offset > 0 || selection.from() != selection.to() {
            return false;
        }
        self.chain(&[Command::LiftListItem])
    }

    fn mdx_slot_arrow_down(&mut self) -> bool {
        let state = &self.state;
        let selection = state.selection;
        if !selection.is_text() || !selection.empty() {
            return false;
        }
        let Some(head) = resolve(&state.doc, selection.head) else {
            return false;
        };
        if !head.parent().is_textblock() || head.parent_offset < head.parent().content_size() {
            return false;
        }
        let Some(slot_depth) = (1..=head.depth())
            .rev()
            .find(|d| head.node(*d).kind == NodeKind::MdxSlot)
        else {
            return false;
        };
        for depth in slot_depth..head.depth() {
            if head.index(depth) + 1 != head.node(depth).child_count() {
                return false;
            }
        }
        let after = head.after(head.depth());
        let gap = resolve(&state.doc, after).and_then(|p| find_gap_cursor_from(&p, 1, false));
        let mut tr = state.tr();
        if let Some(gap) = gap {
            tr.set_selection(Selection::gap(gap.pos));
            tr.scroll_into_view();
            self.dispatch(tr);
            return true;
        }
        let next = resolve(&state.doc, head.after(slot_depth))
            .and_then(|p| Selection::find_from(&p, 1, true));
        let Some(next) = next else {
            return false;
        };
        tr.set_selection(next);
        tr.scroll_into_view();
        self.dispatch(tr);
        true
    }

    fn gap_cursor(&mut self, dir: Direction) -> bool {
        let state = &self.state;
        let selection = state.selection;
        let forward = matches!(dir, Direction::Right | Direction::Down);
        let Some(mut start) = resolve(
            &state.doc,
            if forward {
                selection.to()
            } else {
                selection.from()
            },
        ) else {
            return false;
        };
        let mut must_move = selection.empty();
        if selection.is_text() {
            if !self.view.end_of_textblock(state, dir) || start.depth() == 0 {
                return false;
            }
            must_move = false;
            let pos = if forward {
                start.after(start.depth())
            } else {
                start.before(start.depth())
            };
            let Some(resolved) = resolve(&state.doc, pos) else {
                return false;
            };
            start = resolved;
        }
        let Some(found) = find_gap_cursor_from(&start, if forward { 1 } else { -1 }, must_move)
        else {
            return false;
        };
        let mut tr = state.tr();
        tr.set_selection(Selection::gap(found.pos));
        self.dispatch(tr);
        true
    }

    fn code_block_backspace(&mut self) -> bool {
        let state = &self.state;
        let selection = state.selection;
        let Some(anchor) = resolve(&state.doc, selection.anchor) else {
            return false;
        };
        if !selection.empty() || anchor.parent().kind != NodeKind::CodeBlock {
            return false;
        }
        if anchor.pos == 1 || anchor.parent().content_size() == 0 {
            return self.command(&Command::ClearNodes);
        }
        false
    }

    fn code_block_enter(&mut self) -> bool {
        let state = &self.state;
        let selection = state.selection;
        let Some(from) = resolve(&state.doc, selection.from()) else {
            return false;
        };
        if !selection.empty() || from.parent().kind != NodeKind::CodeBlock {
            return false;
        }
        let at_end = from.parent_offset == from.parent().content_size();
        if !at_end || !from.parent().text_content().ends_with("\n\n") {
            return false;
        }
        let pos = from.pos;
        self.chain(&[
            Command::DeleteRange {
                from: pos - 2,
                to: pos,
            },
            Command::ExitCode,
        ])
    }

    fn code_block_arrow_down(&mut self) -> bool {
        let state = self.state.clone();
        let selection = state.selection;
        let Some(from) = resolve(&state.doc, selection.from()) else {
            return false;
        };
        if !selection.empty() || from.parent().kind != NodeKind::CodeBlock {
            return false;
        }
        if from.parent_offset != from.parent().content_size() {
            return false;
        }
        let after = from.after(from.depth());
        if state.doc.node_at(after).is_some() {
            let mut tr = state.tr();
            if let Some(resolved) = resolve(&state.doc, after) {
                tr.set_selection(Selection::near(&resolved, 1));
            }
            self.dispatch(tr);
            return true;
        }
        self.command(&Command::ExitCode)
    }

    fn blockquote_backspace(&mut self) -> bool {
        let state = self.state.clone();
        let selection = state.selection;
        if !selection.empty() {
            return false;
        }
        let Some(from) = resolve(&state.doc, selection.from()) else {
            return false;
        };
        if from.parent_offset != 0 || from.depth() == 0 {
            return false;
        }
        let parent_depth = from.depth() - 1;
        let parent = from.node(parent_depth).clone();
        let index = from.index(parent_depth);
        if index == 0 {
            return false;
        }
        if parent.kind == NodeKind::Blockquote {
            return self.command(&Command::Lift {
                node: NodeKind::Blockquote,
                attrs: Attrs::new(),
            });
        }
        let previous = &parent.content[index - 1];
        if previous.kind != NodeKind::Blockquote
            || !previous.last_child().is_some_and(|c| c.is_textblock())
        {
            return false;
        }
        let block_start = from.before(from.depth());
        let target = block_start - 2;
        let mut tr = state.tr();
        if tr.delete(block_start, from.after(from.depth())).is_err() {
            return false;
        }
        if tr.insert(target, from.parent().content.clone()).is_err() {
            return false;
        }
        tr.set_selection(Selection::cursor(target));
        tr.scroll_into_view();
        self.dispatch(tr);
        true
    }
}

/// The core Backspace's second step: in an empty textblock (not a
/// paragraph) at the very start of the document or of an isolating
/// container, reset it with clearNodes.
fn clear_at_document_start(cx: &mut Cx) -> bool {
    let selection = cx.selection();
    let doc = cx.doc();
    let Some(anchor) = resolve(&doc, selection.anchor) else {
        return false;
    };
    let pos = anchor.pos;
    let parent = anchor.parent().clone();
    let parent_pos = if parent.is_textblock() && pos > 0 {
        resolve(&doc, pos - 1)
    } else {
        Some(anchor.clone())
    };
    let Some(parent_pos) = parent_pos else {
        return false;
    };
    let isolating = parent_pos.parent().kind.is_isolating();
    let start = anchor.pos - anchor.parent_offset;
    let at_start = if isolating && parent_pos.parent().child_count() == 1 {
        start == anchor.pos
    } else {
        Selection::at_start(&doc).from() == pos
    };
    if !selection.empty()
        || !parent.is_textblock()
        || !parent.text_content().is_empty()
        || !at_start
        || parent.kind == NodeKind::Paragraph
    {
        return false;
    }
    super::blocks::clear_nodes(cx)
}

/// The list keymap's `isAtEndOfNode(state, "listItem")`.
fn at_end_of_list_item(state: &EditorState) -> bool {
    let Some(from) = resolve(&state.doc, state.selection.from()) else {
        return false;
    };
    let Some(depth) = (1..=from.depth())
        .rev()
        .find(|d| from.node(*d).kind == NodeKind::ListItem)
    else {
        return false;
    };
    let item_pos = from.before(depth);
    let Some(inside) = resolve(&state.doc, item_pos + 1) else {
        return false;
    };
    state.selection.anchor + 1 == inside.end(inside.depth())
}

/// `findListItemPos`: the position just inside the enclosing list item's
/// level, walking up one position per level, and that item's depth.
fn find_list_item_pos(state: &EditorState) -> Option<(usize, usize)> {
    let from = resolve(&state.doc, state.selection.from())?;
    let mut depth = from.depth();
    let mut pos = from.pos;
    while depth > 0 {
        if from.node(depth).kind == NodeKind::ListItem {
            return Some((pos, depth));
        }
        depth -= 1;
        pos = pos.saturating_sub(1);
    }
    None
}

/// `getNextListDepth`: the depth of the deepest list item around the
/// position four past the current item's, or `None` when there is none.
fn next_list_depth(state: &EditorState) -> Option<usize> {
    let (pos, _) = find_list_item_pos(state)?;
    let probe = resolve(&state.doc, pos + 4)?;
    (1..=probe.depth().min(20))
        .rev()
        .find(|d| probe.node(*d).kind == NodeKind::ListItem)
}

fn has_list_before(state: &EditorState) -> bool {
    let anchor = state.selection.anchor;
    let previous = anchor.saturating_sub(2);
    resolve(&state.doc, previous).is_some_and(|p| p.parent().kind.is_list())
}

/// Handles a key press. `key` uses ProseMirror's notation, with `Mod` for
/// Command.
pub fn handle_key(state: &EditorState, key: &str) -> KeyResult {
    handle_key_in(state, key, &NoLayout)
}

/// [`handle_key`] with a view that answers layout questions.
pub fn handle_key_in(state: &EditorState, key: &str, view: &dyn KeyView) -> KeyResult {
    let pressed = parse_key(key);
    let mut session = Session {
        state: state.clone(),
        edit_link: false,
        failed: false,
        view,
    };
    let mut handled = false;
    for (binding, handler) in bindings(state.config.syntax.has_components()) {
        let applies = match binding {
            Some(binding) => parse_key(binding) == pressed,
            None => pressed.base == "Enter",
        };
        if applies && session.handle(handler, &pressed) {
            handled = true;
            break;
        }
        if session.failed {
            break;
        }
    }
    KeyResult {
        state: session.state,
        handled,
        edit_link: session.edit_link,
        failed: session.failed,
    }
}
