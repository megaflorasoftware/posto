//! marked's `helpers.ts`, plus the JavaScript string semantics the port
//! relies on.
//!
//! marked indexes strings in UTF-16 code units. Wherever it does arithmetic
//! across two different strings (a length from one, a slice of the other),
//! the port has to count the same way to land on the same place; these
//! helpers convert. A cut that JavaScript would make between the two halves
//! of a surrogate pair rounds down to the start of that character.

/// JavaScript's whitespace (`\s` and `trim`): Unicode spaces plus U+FEFF,
/// but not U+0085.
pub(crate) fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\x0B' | '\x0C' | '\r' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

pub(crate) fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

pub(crate) fn js_trim_end(s: &str) -> &str {
    s.trim_end_matches(is_js_space)
}

/// `s.length` in JavaScript.
pub(crate) fn len16(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// The byte offset of UTF-16 index `n`, clamped to the string.
pub(crate) fn byte16(s: &str, n: usize) -> usize {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        let next = units + c.len_utf16();
        if next > n {
            return i;
        }
        units = next;
    }
    s.len()
}

/// Resolves a JavaScript `slice` index (negative counts from the end).
fn slice_index(len: usize, i: i64) -> usize {
    if i < 0 {
        len.saturating_sub(i.unsigned_abs() as usize)
    } else {
        (i as usize).min(len)
    }
}

/// `s.slice(start, end)` in UTF-16 units.
pub(crate) fn js_slice(s: &str, start: i64, end: Option<i64>) -> &str {
    let len = len16(s);
    let from = slice_index(len, start);
    let to = end.map_or(len, |e| slice_index(len, e));
    if from >= to {
        return "";
    }
    &s[byte16(s, from)..byte16(s, to)]
}

/// `s.substring(start, end)` in UTF-16 units.
pub(crate) fn js_substring(s: &str, start: i64, end: Option<i64>) -> &str {
    let len = len16(s);
    let clamp = |i: i64| (i.max(0) as usize).min(len);
    let a = clamp(start);
    let b = end.map_or(len, clamp);
    let (from, to) = if a <= b { (a, b) } else { (b, a) };
    &s[byte16(s, from)..byte16(s, to)]
}

/// The rest of `src` after `n` bytes, as `src.substring(n)` does when `n` is
/// a length taken from a prefix of `src`.
pub(crate) fn advance(src: &str, n: usize) -> &str {
    let mut n = n.min(src.len());
    while !src.is_char_boundary(n) {
        n -= 1;
    }
    &src[n..]
}

/// `str.split('\n', 1)[0]`.
pub(crate) fn first_line(s: &str) -> &str {
    s.split('\n').next().unwrap_or("")
}

/// marked's `rtrim`: removes trailing `c`s.
pub(crate) fn rtrim(s: &str, c: char) -> &str {
    s.trim_end_matches(c)
}

/// marked's `splitCells`.
pub(crate) fn split_cells(table_row: &str, count: Option<usize>) -> Vec<String> {
    // Put a space before every unescaped pipe to tell it apart from an
    // escaped one.
    let mut row = String::with_capacity(table_row.len() + 8);
    let bytes = table_row.as_bytes();
    for (i, ch) in table_row.char_indices() {
        if ch == '|' {
            let backslashes = bytes[..i].iter().rev().take_while(|&&b| b == b'\\').count();
            if backslashes % 2 == 0 {
                row.push(' ');
            }
        }
        row.push(ch);
    }
    let mut cells: Vec<String> = row.split(" |").map(str::to_string).collect();

    // First/last cell in a row cannot be empty if it has no leading/trailing pipe.
    if cells.first().is_some_and(|c| js_trim(c).is_empty()) {
        cells.remove(0);
    }
    if cells.last().is_some_and(|c| js_trim(c).is_empty()) {
        cells.pop();
    }

    if let Some(count) = count.filter(|&c| c > 0) {
        if cells.len() > count {
            cells.truncate(count);
        } else {
            cells.resize(count, String::new());
        }
    }

    cells
        .iter()
        .map(|cell| js_trim(cell).replace("\\|", "|"))
        .collect()
}

/// marked's `findClosingBracket`, returning a UTF-16 index, -1 for none and
/// -2 for unbalanced.
pub(crate) fn find_closing_bracket(s: &str, open: char, close: char) -> i64 {
    if !s.contains(close) {
        return -1;
    }
    let mut level = 0i64;
    let mut index = 0i64;
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            // marked skips one code unit; the half of a pair it would leave
            // behind can't be a bracket, so skipping the whole character is
            // the same.
            index += 1;
            if let Some(skipped) = chars.next() {
                index += skipped.len_utf16() as i64;
            }
            continue;
        } else if c == open {
            level += 1;
        } else if c == close {
            level -= 1;
            if level < 0 {
                return index;
            }
        }
        index += c.len_utf16() as i64;
    }
    if level > 0 {
        return -2;
    }
    -1
}

/// marked's `expandTabs`: columns count code points, not UTF-16 units.
pub(crate) fn expand_tabs(line: &str, indent: usize) -> String {
    let mut col = indent;
    let mut expanded = String::with_capacity(line.len());
    for c in line.chars() {
        if c == '\t' {
            let added = 4 - (col % 4);
            expanded.extend(std::iter::repeat_n(' ', added));
            col += added;
        } else {
            expanded.push(c);
            col += 1;
        }
    }
    expanded
}

/// Index of the first character that isn't a plain space (marked's
/// `search(/[^ ]/)`). Everything before it is ASCII, so bytes and UTF-16
/// units agree.
pub(crate) fn first_non_space(s: &str) -> Option<usize> {
    s.find(|c| c != ' ')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_slicing() {
        assert_eq!(len16("a😀b"), 4);
        assert_eq!(js_slice("a😀b", 1, Some(3)), "😀");
        assert_eq!(js_slice("a😀b", -1, None), "b");
        assert_eq!(js_substring("abc", 2, Some(-5)), "ab");
    }

    #[test]
    fn cells() {
        assert_eq!(split_cells("| a | b \\| c |", None), vec!["a", "b | c"]);
        assert_eq!(split_cells("a|b", Some(3)), vec!["a", "b", ""]);
    }

    #[test]
    fn brackets() {
        assert_eq!(find_closing_bracket("a(b)c)d", '(', ')'), 5);
        assert_eq!(find_closing_bracket("((a)", '(', ')'), -2);
        assert_eq!(find_closing_bracket("a\\)b", '(', ')'), -1);
    }
}
