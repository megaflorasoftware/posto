//! Where the caret goes for each movement key.

use super::text_block::{TextBoxes, Vertical};
use gpui_kit::{px, Pixels};
use posto_richtext::model::{text, Node, ResolvedPos};
use posto_richtext::state::Selection;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    Up,
    Down,
    WordLeft,
    WordRight,
    RowStart,
    RowEnd,
    BlockStart,
    BlockEnd,
    DocumentStart,
    DocumentEnd,
}

impl Motion {
    fn direction(self) -> isize {
        match self {
            Self::Left
            | Self::Up
            | Self::WordLeft
            | Self::RowStart
            | Self::BlockStart
            | Self::DocumentStart => -1,
            _ => 1,
        }
    }
}

/// The selection after `motion`. `column` is the horizontal position that
/// repeated Up and Down keep to; every other motion clears it.
pub fn moved(
    doc: &Arc<Node>,
    selection: Selection,
    motion: Motion,
    extend: bool,
    column: &mut Option<Pixels>,
    boxes: &TextBoxes,
) -> Selection {
    let vertical = match motion {
        Motion::Up => Some(Vertical::Up),
        Motion::Down => Some(Vertical::Down),
        _ => None,
    };
    if vertical.is_none() {
        *column = None;
    }
    let direction = motion.direction();
    // Without Shift, a selection first collapses to the side being moved to.
    let collapse = !extend && !selection.empty();
    let from = if collapse && direction < 0 {
        selection.from()
    } else if collapse {
        selection.to()
    } else {
        selection.head
    };
    if collapse && matches!(motion, Motion::Left | Motion::Right) {
        return match doc.resolve(from) {
            Ok(position) if position.parent().is_textblock() => Selection::cursor(from),
            Ok(position) => beyond(&position, direction, false).unwrap_or(selection),
            Err(_) => selection,
        };
    }
    let target = match vertical {
        Some(vertical) => {
            let x = *column
                .get_or_insert_with(|| boxes.caret(from).map_or(px(0.), |caret| caret.left()));
            move_vertically(doc, from, vertical, x, extend, boxes)
        }
        None => move_horizontally(doc, from, motion, extend, boxes),
    };
    let Some(target) = target else {
        return selection;
    };
    if extend {
        Selection::text(doc, selection.anchor, target.head)
    } else {
        target
    }
}

fn move_horizontally(
    doc: &Arc<Node>,
    from: usize,
    motion: Motion,
    extend: bool,
    boxes: &TextBoxes,
) -> Option<Selection> {
    let position = doc.resolve(from).ok()?;
    let in_text = position.parent().is_textblock();
    let depth = position.depth();
    let within = match motion {
        Motion::DocumentStart => return Some(Selection::at_start(doc)),
        Motion::DocumentEnd => return Some(Selection::at_end(doc)),
        Motion::BlockStart => return in_text.then(|| Selection::cursor(position.start(depth))),
        Motion::BlockEnd => return in_text.then(|| Selection::cursor(position.end(depth))),
        Motion::RowStart => return boxes.row_ends(from).map(|row| Selection::cursor(row.start)),
        Motion::RowEnd => return boxes.row_ends(from).map(|row| Selection::cursor(row.end)),
        Motion::Left => text::prev_grapheme(doc, from),
        Motion::Right => text::next_grapheme(doc, from),
        Motion::WordLeft => text::prev_word_start(doc, from),
        Motion::WordRight => text::next_word_end(doc, from),
        Motion::Up | Motion::Down => None,
    };
    match within {
        Some(target) => Some(Selection::cursor(target)),
        None => beyond(&position, motion.direction(), extend),
    }
}

fn move_vertically(
    doc: &Arc<Node>,
    from: usize,
    direction: Vertical,
    x: Pixels,
    extend: bool,
    boxes: &TextBoxes,
) -> Option<Selection> {
    if let Some(target) = boxes.move_within_block(from, x, direction) {
        return Some(Selection::cursor(target));
    }
    let position = doc.resolve(from).ok()?;
    let step = if direction == Vertical::Up { -1 } else { 1 };
    let Some(next) = beyond(&position, step, extend) else {
        // Nothing above or below: go to the very start or end, as on a Mac.
        let depth = position.depth();
        let end = if step < 0 {
            position.start(depth)
        } else {
            position.end(depth)
        };
        return position
            .parent()
            .is_textblock()
            .then(|| Selection::cursor(end));
    };
    if !next.is_text() {
        return Some(next);
    }
    let block = doc.resolve(next.head).ok()?;
    let start = block.start(block.depth());
    let entered = boxes.enter_block(start, x, direction).unwrap_or(next.head);
    Some(Selection::cursor(entered))
}

/// The nearest selection past the block holding `position`.
fn beyond(position: &ResolvedPos, direction: isize, text_only: bool) -> Option<Selection> {
    let depth = position.depth();
    let edge = match (position.parent().is_textblock(), direction < 0) {
        (false, _) => position.pos,
        (true, _) if depth == 0 => return None,
        (true, true) => position.before(depth),
        (true, false) => position.after(depth),
    };
    let edge = position.doc().resolve(edge).ok()?;
    Selection::find_from(&edge, direction, text_only)
}

#[cfg(test)]
mod tests {
    use super::*;
    use posto_richtext::markdown::{parse, MarkdownOptions};

    fn moves(markdown: &str, at: usize, motions: &[Motion]) -> Selection {
        let doc = parse(markdown, MarkdownOptions { mdx: false });
        let boxes = TextBoxes::default();
        let mut column = None;
        motions
            .iter()
            .fold(Selection::cursor(at), |selection, motion| {
                moved(&doc, selection, *motion, false, &mut column, &boxes)
            })
    }

    #[test]
    fn crosses_from_one_paragraph_to_the_next() {
        // Positions: 1 a 2 b 3 | 5 c 6 d 7
        assert_eq!(moves("ab\n\ncd", 2, &[Motion::Right]), Selection::cursor(3));
        assert_eq!(moves("ab\n\ncd", 3, &[Motion::Right]), Selection::cursor(5));
        assert_eq!(moves("ab\n\ncd", 5, &[Motion::Left]), Selection::cursor(3));
        assert_eq!(moves("ab\n\ncd", 1, &[Motion::Left]), Selection::cursor(1));
    }

    #[test]
    fn steps_over_whole_characters() {
        // "é" is two bytes and the family emoji is many, each one step.
        assert_eq!(moves("é", 1, &[Motion::Right]), Selection::cursor(3));
        let family = "👨‍👩‍👧";
        assert_eq!(
            moves(family, 1, &[Motion::Right]),
            Selection::cursor(1 + family.len())
        );
    }

    #[test]
    fn selects_a_rule_on_the_way_past_it() {
        let rule = moves("a\n\n---\n\nb", 2, &[Motion::Right]);
        assert!(rule.is_node());
        assert_eq!(
            moves("a\n\n---\n\nb", 2, &[Motion::Right; 2]),
            Selection::cursor(5)
        );
    }

    #[test]
    fn shift_keeps_the_other_end() {
        let doc = parse("ab\n\ncd", MarkdownOptions { mdx: false });
        let boxes = TextBoxes::default();
        let extended = moved(
            &doc,
            Selection::cursor(3),
            Motion::Right,
            true,
            &mut None,
            &boxes,
        );
        assert_eq!((extended.anchor, extended.head), (3, 5));
        let collapsed = moved(&doc, extended, Motion::Left, false, &mut None, &boxes);
        assert_eq!(collapsed, Selection::cursor(3));
    }
}
