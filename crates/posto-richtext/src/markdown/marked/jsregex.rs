//! JavaScript regular expressions on top of `fancy-regex`.
//!
//! marked's rules are JavaScript regex sources. Rather than hand-translating
//! each one (and drifting from marked), we keep the sources verbatim and
//! rewrite the syntax whose meaning differs between the two engines: `\s`,
//! `\w`, `\d` and `\b` are ASCII or JS-specific in JavaScript, `.` also stops
//! at `\r`, U+2028 and U+2029, `\<` is a literal there but a word boundary in
//! fancy-regex, the `i` flag folds only ASCII in non-unicode JS regexes, and
//! `m` makes `^`/`$` match around every JS line terminator.

use fancy_regex::{Regex, RegexBuilder};

/// The characters JavaScript's `\s` and `String.prototype.trim` treat as
/// whitespace, as items of a character class. Rust's `\s` differs: it has
/// U+0085 and lacks U+FEFF.
const JS_SPACE_ITEMS: &str = r"\t\n\x0B\x0C\r\x20\xA0\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}";
const JS_WORD_ITEMS: &str = "0-9A-Za-z_";
const JS_LINE_TERMINATORS: &str = r"[\n\r\x{2028}\x{2029}]";

/// Patterns that hit this many backtracking steps are treated as not
/// matching. JavaScript has no such limit, so it is set far above anything a
/// real document needs.
const BACKTRACK_LIMIT: usize = 50_000_000;

#[derive(Debug)]
pub(crate) struct JsRegex {
    re: Regex,
}

/// One successful match: group spans as byte ranges into the haystack.
#[derive(Clone, Debug)]
pub(crate) struct Caps<'t> {
    text: &'t str,
    groups: Vec<Option<(usize, usize)>>,
}

impl<'t> Caps<'t> {
    /// The whole match, like JavaScript's `match[0]`.
    pub(crate) fn whole(&self) -> &'t str {
        self.get(0).unwrap_or("")
    }

    /// Group `i`, or `None` where JavaScript would have `undefined`.
    pub(crate) fn get(&self, i: usize) -> Option<&'t str> {
        self.groups
            .get(i)
            .copied()
            .flatten()
            .map(|(s, e)| &self.text[s..e])
    }

    /// Group `i` as JavaScript's truthiness sees it: absent or empty is `None`.
    pub(crate) fn truthy(&self, i: usize) -> Option<&'t str> {
        self.get(i).filter(|s| !s.is_empty())
    }

    pub(crate) fn start(&self) -> usize {
        self.groups.first().copied().flatten().map_or(0, |(s, _)| s)
    }

    pub(crate) fn end(&self) -> usize {
        self.groups.first().copied().flatten().map_or(0, |(_, e)| e)
    }

    fn group_count(&self) -> usize {
        self.groups.len()
    }
}

impl JsRegex {
    /// Compiles a JavaScript regex source with the given flags (`i`, `m`;
    /// `g` and `u` need no translation). Only used on sources this module
    /// controls, so a failure is a bug rather than bad input.
    pub(crate) fn new(source: &str, flags: &str) -> JsRegex {
        let translated = translate(source, flags.contains('i'), flags.contains('m'));
        let re = RegexBuilder::new(&translated)
            .backtrack_limit(BACKTRACK_LIMIT)
            .build()
            .unwrap_or_else(|err| {
                panic!("marked rule /{source}/ ({translated}) failed to compile: {err}")
            });
        JsRegex { re }
    }

    /// `regex.exec(text)` for a regex without the `g` flag.
    pub(crate) fn exec<'t>(&self, text: &'t str) -> Option<Caps<'t>> {
        self.exec_at(text, 0)
    }

    /// `exec` for a `g` regex whose `lastIndex` is `pos` (a byte offset).
    pub(crate) fn exec_at<'t>(&self, text: &'t str, pos: usize) -> Option<Caps<'t>> {
        if pos > text.len() || !text.is_char_boundary(pos) {
            return None;
        }
        let caps = self.re.captures_from_pos(text, pos).ok().flatten()?;
        let groups = (0..caps.len())
            .map(|i| caps.get(i).map(|m| (m.start(), m.end())))
            .collect();
        Some(Caps { text, groups })
    }

    pub(crate) fn test(&self, text: &str) -> bool {
        self.re.is_match(text).unwrap_or(false)
    }

    /// `text.replace(regex, replacement)`: every match when `global`, else
    /// the first, with JavaScript's `$` patterns in `replacement`.
    pub(crate) fn replace(&self, text: &str, replacement: &str, global: bool) -> String {
        let mut out = String::with_capacity(text.len());
        let mut last = 0;
        let mut pos = 0;
        while let Some(caps) = self.exec_at(text, pos) {
            out.push_str(&text[last..caps.start()]);
            substitute(&caps, replacement, &mut out);
            last = caps.end();
            if !global {
                break;
            }
            pos = if caps.end() == caps.start() {
                // An empty match moves on one character, as JavaScript does.
                match text[caps.end()..].chars().next() {
                    Some(c) => caps.end() + c.len_utf8(),
                    None => break,
                }
            } else {
                caps.end()
            };
        }
        out.push_str(&text[last..]);
        out
    }

    pub(crate) fn replace_all(&self, text: &str, replacement: &str) -> String {
        self.replace(text, replacement, true)
    }

    pub(crate) fn replace_first(&self, text: &str, replacement: &str) -> String {
        self.replace(text, replacement, false)
    }
}

