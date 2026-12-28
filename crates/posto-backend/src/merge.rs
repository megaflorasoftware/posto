//! Putting two people's changes to a text together, line by line.
//!
//! [`merge`] is git's, and leaves it to someone to choose when both changed the same.
//! [`merge_over`] and [`combine`] choose ours. [`carry`] is for a text that was formatted
//! after it was edited: it has the next edits made in the formatted one.

use git2::{merge_file, FileFavor, MergeFileInput, MergeFileOptions};
use similar::{capture_diff_slices, Algorithm};

/// Both sides' changes to `base`, unless they touch the same lines.
pub fn merge(base: &str, ours: &str, theirs: &str) -> Option<String> {
    merge_files(base, ours, theirs, false)
}

/// Both sides' changes to `base`, and ours where they touch the same lines.
pub fn merge_over(base: &str, ours: &str, theirs: &str) -> String {
    merge_files(base, ours, theirs, true).unwrap_or_else(|| ours.to_string())
}

fn merge_files(base: &str, ours: &str, theirs: &str, ours_wins: bool) -> Option<String> {
    if ours == base || ours == theirs {
        return Some(theirs.to_string());
    }
    if theirs == base {
        return Some(ours.to_string());
    }
    // Only with an empty side can the result be empty, and git2 reads that from
    // a null pointer.
    if ours.is_empty() || theirs.is_empty() {
        return ours_wins.then(|| ours.to_string());
    }
    let mut options = MergeFileOptions::new();
    if ours_wins {
        options.favor(FileFavor::Ours);
    }
    // `merge_file` uses libgit2 without setting it up, which corrupts the
    // thread's memory if nothing else has. Reading an id sets it up.
    git2::Oid::from_str("0").ok()?;
    let input = |text| {
        let mut input = MergeFileInput::new();
        input.content(text);
        input
    };
    let (base, ours, theirs) = (
        input(base.as_bytes()),
        input(ours.as_bytes()),
        input(theirs.as_bytes()),
    );
    let merged = merge_file(&base, &ours, &theirs, Some(&mut options)).ok()?;
    if !merged.is_automergeable() {
        return None;
    }
    String::from_utf8(merged.content().to_vec()).ok()
}

/// `base` with the changes of both. Lines that both changed are as in `ours`, and what
/// both added in one place is all there.
pub fn combine(base: &str, ours: &str, theirs: &str) -> String {
    let (base, own, other) = (lines(base), lines(ours), lines(theirs));
    let keys = without_endings(&base);
    let own = Side::new(&keys, &without_endings(&own), own);
    let other = Side::new(&keys, &without_endings(&other), other);
    // What was typed exists nowhere else, so nothing of it may be missing.
    let added = own.new_lines(&base);
    let combined = join(&base, &own, &other);
    let mut left = lines(&combined).into_iter().map(without_ending);
    match added.iter().all(|line| left.any(|other| other == *line)) {
        true => combined,
        false => ours.to_string(),
    }
}

/// `text` was formatted as `formatted`, and then edited as `content`. The same edits made
/// in `formatted`. `None` if those can't be told from what the formatter did.
pub fn carry(text: &str, content: &str, formatted: &str) -> Option<String> {
    if text == formatted {
        return Some(content.to_string());
    }
    let (base, own, other) = (lines(text), lines(content), lines(formatted));
    let own = Side::new(&without_endings(&base), &without_endings(&own), own);
    // Every line can look different, so they're found by their words.
    let other = Side::new(&keys(&base), &keys(&other), other);
    let carried = join(&base, &own, &other);
    let ((was, breaks), (is, now)) = (words(content), words(&carried));
    let is_whole = was == is && breaks.iter().all(|at| now.binary_search(at).is_ok());
    is_whole.then_some(carried)
}

fn lines(text: &str) -> Vec<&str> {
    str::split_inclusive(text, '\n').collect()
}

fn without_ending(line: &str) -> &str {
    line.trim_end_matches(['\r', '\n'])
}

fn without_endings<'a>(lines: &[&'a str]) -> Vec<&'a str> {
    lines.iter().map(|line| without_ending(line)).collect()
}

/// Whether nothing but line endings differs.
fn is_same(a: &[&str], b: &[&str]) -> bool {
    without_endings(a) == without_endings(b)
}

/// The letters and digits of a line, without the number of an item in a list.
fn letters(line: &str) -> impl Iterator<Item = char> + '_ {
    let line = line.trim_start_matches(|ch: char| ch.is_whitespace() || ch == '>');
    let rest = line.trim_start_matches(|ch: char| ch.is_ascii_digit());
    let is_item = rest.len() < line.len() && rest.starts_with(['.', ')']);
    let letters = if is_item { rest } else { line };
    letters.chars().filter(|ch| ch.is_alphanumeric())
}

