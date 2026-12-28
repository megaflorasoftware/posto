//! Putting two people's changes to a text together, line by line.
//!
//! [`merge`] is git's, and leaves it to someone to choose when both changed the same.
//! [`merge_over`] chooses ours. So does [`combine`], which goes by paragraphs, items and
//! headings, and finds them by their words: wrapping a text again moves words from one line
//! to the next, and formatting can change every line. [`carry`] is for a text that was
//! formatted after it was edited: it has the next edits made in the formatted one.

use git2::{merge_file, FileFavor, MergeFileInput, MergeFileOptions};
use regex::Regex;
use similar::{capture_diff_slices_deadline, Algorithm};
use std::ops::Range;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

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

/// `base` with the changes of both. A paragraph that both changed is as in `ours`, and
/// what both added in one place is all there.
pub fn combine(base: &str, ours: &str, theirs: &str) -> String {
    // Comparing more than this takes minutes when all of it is different.
    const MOST: usize = 20_000;
    let texts = [base, ours, theirs];
    if texts.iter().any(|text| text.matches('\n').count() > MOST) {
        return merge_over(base, ours, theirs);
    }
    let [base, own, other] = texts.map(Lines::new);
    let (own, other) = (Side::new(&base, own), Side::new(&base, other));
    let combined = join(&base, &own, &other);
    // What was typed exists nowhere else, so nothing of it may be missing.
    let mut left = lines(&combined).into_iter().map(without_ending);
    let is_whole = own
        .new_lines(&base.all)
        .iter()
        .all(|line| left.any(|other| other == *line));
    match is_whole {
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
    let carried = combine(text, content, formatted);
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

/// Whether nothing but line endings differs.
fn is_same(a: &[&str], b: &[&str]) -> bool {
    let (a, b) = (a.iter(), b.iter());
    a.map(|line| without_ending(line))
        .eq(b.map(|line| without_ending(line)))
}

fn is_blank(line: &str) -> bool {
    line.trim().is_empty()
}

/// The letters and digits of a line, without the number of an item in a list.
fn letters(line: &str) -> impl Iterator<Item = char> + '_ {
    let line = line.trim_start_matches(|ch: char| ch.is_whitespace() || ch == '>');
    let rest = line.trim_start_matches(|ch: char| ch.is_ascii_digit());
    let is_item = rest.len() < line.len() && rest.starts_with(['.', ')']);
    let letters = if is_item { rest } else { line };
    letters.chars().filter(|ch| ch.is_alphanumeric())
}

/// What to find each line by. One without letters goes by those around it, as it could be
/// any other like it.
fn keys(lines: &[&str]) -> Vec<String> {
    const NEAR: usize = 12;
    let own: Vec<String> = lines.iter().map(|line| letters(line).collect()).collect();
    // The last letters above each line, and the first ones below it.
    let near = |keys: &mut dyn Iterator<Item = Vec<char>>| -> Vec<String> {
        let mut last: Vec<char> = Vec::new();
        let near = keys.map(|key| {
            let now = last.iter().collect();
            last.extend(key);
            last.drain(..last.len().saturating_sub(NEAR));
            now
        });
        near.collect()
    };
    let above = near(&mut own.iter().map(|key| key.chars().collect()));
    let mut below = near(&mut own.iter().rev().map(|key| key.chars().rev().collect()));
    below.reverse();
    let key = |(at, key): (usize, &String)| match key.is_empty() {
        true => format!("{}\n{}\n{}", above[at], is_blank(lines[at]), below[at]),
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
        if is_blank(line) && breaks.last() != Some(&words.len()) {
            breaks.push(words.len());
        }
    }
    breaks.retain(|at| *at > 0 && *at < words.len());
    (words, breaks)
}

/// Lines that don't go on with the text of the one above them. Links, code and tags can be
/// in the middle of a text that's wrapped.
static STARTS: LazyLock<Regex> = LazyLock::new(|| {
    let starts = [
        r"(?:[-*+]|\d+[.)])(?:\s|$)",
        r"#{1,6}\s",
        r"\|",
        r"```|~~~",
        r":{2,}\w",
        r"\{[:.#]",
        r"<!--|</?[A-Z]",
        r"</?(?i:address|article|aside|blockquote|center|dd|details|div|dl|dt|figcaption|figure|\
            footer|form|h[1-6]|header|hr|iframe|li|main|nav|ol|p|pre|script|section|style|summary|\
            table|tbody|td|tfoot|th|thead|tr|ul|video)\b",
    ];
    Regex::new(&format!(r"^\s*(?:{})", starts.join("|"))).expect("a pattern")
});

/// A line with nothing but a tag.
static TAG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:\{%[^%]*%\}|\{\{[<%].*[>%]\}\}|:{2,})\s*$").expect("a pattern")
});

