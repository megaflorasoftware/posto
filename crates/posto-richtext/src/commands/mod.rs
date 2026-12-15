//! Editing commands: TipTap's commands and the ProseMirror commands they
//! wrap, with TipTap's calling convention.
//!
//! A command runs against a transaction it shares with whoever called it
//! (TipTap's `CommandProps.tr`), so chained and nested commands see each
//! other's changes. With `dispatch` off it only answers whether it could
//! run, which is how toolbars decide what is enabled. Like TipTap, running a
//! command hands back its transaction even when the command returns false:
//! the editor dispatches it either way, and the normalizers (the trailing
//! paragraph, for one) react to empty transactions too.

pub mod active;
mod base;
mod blocks;
mod by_name;
mod content;
pub mod keymap;
pub mod links;
mod lists;
mod marks;
pub mod media;

pub use content::{Content, InsertOptions};

use crate::model::{Attrs, MarkKind, Node, NodeKind, ResolvedPos};
use crate::state::{EditorState, Selection, Transaction};
use crate::transform::TransformError;
use std::sync::Arc;

/// Which node or mark `updateAttributes` changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttrTarget {
    Node(NodeKind),
    Mark(MarkKind),
}

/// Every command the editor offers, named after TipTap's.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    // Marks.
    ToggleMark {
        mark: MarkKind,
        attrs: Attrs,
        extend_empty_mark_range: bool,
    },
    SetMark {
        mark: MarkKind,
        attrs: Attrs,
    },
    UnsetMark {
        mark: MarkKind,
        extend_empty_mark_range: bool,
    },
    UnsetAllMarks,
    ExtendMarkRange {
        mark: MarkKind,
        attrs: Option<Attrs>,
    },
    ToggleBold,
    ToggleItalic,
    ToggleStrike,
    ToggleCode,
    /// `attrs` holds `href` and optionally `target`, `rel`, `class`, `title`.
    SetLink {
        attrs: Attrs,
    },
    ToggleLink {
        attrs: Attrs,
    },
    UnsetLink,

    // Textblock types.
    SetNode {
        node: NodeKind,
        attrs: Attrs,
    },
    ToggleNode {
        node: NodeKind,
        toggle: NodeKind,
        attrs: Attrs,
    },
    SetParagraph,
    SetHeading {
        level: u8,
    },
    ToggleHeading {
        level: u8,
    },
    SetCodeBlock {
        attrs: Attrs,
    },
    ToggleCodeBlock {
        attrs: Attrs,
    },
    ClearNodes,

    // Wrappers.
    WrapIn {
        node: NodeKind,
        attrs: Attrs,
    },
    ToggleWrap {
        node: NodeKind,
        attrs: Attrs,
    },
    Lift {
        node: NodeKind,
        attrs: Attrs,
    },
    SetBlockquote,
    ToggleBlockquote,
    UnsetBlockquote,

    // Lists.
    ToggleList {
        list: NodeKind,
        item: NodeKind,
        keep_marks: bool,
        attrs: Attrs,
    },
    ToggleBulletList,
    ToggleOrderedList,
    WrapInList {
        list: NodeKind,
        attrs: Attrs,
    },
    LiftListItem,
    SinkListItem,
    SplitListItem {
        attrs: Attrs,
    },

    // ProseMirror's base commands.
    DeleteSelection,
    JoinBackward,
    JoinForward,
    JoinUp,
    JoinDown,
    JoinTextblockBackward,
    JoinTextblockForward,
    JoinItemBackward,
    JoinItemForward,
    SelectNodeBackward,
    SelectNodeForward,
    SplitBlock {
        keep_marks: bool,
    },
    LiftEmptyBlock,
    CreateParagraphNear,
    NewlineInCode,
    ExitCode,
    SelectAll,
    SelectParentNode,
    SelectTextblockStart,
    SelectTextblockEnd,
    DeleteCurrentNode,
    DeleteNode {
        node: NodeKind,
    },
    DeleteRange {
        from: usize,
        to: usize,
    },
    UndoInputRule,

    // Insertion.
    InsertContent {
        content: Content,
        options: InsertOptions,
    },
    InsertContentAt {
        from: usize,
        to: usize,
        content: Content,
        options: InsertOptions,
    },
    SetHardBreak,
    SetHorizontalRule,
    /// TipTap's `cut`: moves `from..to` to `target`.
    MoveRange {
        from: usize,
        to: usize,
        target: usize,
    },

    // Selection and attributes.
    SetTextSelection {
        from: usize,
        to: usize,
    },
    SetNodeSelection {
        pos: usize,
    },
    /// Only moves the caret here: focus itself is the view's business.
    Focus {
        pos: Option<usize>,
    },
    UpdateAttributes {
        target: AttrTarget,
        attrs: Attrs,
    },
    /// TipTap's `setMeta("preventAutolink", true)`, used in link chains.
    PreventAutolink,

    // History.
    Undo,
    Redo,
}

