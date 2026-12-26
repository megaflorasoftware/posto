//! Template syntax in Markdown text: `{{ … }}`, `{% … %}`, `{# … #}` and
//! Hugo's shortcodes. The tools that read it run before Markdown or beside it,
//! so nothing between its delimiters is Markdown.
//!
//! A tag or shortcode on a line of its own is a block. Any other template takes
//! the place of a character in the text around it: it's lexed as one that means
//! nothing, which lets it be part of a link's address or an HTML attribute.

use super::js::js_re;
use super::marked::{Level, Lexer, Token, TokenizerExtension};
use super::sources::{is_stand_in, Sources};
use posto_core::TemplateSyntax;
use std::ops::Range;

struct Template {
    length: usize,
    /// `{{ … }}`, which stands for text.
    output: bool,
}

/// The length of the template that `src` starts with, with the content of
/// verbatim tags such as `{% raw %}`.
pub(crate) fn template_length(src: &str, syntax: TemplateSyntax) -> Option<usize> {
    template(src, syntax).map(|template| template.length)
}

fn template(src: &str, syntax: TemplateSyntax) -> Option<Template> {
    let rest = src.strip_prefix('{')?;
    let (length, output) = match rest.as_bytes().first()? {
        b'%' if syntax.tags => (tag_length(src, syntax)?, false),
        b'#' if syntax.comments => (comment_length(src)?, false),
        b'{' => {
            let shortcode = syntax.shortcodes && rest[1..].starts_with(['<', '%']);
            match shortcode.then(|| shortcode_length(src, syntax)).flatten() {
                Some(length) => (length, false),
                None if syntax.output => (output_length(src)?, true),
                None => return None,
            }
        }
        _ => return None,
    };
    Some(Template { length, output })
}

fn brace_count(src: &str) -> usize {
    src.len() - src.trim_start_matches('{').len()
}

/// Whether text ends inside of a template that isn't closed yet.
pub(crate) fn is_unclosed(text: &str, syntax: TemplateSyntax) -> bool {
    let end = find_templates(text, syntax)
        .last()
        .map_or(0, |last| last.end);
    let opens = [
        (syntax.output || syntax.shortcodes, "{{"),
        (syntax.tags, "{%"),
        (syntax.comments, "{# "),
    ];
    let rest = &text[end..];
    opens
        .iter()
        .any(|(used, open)| *used && rest.contains(open))
}

/// The templates in text without any Markdown, such as what's typed or pasted.
pub(crate) fn find_templates(text: &str, syntax: TemplateSyntax) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(next) = text[at..].find('{').map(|next| at + next) {
        at = match template_length(&text[next..], syntax) {
            Some(length) => {
                found.push(next..next + length);
                next + length
            }
            // `{{{ a }}` isn't a `{{ a }}` with a brace before it.
            None => next + brace_count(&text[next..]),
        };
    }
    found
}

/// The length of the template at the start of `src` if it's a block: a tag,
/// shortcode or comment with nothing after it on its line. A value is one only
/// as a paragraph of its own, as it's part of the text otherwise.
pub(crate) fn block_length(src: &str, syntax: TemplateSyntax) -> Option<usize> {
    let indent = src.len() - src.trim_start_matches(' ').len();
    if indent > 3 || !src[indent..].starts_with('{') {
        return None;
    }
    let template = template(&src[indent..], syntax)?;
    let end = indent + template.length;
    let rest = src[end..].trim_start_matches([' ', '\t']);
    let below = match rest.strip_prefix('\n') {
        Some(below) => below,
        None if rest.is_empty() => "",
        None => return None,
    };
    let line = below.split('\n').next().unwrap_or("");
    (!template.output || line.trim().is_empty()).then_some(end)
}

/// Whether a block starts here that ends the text or list above it.
pub(super) fn starts_block(src: &str, syntax: TemplateSyntax) -> bool {
    let line = src.trim_start_matches(' ');
    line.starts_with('{')
        && template(line, syntax).is_some_and(|template| !template.output)
        && block_length(src, syntax).is_some()
}