/// What to find each line by. One without letters goes by those next to it, as it could
/// be any other like it.
fn keys(lines: &[&str]) -> Vec<String> {
    let own: Vec<String> = lines.iter().map(|line| letters(line).collect()).collect();
    let near = |mut lines: Box<dyn Iterator<Item = &String> + '_>| {
        lines
            .find(|key| !key.is_empty())
            .cloned()
            .unwrap_or_default()
    };
    let key = |(at, key): (usize, &String)| match key.is_empty() {
        true => {
            let above = near(Box::new(own[..at].iter().rev()));
            format!("{above}\n{}", near(Box::new(own[at + 1..].iter())))
        }
        false => key.clone(),
    };
    own.iter().enumerate().map(key).collect()
}

/// All the letters of a text, and after how many of them there's a blank line.
fn words(text: &str) -> (Vec<char>, Vec<usize>) {
    let mut words = Vec::new();
    let mut breaks = Vec::new();
    for line in text.lines() {
        words.extend(letters(line));
        if line.trim().is_empty() && breaks.last() != Some(&words.len()) {
            breaks.push(words.len());
        }
    }
    breaks.retain(|at| *at > 0 && *at < words.len());
    (words, breaks)
}

fn join(base: &[&str], ours: &Side, theirs: &Side) -> String {
    let mut out = String::new();
    let mut add = |lines: &[&str]| {
        for line in lines {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            out += line;
        }
    };
    let mut from = 0;
    for to in 0..=base.len() {
        if !ours.is_edge[to] || !theirs.is_edge[to] {
            continue;
        }
        if to > from {
            let (own, other) = (ours.between(from, to), theirs.between(from, to));
            let base = &base[from..to];
            // Other line endings are only kept over what's no change at all.
            let is_theirs = own == base || is_same(own, base) && !is_same(other, base);
            add(if is_theirs { other } else { own });
        }
        let (own, other) = (ours.added(to), theirs.added(to));
        add(own);
        if own != other {
            add(other);
        }
        from = to;
    }
    out
}

/// One side of a merge: which of its lines are in the place of which of the base.
struct Side<'a> {
    lines: Vec<&'a str>,
    /// Whether what's before and after a line of the base can be told apart.
    is_edge: Vec<bool>,
    /// Where the lines end that are in the place of those before it, and where those
    /// start that are in the place of the ones after it. What's between was added.
    before: Vec<usize>,
    after: Vec<usize>,
}

impl<'a> Side<'a> {
    /// Finds the lines by `base` and `keys`, which have one for each.
    fn new<T: Eq + std::hash::Hash + Ord>(base: &[T], keys: &[T], lines: Vec<&'a str>) -> Self {
        let count = base.len() + 1;
        let mut side = Self {
            is_edge: vec![true; count],
            before: vec![0; count],
            after: vec![lines.len(); count],
            lines,
        };
        // Where `similar` says a change is in the new lines can be wrong for deletions.
        let mut at = 0;
        for op in capture_diff_slices(Algorithm::Myers, base, keys) {
            let old = op.old_range();
            let new = at..at + op.new_range().len();
            at = new.end;
            if old.is_empty() {
                continue;
            }
            side.after[old.start] = new.start;
            side.before[old.end] = new.end;
            for at in old.start + 1..old.end {
                // Lines that were changed one by one, or all gone.
                let own = match new.is_empty() {
                    true => new.start,
                    false => new.start + at - old.start,
                };
                side.is_edge[at] = new.is_empty() || new.len() == old.len();
                (side.before[at], side.after[at]) = (own, own);
            }
        }
        side
    }

    fn between(&self, from: usize, to: usize) -> &[&'a str] {
        self.lines
            .get(self.after[from]..self.before[to])
            .unwrap_or_default()
    }

    fn added(&self, at: usize) -> &[&'a str] {
        self.lines
            .get(self.before[at]..self.after[at])
            .unwrap_or_default()
    }

    /// Those that aren't in the base, in order.
    fn new_lines(&self, base: &[&str]) -> Vec<&'a str> {
        let mut known = without_endings(base);
        known.sort_unstable();
        let lines = self.lines.iter().map(|line| without_ending(line));
        lines
            .filter(|line| !line.trim().is_empty() && known.binary_search(line).is_err())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_are_combined_line_by_line() {
        for (base, ours, theirs, expected) in [
            ("a\nb\nc\n", "A\nb\nc\n", "a\nB\nc\n", "A\nB\nc\n"),
            ("a\nb\n", "A\nb\n", "x\ny\n", "A\ny\n"),
            ("a\nb\n", "a\nx\nb\n", "a\ny\nb\n", "a\nx\ny\nb\n"),
            ("a\nb\n", "a\n", "a\nb\nc\n", "a\nc\n"),
            ("a\nb", "a\nb\nc", "a\nb\nd", "a\nb\nc\nd"),
            ("", "a\n", "", "a\n"),
            ("a\nb\nc\n", "a\nX\nc\n", "a\nb1\nb2\nc\n", "a\nX\nc\n"),
            (
                "One.\n\nTwo.\n\nThree.\n\nFour.\n",
                "\nTwo.\n\nThree.\n\nFour mine.\n",
                "One.\n\nTwo.\n\nThree.\n\nFour theirs.\n",
                "\nTwo.\n\nThree.\n\nFour mine.\n",
            ),
        ] {
            assert_eq!(combine(base, ours, theirs), expected);
        }
    }