/// A field, in the lines that a page starts with.
static FIELD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^\s*"?[\w-]+"?\s*[:=]"#).expect("a pattern"));

/// How many lines the fields of a page are in.
fn front(lines: &[&str]) -> usize {
    let first = lines.first().map_or("", |line| line.trim_end());
    if first != "---" && first != "+++" {
        return 0;
    }
    let last = lines
        .iter()
        .skip(1)
        .position(|line| line.trim_end() == first);
    last.map_or(0, |last| last + 2)
}

/// `text` with the fields of `other`.
pub fn with_front_of(other: &str, text: &str) -> String {
    let (own, text) = (lines(other), lines(text));
    let (own, body) = (&own[..front(&own)], &text[front(&text)..]);
    own.concat() + &body.concat()
}

/// A text by its lines.
struct Lines<'a> {
    all: Vec<&'a str>,
    /// How many of them have its fields.
    front: usize,
}

impl<'a> Lines<'a> {
    fn new(text: &'a str) -> Self {
        let all = lines(text);
        let front = front(&all);
        Self { all, front }
    }

    /// Whether what's before the line at `at` can change apart from what's after it.
    fn is_edge(&self, at: usize) -> bool {
        /// How many quotes a line is in, and the rest of it.
        fn quoted(line: &str) -> (usize, &str) {
            let rest = line.trim_start_matches([' ', '\t', '>']);
            let quote = &line[..line.len() - rest.len()];
            (quote.matches('>').count(), rest)
        }
        if at == 0 || at >= self.all.len() || at == self.front {
            return true;
        }
        let ((above, before), (depth, line)) = (quoted(self.all[at - 1]), quoted(self.all[at]));
        is_blank(before)
            || is_blank(line)
            || depth > above
            || STARTS.is_match(line)
            || TAG.is_match(line)
            || TAG.is_match(before)
            || at < self.front && FIELD.is_match(line)
    }

    /// The paragraphs, items and the like in some of the lines.
    fn units(&self, part: &Range<usize>) -> Vec<Range<usize>> {
        let mut units: Vec<Range<usize>> = Vec::new();
        for at in part.clone() {
            match units.last_mut().filter(|_| !self.is_edge(at)) {
                Some(unit) => unit.end = at + 1,
                None => units.push(at..at + 1),
            }
        }
        units
    }
}

/// Whether two texts have most of their words in common, or have none.
fn is_alike(a: &[&str], b: &[&str]) -> bool {
    let words = |lines: &[&str]| -> Vec<String> {
        let text = lines.concat();
        let words = text.split(|ch: char| !ch.is_alphanumeric());
        let mut words: Vec<_> = words
            .filter(|word| !word.is_empty())
            .map(String::from)
            .collect();
        words.sort_unstable();
        words
    };
    let (was, is) = (words(a), words(b));
    if was.is_empty() || is.is_empty() {
        let is_all_blank = |lines: &[&str]| lines.iter().all(|line| is_blank(line));
        return was.len() == is.len() && is_all_blank(a) == is_all_blank(b);
    }
    let mut left = is.iter().peekable();
    let common = was.iter().filter(|word| {
        while left.next_if(|other| other < word).is_some() {}
        left.next_if(|other| other == word).is_some()
    });
    common.count() * 4 >= was.len() + is.len()
}

/// Lines of the base, and those that a side has in their place.
type Pair = (Range<usize>, Range<usize>);

/// Which lines are in the place of which, in order.
fn pairs(base: &Lines, side: &Lines) -> Vec<Pair> {
    const LONGEST: Duration = Duration::from_secs(1);
    let mut pairs = Vec::new();
    // Where `similar` says a change is in the new lines can be wrong for deletions.
    let mut at = 0;
    let end = Some(Instant::now() + LONGEST);
    let (old, new) = (keys(&base.all), keys(&side.all));
    for op in capture_diff_slices_deadline(Algorithm::Myers, &old, &new, end) {
        let old = op.old_range();
        let new = at..at + op.new_range().len();
        at = new.end;
        match matches!(op, similar::DiffOp::Equal { .. }) {
            true => pairs.extend(old.zip(new).map(|(old, new)| (old..old + 1, new..new + 1))),
            false => add_changed(base, side, old, new, &mut pairs),
        }
    }
    pairs
}

