//! Breaking one line of shaped text into rows.

use unicode_linebreak::{linebreaks, BreakOpportunity};
use unicode_segmentation::UnicodeSegmentation as _;

/// Stands in for an inline element, which may break on either side.
pub const ATOM: char = '\u{FFFC}';

/// Byte offsets where rows after the first start. `x_at` gives the distance
/// from the line's start to a byte offset. Spaces at the end of a row hang past
/// its edge; a word too long for a row breaks between characters.
pub fn row_starts(text: &str, width: f32, x_at: impl Fn(usize) -> f32) -> Vec<usize> {
    // Absorbs rounding, so text laid out at its own width stays on one row.
    let width = width + 0.5;
    if x_at(text.len()) <= width {
        return Vec::new();
    }
    let mut starts = Vec::new();
    let mut row = 0;
    let mut candidate = 0;
    for (end, opportunity) in linebreaks(text) {
        let visible = text[..end]
            .trim_end_matches([' ', '\t'])
            .len()
            .max(candidate);
        while x_at(visible) - x_at(row) > width {
            if candidate > row {
                row = candidate;
            } else {
                row = overflow_break(&text[..visible], row, width, &x_at);
                if row >= visible {
                    break;
                }
            }
            starts.push(row);
        }
        // The algorithm also reports the end of the text, which isn't a break.
        if opportunity == BreakOpportunity::Allowed || end < text.len() {
            candidate = end;
        }
    }
    starts
}

/// The last character boundary that fits, always at least one character on.
fn overflow_break(text: &str, row: usize, width: f32, x_at: impl Fn(usize) -> f32) -> usize {
    let start = x_at(row);
    let mut last = text.len();
    for (index, (offset, grapheme)) in text[row..].grapheme_indices(true).enumerate() {
        let end = row + offset + grapheme.len();
        if x_at(end) - start > width {
            return if index == 0 { end } else { row + offset };
        }
        last = end;
    }
    last
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every character is 10 wide.
    fn rows(text: &str, width: f32) -> Vec<&str> {
        let starts = row_starts(text, width, |offset| {
            text[..offset].chars().count() as f32 * 10.
        });
        let mut ends = starts.clone();
        ends.push(text.len());
        let mut begin = 0;
        ends.into_iter()
            .map(|end| {
                let row = &text[begin..end];
                begin = end;
                row
            })
            .collect()
    }

    #[test]
    fn keeps_text_that_fits_on_one_row() {
        assert_eq!(rows("hello world", 110.), ["hello world"]);
        assert_eq!(rows("", 10.), [""]);
    }

    #[test]
    fn breaks_between_words() {
        assert_eq!(rows("one two three", 80.), ["one two ", "three"]);
        assert_eq!(rows("one two three", 50.), ["one ", "two ", "three"]);
    }

    #[test]
    fn lets_spaces_hang_past_the_edge() {
        assert_eq!(rows("word    next", 40.), ["word    ", "next"]);
    }

    #[test]
    fn breaks_long_words_between_characters() {
        assert_eq!(rows("abcdefgh", 30.), ["abc", "def", "gh"]);
        assert_eq!(rows("a abcdefgh", 30.), ["a ", "abc", "def", "gh"]);
        assert_eq!(rows("ééééé", 20.), ["éé", "éé", "é"]);
    }

    #[test]
    fn puts_at_least_one_character_on_a_row() {
        assert_eq!(rows("abc", 5.), ["a", "b", "c"]);
    }

    #[test]
    fn breaks_around_atoms() {
        assert_eq!(rows("ab\u{FFFC}cd", 20.), ["ab", "\u{FFFC}", "cd"]);
    }

    #[test]
    fn breaks_text_without_spaces_where_the_script_allows() {
        assert_eq!(rows("日本語文章", 20.), ["日本", "語文", "章"]);
    }
}
