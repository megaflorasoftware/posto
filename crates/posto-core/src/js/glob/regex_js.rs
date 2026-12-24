//! Rewrites a JavaScript regex source (no flags, not unicode mode) into
//! the fancy-regex dialect with the same meaning.
//!
//! picomatch passes glob text through to the regex almost verbatim, so the
//! source can hold anything JavaScript tolerates: identity escapes like
//! `\/` or `\é`, a literal `{` that isn't a quantifier, `[`, `&&` or `~~`
//! inside a class. Rust's regex syntax rejects or reinterprets all of
//! those, so the source is re-tokenized and re-escaped. `None` means
//! JavaScript would throw a `SyntaxError` too (picomatch then matches
//! nothing), or the construct has no Rust equivalent.
//!
//! JavaScript regexes outside unicode mode see UTF-16 code units, so `[^/]`
//! consumes half of an emoji. To keep that, the glob, and so the source
//! built from it, and the text being matched all go through
//! [`code_units`], which splits every character outside the Basic
//! Multilingual Plane into two stand-ins for its surrogates.

/// Where surrogate code units are parked: the start of plane 15, which
/// can't otherwise occur once astral characters have been split.
const SURROGATE_BASE: u32 = 0xF0000;

/// `text` as one char per UTF-16 code unit, surrogates mapped into plane 15.
pub fn code_units(text: &str) -> String {
    text.encode_utf16().filter_map(unit_char).collect()
}

fn unit_char(unit: u16) -> Option<char> {
    let unit = u32::from(unit);
    if (0xD800..=0xDFFF).contains(&unit) {
        char::from_u32(SURROGATE_BASE + unit - 0xD800)
    } else {
        char::from_u32(unit)
    }
}

/// Undoes [`code_units`]. A surrogate without its partner becomes U+FFFD.
pub fn from_code_units(text: &str) -> String {
    let units: Vec<u16> = text.chars().map(|c| unit_value(c) as u16).collect();
    String::from_utf16_lossy(&units)
}

/// The code unit a stand-in char represents, for ordering.
pub fn unit_value(c: char) -> u32 {
    let c = c as u32;
    if c >= SURROGATE_BASE {
        c - SURROGATE_BASE + 0xD800
    } else {
        c
    }
}

/// Whether `source` compiles as a JavaScript regex, as far as picomatch's
/// `expandRange` cares.
pub fn is_valid(source: &str) -> bool {
    translate(source).is_some_and(|rust| fancy_regex::Regex::new(&rust).is_ok())
}

/// What the last thing written was, for deciding what a quantifier after
/// it means.
#[derive(Clone, Copy)]
enum Last {
    /// Nothing quantifiable: the start, `(`, `|`, `^`, `$`, `\b` or a
    /// quantifier. A quantifier here is a JavaScript syntax error.
    Nothing,
    Atom,
    /// `(?:)` or `()`. JavaScript repeats the empty match; Rust refuses an
    /// empty repetition, and dropping the quantifier means the same.
    EmptyGroup,
    /// A lookahead, which JavaScript (outside unicode mode) lets take a
    /// quantifier and Rust doesn't. Holds where it starts in the output.
    Lookahead(usize),
}

struct Group {
    out_start: usize,
    content_start: usize,
    lookahead: bool,
}

