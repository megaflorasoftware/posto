//! What code says, whatever way it's laid out.
//!
//! For code in a page that a formatter also formats. It's read as one list of words and
//! signs, in order, without knowing the language. Where that isn't enough to be sure,
//! two texts are different: then the code is kept as it was.

use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_span::SourceType;

/// Between two things in code.
const APART: char = '\u{4}';
/// The same where a line or a statement ends.
const ENDS: char = '\u{5}';

/// Everything in `code` in order. Formatters may change space, semicolons, parentheses,
/// the last comma, and which quotes there are, and nothing else.
pub fn meaning(code: &str) -> String {
    let mut reader = Reader {
        code,
        at: 0,
        meaning: String::with_capacity(code.len()),
        has_comma: false,
        has_break: false,
        can_end: false,
    };
    while reader.step() {}
    reader.meaning
}

struct Reader<'a> {
    code: &'a str,
    at: usize,
    meaning: String,
    /// Whether there was a comma, which only counts if something comes after it.
    has_comma: bool,
    /// Whether a line or a statement ended since the last thing.
    has_break: bool,
    /// Whether a statement can end after the last thing.
    can_end: bool,
}

const ENDED: [&str; 6] = ["return", "throw", "yield", "break", "continue", "async"];

fn last_word(text: &str) -> &str {
    text.rsplit(|ch| !is_word(ch)).next().unwrap_or_default()
}

fn is_word(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '$' || !ch.is_ascii() && !ch.is_whitespace()
}

impl Reader<'_> {
    fn add(&mut self, text: &str, starts: bool, can_end: bool) {
        if std::mem::take(&mut self.has_comma) && !matches!(text, "]" | "}" | ">") {
            self.meaning.push(APART);
            self.meaning.push(',');
            self.can_end = false;
        }
        // Without its line, `return a` would go on what's before it.
        let ends = std::mem::take(&mut self.has_break) && self.can_end && starts;
        self.meaning.push(if ends { ENDS } else { APART });
        self.meaning += text;
        self.can_end = can_end;
    }

    /// Reads one thing. Whether there was any.
    fn step(&mut self) -> bool {
        let rest = &self.code[self.at..];
        let Some(first) = rest.chars().next() else {
            return false;
        };
        let line = rest.find('\n').unwrap_or(rest.len());
        let mut length = first.len_utf8();
        if first == ';' {
            self.has_break = true;
        } else if first.is_whitespace() {
            let next = rest.trim_start();
            length = rest.len() - next.len();
            let is_line = rest[..length].contains('\n');
            self.has_break |= is_line;
            let before = &self.code[..self.at];
            // What's on the next line isn't what these are for.
            if is_line && ENDED.contains(&last_word(before)) {
                self.meaning.push(ENDS);
            }
            if !is_line && is_shown(before, next) {
                self.meaning.push(APART);
                self.meaning.push(' ');
            }
        } else if first == ',' {
            // Several are holes in a list.
            if self.has_comma {
                self.add("", false, false);
            }
            self.has_comma = true;
        } else if rest.starts_with("=>") {
            // It can't be on another line than what it's for.
            length = 2;
            self.add("=>", true, false);
        } else if first == '(' || first == ')' {
            self.has_comma &= first == '(';
            self.can_end = first == ')';
        } else if rest.starts_with("//") {
            length = line;
            self.add(rest[..line].trim_end(), false, true);
            // All that comes after it in its line is part of it.
            if line < rest.len() {
                self.meaning.push(ENDS);
            }
            self.has_break = true;
        } else if let Some(end) = rest
            .strip_prefix("/*")
            .and_then(|comment| comment.find("*/"))
        {
            length = end + 4;
            let lines: Vec<_> = rest[..length].lines().map(str::trim).collect();
            self.add(&lines.join("\n"), false, self.can_end);
        } else if let Some(end) = end_of_string(rest) {
            length = end;
            let inside = &rest[1..end - 1];
            let inside = match first {
                '`' => format!("`{inside}`"),
                _ => format!("\"{}\"", inside.replace("\\'", "'").replace("\\\"", "\"")),
            };
            self.add(&inside, true, true);
        } else if is_word(first) {
            length = rest.find(|ch| !is_word(ch)).unwrap_or(rest.len());
            self.add(&rest[..length], true, true);
        } else {
            self.add(&rest[..length], false, matches!(first, ']' | '}'));
        }
        self.at += length;
        true
    }
}

