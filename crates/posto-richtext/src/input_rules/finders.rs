//! The patterns each extension's input rules look for at the end of the text
//! before the caret. TipTap writes most of them as JavaScript regexes with
//! lookaheads; the `regex` crate has none, so the anchored ones are matched by
//! hand here. Each matcher returns what the regex's `exec` would, including
//! capture groups, with byte offsets in place of UTF-16 ones.

use super::rule::RuleMatch;
use crate::markdown::templates::find_templates;
use posto_core::TemplateSyntax;
use regex::Regex;
use std::sync::OnceLock;

/// JavaScript's `\s`: Unicode spaces, line terminators and the BOM. Rust's
/// `char::is_whitespace` differs (it has U+0085 and lacks U+FEFF).
pub fn js_is_space(c: char) -> bool {
    matches!(
        c,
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

/// The single whitespace character `text` consists of, if that is all it is.
fn is_one_space(text: &str) -> bool {
    let mut chars = text.chars();
    matches!((chars.next(), chars.next()), (Some(c), None) if js_is_space(c))
}

/// Splits off a trailing single whitespace character: `^(…)\s$`.
fn strip_trailing_space(text: &str) -> Option<&str> {
    let last = text.chars().next_back()?;
    js_is_space(last).then(|| &text[..text.len() - last.len_utf8()])
}

/// Heading `^(#{1,level})\s$`.
pub fn heading(text: &str, level: usize) -> Option<RuleMatch> {
    let hashes = strip_trailing_space(text)?;
    let count = hashes.len();
    if count == 0 || count > level || hashes.bytes().any(|b| b != b'#') {
        return None;
    }
    Some(RuleMatch::groups(text, vec![Some(hashes.to_string())]))
}

/// Blockquote `^\s*>\s$`.
pub fn blockquote(text: &str) -> Option<RuleMatch> {
    let body = strip_trailing_space(text)?;
    let lead = body.strip_suffix('>')?;
    lead.chars()
        .all(js_is_space)
        .then(|| RuleMatch::groups(text, Vec::new()))
}

/// Bullet list `^\s*([-+*])\s$`.
pub fn bullet_list(text: &str) -> Option<RuleMatch> {
    let body = strip_trailing_space(text)?;
    let marker = body.chars().next_back()?;
    if !matches!(marker, '-' | '+' | '*') {
        return None;
    }
    let lead = &body[..body.len() - 1];
    lead.chars()
        .all(js_is_space)
        .then(|| RuleMatch::groups(text, vec![Some(marker.to_string())]))
}

/// Ordered list `^(\d+)\.\s$`; `\d` is ASCII only in JavaScript.
pub fn ordered_list(text: &str) -> Option<RuleMatch> {
    let body = strip_trailing_space(text)?;
    let digits = body.strip_suffix('.')?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(RuleMatch::groups(text, vec![Some(digits.to_string())]))
}

/// Code fences `^```([a-z]+)?[\s\n]$` and the same with `~~~`.
pub fn code_fence(text: &str, fence: &str) -> Option<RuleMatch> {
    let body = strip_trailing_space(text)?;
    let language = body.strip_prefix(fence)?;
    if !language.bytes().all(|b| b.is_ascii_lowercase()) {
        return None;
    }
    let group = (!language.is_empty()).then(|| language.to_string());
    Some(RuleMatch::groups(text, vec![group]))
}

/// Horizontal rule `^(?:---|—-|___\s|\*\*\*\s)$`.
pub fn horizontal_rule(text: &str) -> Option<RuleMatch> {
    let matched = match text {
        "---" | "\u{2014}-" => true,
        _ => ["___", "***"]
            .iter()
            .any(|prefix| text.strip_prefix(prefix).is_some_and(is_one_space)),
    };
    matched.then(|| RuleMatch::groups(text, Vec::new()))
}

/// The emphasis rules, all of the shape
/// `(?:^|\s)(D(?!\s+D)((?:[^c]+))D(?!\s+D))$` for a delimiter `D` made of
/// the character `c` (`**`, `__`, `*`, `_`, `~~`). Group 1 is the delimited
/// text, group 2 its content.
///
/// Because the content cannot contain `c`, the only candidate is the run
/// after the last `c` before the closing delimiter, so no search is needed.
/// The lookahead after the opening delimiter rejects content that is only
/// whitespace (the closing delimiter is the first `c` after it); the one
/// after the closing delimiter always passes at the end of the text.
pub fn delimited(text: &str, delimiter: &str) -> Option<RuleMatch> {
    let c = delimiter.chars().next()?;
    let inner = text.strip_suffix(delimiter)?;
    let content_start = inner.rfind(c).map_or(0, |index| index + c.len_utf8());
    let content = &inner[content_start..];
    if content.is_empty() || content.chars().all(js_is_space) {
        return None;
    }
    let open = inner[..content_start].strip_suffix(delimiter)?;
    let open_start = open.len();
    // `(?:^|\s)`: the opening delimiter starts the text or follows a space,
    // and that space belongs to the match.
    let match_start = if open_start == 0 {
        0
    } else {
        let before = open.chars().next_back()?;
        if !js_is_space(before) {
            return None;
        }
        open_start - before.len_utf8()
    };
    Some(RuleMatch::groups(
        &text[match_start..],
        vec![
            Some(text[open_start..].to_string()),
            Some(content.to_string()),
        ],
    ))
}

/// Inline code's function finder: `` /`([^`]+)`(?!`)$/ `` whose opening
/// backtick does not follow another backtick. TipTap returns the content as
/// `replaceWith`, so the match is `[text, content]`.
pub fn inline_code(text: &str) -> Option<RuleMatch> {
    let inner = text.strip_suffix('`')?;
    let open = inner.rfind('`')?;
    let content = &inner[open + 1..];
    if content.is_empty() || inner[..open].ends_with('`') {
        return None;
    }
    Some(RuleMatch::groups(
        &text[open..],
        vec![Some(content.to_string())],
    ))
}

/// JavaScript's `\s` as a regex class body, and `.` (anything but a line
/// terminator), so the image regex keeps JavaScript's meaning.
const JS_SPACE: &str = r"\t\n\x0B\x0C\r \x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}";

fn image_regex() -> Option<&'static Regex> {
    static REGEX: OnceLock<Option<Regex>> = OnceLock::new();
    REGEX
        .get_or_init(|| {
            // TipTap's `/(?:^|\s)(!\[(.+|:?)]\((\S+)(?:(?:\s+)["'](\S+)["'])?\))$/`.
            // It has no lookaround, and the regex crate's leftmost-first
            // matching gives the same captures as a backtracking engine.
            let space = format!("[{JS_SPACE}]");
            let non_space = format!("[^{JS_SPACE}]");
            let dot = r"[^\n\r\x{2028}\x{2029}]";
            let pattern = format!(
                r#"(?:^|{space})(!\[({dot}+|:?)\]\(({non_space}+)(?:(?:{space}+)["']({non_space}+)["'])?\))$"#
            );
            Regex::new(&pattern).ok()
        })
        .as_ref()
}

/// The image node's rule: `![alt](src "title")` typed up to its `)`.
pub fn image(text: &str) -> Option<RuleMatch> {
    let captures = image_regex()?.captures(text)?;
    let full = captures.get(0)?.as_str();
    let groups = (1..captures.len())
        .map(|index| captures.get(index).map(|m| m.as_str().to_string()))
        .collect();
    Some(RuleMatch::groups(full, groups))
}

/// `htmlInputMatch` from HtmlNodes.tsx: a complete HTML element ending the
/// text, typed into a paragraph (`block` false) or making up the whole
/// textblock (`block` true). In MDX, capitalized elements are components and
/// never match.
pub fn html(text: &str, block: bool, mdx: bool) -> Option<RuleMatch> {
    let mut index = text.find('<');
    while let Some(at) = index {
        let source = &text[at..];
        if let Some(element) = posto_core::mdx::scan_html_element(source) {
            if element.raw.len() == source.len() {
                if mdx && element.name.starts_with(|c: char| c.is_ascii_uppercase()) {
                    return None;
                }
                if block != (at == 0) {
                    return None;
                }
                let mut matched = RuleMatch::groups(source, Vec::new());
                matched.data_source = Some(source.to_string());
                return Some(matched);
            }
        }
        // A valid-looking opening tag before the candidate is still
        // incomplete: a finished child must not collapse while one of its
        // ancestors is open.
        if opens_tag(source) {
            return None;
        }
        index = text[at + 1..].find('<').map(|next| at + 1 + next);
    }
    None
}

/// A template tag that the text ends with.
pub fn template(text: &str, syntax: TemplateSyntax) -> Option<RuleMatch> {
    let last = find_templates(text, syntax).pop()?;
    let found = &text[last.clone()];
    // Other nodes are only a placeholder here.
    let whole = last.end == text.len() && !found.contains("%leaf%");
    whole.then(|| RuleMatch::groups(found, Vec::new()))
}

/// `/^<[A-Za-z_:][A-Za-z0-9_.:-]*(?=[\s/>])/`.
fn opens_tag(source: &str) -> bool {
    let mut chars = source.chars();
    if chars.next() != Some('<') {
        return false;
    }
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' || c == ':' => {}
        _ => return false,
    }
    for c in chars {
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '-') {
            continue;
        }
        return js_is_space(c) || c == '/' || c == '>';
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn groups(m: Option<RuleMatch>) -> Option<Vec<Option<String>>> {
        m.map(|m| m.groups)
    }

    fn s(text: &str) -> Option<String> {
        Some(text.to_string())
    }

    #[test]
    fn headings_need_hashes_then_one_space() {
        assert_eq!(groups(heading("## ", 2)), Some(vec![s("## "), s("##")]));
        assert_eq!(groups(heading("## ", 1)), None);
        assert_eq!(groups(heading("#\n", 1)), Some(vec![s("#\n"), s("#")]));
        assert_eq!(groups(heading("####### ", 6)), None);
        assert_eq!(groups(heading("a# ", 6)), None);
        assert_eq!(groups(heading("# x", 6)), None);
    }

    #[test]
    fn block_markers() {
        assert!(blockquote("> ").is_some());
        assert!(blockquote("  >\u{a0}").is_some());
        assert!(blockquote("a> ").is_none());
        assert_eq!(groups(bullet_list(" * ")), Some(vec![s(" * "), s("*")]));
        assert!(bullet_list("-- ").is_none());
        assert_eq!(groups(ordered_list("12. ")), Some(vec![s("12. "), s("12")]));
        assert!(ordered_list(". ").is_none());
        assert!(ordered_list("١. ").is_none());
    }

    #[test]
    fn code_fences() {
        assert_eq!(
            groups(code_fence("```js ", "```")),
            Some(vec![s("```js "), s("js")])
        );
        assert_eq!(
            groups(code_fence("``` ", "```")),
            Some(vec![s("``` "), None])
        );
        assert_eq!(
            groups(code_fence("~~~\n", "~~~")),
            Some(vec![s("~~~\n"), None])
        );
        assert!(code_fence("```Js ", "```").is_none());
        assert!(code_fence("```", "```").is_none());
    }

    #[test]
    fn horizontal_rules() {
        assert!(horizontal_rule("---").is_some());
        assert!(horizontal_rule("\u{2014}-").is_some());
        assert!(horizontal_rule("___ ").is_some());
        assert!(horizontal_rule("*** ").is_some());
        assert!(horizontal_rule("***").is_none());
        assert!(horizontal_rule("----").is_none());
    }

    #[test]
    fn emphasis_matches_like_the_regexes() {
        assert_eq!(
            groups(delimited("**bold**", "**")),
            Some(vec![s("**bold**"), s("**bold**"), s("bold")])
        );
        assert_eq!(
            groups(delimited("a **b c**", "**")),
            Some(vec![s(" **b c**"), s("**b c**"), s("b c")])
        );
        assert!(delimited("a**b**", "**").is_none());
        assert!(delimited("**  **", "**").is_none());
        assert!(delimited("****", "**").is_none());
        // Italic waits while the text is still a bold opener.
        assert!(delimited("**it*", "*").is_none());
        assert_eq!(
            groups(delimited("*it*", "*")),
            Some(vec![s("*it*"), s("*it*"), s("it")])
        );
        assert_eq!(
            groups(delimited("x\u{3000}~~👍 ok~~", "~~")),
            Some(vec![s("\u{3000}~~👍 ok~~"), s("~~👍 ok~~"), s("👍 ok")])
        );
    }

    #[test]
    fn inline_code_skips_double_backticks() {
        assert_eq!(
            groups(inline_code("a `code`")),
            Some(vec![s("`code`"), s("code")])
        );
        assert!(inline_code("``code`").is_none());
        assert!(inline_code("``").is_none());
        assert!(inline_code("code`").is_none());
    }

    #[test]
    fn image_captures_alt_src_and_title() {
        let m = groups(image(r#"see ![a b](/x.png "t")"#));
        assert_eq!(
            m,
            Some(vec![
                s(r#" ![a b](/x.png "t")"#),
                s(r#"![a b](/x.png "t")"#),
                s("a b"),
                s("/x.png"),
                s("t"),
            ])
        );
        assert_eq!(
            groups(image("![](/x.png)")),
            Some(vec![
                s("![](/x.png)"),
                s("![](/x.png)"),
                s(""),
                s("/x.png"),
                None
            ])
        );
        assert!(image("a![x](/y)").is_none());
    }

    #[test]
    fn html_needs_a_complete_element() {
        let m = html("press <kbd>x</kbd>", false, false).map(|m| m.data_source);
        assert_eq!(m, Some(s("<kbd>x</kbd>")));
        assert!(html("<kbd>x</kbd>", false, false).is_none());
        assert!(html("<kbd>x</kbd>", true, false).is_some());
        assert!(html("a <Card>x</Card>", false, true).is_none());
        assert!(html("<div><b>x</b>", true, false).is_none());
        assert!(html("<div", true, false).is_none());
    }
}
