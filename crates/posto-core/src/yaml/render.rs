//! New values written the way npm `yaml` 2.x writes nodes made by
//! `doc.createNode` (`toString({ lineWidth: 0 })`: two-space indents,
//! sequences indented under their key, `{ a: 1 }` flow padding, no folding).
//! Lines are joined with `\n`; the document converts them to its own line
//! ending.

use super::scalar::{array_index, core_number, number_text};
use super::StringStyle;
use serde_json::{Map, Value};

/// npm `yaml`'s `doubleQuotedMinMultiLineLength`: shorter strings keep `\n`
/// escapes, longer ones break their lines in the quotes.
const MIN_MULTI_LINE_LENGTH: usize = 40;

#[derive(Clone, Copy)]
pub(crate) struct Ctx {
    pub style: StringStyle,
    /// Indent of a string's continuation lines: two past the key or dash that
    /// owns it, 0 for a document that is a lone scalar.
    pub indent: usize,
    pub in_flow: bool,
}

impl Ctx {
    /// The context for a value after a key or dash at `column`.
    pub fn at(column: usize, style: StringStyle) -> Self {
        Self {
            style,
            indent: column + 2,
            in_flow: false,
        }
    }

    fn child_indent(&self) -> String {
        " ".repeat(self.indent)
    }
}

/// A value that fits on the indicator's line: scalars and empty collections.
pub(crate) fn is_inline(value: &Value) -> bool {
    match value {
        Value::Array(items) => items.is_empty(),
        Value::Object(map) => map.is_empty(),
        _ => true,
    }
}

/// A scalar or an empty collection, as written after `key: ` or `- `.
pub(crate) fn inline(value: &Value, ctx: Ctx) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(value) => value.to_string(),
        Value::Number(number) => number_text(number),
        Value::String(text) => string(text, ctx, false),
        Value::Array(items) if items.is_empty() => "[]".into(),
        Value::Object(map) if map.is_empty() => "{}".into(),
        other => flow(other, ctx),
    }
}

/// A collection in flow style: `[ a, b ]`, `{ a: 1 }`.
pub(crate) fn flow(value: &Value, ctx: Ctx) -> String {
    let ctx = Ctx {
        in_flow: true,
        ..ctx
    };
    match value {
        Value::Array(items) if items.is_empty() => "[]".into(),
        Value::Object(map) if map.is_empty() => "{}".into(),
        Value::Array(items) => {
            let parts: Vec<String> = items.iter().map(|item| flow(item, ctx)).collect();
            format!("[ {} ]", parts.join(", "))
        }
        Value::Object(map) => {
            let parts: Vec<String> = js_key_order(map)
                .into_iter()
                .map(|key| format!("{}: {}", key_text(key, ctx), flow(&map[key], ctx)))
                .collect();
            format!("{{ {} }}", parts.join(", "))
        }
        scalar => inline(scalar, ctx),
    }
}

/// A non-empty collection's block lines, each indented to `column`.
pub(crate) fn block_lines(value: &Value, column: usize, style: StringStyle) -> Vec<String> {
    let indent = " ".repeat(column);
    let ctx = Ctx::at(column, style);
    let mut lines = Vec::new();
    match value {
        Value::Object(map) => {
            for key in js_key_order(map) {
                let head = format!("{indent}{}:", key_text(key, ctx));
                push_after_indicator(&mut lines, head, &map[key], column, style, true);
            }
        }
        Value::Array(items) => {
            for item in items {
                push_after_indicator(&mut lines, format!("{indent}-"), item, column, style, false);
            }
        }
        scalar => lines.push(format!("{indent}{}", inline(scalar, ctx))),
    }
    lines
}

/// `head` is `key:` or `-` at `column`; appends the value after it.
fn push_after_indicator(
    lines: &mut Vec<String>,
    head: String,
    value: &Value,
    column: usize,
    style: StringStyle,
    after_key: bool,
) {
    let ctx = Ctx::at(column, style);
    if is_inline(value) {
        lines.push(format!("{head} {}", inline(value, ctx)));
        return;
    }
    if after_key {
        // A collection under a key starts on the next line, two deeper; npm
        // `yaml` indents sequences under their key too (`indentSeq`).
        lines.push(head);
        lines.extend(block_lines(value, column + 2, style));
        return;
    }
    // In a sequence the first line shares the dash's line: `- a: 1`.
    let mut nested = block_lines(value, column + 2, style).into_iter();
    if let Some(first) = nested.next() {
        lines.push(format!("{head} {}", first.trim_start()));
    }
    lines.extend(nested);
}

