//! Document transforms, following prosemirror-transform: steps, position
//! mapping, and the helpers that build steps (replace with slice fitting,
//! marks, lift, wrap, split, join, block type changes).

mod map;
mod mark;
mod replace;
mod step;
mod structure;

pub use map::{Assoc, MapResult, Mappable, Mapping, Recover, StepMap};
pub use replace::{replace_step, ReplaceStepError};
pub use step::{doc_slice, Step, StepError};
pub use structure::{
    can_change_type, can_join, can_split, drop_point, find_wrapping, find_wrapping_with_inner,
    insert_point, join_point, joinable, lift_target, Wrapper,
};

use crate::model::{Attrs, Mark, MarkKind, Node, NodeKind, NodeRange, Slice};
use serde_json::Value;
use std::sync::Arc;

pub type TransformError = StepError;

/// A document plus the steps applied to it so far.
#[derive(Clone, Debug)]
pub struct Transform {
    pub doc: Arc<Node>,
    pub steps: Vec<Step>,
    /// The document before each step.
    pub docs: Vec<Arc<Node>>,
    pub mapping: Mapping,
}

impl Transform {
    pub fn new(doc: Arc<Node>) -> Transform {
        Transform {
            doc,
            steps: Vec::new(),
            docs: Vec::new(),
            mapping: Mapping::new(),
        }
    }

    /// The document before any step.
    pub fn before(&self) -> &Arc<Node> {
        self.docs.first().unwrap_or(&self.doc)
    }

    pub fn doc_changed(&self) -> bool {
        !self.steps.is_empty()
    }

    pub fn step(&mut self, step: Step) -> Result<&mut Self, TransformError> {
        let doc = step.apply(&self.doc)?;
        self.add_step(step, doc);
        Ok(self)
    }

    /// Applies `step` if it applies, reporting whether it did.
    pub fn maybe_step(&mut self, step: Step) -> bool {
        match step.apply(&self.doc) {
            Ok(doc) => {
                self.add_step(step, doc);
                true
            }
            Err(_) => false,
        }
    }

    pub(crate) fn add_step(&mut self, step: Step, doc: Arc<Node>) {
        let previous = std::mem::replace(&mut self.doc, doc);
        self.docs.push(previous);
        self.mapping.append_map(step.get_map(), None);
        self.steps.push(step);
    }

    /// The range of the current document touched by the steps so far.
    pub fn changed_range(&self) -> Option<(usize, usize)> {
        let mut from = usize::MAX;
        let mut to = 0usize;
        let mut any = false;
        for (index, map) in self.mapping.maps().iter().enumerate() {
            if index > 0 && any {
                from = map.map(from, 1);
                to = map.map(to, -1);
            }
            map.for_each(|_, _, start, end| {
                any = true;
                from = from.min(start);
                to = to.max(end);
            });
        }
        any.then_some((from, to))
    }

    pub fn replace(
        &mut self,
        from: usize,
        to: usize,
        slice: Slice,
    ) -> Result<&mut Self, TransformError> {
        if let Some(step) = replace_step(&self.doc, from, to, slice)? {
            self.step(step)?;
        }
        Ok(self)
    }

    pub fn replace_with(
        &mut self,
        from: usize,
        to: usize,
        content: Vec<Arc<Node>>,
    ) -> Result<&mut Self, TransformError> {
        self.replace(from, to, Slice::new(content, 0, 0))
    }

    pub fn delete(&mut self, from: usize, to: usize) -> Result<&mut Self, TransformError> {
        self.replace(from, to, Slice::empty())
    }

    pub fn insert(
        &mut self,
        pos: usize,
        content: Vec<Arc<Node>>,
    ) -> Result<&mut Self, TransformError> {
        self.replace_with(pos, pos, content)
    }

    pub fn replace_range(
        &mut self,
        from: usize,
        to: usize,
        slice: Slice,
    ) -> Result<&mut Self, TransformError> {
        replace::replace_range(self, from, to, slice)?;
        Ok(self)
    }

    pub fn replace_range_with(
        &mut self,
        from: usize,
        to: usize,
        node: Arc<Node>,
    ) -> Result<&mut Self, TransformError> {
        replace::replace_range_with(self, from, to, node)?;
        Ok(self)
    }

    pub fn delete_range(&mut self, from: usize, to: usize) -> Result<&mut Self, TransformError> {
        replace::delete_range(self, from, to)?;
        Ok(self)
    }

    pub fn lift(&mut self, range: &NodeRange, target: usize) -> Result<&mut Self, TransformError> {
        structure::lift(self, range, target)?;
        Ok(self)
    }

    pub fn join(&mut self, pos: usize, depth: usize) -> Result<&mut Self, TransformError> {
        structure::join(self, pos, depth)?;
        Ok(self)
    }

    pub fn wrap(
        &mut self,
        range: &NodeRange,
        wrappers: &[Wrapper],
    ) -> Result<&mut Self, TransformError> {
        structure::wrap(self, range, wrappers)?;
        Ok(self)
    }

    pub fn set_block_type(
        &mut self,
        from: usize,
        to: usize,
        kind: NodeKind,
        attrs: &dyn Fn(&Node) -> Attrs,
    ) -> Result<&mut Self, TransformError> {
        structure::set_block_type(self, from, to, kind, attrs)?;
        Ok(self)
    }

    pub fn set_node_markup(
        &mut self,
        pos: usize,
        kind: Option<NodeKind>,
        attrs: &Attrs,
        marks: Option<Vec<Mark>>,
    ) -> Result<&mut Self, TransformError> {
        structure::set_node_markup(self, pos, kind, attrs, marks)?;
        Ok(self)
    }

    pub fn set_node_attribute(
        &mut self,
        pos: usize,
        attr: &str,
        value: Value,
    ) -> Result<&mut Self, TransformError> {
        self.step(Step::Attr {
            pos,
            attr: attr.to_string(),
            value,
        })
    }

    pub fn split(
        &mut self,
        pos: usize,
        depth: usize,
        types_after: &[Option<Wrapper>],
    ) -> Result<&mut Self, TransformError> {
        structure::split(self, pos, depth, types_after)?;
        Ok(self)
    }

    pub fn add_mark(
        &mut self,
        from: usize,
        to: usize,
        mark: &Mark,
    ) -> Result<&mut Self, TransformError> {
        mark::add_mark(self, from, to, mark)?;
        Ok(self)
    }

    /// Removes `mark` exactly, every mark of `kind`, or (with neither) all
    /// marks between `from` and `to`.
    pub fn remove_mark(
        &mut self,
        from: usize,
        to: usize,
        mark: MarkFilter,
    ) -> Result<&mut Self, TransformError> {
        mark::remove_mark(self, from, to, mark)?;
        Ok(self)
    }

    pub fn clear_incompatible(
        &mut self,
        pos: usize,
        parent: NodeKind,
        matched: Option<crate::model::ContentMatch>,
    ) -> Result<&mut Self, TransformError> {
        mark::clear_incompatible(self, pos, parent, matched, true)?;
        Ok(self)
    }
}

/// What `remove_mark` removes.
#[derive(Clone, Debug)]
pub enum MarkFilter {
    Exact(Mark),
    Kind(MarkKind),
    All,
}
