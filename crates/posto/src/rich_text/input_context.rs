//! The text around the caret as the system's input methods see it.
//!
//! They count in UTF-16 units over plain text, so each textblock is offered as
//! a string of its own, with anything that isn't text as one placeholder.

use posto_richtext::model::{Node, NodeKind};
use std::ops::Range;
use std::sync::Arc;

const PLACEHOLDER: char = '\u{fffc}';

pub struct InputContext {
    /// Document position where the textblock's content starts.
    start: usize,
    text: String,
    /// Byte offsets in `text` of placeholders, which take one document
    /// position but several bytes.
    placeholders: Vec<(usize, usize)>,
}

impl InputContext {
    /// The textblock holding `position`.
    pub fn at(doc: &Arc<Node>, position: usize) -> Option<Self> {
        let position = doc.resolve(position).ok()?;
        let block = position.parent();
        if !block.is_textblock() {
            return None;
        }
        let mut text = String::new();
        let mut placeholders = Vec::new();
        for child in &block.content {
            match &child.text {
                Some(run) => text.push_str(run),
                None => {
                    let char = match child.kind {
                        NodeKind::HardBreak => '\n',
                        _ => PLACEHOLDER,
                    };
                    placeholders.push((text.len(), char.len_utf8()));
                    text.push(char);
                }
            }
        }
        Some(Self {
            start: position.start(position.depth()),
            text,
            placeholders,
        })
    }

    pub fn utf16_len(&self) -> usize {
        self.text.encode_utf16().count()
    }

    /// `range` cut to what exists, with the text it covers.
    pub fn text_in(&self, range: Range<usize>) -> (Range<usize>, String) {
        let from = self.byte_at(range.start);
        let to = self.byte_at(range.end).max(from);
        let units = |byte: usize| self.text[..byte].encode_utf16().count();
        (units(from)..units(to), self.text[from..to].to_string())
    }

    /// The document position of a UTF-16 offset.
    pub fn position(&self, offset: usize) -> usize {
        let byte = self.byte_at(offset);
        let extra: usize = self
            .placeholders
            .iter()
            .take_while(|(at, _)| *at < byte)
            .map(|(_, len)| len - 1)
            .sum();
        self.start + byte - extra
    }

    pub fn positions(&self, range: Range<usize>) -> Range<usize> {
        self.position(range.start)..self.position(range.end)
    }

    /// The UTF-16 offset of a document position, cut to this textblock.
    pub fn offset(&self, position: usize) -> usize {
        let mut byte = position.saturating_sub(self.start);
        for (at, len) in &self.placeholders {
            if *at < byte {
                byte += len - 1;
            }
        }
        let byte = byte.min(self.text.len());
        let byte = (0..=byte)
            .rev()
            .find(|byte| self.text.is_char_boundary(*byte))
            .unwrap_or(0);
        self.text[..byte].encode_utf16().count()
    }

    pub fn offsets(&self, range: Range<usize>) -> Range<usize> {
        self.offset(range.start)..self.offset(range.end)
    }

    fn byte_at(&self, offset: usize) -> usize {
        let mut units = 0;
        for (byte, char) in self.text.char_indices() {
            if units >= offset {
                return byte;
            }
            units += char.len_utf16();
        }
        self.text.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use posto_richtext::markdown::{parse, MarkdownOptions};

    #[test]
    fn counts_the_way_the_system_does() {
        // é is 2 bytes and 1 unit; 🙂 is 4 bytes and 2 units.
        let doc = parse("first\n\né🙂z", MarkdownOptions { mdx: false });
        let context = InputContext::at(&doc, 8).expect("in the second paragraph");
        assert_eq!(context.utf16_len(), 4);
        for (offset, position) in [(0, 8), (1, 10), (3, 14), (4, 15)] {
            assert_eq!(context.position(offset), position);
            assert_eq!(context.offset(position), offset);
        }
        assert_eq!(context.text_in(1..3), (1..3, "🙂".to_string()));
        assert_eq!(context.text_in(1..99), (1..4, "🙂z".to_string()));
    }

    #[test]
    fn counts_a_line_break_once() {
        let doc = parse("a  \nb ![x](/x.png) c", MarkdownOptions { mdx: false });
        let context = InputContext::at(&doc, 1).expect("in the paragraph");
        for offset in 0..=context.utf16_len() {
            let position = context.position(offset);
            assert_eq!(position, 1 + offset);
            assert_eq!(context.offset(position), offset);
        }
    }
}