/// Adds the pairs in lines that were changed, by what they're most like.
fn add_changed(
    base: &Lines,
    side: &Lines,
    old: Range<usize>,
    new: Range<usize>,
    pairs: &mut Vec<Pair>,
) {
    /// Comparing more takes too long.
    const MOST: usize = 40_000;
    let (olds, news) = (base.units(&old), side.units(&new));
    let (rows, columns) = (olds.len(), news.len());
    let mut add = |old: Range<usize>, new: Range<usize>| {
        if !old.is_empty() || !new.is_empty() {
            pairs.push((old, new));
        }
    };
    if rows * columns == 0 || rows * columns > MOST {
        return add(old, new);
    }
    let alike: Vec<Vec<bool>> = olds
        .iter()
        .map(|old| {
            let old = &base.all[old.clone()];
            news.iter()
                .map(|new| is_alike(old, &side.all[new.clone()]))
                .collect()
        })
        .collect();
    // How many pairs there can be from each on.
    let mut most = vec![vec![0_usize; columns + 1]; rows + 1];
    for row in (0..rows).rev() {
        for column in (0..columns).rev() {
            most[row][column] = match alike[row][column] {
                true => most[row + 1][column + 1] + 1,
                false => most[row + 1][column].max(most[row][column + 1]),
            };
        }
    }
    let (mut row, mut column) = (0, 0);
    let (mut old_at, mut new_at) = (old.start, new.start);
    while row < rows && column < columns {
        if alike[row][column] {
            let (own, other) = (olds[row].clone(), news[column].clone());
            add(old_at..own.start, new_at..other.start);
            (old_at, new_at) = (own.end, other.end);
            add(own, other);
            (row, column) = (row + 1, column + 1);
        } else if most[row + 1][column] >= most[row][column + 1] {
            row += 1;
        } else {
            column += 1;
        }
    }
    add(old_at..old.end, new_at..new.end);
}

fn join(base: &Lines, ours: &Side, theirs: &Side) -> String {
    let mut out = Joined::default();
    let letters = |lines: &[&str]| -> String {
        let lines = lines.iter();
        lines.flat_map(|line| letters(line)).collect()
    };
    let mut from = 0;
    for to in 0..=base.all.len() {
        if !ours.is_edge[to] || !theirs.is_edge[to] || !base.is_edge(to) {
            continue;
        }
        if to > from {
            let (own, other) = (ours.between(from, to), theirs.between(from, to));
            let is_apart = ours.is_apart(own.start) && theirs.is_apart(other.start);
            let (own, other) = (&ours.lines[own], &theirs.lines[other]);
            let base = &base.all[from..to];
            // Other line endings are only kept over what's no change at all.
            let is_theirs = own == base || is_same(own, base) && !is_same(other, base);
            out.add(if is_theirs { other } else { own }, is_apart);
        }
        let (own, other) = (ours.added(to), theirs.added(to));
        let is_apart = [ours.is_apart(own.start), theirs.is_apart(other.start)];
        let (own, other) = (&ours.lines[own], &theirs.lines[other]);
        out.add(own, is_apart[0]);
        // The same in another layout is there already.
        if own.is_empty() || letters(own) != letters(other) {
            out.add(other, is_apart[1]);
        }
        from = to;
    }
    out.text
}

#[derive(Default)]
struct Joined {
    text: String,
    /// Whether the last line has something in it.
    has_text: bool,
}

impl Joined {
    /// Adds lines, `is_apart` from what's above them if there was a blank line. Each side
    /// can have another one of those, and then none is left.
    fn add(&mut self, lines: &[&str], is_apart: bool) {
        let newline = if self.text.ends_with("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        for (at, line) in lines.iter().enumerate() {
            if !self.text.is_empty() && !self.text.ends_with('\n') {
                self.text += newline;
            }
            if at == 0 && is_apart && self.has_text && !is_blank(line) {
                self.text += newline;
            }
            self.text += line;
            self.has_text = !is_blank(line);
        }
    }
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
    fn new(base: &Lines, side: Lines<'a>) -> Self {
        let count = base.all.len() + 1;
        let pairs = pairs(base, &side);
        let lines = side.all;
        let mut side = Self {
            is_edge: vec![true; count],
            before: vec![0; count],
            after: vec![lines.len(); count],
            lines,
        };
        for (old, new) in pairs {
            if old.is_empty() {
                continue;
            }
            side.after[old.start] = new.start;
            side.before[old.end] = new.end;
            for at in old.start + 1..old.end {
                // All of them are gone, or it's not known which are which.
                side.is_edge[at] = new.is_empty();
                (side.before[at], side.after[at]) = (new.start, new.start);
            }
        }
        side
    }

