//! Transactions, prosemirror-state's `Transaction`: a transform that also
//! tracks the selection, stored marks, a timestamp and metadata.

use super::selection::Selection;
use super::EditorState;
use crate::model::{Mark, Node, Slice};
use crate::transform::{Transform, TransformError};
use serde_json::Value;
use std::collections::BTreeMap;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

/// Where a change came from, ProseMirror's `uiEvent` meta.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiEvent {
    Paste,
    Cut,
    Drop,
}

/// What the input rule that produced a transaction replaced, so Backspace
/// right after can undo it (TipTap's `undoInputRule`).
#[derive(Clone, Debug)]
pub struct InputRuleUndo {
    pub steps: Vec<crate::transform::Step>,
    pub docs: Vec<Arc<Node>>,
    pub from: usize,
    pub to: usize,
    pub text: String,
}

/// Transaction metadata. Named fields cover what the editor's plugins read;
/// `other` carries anything else a caller wants to pass along.
#[derive(Clone, Debug, Default)]
pub struct Meta {
    /// `Some(false)` keeps the transaction out of undo history.
    pub add_to_history: Option<bool>,
    /// Starts a new undo group with the next change.
    pub close_history: bool,
    /// Set on the transactions undo and redo produce.
    pub history: Option<HistoryMeta>,
    pub ui_event: Option<UiEvent>,
    /// A paste whose HTML came from a ProseMirror editor (`data-pm-slice`);
    /// TipTap's paste rules skip those.
    pub pasted_from_editor: bool,
    /// TipTap's `preventAutolink`.
    pub prevent_autolink: bool,
    pub prevent_clear_document: bool,
    pub composition: Option<u64>,
    /// Set on transactions the normalizers append.
    pub appended: bool,
    pub skip_trailing_node: bool,
    pub mdx_slot_sync: bool,
    pub mdx_raw_invalidate: bool,
    /// New component schemas; also re-runs slot sync.
    pub mdx_schemas: Option<Arc<super::ComponentSchemas>>,
    pub input_rule: Option<Arc<InputRuleUndo>>,
    pub scroll_into_view: bool,
    pub other: BTreeMap<String, Value>,
}

#[derive(Clone, Debug)]
pub struct HistoryMeta {
    pub redo: bool,
    pub state: Arc<crate::history::HistoryState>,
}

#[derive(Clone, Debug)]
pub struct Transaction {
    transform: Transform,
    cur_selection: Selection,
    cur_selection_for: usize,
    selection_set: bool,
    stored_marks: Option<Vec<Mark>>,
    stored_marks_for: usize,
    stored_marks_set: bool,
    /// Milliseconds; history groups changes closer than 500 ms.
    pub time: u64,
    pub meta: Meta,
}

impl Deref for Transaction {
    type Target = Transform;

    fn deref(&self) -> &Transform {
        &self.transform
    }
}