/// JavaScript's GetSubstitution for `$$`, `$&`, `` $` ``, `$'` and `$n`.
fn substitute(caps: &Caps<'_>, replacement: &str, out: &mut String) {
    let bytes = replacement.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'$' || i + 1 >= bytes.len() {
            let ch = replacement[i..].chars().next().unwrap_or('$');
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        match bytes[i + 1] {
            b'$' => {
                out.push('$');
                i += 2;
            }
            b'&' => {
                out.push_str(caps.whole());
                i += 2;
            }
            b'`' => {
                out.push_str(&caps.text[..caps.start()]);
                i += 2;
            }
            b'\'' => {
                out.push_str(&caps.text[caps.end()..]);
                i += 2;
            }
            d if d.is_ascii_digit() => {
                let groups = caps.group_count().saturating_sub(1);
                let one = usize::from(d - b'0');
                let two = bytes
                    .get(i + 2)
                    .filter(|b| b.is_ascii_digit())
                    .map(|b| one * 10 + usize::from(b - b'0'));
                if let Some(n) = two.filter(|n| (1..=groups).contains(n)) {
                    out.push_str(caps.get(n).unwrap_or(""));
                    i += 3;
                } else if (1..=groups).contains(&one) {
                    out.push_str(caps.get(one).unwrap_or(""));
                    i += 2;
                } else {
                    out.push('$');
                    i += 1;
                }
            }
            _ => {
                out.push('$');
                i += 1;
            }
        }
    }
}

/// Rewrites a JavaScript regex source into fancy-regex syntax with the same
/// meaning.
fn translate(source: &str, ignore_case: bool, multiline: bool) -> String {
    let chars: Vec<char> = source.chars().collect();
    let mut out = String::with_capacity(source.len() * 2);
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\\' => {
                let Some(&next) = chars.get(i + 1) else {
                    out.push_str(r"\\");
                    i += 1;
                    continue;
                };
                i += 2;
                match next {
                    's' => out.push_str(&format!("[{JS_SPACE_ITEMS}]")),
                    'S' => out.push_str(&format!("[^{JS_SPACE_ITEMS}]")),
                    'w' => out.push_str(&format!("[{JS_WORD_ITEMS}]")),
                    'W' => out.push_str(&format!("[^{JS_WORD_ITEMS}]")),
                    'd' => out.push_str("[0-9]"),
                    'D' => out.push_str("[^0-9]"),
                    'b' => out.push_str(&format!(
                        "(?:(?<=[{w}])(?![{w}])|(?<![{w}])(?=[{w}]))",
                        w = JS_WORD_ITEMS
                    )),
                    'k' => {
                        // Named backreference: copy `\k<name>` as is.
                        out.push_str(r"\k");
                        while let Some(&ch) = chars.get(i) {
                            out.push(ch);
                            i += 1;
                            if ch == '>' {
                                break;
                            }
                        }
                    }
                    'p' | 'P' => {
                        out.push('\\');
                        out.push(next);
                        while let Some(&ch) = chars.get(i) {
                            out.push(ch);
                            i += 1;
                            if ch == '}' {
                                break;
                            }
                        }
                    }
                    d if d.is_ascii_digit() && d != '0' => {
                        out.push('\\');
                        out.push(d);
                        while let Some(&ch) = chars.get(i).filter(|c| c.is_ascii_digit()) {
                            out.push(ch);
                            i += 1;
                        }
                    }
                    _ => {
                        let (ch, used) = escape_char(next, &chars[i..]);
                        i += used;
                        push_literal(&mut out, ch, ignore_case);
                    }
                }
            }
            '.' => {
                out.push_str(r"[^\n\r\x{2028}\x{2029}]");
                i += 1;
            }
            '[' => {
                i = translate_class(&chars, i, ignore_case, &mut out);
            }
            '(' => {
                out.push('(');
                i += 1;
                if chars.get(i) == Some(&'?') {
                    out.push('?');
                    i += 1;
                    if chars.get(i) == Some(&'<')
                        && chars.get(i + 1).is_some_and(|c| c.is_ascii_alphabetic())
                    {
                        // Named group: the name must not be case-expanded.
                        while let Some(&ch) = chars.get(i) {
                            out.push(ch);
                            i += 1;
                            if ch == '>' {
                                break;
                            }
                        }
                    } else {
                        let lookbehind = chars.get(i) == Some(&'<');
                        if lookbehind {
                            out.push('<');
                            i += 1;
                        }
                        if let Some(&ch) = chars.get(i).filter(|c| matches!(c, '=' | '!' | ':')) {
                            out.push(ch);
                            i += 1;
                        }
                    }
                }
            }
            '{' => {
                let rest: String = chars[i..].iter().take(16).collect();
                match quantifier_len(&rest) {
                    Some(len) => {
                        out.push_str(&rest[..len]);
                        i += rest[..len].chars().count();
                    }
                    None => {
                        out.push_str(r"\{");
                        i += 1;
                    }
                }
            }
            '^' if multiline => {
                out.push_str(&format!("(?:^|(?<={JS_LINE_TERMINATORS}))"));
                i += 1;
            }
            '$' if multiline => {
                out.push_str(&format!("(?:$|(?={JS_LINE_TERMINATORS}))"));
                i += 1;
            }
            '^' | '$' | '|' | '*' | '+' | '?' | ')' => {
                out.push(c);
                i += 1;
            }
            _ => {
                push_literal(&mut out, c, ignore_case);
                i += 1;
            }
        }
    }
    out
}