/// TipTap's `CommandProps`: the shared transaction, whether to apply
/// changes, and the state the outermost command started from.
pub(crate) struct Cx<'a> {
    pub tr: &'a mut Transaction,
    pub dispatch: bool,
    pub state: &'a EditorState,
    /// Set when a transform step failed: where TipTap would have thrown,
    /// and the transaction must not be dispatched.
    pub failed: bool,
}

impl<'a> Cx<'a> {
    pub fn new(tr: &'a mut Transaction, dispatch: bool, state: &'a EditorState) -> Cx<'a> {
        Cx {
            tr,
            dispatch,
            state,
            failed: false,
        }
    }

    /// Records a failed step; returns false for the caller to pass on.
    pub fn fail(&mut self) -> bool {
        self.failed = true;
        false
    }

    /// Records the failure of a step whose result the command ignores.
    pub fn track<T, E>(&mut self, result: Result<T, E>) {
        if result.is_err() {
            self.failed = true;
        }
    }

    pub fn doc(&self) -> Arc<Node> {
        self.tr.doc().clone()
    }

    pub fn selection(&self) -> Selection {
        self.tr.selection()
    }
}

pub(crate) fn resolve(doc: &Arc<Node>, pos: usize) -> Option<ResolvedPos> {
    doc.resolve(pos).ok()
}

/// Commands treat a transform error as "can't": in TipTap it would throw
/// out of the command.
pub(crate) fn ok<T>(result: Result<T, TransformError>) -> bool {
    result.is_ok()
}

impl Command {
    fn exec(&self, cx: &mut Cx) -> bool {
        use Command::*;
        match self {
            ToggleMark {
                mark,
                attrs,
                extend_empty_mark_range,
            } => marks::toggle_mark(cx, *mark, attrs, *extend_empty_mark_range),
            SetMark { mark, attrs } => marks::set_mark(cx, *mark, attrs),
            UnsetMark {
                mark,
                extend_empty_mark_range,
            } => marks::unset_mark(cx, *mark, *extend_empty_mark_range),
            UnsetAllMarks => marks::unset_all_marks(cx),
            ExtendMarkRange { mark, attrs } => marks::extend_mark_range(cx, *mark, attrs.as_ref()),
            ToggleBold => marks::toggle_mark(cx, MarkKind::Bold, &Attrs::new(), false),
            ToggleItalic => marks::toggle_mark(cx, MarkKind::Italic, &Attrs::new(), false),
            ToggleStrike => marks::toggle_mark(cx, MarkKind::Strike, &Attrs::new(), false),
            ToggleCode => marks::toggle_mark(cx, MarkKind::Code, &Attrs::new(), false),
            SetLink { attrs } => links::set_link(cx, attrs),
            ToggleLink { attrs } => links::toggle_link(cx, attrs),
            UnsetLink => links::unset_link(cx),

            SetNode { node, attrs } => blocks::set_node(cx, *node, attrs),
            ToggleNode {
                node,
                toggle,
                attrs,
            } => blocks::toggle_node(cx, *node, *toggle, attrs),
            SetParagraph => blocks::set_node(cx, NodeKind::Paragraph, &Attrs::new()),
            SetHeading { level } => {
                if !(1..=6).contains(level) {
                    return false;
                }
                blocks::set_node(cx, NodeKind::Heading, &level_attrs(*level))
            }
            ToggleHeading { level } => {
                if !(1..=6).contains(level) {
                    return false;
                }
                blocks::toggle_node(
                    cx,
                    NodeKind::Heading,
                    NodeKind::Paragraph,
                    &level_attrs(*level),
                )
            }
            SetCodeBlock { attrs } => blocks::set_node(cx, NodeKind::CodeBlock, attrs),
            ToggleCodeBlock { attrs } => {
                blocks::toggle_node(cx, NodeKind::CodeBlock, NodeKind::Paragraph, attrs)
            }
            ClearNodes => blocks::clear_nodes(cx),

            WrapIn { node, attrs } => blocks::wrap_in(cx, *node, attrs),
            ToggleWrap { node, attrs } => blocks::toggle_wrap(cx, *node, attrs),
            Lift { node, attrs } => blocks::lift(cx, *node, attrs),
            SetBlockquote => blocks::wrap_in(cx, NodeKind::Blockquote, &Attrs::new()),
            ToggleBlockquote => blocks::toggle_wrap(cx, NodeKind::Blockquote, &Attrs::new()),
            UnsetBlockquote => blocks::lift(cx, NodeKind::Blockquote, &Attrs::new()),

            ToggleList {
                list,
                item,
                keep_marks,
                attrs,
            } => lists::toggle_list(cx, *list, *item, *keep_marks, attrs),
            ToggleBulletList => lists::toggle_list(
                cx,
                NodeKind::BulletList,
                NodeKind::ListItem,
                false,
                &Attrs::new(),
            ),
            ToggleOrderedList => lists::toggle_list(
                cx,
                NodeKind::OrderedList,
                NodeKind::ListItem,
                false,
                &Attrs::new(),
            ),
            WrapInList { list, attrs } => lists::wrap_in_list(cx, *list, attrs),
            LiftListItem => lists::lift_list_item(cx),
            SinkListItem => lists::sink_list_item(cx),
            SplitListItem { attrs } => lists::split_list_item(cx, attrs),

            DeleteSelection => base::delete_selection(cx),
            JoinBackward => base::join_backward(cx),
            JoinForward => base::join_forward(cx),
            JoinUp => base::join_up(cx),
            JoinDown => base::join_down(cx),
            JoinTextblockBackward => base::join_textblock_backward(cx),
            JoinTextblockForward => base::join_textblock_forward(cx),
            JoinItemBackward => base::join_item(cx, -1),
            JoinItemForward => base::join_item(cx, 1),
            SelectNodeBackward => base::select_node_backward(cx),
            SelectNodeForward => base::select_node_forward(cx),
            SplitBlock { keep_marks } => base::split_block(cx, *keep_marks),
            LiftEmptyBlock => base::lift_empty_block(cx),
            CreateParagraphNear => base::create_paragraph_near(cx),
            NewlineInCode => base::newline_in_code(cx),
            ExitCode => base::exit_code(cx),
            SelectAll => base::select_all(cx),
            SelectParentNode => base::select_parent_node(cx),
            SelectTextblockStart => base::select_textblock_side(cx, -1),
            SelectTextblockEnd => base::select_textblock_side(cx, 1),
            DeleteCurrentNode => blocks::delete_current_node(cx),
            DeleteNode { node } => blocks::delete_node(cx, *node),
            DeleteRange { from, to } => {
                if cx.dispatch && cx.tr.delete(*from, *to).is_err() {
                    return cx.fail();
                }
                true
            }
            UndoInputRule => base::undo_input_rule(cx),

            InsertContent { content, options } => {
                let selection = cx.selection();
                content::insert_content_at(cx, selection.from(), selection.to(), content, options)
            }
            InsertContentAt {
                from,
                to,
                content,
                options,
            } => content::insert_content_at(cx, *from, *to, content, options),
            SetHardBreak => blocks::set_hard_break(cx),
            SetHorizontalRule => blocks::set_horizontal_rule(cx),
            MoveRange { from, to, target } => base::move_range(cx, *from, *to, *target),

            SetTextSelection { from, to } => base::set_text_selection(cx, *from, *to),
            SetNodeSelection { pos } => base::set_node_selection(cx, *pos),
            Focus { pos } => base::focus(cx, *pos),
            UpdateAttributes { target, attrs } => blocks::update_attributes(cx, *target, attrs),
            PreventAutolink => {
                cx.tr.meta.prevent_autolink = true;
                true
            }

            Undo => base::history(cx, false),
            Redo => base::history(cx, true),
        }
    }
}