/// The value after `key:` or `-` (with its leading space or line break) for a
/// key or dash at `column`.
pub(crate) fn after_indicator(
    value: &Value,
    column: usize,
    style: StringStyle,
    after_key: bool,
) -> String {
    let mut lines = Vec::new();
    push_after_indicator(&mut lines, String::new(), value, column, style, after_key);
    // The head was empty, so an inline value starts with its space and a
    // block one under a key with its line break.
    lines.join("\n")
}

/// A map key as an implicit (single-line) key.
pub(crate) fn key_text(key: &str, ctx: Ctx) -> String {
    plain(key, ctx, true)
}

fn string(text: &str, ctx: Ctx, implicit_key: bool) -> String {
    // Inside a flow collection a string stays on one line: continuation
    // lines would need to be indented past the block that holds the
    // collection, which the user's text may not leave room for.
    let implicit_key = implicit_key || ctx.in_flow;
    match ctx.style {
        StringStyle::DoubleQuoted => double_quoted(text, &string_indent(text, ctx), implicit_key),
        StringStyle::Plain => plain(text, ctx, implicit_key),
    }
}

/// The indent for a string's continuation lines: one step past its owner.
fn string_indent(text: &str, ctx: Ctx) -> String {
    let indent = ctx.child_indent();
    if indent.is_empty() && contains_document_marker(text) {
        "  ".into()
    } else {
        indent
    }
}

fn contains_document_marker(text: &str) -> bool {
    text.split('\n')
        .any(|line| line.starts_with('%') || line.starts_with("---") || line.starts_with("..."))
}

/// `JSON.stringify` for a string.
fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// npm `yaml`'s `doubleQuotedString` with folding off.
pub(crate) fn double_quoted(value: &str, indent: &str, implicit_key: bool) -> String {
    let json = json_string(value);
    let bytes = json.as_bytes();
    // JavaScript measures the length in UTF-16 units.
    let json_length: usize = json.chars().map(char::len_utf16).sum();
    let at = |i: usize| bytes.get(i).copied().unwrap_or(0);
    let mut out = String::new();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        let mut ch = bytes[i];
        if ch == b' ' && at(i + 1) == b'\\' && at(i + 2) == b'n' {
            // A space before a line break is escaped so folding keeps it.
            out.push_str(&json[start..i]);
            out.push_str("\\ ");
            i += 1;
            start = i;
            ch = b'\\';
        }
        if ch == b'\\' {
            match at(i + 1) {
                b'u' => {
                    out.push_str(&json[start..i]);
                    let code = json.get(i + 2..i + 6).unwrap_or("");
                    match code {
                        "0000" => out.push_str("\\0"),
                        "0007" => out.push_str("\\a"),
                        "000b" => out.push_str("\\v"),
                        "001b" => out.push_str("\\e"),
                        "0085" => out.push_str("\\N"),
                        "00a0" => out.push_str("\\_"),
                        "2028" => out.push_str("\\L"),
                        "2029" => out.push_str("\\P"),
                        _ if code.starts_with("00") => {
                            out.push_str("\\x");
                            out.push_str(&code[2..]);
                        }
                        _ => out.push_str(json.get(i..i + 6).unwrap_or("")),
                    }
                    i += 5;
                    start = i + 1;
                }
                b'n' => {
                    if implicit_key || at(i + 2) == b'"' || json_length < MIN_MULTI_LINE_LENGTH {
                        i += 1;
                    } else {
                        // A blank line inside double quotes reads as one break.
                        out.push_str(&json[start..i]);
                        out.push_str("\n\n");
                        while at(i + 2) == b'\\' && at(i + 3) == b'n' && at(i + 4) != b'"' {
                            out.push('\n');
                            i += 2;
                        }
                        out.push_str(indent);
                        if at(i + 2) == b' ' {
                            out.push('\\');
                        }
                        i += 1;
                        start = i + 1;
                    }
                }
                _ => i += 1,
            }
        }
        i += 1;
    }
    if start > 0 {
        out.push_str(&json[start.min(json.len())..]);
        out
    } else {
        json
    }
}