/// Length in bytes of a `{n}`, `{n,}` or `{n,m}` quantifier at the start of
/// `s`. Anything else is a literal brace in a non-unicode JS regex.
fn quantifier_len(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = 1;
    let digits = |i: &mut usize| {
        let start = *i;
        while bytes.get(*i).is_some_and(u8::is_ascii_digit) {
            *i += 1;
        }
        *i > start
    };
    if !digits(&mut i) {
        return None;
    }
    if bytes.get(i) == Some(&b',') {
        i += 1;
        digits(&mut i);
    }
    (bytes.get(i) == Some(&b'}')).then_some(i + 1)
}

/// Decodes a simple escape (`\n`, `\x41`, `\u0041`, `\/`...). `next` is the
/// character after the backslash and `rest` what follows it. Returns the
/// character and how many characters of `rest` it used.
fn escape_char(next: char, rest: &[char]) -> (char, usize) {
    let hex = |n: usize| -> Option<char> {
        let s: String = rest.iter().take(n).collect();
        (s.len() == n)
            .then(|| u32::from_str_radix(&s, 16).ok())
            .flatten()
            .and_then(char::from_u32)
    };
    match next {
        'n' => ('\n', 0),
        't' => ('\t', 0),
        'r' => ('\r', 0),
        'f' => ('\x0C', 0),
        'v' => ('\x0B', 0),
        '0' => ('\0', 0),
        'x' => hex(2).map_or(('x', 0), |c| (c, 2)),
        'u' if rest.first() == Some(&'{') => {
            let len = rest.iter().position(|&c| c == '}').unwrap_or(0);
            let s: String = rest[1..len.max(1)].iter().collect();
            u32::from_str_radix(&s, 16)
                .ok()
                .and_then(char::from_u32)
                .map_or(('u', 0), |c| (c, len + 1))
        }
        'u' => hex(4).map_or(('u', 0), |c| (c, 4)),
        other => (other, 0),
    }
}

/// Emits a literal character. Every ASCII non-alphanumeric goes out as a hex
/// escape so nothing is mistaken for syntax on the Rust side.
fn push_literal(out: &mut String, c: char, ignore_case: bool) {
    if c.is_ascii_alphabetic() && ignore_case {
        out.push('[');
        out.push(c.to_ascii_lowercase());
        out.push(c.to_ascii_uppercase());
        out.push(']');
    } else if c.is_ascii_alphanumeric() || !c.is_ascii() {
        out.push(c);
    } else {
        out.push_str(&format!(r"\x{{{:02X}}}", u32::from(c)));
    }
}

fn push_class_char(out: &mut String, c: char) {
    if c.is_ascii_alphanumeric() || !c.is_ascii() {
        out.push(c);
    } else {
        out.push_str(&format!(r"\x{{{:02X}}}", u32::from(c)));
    }
}

enum ClassAtom {
    Char(char),
    /// Already-translated class items (`\s`, `\p{P}`...), which can't be
    /// range endpoints.
    Items(String),
}