fn level_attrs(level: u8) -> Attrs {
    let mut attrs = Attrs::new();
    attrs.insert("level".into(), serde_json::Value::from(level));
    attrs
}

/// Runs `command` as `editor.commands.x()` does: the result, and the
/// transaction to dispatch whatever the result. No transaction means a step
/// failed midway, where TipTap would have thrown before dispatching.
pub fn run(state: &EditorState, command: &Command) -> (bool, Option<Transaction>) {
    run_chain(state, std::slice::from_ref(command))
}

/// Whether `command` can run, as `editor.can().x()` answers.
pub fn can(state: &EditorState, command: &Command) -> bool {
    can_chain(state, std::slice::from_ref(command))
}

/// `editor.chain()…run()`: every command runs on one transaction, whatever
/// the earlier ones returned; the result is whether all succeeded.
pub fn run_chain(state: &EditorState, commands: &[Command]) -> (bool, Option<Transaction>) {
    let mut tr = state.tr();
    let mut cx = Cx::new(&mut tr, true, state);
    let mut all = true;
    for command in commands {
        all &= command.exec(&mut cx);
        if cx.failed {
            return (false, None);
        }
    }
    (all, Some(tr))
}

/// `editor.can().chain()…run()`.
pub fn can_chain(state: &EditorState, commands: &[Command]) -> bool {
    let mut tr = state.tr();
    let mut cx = Cx::new(&mut tr, false, state);
    let mut all = true;
    for command in commands {
        all &= command.exec(&mut cx);
        if cx.failed {
            return false;
        }
    }
    all
}

/// Runs `command` and applies its transaction, returning the new state and
/// the command's result.
pub fn execute(state: &EditorState, command: &Command) -> (EditorState, bool) {
    match run(state, command) {
        (result, Some(tr)) => (state.apply(tr), result),
        (_, None) => (state.clone(), false),
    }
}

/// clearNodes on a transaction of `state`, for the clear-document
/// normalizer.
pub(crate) fn clear_nodes_tr(tr: &mut Transaction, state: &EditorState) -> bool {
    blocks::clear_nodes(&mut Cx::new(tr, true, state))
}