    fn between(&self, from: usize, to: usize) -> Range<usize> {
        self.after[from]..self.before[to].max(self.after[from])
    }

    fn added(&self, at: usize) -> Range<usize> {
        self.before[at]..self.after[at].max(self.before[at])
    }

    /// Whether there's a blank line above the one at `at`.
    fn is_apart(&self, at: usize) -> bool {
        at.checked_sub(1)
            .is_some_and(|above| is_blank(self.lines[above]))
    }

    /// Those that aren't in the base, in order.
    fn new_lines(&self, base: &[&str]) -> Vec<&'a str> {
        let mut known: Vec<_> = base.iter().map(|line| without_ending(line)).collect();
        known.sort_unstable();
        let lines = self.lines.iter().map(|line| without_ending(line));
        lines
            .filter(|line| !is_blank(line) && known.binary_search(line).is_err())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_paragraph_that_both_changed_is_ours() {
        for (base, ours, theirs, expected) in [
            (
                "- a\n- b\n- c\n",
                "- a A\n- b\n- c\n",
                "- a\n- b B\n- c\n",
                "- a A\n- b B\n- c\n",
            ),
            ("a b\nc d\n", "a b A\nc d\n", "a b\nc D d\n", "a b A\nc d\n"),
            (
                "> a b\n> c d\n",
                "> a b A\n> c d\n",
                "> a b\n> c D d\n",
                "> a b A\n> c d\n",
            ),
            (
                "a b\n<i>c</i> d\n",
                "a b A\n<i>c</i> d\n",
                "a b\n<i>c</i> D d\n",
                "a b A\n<i>c</i> d\n",
            ),
            (
                "a\n{% b %}\nc d\n",
                "a A\n{% b %}\nc d\n",
                "a\n{% b %}\nc d D\n",
                "a A\n{% b %}\nc d D\n",
            ),
            (
                "a b\nNote: c d\n",
                "a b A\nNote: c d\n",
                "a b\nNote: c D d\n",
                "a b A\nNote: c d\n",
            ),
            (
                "---\na: b\nc: d\n---\n\ne\n",
                "---\na: B\nc: d\n---\n\ne\n",
                "---\na: b\nc: D\n---\n\ne\n",
                "---\na: B\nc: D\n---\n\ne\n",
            ),
            (
                "a\n\nb\n",
                "a\n\nx\n\nb\n",
                "a\n\ny\n\nb\n",
                "a\n\nx\n\ny\n\nb\n",
            ),
            ("- a\n- b\n", "- a\n", "- a\n- b\n- c\n", "- a\n- c\n"),
            (
                "- a\n- b",
                "- a\n- b\n- c",
                "- a\n- b\n- d",
                "- a\n- b\n- c\n- d",
            ),
            ("", "a\n", "", "a\n"),
            // Each side leaves another blank line out.
            (
                "a b\n\n\n# c\n",
                "a b\n\nnew\n\n\n# c\n",
                "a b\n\n# c\n",
                "a b\n\nnew\n\n# c\n",
            ),
            // They were joined.
            (
                "a b\n\nc d\n\ne\n",
                "a b\nc d\n\ne\n",
                "a b\n\nc d\n\ne f\n",
                "a b\nc d\n\ne f\n",
            ),
            // The same, but wrapped again and with other signs.
            (
                "* one *two* three\nfour five\n\nsix *seven* eight\n",
                "* one *two* three\nfour five\n\nsix *seven* eight nine\n",
                "- one _two_\n  three four five ten\n\nsix _seven_ eight\n",
                "- one _two_\n  three four five ten\n\nsix *seven* eight nine\n",
            ),
            (
                "My trip\n=======\n\nText.\n",
                "My long trip\n=======\n\nText.\n",
                "# My trip\n\nText, pulled.\n",
                "My long trip\n=======\n\nText, pulled.\n",
            ),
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