impl DerefMut for Transaction {
    fn deref_mut(&mut self) -> &mut Transform {
        &mut self.transform
    }
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl Transaction {
    pub fn new(state: &EditorState) -> Transaction {
        Transaction {
            transform: Transform::new(state.doc.clone()),
            cur_selection: state.selection,
            cur_selection_for: 0,
            selection_set: false,
            stored_marks: state.stored_marks.clone(),
            stored_marks_for: 0,
            stored_marks_set: false,
            time: state.clock.unwrap_or_else(now_ms),
            meta: Meta::default(),
        }
    }

    pub fn transform(&self) -> &Transform {
        &self.transform
    }

    /// The selection, mapped through any steps added since it was set.
    pub fn selection(&self) -> Selection {
        if self.cur_selection_for < self.transform.steps.len() {
            let mapping = self.transform.mapping.slice_from(self.cur_selection_for);
            self.cur_selection.map(&self.transform.doc, &mapping)
        } else {
            self.cur_selection
        }
    }

    fn sync_selection(&mut self) {
        if self.cur_selection_for < self.transform.steps.len() {
            self.cur_selection = self.selection();
            self.cur_selection_for = self.transform.steps.len();
        }
    }

    pub fn set_selection(&mut self, selection: Selection) -> &mut Self {
        self.cur_selection = selection;
        self.cur_selection_for = self.transform.steps.len();
        self.selection_set = true;
        self.stored_marks = None;
        self.stored_marks_set = false;
        self.stored_marks_for = self.transform.steps.len();
        self
    }

    pub fn selection_set(&self) -> bool {
        self.selection_set
    }

    /// Stored marks are cleared by any step, as in ProseMirror.
    pub fn stored_marks(&self) -> Option<&Vec<Mark>> {
        if self.stored_marks_for == self.transform.steps.len() {
            self.stored_marks.as_ref()
        } else {
            None
        }
    }

    pub fn stored_marks_set(&self) -> bool {
        self.stored_marks_set && self.stored_marks_for == self.transform.steps.len()
    }

    pub fn set_stored_marks(&mut self, marks: Option<Vec<Mark>>) -> &mut Self {
        self.stored_marks = marks;
        self.stored_marks_for = self.transform.steps.len();
        self.stored_marks_set = true;
        self
    }

    /// Makes typed text get exactly `marks` unless they already apply.
    pub fn ensure_marks(&mut self, marks: Vec<Mark>) -> &mut Self {
        let current = match self.stored_marks() {
            Some(marks) => marks.clone(),
            None => self.marks_at(self.selection().from()),
        };
        if !Mark::same_set(&current, &marks) {
            self.set_stored_marks(Some(marks));
        }
        self
    }

    fn marks_at(&self, pos: usize) -> Vec<Mark> {
        self.transform
            .doc
            .resolve(pos)
            .map(|resolved| resolved.marks())
            .unwrap_or_default()
    }

    pub fn add_stored_mark(&mut self, mark: &Mark) -> &mut Self {
        let base = self
            .stored_marks()
            .cloned()
            .unwrap_or_else(|| self.marks_at(self.selection().head));
        self.ensure_marks(mark.add_to_set(&base))
    }

    pub fn remove_stored_mark(&mut self, kind: crate::model::MarkKind) -> &mut Self {
        let base = self
            .stored_marks()
            .cloned()
            .unwrap_or_else(|| self.marks_at(self.selection().head));
        self.ensure_marks(crate::model::remove_kind(&base, kind))
    }

    pub fn doc(&self) -> &Arc<Node> {
        &self.transform.doc
    }

    pub fn scroll_into_view(&mut self) -> &mut Self {
        self.meta.scroll_into_view = true;
        self
    }

    /// Replaces the selection with `slice`, putting the caret after it.
    pub fn replace_selection(&mut self, slice: Slice) -> Result<&mut Self, TransformError> {
        self.sync_selection();
        let selection = self.selection();
        super::ops::replace_selection(self, selection, slice)?;
        Ok(self)
    }

    /// Replaces the selection with `node`, taking the marks at the selection
    /// when `inherit_marks` is set.
    pub fn replace_selection_with(
        &mut self,
        node: Arc<Node>,
        inherit_marks: bool,
    ) -> Result<&mut Self, TransformError> {
        self.sync_selection();
        let selection = self.selection();
        let node = if inherit_marks {
            let marks = match self.stored_marks() {
                Some(marks) => marks.clone(),
                None => {
                    let doc = self.doc().clone();
                    let from = doc.resolve(selection.from())?;
                    if selection.empty() {
                        from.marks()
                    } else {
                        let to = doc.resolve(selection.to())?;
                        from.marks_across(&to).unwrap_or_default()
                    }
                }
            };
            Arc::new(node.with_marks(marks))
        } else {
            node
        };
        super::ops::replace_selection_with(self, selection, node)?;
        Ok(self)
    }

    pub fn delete_selection(&mut self) -> Result<&mut Self, TransformError> {
        self.replace_selection(Slice::empty())
    }

    /// Types `text` over the selection, or over `from..to` when given.
    pub fn insert_text(
        &mut self,
        text: &str,
        range: Option<(usize, usize)>,
    ) -> Result<&mut Self, TransformError> {
        let Some((from, to)) = range else {
            if text.is_empty() {
                return self.delete_selection();
            }
            return self.replace_selection_with(Arc::new(Node::text(text, Vec::new())), true);
        };
        if text.is_empty() {
            return self.delete_range(from, to).map(|_| ()).map(|_| self);
        }
        let marks = match self.stored_marks() {
            Some(marks) => marks.clone(),
            None => {
                let doc = self.doc().clone();
                let start = doc.resolve(from)?;
                if to == from {
                    start.marks()
                } else {
                    start.marks_across(&doc.resolve(to)?).unwrap_or_default()
                }
            }
        };
        self.replace_range_with(from, to, Arc::new(Node::text(text, marks)))?;
        let selection = self.selection();
        if !selection.empty() && selection.to() == from + text.len() {
            let doc = self.doc().clone();
            let resolved = doc.resolve(selection.to())?;
            self.set_selection(Selection::near(&resolved, 1));
        }
        Ok(self)
    }

    pub fn set_meta_value(&mut self, key: &str, value: Value) -> &mut Self {
        self.meta.other.insert(key.to_string(), value);
        self
    }

    pub fn meta_value(&self, key: &str) -> Option<&Value> {
        self.meta.other.get(key)
    }
}