fn single_quoted(value: &str, ctx: Ctx, implicit_key: bool) -> String {
    if (implicit_key && value.contains('\n')) || has_space_around_newline(value) {
        return double_quoted(value, &string_indent(value, ctx), implicit_key);
    }
    let indent = string_indent(value, ctx);
    let mut out = String::from("'");
    let escaped = value.replace('\'', "''");
    let mut chars = escaped.chars().peekable();
    while let Some(ch) = chars.next() {
        out.push(ch);
        if ch == '\n' {
            while chars.peek() == Some(&'\n') {
                out.push('\n');
                chars.next();
            }
            out.push('\n');
            out.push_str(&indent);
        }
    }
    out.push('\'');
    out
}

fn has_space_around_newline(value: &str) -> bool {
    value.contains(" \n")
        || value.contains("\t\n")
        || value.contains("\n ")
        || value.contains("\n\t")
}

/// npm `yaml`'s `quotedString` with the default `singleQuote: null`.
fn quoted(value: &str, ctx: Ctx, implicit_key: bool) -> String {
    let has_double = value.contains('"');
    let has_single = value.contains('\'');
    if has_double && !has_single {
        single_quoted(value, ctx, implicit_key)
    } else {
        double_quoted(value, &string_indent(value, ctx), implicit_key)
    }
}

/// npm `yaml`'s `plainString`: plain where that reads back as the same
/// string, quoted or a block scalar otherwise.
pub(crate) fn plain(value: &str, ctx: Ctx, implicit_key: bool) -> String {
    if has_forced_double(value) {
        return double_quoted(value, &string_indent(value, ctx), implicit_key);
    }
    if (implicit_key && value.contains('\n'))
        || (ctx.in_flow && value.contains(['[', ']', '{', '}', ',']))
    {
        return quoted(value, ctx, implicit_key);
    }
    if needs_quotes(value) {
        return if implicit_key || ctx.in_flow || !value.contains('\n') {
            quoted(value, ctx, implicit_key)
        } else {
            block_literal(value, ctx)
        };
    }
    if !implicit_key && !ctx.in_flow && value.contains('\n') {
        return block_literal(value, ctx);
    }
    if contains_document_marker(value) && ctx.indent == 0 && !implicit_key {
        return block_literal(value, ctx);
    }
    // A plain string that would read back as a number, boolean or null.
    if resolves_to_non_string(value) {
        return quoted(value, ctx, implicit_key);
    }
    if value.contains('\n') {
        // Only reached in flow context. npm `yaml` writes the lines out with
        // its indent, which a flow collection inside a block can't always
        // take; quotes always read back the same.
        return quoted(value, ctx, implicit_key);
    }
    value.to_string()
}

fn has_forced_double(value: &str) -> bool {
    value.chars().any(|c| {
        let code = c as u32;
        // npm `yaml` writes a byte order mark as is, which YAML 1.2 readers
        // refuse or drop outside quotes.
        (code <= 0x08)
            || (0x0b..=0x1f).contains(&code)
            || (0x7f..=0x9f).contains(&code)
            || c == '\u{feff}'
    })
}

fn resolves_to_non_string(value: &str) -> bool {
    matches!(value, "" | "~" | "null" | "Null" | "NULL")
        || matches!(
            value,
            "true" | "True" | "TRUE" | "false" | "False" | "FALSE"
        )
        || core_number(value).is_some()
}