/// Translates the class starting at `chars[start] == '['`, returning the
/// index after its closing `]`.
fn translate_class(chars: &[char], start: usize, ignore_case: bool, out: &mut String) -> usize {
    let mut i = start + 1;
    let negated = chars.get(i) == Some(&'^');
    if negated {
        i += 1;
    }
    // In JavaScript `[]` matches nothing and `[^]` matches anything.
    if chars.get(i) == Some(&']') {
        out.push_str(if negated { r"[\s\S]" } else { r"[^\s\S]" });
        return i + 1;
    }
    let mut body = String::new();
    let mut ranges: Vec<(char, char)> = Vec::new();
    while i < chars.len() && chars[i] != ']' {
        let (atom, next) = class_atom(chars, i);
        i = next;
        if let ClassAtom::Char(lo) = atom {
            let is_range =
                chars.get(i) == Some(&'-') && chars.get(i + 1).is_some_and(|&c| c != ']');
            if is_range {
                let (hi_atom, after) = class_atom(chars, i + 1);
                if let ClassAtom::Char(hi) = hi_atom {
                    i = after;
                    push_class_char(&mut body, lo);
                    body.push('-');
                    push_class_char(&mut body, hi);
                    ranges.push((lo, hi));
                    continue;
                }
            }
            push_class_char(&mut body, lo);
            ranges.push((lo, lo));
        } else if let ClassAtom::Items(items) = atom {
            body.push_str(&items);
        }
    }
    if ignore_case {
        // Non-unicode JS `i` canonicalizes with toUpperCase but never maps a
        // non-ASCII character onto ASCII, so only ASCII letters gain their
        // other case.
        for (lo, hi) in ranges {
            for (from, to, shift) in [('a', 'z', -32i32), ('A', 'Z', 32)] {
                let a = lo.max(from);
                let b = hi.min(to);
                if a <= b {
                    let map = |c: char| char::from_u32((c as i32 + shift) as u32).unwrap_or(c);
                    push_class_char(&mut body, map(a));
                    body.push('-');
                    push_class_char(&mut body, map(b));
                }
            }
        }
    }
    out.push('[');
    if negated {
        out.push('^');
    }
    out.push_str(&body);
    out.push(']');
    i + 1
}

fn class_atom(chars: &[char], i: usize) -> (ClassAtom, usize) {
    let c = chars[i];
    if c != '\\' {
        return (ClassAtom::Char(c), i + 1);
    }
    let Some(&next) = chars.get(i + 1) else {
        return (ClassAtom::Char('\\'), i + 1);
    };
    let after = i + 2;
    match next {
        's' => (ClassAtom::Items(JS_SPACE_ITEMS.to_string()), after),
        'S' => (ClassAtom::Items(format!("[^{JS_SPACE_ITEMS}]")), after),
        'w' => (ClassAtom::Items(JS_WORD_ITEMS.to_string()), after),
        'W' => (ClassAtom::Items(format!("[^{JS_WORD_ITEMS}]")), after),
        'd' => (ClassAtom::Items("0-9".to_string()), after),
        'D' => (ClassAtom::Items("[^0-9]".to_string()), after),
        'b' => (ClassAtom::Char('\x08'), after),
        'p' | 'P' => {
            let mut end = after;
            while end < chars.len() && chars[end] != '}' {
                end += 1;
            }
            let items: String = chars[i..(end + 1).min(chars.len())].iter().collect();
            (ClassAtom::Items(items), end + 1)
        }
        _ => {
            let (ch, used) = escape_char(next, &chars[after..]);
            (ClassAtom::Char(ch), after + used)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn js_whitespace_and_dot() {
        let re = JsRegex::new(r"^\s+$", "");
        assert!(re.test("\u{feff} \t"));
        assert!(!re.test("\u{85}"));
        let dot = JsRegex::new(r"^.$", "");
        assert!(!dot.test("\u{2028}"));
        assert!(dot.test("é"));
    }

    #[test]
    fn ascii_only_case_folding() {
        let re = JsRegex::new(r"^<(script)[a-z]$", "i");
        assert!(re.test("<SCRIPTx"));
        assert!(re.test("<scriptX"));
        // Kelvin sign and long s fold to k and s in Unicode, not in JS.
        assert!(!re.test("<\u{17f}cript"));
    }

    #[test]
    fn replacement_patterns() {
        let re = JsRegex::new(r"\\([\[\]])", "g");
        assert_eq!(re.replace_all(r"a\[b\]", "$1"), "a[b]");
        let re = JsRegex::new(r"x", "g");
        assert_eq!(re.replace_all("axb", "$$-$&-$2"), "a$-x-$2b");
    }

    #[test]
    fn escaped_angle_brackets_are_literals() {
        let re = JsRegex::new(r"^<\/a>", "i");
        assert!(re.test("</A>"));
    }
}