/// Translates a source already in [`code_units`] form.
pub fn translate(source: &str) -> Option<String> {
    let chars: Vec<char> = source.chars().collect();
    let context = Context {
        groups: capturing_groups(&chars),
    };
    let mut out = String::with_capacity(source.len() + 16);
    let mut groups: Vec<Group> = Vec::new();
    let mut last = Last::Nothing;
    let mut i = 0;

    while i < chars.len() {
        let c = chars[i];
        match c {
            '\\' => {
                let (text, next) = escape(&chars, i, false, &context)?;
                out.push_str(&text.rust);
                last = if text.assertion {
                    Last::Nothing
                } else {
                    Last::Atom
                };
                i = next;
                continue;
            }
            '[' => {
                let (class, next) = class(&chars, i, &context)?;
                out.push_str(&class);
                last = Last::Atom;
                i = next;
                continue;
            }
            '(' => {
                let out_start = out.len();
                out.push('(');
                let mut lookahead = false;
                // Group prefixes pass through: `(?:`, `(?=`, `(?!`, `(?<=`,
                // `(?<!` and `(?<name>`.
                if chars.get(i + 1) == Some(&'?') {
                    let prefix_len = match (chars.get(i + 2), chars.get(i + 3)) {
                        (Some(':'), _) => 2,
                        (Some('=' | '!'), _) => {
                            lookahead = true;
                            2
                        }
                        (Some('<'), Some('=' | '!')) => 3,
                        (Some('<'), _) => {
                            let name = chars[i + 3..]
                                .iter()
                                .take_while(|c| c.is_ascii_alphanumeric() || **c == '_')
                                .count();
                            if name == 0 || chars.get(i + 3 + name) != Some(&'>') {
                                return None;
                            }
                            name + 3
                        }
                        _ => return None,
                    };
                    out.extend(&chars[i + 1..=i + prefix_len]);
                    i += prefix_len;
                }
                groups.push(Group {
                    out_start,
                    content_start: out.len(),
                    lookahead,
                });
                last = Last::Nothing;
            }
            ')' => {
                let group = groups.pop()?;
                let empty = out.len() == group.content_start;
                out.push(')');
                last = if group.lookahead {
                    Last::Lookahead(group.out_start)
                } else if empty {
                    Last::EmptyGroup
                } else {
                    Last::Atom
                };
            }
            '|' => {
                out.push('|');
                last = Last::Nothing;
            }
            '^' | '$' => {
                out.push(c);
                last = Last::Nothing;
            }
            '*' | '+' | '?' | '{' => {
                let (min, end) = match c {
                    '*' | '?' => (0, i),
                    '+' => (1, i),
                    _ => match quantifier(&chars, i) {
                        Some(found) => found,
                        None => {
                            // Not a quantifier, so a literal brace.
                            out.push_str("\\{");
                            last = Last::Atom;
                            i += 1;
                            continue;
                        }
                    },
                };
                let lazy = chars.get(end + 1) == Some(&'?');
                match last {
                    Last::Nothing => return None,
                    Last::Atom => {
                        out.extend(&chars[i..=end]);
                        if lazy {
                            out.push('?');
                        }
                    }
                    Last::EmptyGroup => {}
                    // An optional assertion always passes, so it goes; a
                    // required one is the assertion once.
                    Last::Lookahead(start) => {
                        if min == 0 {
                            out.truncate(start);
                        }
                    }
                }
                i = end + usize::from(lazy);
                last = Last::Nothing;
            }
            '}' | ']' => {
                out.push('\\');
                out.push(c);
                last = Last::Atom;
            }
            // JavaScript's dot stops at every line terminator, Rust's only
            // at `\n`.
            '.' => {
                out.push_str("[^\\n\\r\u{2028}\u{2029}]");
                last = Last::Atom;
            }
            _ => {
                push_literal(&mut out, c, false);
                last = Last::Atom;
            }
        }
        i += 1;
    }

    groups.is_empty().then_some(out)
}

/// Facts about the whole source that escapes depend on.
struct Context {
    /// How many capturing groups there are: `\N` is a backreference up to
    /// this and an octal escape past it.
    groups: usize,
}