/// Whether space between two texts shows in JSX and HTML, as it's next to a tag. At the
/// end of a line, it doesn't.
fn is_shown(before: &str, after: &str) -> bool {
    let (Some(last), Some(next)) = (before.chars().last(), after.chars().next()) else {
        return false;
    };
    let is_text = is_word(last)
        && !matches!(last_word(before), "return" | "default" | "case" | "yield")
        || "}.!".contains(last);
    let mut tag = after.chars();
    let opens = tag.next() == Some('<') && tag.next().is_some_and(|ch| is_word(ch) || ch == '/');
    let is_closed = last == '>' && !before.ends_with("=>");
    is_closed && (is_word(next) || next == '{' || opens) || is_text && opens
}

/// Where the string ends that `text` starts with.
fn end_of_string(text: &str) -> Option<usize> {
    let quote = text.chars().next().filter(|ch| "\"'`".contains(*ch))?;
    let mut chars = text.char_indices().skip(1);
    while let Some((at, ch)) = chars.next() {
        match ch {
            '\\' => drop(chars.next()),
            // It's an apostrophe in a text.
            '\n' if quote != '`' => return None,
            _ if ch == quote => return Some(at + 1),
            _ => {}
        }
    }
    None
}

/// How the lines of a piece of code are indented: not at all, all the same, or in steps.
/// A formatter that has it wrong can lose that.
pub fn steps(code: &str) -> usize {
    let lines = code.lines().filter(|line| !line.trim().is_empty());
    let mut widths: Vec<_> = lines
        .map(|line| line.len() - line.trim_start().len())
        .collect();
    widths.sort_unstable();
    widths.dedup();
    widths.len().min(3)
}

/// Whether `source` is all of a module, as MDX has it at the start of a paragraph.
pub fn is_module(source: &str) -> bool {
    // Reading all of it again for each blank line in it takes long.
    let count = |signs: &str| source.chars().filter(|ch| signs.contains(*ch)).count();
    if count("{[(") != count("}])") {
        return false;
    }
    let arena = Allocator::default();
    let parsed = Parser::new(&arena, source, SourceType::jsx()).parse();
    !parsed.fatal_error && parsed.diagnostics.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_means_nothing() {
        for (before, after) in [
            ("a( 'b' )", "a(\"b\");"),
            ("[1,2,\n3,]", "[1, 2, 3]"),
            ("{a:1, b:2}", "{\n  a: 1,\n  b: 2,\n}"),
            ("x => x", "(x) => x;"),
            ("const a = 1\nconst b = 2", "const a = 1;\n\nconst b = 2;\n"),
            ("'it\\'s'", "\"it's\""),
            ("a // b  \nc", "a; // b\nc"),
            ("x => <b>c</b>", "(x) => (\n  <b>c</b>\n)"),
            (
                "return <b>\n  c <i>d</i>\n</b>",
                "return (\n  <b>\n    c <i>d</i>\n  </b>\n)",
            ),
            ("a{b:c;d:e}", "a {\n  b: c;\n  d: e;\n}\n"),
        ] {
            assert_eq!(meaning(before), meaning(after), "{after}");
        }
    }

    #[test]
    fn all_else_does() {
        for (before, after) in [
            ("a._b", "a.\\_b"),
            ("const b = 2\n  return a\n}", "const b = 2 return a }"),
            ("a // b\nc", "a // b c"),
            ("a // b\n", "a // b"),
            ("// a\n// b", "// a // b"),
            ("`\n* a\n`", "`\n- a\n`"),
            ("'a  b'", "'a b'"),
            ("a * b * c", "a _ b _ c"),
            ("a b", "ab"),
            ("() => a", "()\n=> a"),
            ("return (a)", "return\n(a)"),
            ("<p>\n  a <b>c</b>\n  d\n</p>", "<p> a <b>c</b> d </p>"),
            ("a <b>c</b>", "a<b>c</b>"),
            ("import b, a", "import a, b"),
            ("[1,,2]", "[1,2]"),
            ("f(a, b)", "f(a b)"),
        ] {
            assert_ne!(meaning(before), meaning(after), "{after}");
        }
        assert_ne!(steps("a {\n  b {\n    c\n"), steps("a {\nb {\nc\n"));
    }

    #[test]
    fn a_module_goes_on_until_it_is_whole() {
        assert!(is_module("export const A = () => <b>it's</b>"));
        assert!(!is_module("export function a() {\n  const b = 1\n"));
        assert!(!is_module("export const a = `\nb"));
    }
}