/// Whether `source`, which a raw node holds, is a template.
pub(crate) fn is_template(source: &str) -> bool {
    let source = source.trim_start();
    ["{{", "{%", "{#"]
        .iter()
        .any(|open| source.starts_with(open))
}

fn tag_length(src: &str, syntax: TemplateSyntax) -> Option<usize> {
    let name = js_re!(r"^\{%[-+~]?\s*(#|\w+)")
        .captures(src)?
        .get(1)?
        .as_str();
    let length = closed_by(src, 2, "%}", name == "liquid")?;
    if !syntax.verbatim.contains(&name) {
        return Some(length);
    }
    let end = closing_tag(&src[length..], |tag| {
        let tag = tag.strip_prefix("{%")?;
        let tag = tag.trim_start_matches(['-', '+', '~']).trim_start();
        let tag = tag.strip_prefix("end")?.strip_prefix(name)?;
        let end = tag.find("%}")?;
        let empty = tag[..end]
            .trim_end_matches(['-', '+', '~'])
            .trim()
            .is_empty();
        empty.then_some(tag.len() - end - 2)
    });
    Some(length + end.unwrap_or(0))
}

fn shortcode_length(src: &str, syntax: TemplateSyntax) -> Option<usize> {
    let close = if src.starts_with("{{<") { ">}}" } else { "%}}" };
    let length = closed_by(src, 3, close, false)?;
    let name = js_re!(r"^..[<%]\s*([\w./-]+)")
        .captures(src)
        .and_then(|found| found.get(1))
        .map_or("", |name| name.as_str());
    let closed = src[..length - 3].trim_end().ends_with('/');
    if closed || !syntax.verbatim.contains(&name) {
        return Some(length);
    }
    let end = closing_tag(&src[length..], |tag| {
        let tag = tag.strip_prefix(&src[..3])?.trim_start();
        let tag = tag.strip_prefix('/')?.trim_start().strip_prefix(name)?;
        let tag = tag.trim_start().strip_prefix(close)?;
        Some(tag.len())
    });
    Some(length + end.unwrap_or(0))
}

/// Where the tag that closes a verbatim one ends. `left` says how much of the
/// source is left after it, if it is one.
fn closing_tag(src: &str, left: impl Fn(&str) -> Option<usize>) -> Option<usize> {
    src.match_indices('{')
        .find_map(|(at, _)| left(&src[at..]))
        .map(|left| src.len() - left)
}

/// A tag on its own that begins or ends verbatim content.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum VerbatimTag<'a> {
    Opens(&'a str),
    Closes(&'a str),
}

pub(crate) fn verbatim_tag(source: &str, syntax: TemplateSyntax) -> Option<VerbatimTag<'_>> {
    let source = source.trim();
    let own = match source.get(..3)? {
        "{{<" if syntax.shortcodes => closed_by(source, 3, ">}}", false)?,
        "{{%" if syntax.shortcodes => closed_by(source, 3, "%}}", false)?,
        tag if tag.starts_with("{%") && syntax.tags => closed_by(source, 2, "%}", false)?,
        _ => return None,
    };
    let pattern = js_re!(r"^(?:\{%[-+~]?\s*(end)?|\{\{[<%]\s*(/)?\s*)([\w./-]+)");
    let found = pattern.captures(source).filter(|_| own == source.len())?;
    let name = found.get(3)?.as_str();
    if !syntax.verbatim.contains(&name) || source.ends_with("/>}}") {
        return None;
    }
    match found.get(1).or(found.get(2)) {
        Some(_) => Some(VerbatimTag::Closes(name)),
        None => Some(VerbatimTag::Opens(name)),
    }
}

fn comment_length(src: &str) -> Option<usize> {
    let inner = &src[2..];
    if !inner.starts_with(|ch: char| ch.is_whitespace() || ch == '-') {
        // `{#id}` is a heading's.
        let end = inner.find('}')?;
        return (end > 1 && inner[..end].ends_with('#')).then_some(end + 3);
    }
    Some(inner.find("#}")? + 4)
}