fn capturing_groups(chars: &[char]) -> usize {
    let mut count = 0;
    let mut in_class = false;
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 1,
            '[' => in_class = true,
            ']' => in_class = false,
            '(' if !in_class => {
                let named = chars.get(i + 1) == Some(&'?')
                    && chars.get(i + 2) == Some(&'<')
                    && !matches!(chars.get(i + 3), Some('=' | '!'));
                if chars.get(i + 1) != Some(&'?') || named {
                    count += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    count
}

/// `{n}`, `{n,}` or `{n,m}` starting at `at`: the minimum and the index
/// of the `}`.
fn quantifier(chars: &[char], at: usize) -> Option<(u32, usize)> {
    let mut i = at + 1;
    let digits = |i: &mut usize| {
        let start = *i;
        while chars.get(*i).is_some_and(char::is_ascii_digit) {
            *i += 1;
        }
        *i > start
    };
    if !digits(&mut i) {
        return None;
    }
    let min: String = chars[at + 1..i].iter().collect();
    if chars.get(i) == Some(&',') {
        i += 1;
        digits(&mut i);
    }
    (chars.get(i) == Some(&'}')).then(|| (min.parse().unwrap_or(u32::MAX), i))
}

/// What `\s` matches in JavaScript.
const JS_SPACE: &str = "\\t\\n\\x0B\\x0C\\r \u{A0}\u{1680}\u{2000}-\u{200A}\u{2028}\u{2029}\u{202F}\u{205F}\u{3000}\u{FEFF}";

struct Escaped {
    rust: String,
    /// The single character it stands for, if it is one (so it can be a
    /// range end inside a class).
    literal: Option<char>,
    /// `\b` and `\B` can't take a quantifier.
    assertion: bool,
}

/// An ASCII word boundary, as JavaScript's `\b` is, from lookarounds.
const WORD_BOUNDARY: &str =
    "(?:(?<=[A-Za-z0-9_])(?![A-Za-z0-9_])|(?<![A-Za-z0-9_])(?=[A-Za-z0-9_]))";
const NOT_WORD_BOUNDARY: &str =
    "(?:(?<=[A-Za-z0-9_])(?=[A-Za-z0-9_])|(?<![A-Za-z0-9_])(?![A-Za-z0-9_]))";

/// Reads the escape starting at `chars[at] == '\\'`.
fn escape(
    chars: &[char],
    at: usize,
    in_class: bool,
    context: &Context,
) -> Option<(Escaped, usize)> {
    // A trailing backslash is a syntax error.
    let c = *chars.get(at + 1)?;
    let mut next = at + 2;
    let literal = |ch: char| {
        let mut rust = String::new();
        push_literal(&mut rust, ch, in_class);
        Escaped {
            rust,
            literal: Some(ch),
            assertion: false,
        }
    };
    let class = |rust: &str| Escaped {
        rust: rust.to_owned(),
        literal: None,
        assertion: false,
    };
    let assertion = |rust: &str| Escaped {
        rust: rust.to_owned(),
        literal: None,
        assertion: true,
    };

    let escaped = match c {
        // JavaScript's classes are ASCII apart from `\s`, Rust's are
        // Unicode, so they're spelled out. Rust allows a class nested in a
        // class, which keeps the negated ones usable inside brackets.
        'd' => class(if in_class { "0-9" } else { "[0-9]" }),
        'w' => class(if in_class {
            "A-Za-z0-9_"
        } else {
            "[A-Za-z0-9_]"
        }),
        's' => class(&if in_class {
            JS_SPACE.to_owned()
        } else {
            format!("[{JS_SPACE}]")
        }),
        'D' => class("[^0-9]"),
        'W' => class("[^A-Za-z0-9_]"),
        'S' => class(&format!("[^{JS_SPACE}]")),
        'b' if in_class => literal('\u{8}'),
        'b' => assertion(WORD_BOUNDARY),
        'B' if in_class => literal('B'),
        'B' => assertion(NOT_WORD_BOUNDARY),
        'f' => literal('\u{c}'),
        'n' => literal('\n'),
        'r' => literal('\r'),
        't' => literal('\t'),
        'v' => literal('\u{b}'),
        'x' => match hex(chars, next, 2) {
            Some(code) => {
                next += 2;
                literal(char::from_u32(code)?)
            }
            None => literal('x'),
        },
        'u' => match hex(chars, next, 4) {
            Some(code) => {
                next += 4;
                literal(unit_char(u16::try_from(code).ok()?)?)
            }
            None => literal('u'),
        },
        'c' => match chars.get(next) {
            Some(letter) if letter.is_ascii_alphabetic() => {
                next += 1;
                literal(char::from_u32(*letter as u32 % 32)?)
            }
            // `\c` without a letter is a backslash, and the `c` is read
            // again as itself.
            _ => {
                next = at + 1;
                literal('\\')
            }
        },
        // A named group makes `\k<name>` a backreference, which nothing
        // here produces on purpose.
        'k' if source_has_named_groups(chars) => return None,
        '1'..='9' if !in_class => {
            let digits: String = chars[at + 1..]
                .iter()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            match digits.parse::<usize>() {
                Ok(group) if group <= context.groups => {
                    next = at + 1 + digits.len();
                    // A group so the next literal digit can't extend it.
                    class(&format!("(?:\\{group})"))
                }
                _ => legacy_escape(chars, at, in_class, &mut next),
            }
        }
        '0'..='9' => legacy_escape(chars, at, in_class, &mut next),
        _ => literal(c),
    };
    Some((escaped, next))
}

/// `\0`, an octal escape like `\12`, or `\8`/`\9` (just the digit), which
/// is what a digit escape means when it isn't a backreference.
fn legacy_escape(chars: &[char], at: usize, in_class: bool, next: &mut usize) -> Escaped {
    let first = chars[at + 1];
    let mut rust = String::new();
    let value = if matches!(first, '8' | '9') {
        *next = at + 2;
        first
    } else {
        // Up to three octal digits, as long as the value fits in a byte.
        let max_len = if first <= '3' { 3 } else { 2 };
        let digits: String = chars[at + 1..]
            .iter()
            .take(max_len)
            .take_while(|c| matches!(c, '0'..='7'))
            .collect();
        *next = at + 1 + digits.len();
        u32::from_str_radix(&digits, 8)
            .ok()
            .and_then(char::from_u32)
            .unwrap_or('\0')
    };
    push_literal(&mut rust, value, in_class);
    Escaped {
        rust,
        literal: Some(value),
        assertion: false,
    }
}

fn source_has_named_groups(chars: &[char]) -> bool {
    chars
        .windows(4)
        .any(|w| w[0] == '(' && w[1] == '?' && w[2] == '<' && !matches!(w[3], '=' | '!'))
}

fn hex(chars: &[char], at: usize, len: usize) -> Option<u32> {
    let digits: String = chars.get(at..at + len)?.iter().collect();
    if digits.chars().all(|c| c.is_ascii_hexdigit()) {
        u32::from_str_radix(&digits, 16).ok()
    } else {
        None
    }
}

/// Reads the class starting at `chars[at] == '['`; returns its Rust form
/// and the index after the closing `]`.
fn class(chars: &[char], at: usize, context: &Context) -> Option<(String, usize)> {
    let mut i = at + 1;
    let negated = chars.get(i) == Some(&'^');
    if negated {
        i += 1;
    }
    // `[]` matches nothing and `[^]` matches anything.
    if chars.get(i) == Some(&']') {
        let rust = if negated { "[\\s\\S]" } else { "[^\\s\\S]" };
        return Some((rust.to_owned(), i + 1));
    }

    let mut out = String::from(if negated { "[^" } else { "[" });
    loop {
        let (atom, next) = class_atom(chars, i, context)?;
        i = next;
        // `a-b` is a range when both ends are single characters; a `-`
        // anywhere else is literal.
        if chars.get(i) == Some(&'-') && chars.get(i + 1).is_some_and(|&c| c != ']') {
            if let Some(low) = atom.literal {
                let (end, next) = class_atom(chars, i + 1, context)?;
                if let Some(high) = end.literal {
                    if unit_value(low) > unit_value(high) {
                        return None;
                    }
                    out.push_str(&atom.rust);
                    out.push('-');
                    out.push_str(&end.rust);
                    i = next;
                    if chars.get(i) == Some(&']') {
                        break;
                    }
                    continue;
                }
            }
        }
        out.push_str(&atom.rust);
        if chars.get(i) == Some(&']') {
            break;
        }
    }
    out.push(']');
    Some((out, i + 1))
}

/// One class member: an escape or a single character. `None` at the end of
/// the source, where the class is unterminated.
fn class_atom(chars: &[char], at: usize, context: &Context) -> Option<(Escaped, usize)> {
    let c = *chars.get(at)?;
    if c == '\\' {
        return escape(chars, at, true, context);
    }
    let mut rust = String::new();
    push_literal(&mut rust, c, true);
    Some((
        Escaped {
            rust,
            literal: Some(c),
            assertion: false,
        },
        at + 1,
    ))
}

/// Writes `c` so Rust's regex parser reads it as that literal character.
fn push_literal(out: &mut String, c: char, in_class: bool) {
    let special = if in_class {
        // Brackets nest and `&&`, `--`, `~~` are set operations in Rust
        // classes, so all of them are escaped.
        matches!(c, '[' | ']' | '\\' | '^' | '-' | '&' | '~')
    } else {
        matches!(
            c,
            '\\' | '.'
                | '+'
                | '*'
                | '?'
                | '('
                | ')'
                | '|'
                | '['
                | ']'
                | '{'
                | '}'
                | '^'
                | '$'
                | '#'
        )
    };
    if special {
        out.push('\\');
    }
    out.push(c);
}
