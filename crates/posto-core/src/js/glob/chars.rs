//! picomatch's POSIX regex fragments (`lib/constants.js`), and the small
//! helpers from `lib/utils.js` the parser calls.

pub const DOT_LITERAL: &str = "\\.";
pub const PLUS_LITERAL: &str = "\\+";
pub const SLASH_LITERAL: &str = "\\/";
pub const ONE_CHAR: &str = "(?=.)";
pub const QMARK: &str = "[^/]";
pub const NO_DOT: &str = "(?!\\.)";
pub const NO_DOT_SLASH: &str = "(?!\\.{0,1}(?:\\/|$))";
pub const QMARK_NO_DOT: &str = "[^.\\/]";
pub const STAR: &str = "[^/]*?";
pub const START_ANCHOR: &str = "(?:^|\\/)";

/// Inputs longer than this make picomatch throw.
pub const MAX_LENGTH: usize = 1024 * 64;

/// `globstar(opts)` with `dot: false` and no capture groups.
pub fn globstar() -> String {
    format!("(?:(?:(?!{START_ANCHOR}{DOT_LITERAL}).)*?)")
}

/// `POSIX_REGEX_SOURCE`: what `[[:name:]]` expands to inside a class.
pub fn posix_class(name: &str) -> Option<&'static str> {
    Some(match name {
        "alnum" => "a-zA-Z0-9",
        "alpha" => "a-zA-Z",
        "ascii" => "\\x00-\\x7F",
        "blank" => " \\t",
        "cntrl" => "\\x00-\\x1F\\x7F",
        "digit" => "0-9",
        "graph" => "\\x21-\\x7E",
        "lower" => "a-z",
        "print" => "\\x20-\\x7E ",
        "punct" => "\\-!\"#$%&'()\\*+,./:;<=>?@[\\]^_`{|}~",
        "space" => " \\t\\r\\n\\v\\f",
        "upper" => "A-Z",
        "word" => "A-Za-z0-9_",
        "xdigit" => "A-Fa-f0-9",
        _ => return None,
    })
}

/// `REPLACEMENTS`: whole patterns picomatch rewrites before parsing.
pub fn replacement(input: &str) -> Option<&'static str> {
    match input {
        "***" => Some("*"),
        "**/**" | "**/**/**" => Some("**"),
        _ => None,
    }
}

/// The characters `REGEX_SPECIAL_CHARS` matches.
pub fn is_regex_special(c: char) -> bool {
    "-*+?.^${}(|)[]".contains(c)
}

/// `utils.escapeRegex`.
pub fn escape_regex(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if is_regex_special(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// `utils.hasRegexChars`.
pub fn has_regex_chars(text: &str) -> bool {
    text.chars().any(is_regex_special)
}

/// The characters `REGEX_NON_SPECIAL_CHARS` stops at.
pub fn is_glob_special(c: char) -> bool {
    "@![].,$*+?^{}()|\\/".contains(c)
}

/// `utils.escapeLast`: escapes the last unescaped `ch` in `input`.
pub fn escape_last(input: &str, ch: char, last_idx: Option<usize>) -> String {
    let search_end = match last_idx {
        Some(limit) => input.len().min(limit + 1),
        None => input.len(),
    };
    let Some(idx) = input.get(..search_end).and_then(|head| head.rfind(ch)) else {
        return input.to_owned();
    };
    if idx > 0 && input.as_bytes()[idx - 1] == b'\\' {
        return escape_last(input, ch, Some(idx - 1));
    }
    format!("{}\\{}", &input[..idx], &input[idx..])
}

/// The parser works on text where every char is one UTF-16 code unit (see
/// `regex_js::code_units`), so a char count is JavaScript's `length`.
pub fn units(text: &str) -> usize {
    text.chars().count()
}

/// `str.slice(0, -n)`. picomatch uses it to take back a token's output it
/// just appended, but sometimes more was appended since; cutting by length
/// anyway is what JavaScript does.
pub fn drop_suffix(text: &mut String, n: usize) {
    if n == 0 {
        return;
    }
    let keep = units(text).saturating_sub(n);
    let cut = text
        .char_indices()
        .nth(keep)
        .map_or(text.len(), |(at, _)| at);
    text.truncate(cut);
}

/// `str.slice(0, n)`.
pub fn prefix(text: &str, n: usize) -> &str {
    let cut = text.char_indices().nth(n).map_or(text.len(), |(at, _)| at);
    &text[..cut]
}