/// The first test in `plainString`: indicators at the start, `: ` or ` #`
/// inside, trailing spaces or colons.
fn needs_quotes(value: &str) -> bool {
    let bytes = value.as_bytes();
    let Some(&first) = bytes.first() else {
        return false;
    };
    if b"\n\t ,[]{}#&*!|>'\"%@`".contains(&first) {
        return true;
    }
    if (first == b'?' || first == b'-') && (bytes.len() == 1 || matches!(bytes[1], b' ' | b'\t')) {
        return true;
    }
    let windows = |a: &[u8], b: &[u8]| {
        bytes
            .windows(2)
            .any(|w| a.contains(&w[0]) && b.contains(&w[1]))
    };
    if windows(b"\n:", b" \t") || windows(b" \t", b"\n") || windows(b"\n\t ", b"#") {
        return true;
    }
    matches!(
        bytes.last(),
        Some(b'\n') | Some(b'\t') | Some(b' ') | Some(b':')
    )
}

/// npm `yaml`'s `blockString` as a literal block (folding is off, so it
/// never picks `>`).
fn block_literal(value: &str, ctx: Ctx) -> String {
    let trailing_space_line = value.rfind('\n').is_some_and(|at| {
        at + 1 < value.len() && value[at + 1..].bytes().all(|b| b == b' ' || b == b'\t')
    });
    if trailing_space_line {
        return quoted(value, ctx, false);
    }
    let indent = {
        let indent = ctx.child_indent();
        if indent.is_empty() && contains_document_marker(value) {
            "  ".to_string()
        } else {
            indent
        }
    };
    if value.is_empty() {
        return "|\n".into();
    }
    let end_start = value.trim_end_matches(['\n', '\t', ' ']).len();
    let mut end = value[end_start..].to_string();
    let chomp = match end.find('\n') {
        None => "-",
        Some(at) if end_start == 0 || at != end.len() - 1 => "+",
        Some(_) => "",
    };
    let mut body = &value[..value.len() - end.len()];
    if !end.is_empty() {
        if end.ends_with('\n') {
            end.pop();
        }
        end = indent_inner_newline_runs(&end, &indent);
    }
    let mut start_with_space = false;
    let mut start_end = 0;
    let mut start_newline: Option<usize> = None;
    for (at, byte) in body.bytes().enumerate() {
        match byte {
            b' ' => start_with_space = true,
            b'\n' => start_newline = Some(at),
            _ => break,
        }
        start_end = at + 1;
    }
    let start_len = match start_newline {
        Some(nl) if nl < start_end => nl + 1,
        _ => start_end,
    };
    let mut start = body[..start_len].to_string();
    if !start.is_empty() {
        body = &body[start_len..];
        start = indent_newline_runs(&start, &indent);
    }
    let indent_size = if indent.is_empty() { "1" } else { "2" };
    let header = format!("{}{chomp}", if start_with_space { indent_size } else { "" });
    let body = indent_newline_runs(body, &indent);
    format!("|{header}\n{indent}{start}{body}{end}")
}

/// Appends `indent` after every run of line breaks.
fn indent_newline_runs(text: &str, indent: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        out.push(ch);
        if ch == '\n' && chars.peek() != Some(&'\n') {
            out.push_str(indent);
        }
    }
    out
}

/// `blockEndNewlines`: like [`indent_newline_runs`] but not for a run at the
/// very end.
fn indent_inner_newline_runs(text: &str, indent: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = text.chars().collect();
    for (at, &ch) in chars.iter().enumerate() {
        out.push(ch);
        if ch == '\n' && at + 1 < chars.len() && chars[at + 1] != '\n' {
            out.push_str(indent);
        }
    }
    out
}

/// npm `YAML.stringify(value, { lineWidth: 0 })`.
pub(crate) fn document(value: &Value, style: StringStyle) -> String {
    let ctx = Ctx {
        style,
        indent: 0,
        in_flow: false,
    };
    let body = if is_inline(value) {
        inline(value, ctx)
    } else {
        block_lines(value, 0, style).join("\n")
    };
    format!("{body}\n")
}

/// Keys of a JSON object in the order JavaScript enumerates them, which is
/// the order npm `yaml` writes them in.
pub(crate) fn js_key_order(map: &Map<String, Value>) -> Vec<&String> {
    let mut keys: Vec<&String> = map.keys().collect();
    keys.sort_by_key(|key| array_index(key).map_or((1, 0), |index| (0, index)));
    keys
}
