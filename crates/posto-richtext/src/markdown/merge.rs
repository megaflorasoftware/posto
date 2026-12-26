//! Edits made in the source of a block rather than in what Posto would write
//! for it, so that only what was edited changes.

use similar::{capture_diff_slices_deadline, Algorithm, DiffOp};
use std::time::{Duration, Instant};

/// How long to look for the least changes. A block that takes longer than this
/// is written anew.
const TIME: Duration = Duration::from_millis(30);

/// `ours` with the changes that make `theirs` of `base`.
pub(super) fn merge(base: &str, ours: &str, theirs: &str) -> Option<String> {
    if base == ours {
        return Some(theirs.to_string());
    }
    let (base, ours, theirs) = (words(base), words(ours), words(theirs));
    let deadline = Instant::now() + TIME;
    let diff =
        |new: &[&str]| capture_diff_slices_deadline(Algorithm::Myers, &base, new, Some(deadline));
    let places = diff(&ours);
    let changes = diff(&theirs);
    if Instant::now() > deadline {
        return None;
    }
    // Where each word of `base` is in `ours`, if it's there.
    let mut place: Vec<Option<usize>> = vec![None; base.len()];
    for op in &places {
        if let DiffOp::Equal {
            old_index,
            new_index,
            len,
        } = *op
        {
            for at in 0..len {
                place[old_index + at] = Some(new_index + at);
            }
        }
    }
    let after = |at: usize| Some(place[at.checked_sub(1)?]? + 1);
    let before = |at: usize| *place.get(at)?;
    // The closest places on both sides of words that aren't there.
    let above = |at: usize| {
        (0..at)
            .rev()
            .find_map(|at| place[at])
            .map_or(0, |at| at + 1)
    };
    let below = |at: usize| {
        (at..base.len())
            .find_map(|at| place[at])
            .unwrap_or(ours.len())
    };

    let mut out = String::new();
    let mut done = 0;
    for op in &changes {
        if matches!(op, DiffOp::Equal { .. }) {
            continue;
        }
        let (old, new) = (op.old_range(), op.new_range());
        let (start, end) = if old.is_empty() {
            let at = after(old.start)
                .or(before(old.start))
                .unwrap_or(above(old.start));
            (at, at)
        } else {
            let start = before(old.start)
                .or(after(old.start))
                .unwrap_or(above(old.start));
            let end = after(old.end).or(before(old.end)).unwrap_or(below(old.end));
            (start, end)
        };
        if start < done || end < start {
            return None;
        }
        out.extend(ours[done..start].iter().copied());
        out.extend(theirs[new].iter().copied());
        done = end;
    }
    out.extend(ours[done..].iter().copied());
    Some(out)
}

/// Words, and each character between them.
fn words(text: &str) -> Vec<&str> {
    let mut words = Vec::new();
    let mut start = 0;
    let mut in_word = false;
    for (at, ch) in text.char_indices() {
        let is_word = ch.is_alphanumeric();
        if at > start && !(is_word && in_word) {
            words.push(&text[start..at]);
            start = at;
        }
        in_word = is_word;
    }
    if start < text.len() {
        words.push(&text[start..]);
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn check(base: &str, ours: &str, theirs: &str, expected: &str) {
        assert_eq!(merge(base, ours, theirs).as_deref(), Some(expected));
    }

    #[test]
    fn changes_only_what_was_edited() {
        check("- a\n- b", "* a\n\n* b", "- ax\n- b", "* ax\n\n* b");
        check("- a\n- b", "* a\n\n* b", "- a\n- new b", "* a\n\n* new b");
        check(
            "*a* [b](/c) d",
            "_a_ [b][c] d",
            "*a* [b](/c) e",
            "_a_ [b][c] e",
        );
        check(
            "[u](u) and more",
            "u and more",
            "[u](u) and less",
            "u and less",
        );
        check("é [x] a", "é \\[x\\] a", "é [x] a!", "é \\[x\\] a!");
    }
}