    const PAGE: &str = "---\ntitle: Trip\ntags:\n  - a\n  - b\n---\n\n# Head\n\n* one *x*\n* \
        two\n* three\n\n---\n\n```js\na();\n\nb();\n```\n\n---\n\nText *y*.\n\n## Last\n\nEnd.\n";

    /// Every small change to the page, with a word that's added elsewhere, as `check` gets
    /// it: ours, theirs and both.
    fn all_changes(page: &str, check: &mut dyn FnMut(&str, &str, &str)) {
        let base: Vec<&str> = page.lines().collect();
        let text = |lines: &[String]| lines.join("\n") + "\n";
        let own =
            |lines: &[&str]| -> Vec<String> { lines.iter().map(|line| line.to_string()).collect() };
        for from in 0..base.len() {
            for to in from..=(from + 3).min(base.len()) {
                for new in [
                    &[][..],
                    &[""],
                    &["NEW."],
                    &["NEW.", ""],
                    &["", "NEW.", "", "NEW2."],
                ] {
                    let mut ours = own(&base);
                    ours.splice(from..to, own(new));
                    for at in 0..base.len() {
                        if base[at].is_empty() || at + 3 > from && at < to + 3 {
                            continue;
                        }
                        let there = if at < from {
                            at
                        } else {
                            at + new.len() + from - to
                        };
                        let (mut theirs, mut both) = (own(&base), ours.clone());
                        theirs[at] += " PULLED";
                        both[there] += " PULLED";
                        check(&text(&ours), &text(&theirs), &text(&both));
                    }
                }
            }
        }
    }

    #[test]
    fn changes_in_different_places_are_all_there() {
        all_changes(PAGE, &mut |ours, theirs, both| {
            assert_eq!(combine(PAGE, ours, theirs), both);
        });
    }

    /// As Prettier does.
    fn formatted(text: &str) -> String {
        let text = text.replace("* ", "- ");
        text.replace("*x*", "_x_").replace("*y*", "_y_")
    }

    #[test]
    fn edits_are_carried_to_the_formatted_text_or_not_at_all() {
        let disk = formatted(PAGE);
        let mut carried = 0;
        let mut all = 0;
        all_changes(PAGE, &mut |ours, _, _| {
            all += 1;
            if let Some(text) = carry(PAGE, ours, &disk) {
                carried += 1;
                assert_eq!(formatted(&text), formatted(ours));
            }
        });
        assert!(carried * 10 > all * 9, "{carried} of {all}");
        // One that has it all in one line.
        assert_eq!(
            carry("a\nb\n\nc\n", "a\nb x\n\nc\n", "a b\n\nc\n").as_deref(),
            Some("a\nb x\n\nc\n")
        );
        assert_eq!(
            carry("* a\r\n* b\r\n", "* a\r\n* bc\r\n", "- a\n- b\n").as_deref(),
            Some("- a\n* bc\r\n")
        );
        assert_eq!(carry("a\n\nb\n", "a\n\nb c\n", "x\n\nb\n"), None);
    }

    const BASE: &str = "---\ntitle: One\n---\n\nFirst.\n\nSecond.\n\nThird.\n";

    /// Reading an empty result from libgit2 ended the app.
    #[test]
    fn merges_files_that_are_or_become_empty() {
        assert_eq!(merge(BASE, BASE, "").as_deref(), Some(""));
        assert_eq!(merge(BASE, "", BASE).as_deref(), Some(""));
        assert_eq!(merge(BASE, "", "").as_deref(), Some(""));
        assert_eq!(merge("", "", "new\n").as_deref(), Some("new\n"));
        // One changed what the other deleted.
        let changed = BASE.replace("First.", "Ours.");
        assert_eq!(merge(BASE, &changed, ""), None);
        assert_eq!(merge(BASE, "", &changed), None);
        assert_eq!(merge_over(BASE, &changed, ""), changed);
        assert_eq!(merge_over(BASE, "", &changed), "");
    }

    #[test]
    fn merges_crlf_files() {
        let base = BASE.replace('\n', "\r\n");
        let theirs = base.replace("Third.", "Third, pulled.");
        let ours = base.replace("title: One", "title: Two");
        let both = ours.replace("Third.", "Third, pulled.");
        assert_eq!(merge(&base, &ours, &theirs), Some(both));
    }
}
