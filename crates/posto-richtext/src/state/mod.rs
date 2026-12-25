//! Editor state and transactions, following prosemirror-state. The state is
//! immutable and cheap to clone: the document is shared, and the history
//! keeps its items behind `Arc`s.
//!
//! The editor's ProseMirror plugins become fixed parts of `apply`: the undo
//! history, TipTap's input-rule undo record, and the normalizers that append
//! transactions (see [`normalize`]).

mod normalize;
mod ops;
mod selection;
mod transaction;

pub use normalize::{used_component_names, Normalizer};
pub use ops::selection_to_insertion_end;
pub use selection::{find_gap_cursor_from, gap_valid, Bookmark, Selection, SelectionKind};
pub use transaction::{now_ms, HistoryMeta, InputRuleUndo, Meta, Transaction, UiEvent};

use crate::history::{self, HistoryOptions, HistoryState, RootInfo};
use crate::model::{Mark, Node, NodeKind};
use posto_core::BodySyntax;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Slots a component declares, as the adapter reports them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ComponentSlots {
    pub slots: Vec<String>,
    pub has_default_slot: bool,
}

/// Component slot schemas keyed by the name the document uses.
pub type ComponentSchemas = BTreeMap<String, ComponentSlots>;

#[derive(Clone, Debug, Default)]
pub struct EditorConfig {
    /// MDX files get the MDX normalizers. Markdown files never contain
    /// components, so the same schema serves both.
    pub syntax: BodySyntax,
    pub component_schemas: Arc<ComponentSchemas>,
    pub history: HistoryOptions,
}

#[derive(Clone, Debug)]
pub struct EditorState {
    pub doc: Arc<Node>,
    pub selection: Selection,
    /// Marks the next typed text gets, when set explicitly (toggling bold
    /// with a caret, for example).
    pub stored_marks: Option<Vec<Mark>>,
    pub history: Arc<HistoryState>,
    /// What the last input rule did, while Backspace can still undo it.
    pub input_rule: Option<Arc<InputRuleUndo>>,
    /// TipTap's trailing-node plugin state: whether the document still needs
    /// a paragraph at its end.
    pub needs_trailing_node: bool,
    pub config: Arc<EditorConfig>,
    /// A fixed time for new transactions, for tests. `None` uses the clock.
    pub clock: Option<u64>,
}

impl EditorState {
    /// A state for `doc` with the caret at the start.
    pub fn new(doc: Arc<Node>, config: EditorConfig) -> EditorState {
        let selection = Selection::at_start(&doc);
        EditorState::with_selection(doc, selection, config)
    }

    pub fn with_selection(
        doc: Arc<Node>,
        selection: Selection,
        config: EditorConfig,
    ) -> EditorState {
        let needs_trailing_node = normalize::needs_trailing_node(&doc);
        EditorState {
            doc,
            selection,
            stored_marks: None,
            history: Arc::new(HistoryState::default()),
            input_rule: None,
            needs_trailing_node,
            config: Arc::new(config),
            clock: None,
        }
    }

    pub fn tr(&self) -> Transaction {
        Transaction::new(self)
    }

    /// Applies a transaction and whatever the normalizers append to it.
    pub fn apply(&self, tr: Transaction) -> EditorState {
        self.apply_transaction(tr).0
    }

    /// Like [`EditorState::apply`], also returning every transaction that
    /// was applied: the root first, then appended ones.
    pub fn apply_transaction(&self, root: Transaction) -> (EditorState, Vec<Transaction>) {
        let normalizers = Normalizer::ordered(self.config.syntax.is_mdx());
        let root_info = RootInfo {
            history_redo: root.meta.history.as_ref().map(|meta| meta.redo),
            add_to_history: root.meta.add_to_history,
        };
        let mut new_state = self.apply_inner(&root, None);
        let mut trs = vec![root];
        // Per normalizer: the state and transaction count it last saw.
        let mut seen: Option<Vec<(EditorState, usize)>> = None;
        // Normalizers settle quickly; the bound stops a buggy one from
        // looping forever.
        for _round in 0..32 {
            let mut have_new = false;
            for (index, normalizer) in normalizers.iter().enumerate() {
                let (old_state, n) = match &seen {
                    Some(seen) => (seen[index].0.clone(), seen[index].1),
                    None => (self.clone(), 0),
                };
                let appended = if n < trs.len() {
                    normalizer.append(&trs[n..], &old_state, &new_state)
                } else {
                    None
                };
                if let Some(mut tr) = appended {
                    tr.meta.appended = true;
                    if seen.is_none() {
                        let mut list = Vec::with_capacity(normalizers.len());
                        for j in 0..normalizers.len() {
                            if j < index {
                                list.push((new_state.clone(), trs.len()));
                            } else {
                                list.push((self.clone(), 0));
                            }
                        }
                        seen = Some(list);
                    }
                    new_state = new_state.apply_inner(&tr, Some(&root_info));
                    trs.push(tr);
                    have_new = true;
                }
                if let Some(seen) = seen.as_mut() {
                    seen[index] = (new_state.clone(), trs.len());
                }
            }
            if !have_new {
                break;
            }
        }
        (new_state, trs)
    }

    fn apply_inner(&self, tr: &Transaction, root: Option<&RootInfo>) -> EditorState {
        let doc = tr.doc().clone();
        let selection = tr.selection();
        let stored_marks = if selection.cursor_pos().is_some() {
            tr.stored_marks().cloned()
        } else {
            None
        };
        let history =
            history::apply_transaction(&self.history, self, tr, root, &self.config.history);
        let input_rule = if let Some(undo) = &tr.meta.input_rule {
            Some(undo.clone())
        } else if tr.selection_set() || tr.doc_changed() {
            None
        } else {
            self.input_rule.clone()
        };
        let needs_trailing_node = if tr.doc_changed() {
            normalize::needs_trailing_node(&doc)
        } else {
            self.needs_trailing_node
        };
        let config = match &tr.meta.mdx_schemas {
            Some(schemas) => Arc::new(EditorConfig {
                component_schemas: schemas.clone(),
                ..(*self.config).clone()
            }),
            None => self.config.clone(),
        };
        EditorState {
            doc,
            selection,
            stored_marks,
            history,
            input_rule,
            needs_trailing_node,
            config,
            clock: self.clock,
        }
    }

    /// Replaces the document without recording history, as TipTap's
    /// `setContent` with `emitUpdate: false` does for external changes.
    pub fn reset_doc(&self, doc: Arc<Node>) -> EditorState {
        let mut state = EditorState::new(doc, (*self.config).clone());
        state.clock = self.clock;
        state
    }

    pub fn undo_depth(&self) -> usize {
        self.history.undo_depth()
    }

    pub fn redo_depth(&self) -> usize {
        self.history.redo_depth()
    }

    /// Whether the document is a single empty paragraph.
    pub fn is_empty(&self) -> bool {
        self.doc.child_count() == 1
            && self.doc.content[0].kind == NodeKind::Paragraph
            && self.doc.content[0].content.is_empty()
    }
}