fn output_length(src: &str) -> Option<usize> {
    for (open, close) in [("{{/*", "*/}}"), ("{{!--", "--}}")] {
        if src.starts_with(open) {
            return Some(src.find(close)? + close.len());
        }
    }
    let (open, close) = match src.starts_with("{{{") {
        true => (3, "}}}"),
        false => (2, "}}"),
    };
    let length = closed_by(src, open, close, false)?;
    let inner = &src[open..length - close.len()];
    (!inner.trim().is_empty()).then_some(length)
}

/// The length of `src` up to the `close` that ends it. One in a string doesn't,
/// and neither does the `}}` of a nested `{ … }`. An apostrophe or brace that
/// isn't closed is only text.
fn closed_by(src: &str, open: usize, close: &str, blank_lines: bool) -> Option<usize> {
    code_closed_by(src, open, close, blank_lines).or_else(|| {
        let length = open + src[open..].find(close)? + close.len();
        let blank = js_re!(r"\n[ \t]*\n").is_match(&src[..length]);
        (blank_lines || !blank).then_some(length)
    })
}

fn code_closed_by(src: &str, open: usize, close: &str, blank_lines: bool) -> Option<usize> {
    let string = js_re!(r#"^(?:"(?:[^"\\]|\\[\s\S])*"|'(?:[^'\\]|\\[\s\S])*'|`[^`]*`)"#);
    let mut depth = 0usize;
    let mut at = open;
    while let Some(ch) = src[at..].chars().next() {
        let rest = &src[at..];
        if depth == 0 && rest.starts_with(close) {
            return Some(at + close.len());
        }
        match ch {
            '"' | '\'' | '`' => {
                at += string.find(rest)?.end();
                continue;
            }
            '\n' if !blank_lines && rest[1..].trim_start_matches([' ', '\t']).starts_with('\n') => {
                return None;
            }
            '{' => depth += 1,
            '}' => depth = depth.checked_sub(1)?,
            _ => {}
        }
        at += ch.len_utf8();
    }
    None
}

/// `text` with a character in the place of each template outside of code, or
/// `None` if it has none.
pub(super) fn mask(text: &str, syntax: TemplateSyntax, sources: &mut Sources) -> Option<String> {
    if syntax.is_none() || !text.contains('{') {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    let mut found = false;
    let special = |ch| matches!(ch, '\\' | '`' | '{') || is_stand_in(ch);
    while let Some(next) = text[at..].find(special).map(|next| at + next) {
        out.push_str(&text[at..next]);
        let rest = &text[next..];
        let template = template_length(rest, syntax);
        if let Some(stand_in) = template.and_then(|length| sources.stand_in(&rest[..length])) {
            out.push(stand_in);
            found = true;
            at = next + template.unwrap_or(0);
            continue;
        }
        let width = |ch: Option<char>| ch.map_or(0, char::len_utf8);
        let mut chars = rest.chars();
        let length = match chars.next() {
            Some('\\') => 1 + width(chars.next()),
            Some('`') => code_length(rest),
            Some('{') => brace_count(rest),
            ch => width(ch),
        };
        match rest.chars().next().filter(|ch| is_stand_in(*ch)) {
            Some(_) => out.extend(sources.stand_in(&rest[..length])),
            None => out.push_str(&rest[..length]),
        }
        at = next + length;
    }
    out.push_str(&text[at..]);
    found.then_some(out)
}

/// The length of the code `src` starts with, or of its backticks if they don't
/// close.
fn code_length(src: &str) -> usize {
    let open = src.len() - src.trim_start_matches('`').len();
    js_re!("`+")
        .find_iter(&src[open..])
        .find(|end| end.len() == open)
        .map_or(open, |end| open + end.end())
}

/// Puts the templates back into what was lexed without them.
pub(super) fn unmask(tokens: &mut Vec<Token>, sources: &Sources) {
    let mut out = Vec::with_capacity(tokens.len());
    for mut token in tokens.drain(..) {
        if token.kind == "text" && token.tokens.is_none() {
            let text = token.text.take().unwrap_or_default();
            for (part, is_source) in sources.split(&text) {
                let kind = match is_source && is_template(part) {
                    true => "template",
                    false => "text",
                };
                out.push(Token {
                    text: Some(part.to_string()),
                    escaped: token.escaped,
                    ..Token::new(kind, part)
                });
            }
            continue;
        }
        token.raw = sources.unmask(token.raw);
        for text in [&mut token.text, &mut token.href, &mut token.title] {
            *text = text.take().map(|text| sources.unmask(text));
        }
        if let Some(tokens) = &mut token.tokens {
            unmask(tokens, sources);
        }
        out.push(token);
    }
    *tokens = out;
}

pub(super) struct TemplateBlock(pub TemplateSyntax);

impl TokenizerExtension for TemplateBlock {
    fn name(&self) -> &str {
        "templateBlock"
    }
    fn level(&self) -> Level {
        Level::Block
    }
    fn start(&self, src: &str) -> Option<usize> {
        src.match_indices('\n')
            .map(|(at, _)| at + 1)
            .find(|&at| starts_block(&src[at..], self.0))
    }
    fn tokenize(&self, src: &str, _lexer: &mut Lexer) -> Option<Token> {
        Some(Token {
            tokens: Some(Vec::new()),
            ..Token::new("templateBlock", &src[..block_length(src, self.0)?])
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(src: &str) -> Option<&str> {
        template_length(src, TemplateSyntax::ANY).map(|length| &src[..length])
    }

    #[test]
    fn ends_at_its_own_delimiter() {
        assert_eq!(found("{{ a }} b }}"), Some("{{ a }}"));
        assert_eq!(found("{{ \"}}\" }}"), Some("{{ \"}}\" }}"));
        assert_eq!(found("{{ {a: {b: 1}} }} c"), Some("{{ {a: {b: 1}} }}"));
        assert_eq!(found("{{ don't }} c"), Some("{{ don't }}"));
        assert_eq!(found("{{{ a }}} b"), Some("{{{ a }}}"));
        assert_eq!(found("{{< a \">}}\" >}} b"), Some("{{< a \">}}\" >}}"));
        assert_eq!(found("{{/* }} */}} b"), Some("{{/* }} */}}"));
        assert_eq!(found("{% a \"%}\" %} b"), Some("{% a \"%}\" %}"));
        assert_eq!(found("{# {{ a }} #} b"), Some("{# {{ a }} #}"));
        assert_eq!(found("{#a#} b"), Some("{#a#}"));
    }

    #[test]
    fn takes_verbatim_content() {
        let raw = "{%- raw -%}\n\n{{ a }} {% endif %}\n{%- endraw -%}";
        assert_eq!(found(&format!("{raw} b")), Some(raw));
        let code = "{{< highlight go >}}\na\n\nb\n{{< /highlight >}}";
        assert_eq!(found(&format!("{code}\nb")), Some(code));
        assert_eq!(found("{% raw %} a"), Some("{% raw %}"));
        assert_eq!(
            found("{{< code a />}} b {{< /code >}}"),
            Some("{{< code a />}}")
        );
        assert_eq!(found("{% rawer %} b {% endraw %}"), Some("{% rawer %}"));
    }

    #[test]
    fn knows_the_tags_around_verbatim_content() {
        let tag = |source| verbatim_tag(source, TemplateSyntax::ANY);
        assert_eq!(tag("{%- raw -%}"), Some(VerbatimTag::Opens("raw")));
        assert_eq!(tag("{% endraw %}"), Some(VerbatimTag::Closes("raw")));
        assert_eq!(
            tag("{{< highlight go >}}"),
            Some(VerbatimTag::Opens("highlight"))
        );
        assert_eq!(
            tag("{{< /highlight >}}"),
            Some(VerbatimTag::Closes("highlight"))
        );
        for source in [
            "{% raw %}a{% endraw %}",
            "{% if raw %}",
            "{% endif %}",
            "{{ raw }}",
        ] {
            assert_eq!(tag(source), None, "{source}");
        }
    }

    #[test]
    fn leaves_other_braces() {
        for text in [
            "{{",
            "{{}}",
            "{{ a",
            "{a}",
            "{#a}",
            "{##}",
            "{#a} b #}",
            "{% %}",
            "{{ a\n\nb }}",
            "a",
        ] {
            assert_eq!(found(text), None, "{text}");
        }
        assert_eq!(template_length("{{ a }}", TemplateSyntax::NONE), None);
    }
}
