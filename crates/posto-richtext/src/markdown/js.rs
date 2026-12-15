//! JavaScript string semantics the ported TipTap code depends on. The
//! TypeScript uses `\s`, `trim()` and UTF-16 lengths; Rust's equivalents
//! differ at the edges (U+FEFF, U+0085, non-ASCII widths).

use regex::Regex;

/// JavaScript's `\s` and `trim()` white space.
pub(crate) fn is_js_space(ch: char) -> bool {
    matches!(
        ch,
        '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

pub(crate) fn js_trim(text: &str) -> &str {
    text.trim_matches(is_js_space)
}

pub(crate) fn js_trim_start(text: &str) -> &str {
    text.trim_start_matches(is_js_space)
}

pub(crate) fn js_trim_end(text: &str) -> &str {
    text.trim_end_matches(is_js_space)
}

/// `text.length` in UTF-16 units.
pub(crate) fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// The byte offset of UTF-16 unit `units`, rounded down to a character
/// boundary so a cut never splits a character.
pub(crate) fn utf16_to_byte(text: &str, units: usize) -> usize {
    let mut seen = 0;
    for (index, ch) in text.char_indices() {
        if seen >= units {
            return index;
        }
        seen += ch.len_utf16();
        if seen > units {
            return index;
        }
    }
    text.len()
}

/// `text.slice(units)` for a UTF-16 count.
pub(crate) fn slice_utf16_from(text: &str, units: usize) -> &str {
    &text[utf16_to_byte(text, units)..]
}

/// JavaScript's `\s` as a regex character class body.
const JS_SPACE: &str = r"\t\n\x0B\x0C\r \x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}";

/// Builds a regex from a JavaScript pattern: `\s`/`\S` are JavaScript white
/// space, `\w`/`\d` are ASCII, and `.` also stops at `\r`, U+2028 and U+2029.
pub(crate) fn js_regex(pattern: &str) -> Regex {
    let mut out = String::with_capacity(pattern.len() * 2);
    let mut chars = pattern.chars().peekable();
    let mut in_class = false;
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => match chars.next() {
                Some('s') if in_class => out.push_str(JS_SPACE),
                Some('s') => out.push_str(&format!("[{JS_SPACE}]")),
                Some('S') => out.push_str(&format!("[^{JS_SPACE}]")),
                Some('w') if in_class => out.push_str("A-Za-z0-9_"),
                Some('w') => out.push_str("[A-Za-z0-9_]"),
                Some('d') if in_class => out.push_str("0-9"),
                Some('d') => out.push_str("[0-9]"),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            },
            '[' if !in_class => {
                in_class = true;
                out.push(ch);
                if chars.peek() == Some(&'^') {
                    out.push('^');
                    chars.next();
                }
                // A leading `]` is literal in both dialects.
                if chars.peek() == Some(&']') {
                    out.push_str("\\]");
                    chars.next();
                }
            }
            ']' if in_class => {
                in_class = false;
                out.push(ch);
            }
            '.' if !in_class => out.push_str("[^\\n\\r\\x{2028}\\x{2029}]"),
            _ => out.push(ch),
        }
    }
    match Regex::new(&out) {
        Ok(re) => re,
        Err(error) => panic!("invalid built-in pattern {pattern:?}: {error}"),
    }
}

macro_rules! js_re {
    ($pattern:expr) => {{
        static RE: std::sync::LazyLock<regex::Regex> =
            std::sync::LazyLock::new(|| $crate::markdown::js::js_regex($pattern));
        &*RE
    }};
}
pub(crate) use js_re;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_cuts_stay_on_boundaries() {
        assert_eq!(slice_utf16_from("ab", 1), "b");
        assert_eq!(slice_utf16_from("😀x", 1), "😀x");
        assert_eq!(slice_utf16_from("😀x", 2), "x");
        assert_eq!(utf16_len("é😀"), 3);
    }

    #[test]
    fn regex_translation() {
        let re = js_regex(r"^(\s*)[a-z]\S.$");
        assert!(re.is_match("\u{FEFF} ab!"));
        assert!(!re.is_match("ab\r"));
        assert!(js_regex(r"[\s\S]").is_match("\n"));
    }
}
