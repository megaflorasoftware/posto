//! marked's grammar (`rules.ts`) for its default options: GFM, not pedantic,
//! no `breaks`.
//!
//! The block and inline sources are marked 17.0.6's final regex sources,
//! copied from `Lexer.rules` after its `edit()` substitutions ran, so they
//! carry every quirk of that string surgery. `scripts/golden/marked.mjs`
//! dumps them again and the golden test checks they still match.

use std::sync::LazyLock;

use super::jsregex::JsRegex;

/// marked's `block.gfm.blockquote` (flags "").
pub(super) const BLOCK_BLOCKQUOTE: &str = r#"^( {0,3}> ?(([^\n]+(?:\n(?! {0,3}((?:-[\t ]*){3,}|(?:_[ \t]*){3,}|(?:\*[ \t]*){3,})(?:\n+|$)| {0,3}#{1,6}(?:\s|$)| {0,3}>| {0,3}(?:`{3,}(?=[^`\n]*\n)|~{3,})[^\n]*\n| {0,3}(?:[*+-]|1[.)])[ \t]|<\/?(?:address|article|aside|base|basefont|blockquote|body|caption|center|col|colgroup|dd|details|dialog|dir|div|dl|dt|fieldset|figcaption|figure|footer|form|frame|frameset|h[1-6]|head|header|hr|html|iframe|legend|li|link|main|menu|menuitem|meta|nav|noframes|ol|optgroup|option|p|param|search|section|summary|table|tbody|td|tfoot|th|thead|title|tr|track|ul)(?: +|\n|\/?>)|<(?:script|pre|style|textarea|!--)| +\n)[^\n]+)*)|[^\n]*)(?:\n|$))+"#;
/// marked's `block.gfm.code` (flags "").
pub(super) const BLOCK_CODE: &str = r#"^((?: {4}| {0,3}\t)[^\n]+(?:\n(?:[ \t]*(?:\n|$))*)?)+"#;
/// marked's `block.gfm.def` (flags "").
pub(super) const BLOCK_DEF: &str = r#"^ {0,3}\[((?!\s*\])(?:\\[\s\S]|[^\[\]\\])+)\]: *(?:\n[ \t]*)?([^<\s][^\s]*|<.*?>)(?:(?: +(?:\n[ \t]*)?| *\n[ \t]*)((?:"(?:\\"?|[^"\\])*"|'[^'\n]*(?:\n[^'\n]+)*\n?'|\([^()]*\))))? *(?:\n+|$)"#;
/// marked's `block.gfm.fences` (flags "").
pub(super) const BLOCK_FENCES: &str = r#"^ {0,3}(`{3,}(?=[^`\n]*(?:\n|$))|~{3,})([^\n]*)(?:\n|$)(?:|([\s\S]*?)(?:\n|$))(?: {0,3}\1[~`]* *(?=\n|$)|$)"#;
/// marked's `block.gfm.heading` (flags "").
pub(super) const BLOCK_HEADING: &str = r#"^ {0,3}(#{1,6})(?=\s|$)(.*)(?:\n+|$)"#;
/// marked's `block.gfm.hr` (flags "").
pub(super) const BLOCK_HR: &str =
    r#"^ {0,3}((?:-[\t ]*){3,}|(?:_[ \t]*){3,}|(?:\*[ \t]*){3,})(?:\n+|$)"#;
/// marked's `block.gfm.html` (flags "i").
pub(super) const BLOCK_HTML: &str = r#"^ {0,3}(?:<(script|pre|style|textarea)[\s>][\s\S]*?(?:<\/\1>[^\n]*\n+|$)|<!--(?:-?>|[\s\S]*?(?:-->|$))[^\n]*(\n+|$)|<\?[\s\S]*?(?:\?>\n*|$)|<![A-Z][\s\S]*?(?:>\n*|$)|<!\[CDATA\[[\s\S]*?(?:\]\]>\n*|$)|<\/?(address|article|aside|base|basefont|blockquote|body|caption|center|col|colgroup|dd|details|dialog|dir|div|dl|dt|fieldset|figcaption|figure|footer|form|frame|frameset|h[1-6]|head|header|hr|html|iframe|legend|li|link|main|menu|menuitem|meta|nav|noframes|ol|optgroup|option|p|param|search|section|summary|table|tbody|td|tfoot|th|thead|title|tr|track|ul)(?: +|\n|\/?>)[\s\S]*?(?:(?:\n[ 	]*)+\n|$)|<(?!script|pre|style|textarea)([a-z][\w-]*)(?: +[a-zA-Z:_][\w.:-]*(?: *= *"[^"\n]*"| *= *'[^'\n]*'| *= *[^\s"'=<>`]+)?)*? *\/?>(?=[ \t]*(?:\n|$))[\s\S]*?(?:(?:\n[ 	]*)+\n|$)|<\/(?!script|pre|style|textarea)[a-z][\w-]*\s*>(?=[ \t]*(?:\n|$))[\s\S]*?(?:(?:\n[ 	]*)+\n|$))"#;
/// marked's `block.gfm.lheading` (flags "").
pub(super) const BLOCK_LHEADING: &str = r#"^(?! {0,3}(?:[*+-]|\d{1,9}[.)]) |(?: {4}| {0,3}\t)| {0,3}(?:`{3,}|~{3,})| {0,3}>| {0,3}#{1,6}| {0,3}<[^\n>]+>\n| {0,3}\|?(?:[:\- ]*\|)+[\:\- ]*\n)((?:.|\n(?!\s*?\n| {0,3}(?:[*+-]|\d{1,9}[.)]) |(?: {4}| {0,3}\t)| {0,3}(?:`{3,}|~{3,})| {0,3}>| {0,3}#{1,6}| {0,3}<[^\n>]+>\n| {0,3}\|?(?:[:\- ]*\|)+[\:\- ]*\n))+?)\n {0,3}(=+|-+) *(?:\n+|$)"#;
/// marked's `block.gfm.list` (flags "").
pub(super) const BLOCK_LIST: &str = r#"^( {0,3}(?:[*+-]|\d{1,9}[.)]))([ \t][^\n]+?)?(?:\n|$)"#;
/// marked's `block.gfm.newline` (flags "").
pub(super) const BLOCK_NEWLINE: &str = r#"^(?:[ \t]*(?:\n|$))+"#;
/// marked's `block.gfm.paragraph` (flags "").
pub(super) const BLOCK_PARAGRAPH: &str = r#"^([^\n]+(?:\n(?! {0,3}((?:-[\t ]*){3,}|(?:_[ \t]*){3,}|(?:\*[ \t]*){3,})(?:\n+|$)| {0,3}#{1,6}(?:\s|$)| {0,3}>| {0,3}(?:`{3,}(?=[^`\n]*\n)|~{3,})[^\n]*\n| {0,3}(?:[*+-]|1[.)])[ \t]|<\/?(?:address|article|aside|base|basefont|blockquote|body|caption|center|col|colgroup|dd|details|dialog|dir|div|dl|dt|fieldset|figcaption|figure|footer|form|frame|frameset|h[1-6]|head|header|hr|html|iframe|legend|li|link|main|menu|menuitem|meta|nav|noframes|ol|optgroup|option|p|param|search|section|summary|table|tbody|td|tfoot|th|thead|title|tr|track|ul)(?: +|\n|\/?>)|<(?:script|pre|style|textarea|!--)| *([^\n ].*)\n {0,3}((?:\| *)?:?-+:? *(?:\| *:?-+:? *)*(?:\| *)?)(?:\n((?:(?! *\n| {0,3}((?:-[\t ]*){3,}|(?:_[ \t]*){3,}|(?:\*[ \t]*){3,})(?:\n+|$)| {0,3}#{1,6}(?:\s|$)| {0,3}>|(?: {4}| {0,3}	)[^\n]| {0,3}(?:`{3,}(?=[^`\n]*\n)|~{3,})[^\n]*\n| {0,3}(?:[*+-]|1[.)])[ \t]|<\/?(?:address|article|aside|base|basefont|blockquote|body|caption|center|col|colgroup|dd|details|dialog|dir|div|dl|dt|fieldset|figcaption|figure|footer|form|frame|frameset|h[1-6]|head|header|hr|html|iframe|legend|li|link|main|menu|menuitem|meta|nav|noframes|ol|optgroup|option|p|param|search|section|summary|table|tbody|td|tfoot|th|thead|title|tr|track|ul)(?: +|\n|\/?>)|<(?:script|pre|style|textarea|!--)).*(?:\n|$))*)\n*|$)| +\n)[^\n]+)*)"#;
/// marked's `block.gfm.table` (flags "").
pub(super) const BLOCK_TABLE: &str = r#"^ *([^\n ].*)\n {0,3}((?:\| *)?:?-+:? *(?:\| *:?-+:? *)*(?:\| *)?)(?:\n((?:(?! *\n| {0,3}((?:-[\t ]*){3,}|(?:_[ \t]*){3,}|(?:\*[ \t]*){3,})(?:\n+|$)| {0,3}#{1,6}(?:\s|$)| {0,3}>|(?: {4}| {0,3}	)[^\n]| {0,3}(?:`{3,}(?=[^`\n]*\n)|~{3,})[^\n]*\n| {0,3}(?:[*+-]|1[.)])[ \t]|<\/?(?:address|article|aside|base|basefont|blockquote|body|caption|center|col|colgroup|dd|details|dialog|dir|div|dl|dt|fieldset|figcaption|figure|footer|form|frame|frameset|h[1-6]|head|header|hr|html|iframe|legend|li|link|main|menu|menuitem|meta|nav|noframes|ol|optgroup|option|p|param|search|section|summary|table|tbody|td|tfoot|th|thead|title|tr|track|ul)(?: +|\n|\/?>)|<(?:script|pre|style|textarea|!--)).*(?:\n|$))*)\n*|$)"#;
/// marked's `block.gfm.text` (flags "").
pub(super) const BLOCK_TEXT: &str = r#"^[^\n]+"#;
/// marked's `inline.gfm._backpedal` (flags "").
pub(super) const INLINE_BACKPEDAL: &str =
    r#"(?:[^?!.,:;*_'"~()&]+|\([^)]*\)|&(?![a-zA-Z0-9]+;$)|[?!.,:;*_'"~)]+(?!$))+"#;
/// marked's `inline.gfm.anyPunctuation` (flags "gu").
pub(super) const INLINE_ANY_PUNCTUATION: &str = r#"\\([\p{P}\p{S}])"#;
/// marked's `inline.gfm.autolink` (flags "").
pub(super) const INLINE_AUTOLINK: &str = r#"^<([a-zA-Z][a-zA-Z0-9+.-]{1,31}:[^\s\x00-\x1f<>]*|[a-zA-Z0-9.!#$%&'*+/=?_`{|}~-]+(@)[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?(?:\.[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?)+(?![-_]))>"#;
/// marked's `inline.gfm.blockSkip` (flags "g").
pub(super) const INLINE_BLOCK_SKIP: &str = r#"\[(?:[^\[\]`]|(?<a>`+)[^`]+\k<a>(?!`))*?\]\((?:\\[\s\S]|[^\\\(\)]|\((?:\\[\s\S]|[^\\\(\)])*\))*\)|(?<!`)()(?<b>`+)[^`]+\k<b>(?!`)|<(?! )[^<>]*?>"#;
/// marked's `inline.gfm.br` (flags "").
pub(super) const INLINE_BR: &str = r#"^( {2,}|\\)\n(?!\s*$)"#;
/// marked's `inline.gfm.code` (flags "").
pub(super) const INLINE_CODE: &str = r#"^(`+)([^`]|[^`][\s\S]*?[^`])\1(?!`)"#;
/// marked's `inline.gfm.del` (flags "").
pub(super) const INLINE_DEL: &str =
    r#"^(~~?)(?=[^\s~])((?:\\[\s\S]|[^\\])*?(?:\\[\s\S]|[^\s~\\]))\1(?=[^~]|$)"#;
/// marked's `inline.gfm.delLDelim` (flags "u").
pub(super) const INLINE_DEL_L_DELIM: &str = r#"^~~?(?:((?!~)[\p{P}\p{S}])|[^\s~])"#;
/// marked's `inline.gfm.delRDelim` (flags "gu").
pub(super) const INLINE_DEL_R_DELIM: &str = r#"^[^~]+(?=[^~])|(?!~)[\p{P}\p{S}](~~?)(?=[\s]|$)|[^\s\p{P}\p{S}](~~?)(?!~)(?=[\s\p{P}\p{S}]|$)|(?!~)[\s\p{P}\p{S}](~~?)(?=[^\s\p{P}\p{S}])|[\s](~~?)(?!~)(?=[\p{P}\p{S}])|(?!~)[\p{P}\p{S}](~~?)(?!~)(?=[\p{P}\p{S}])|[^\s\p{P}\p{S}](~~?)(?=[^\s\p{P}\p{S}])"#;
/// marked's `inline.gfm.emStrongLDelim` (flags "u").
pub(super) const INLINE_EM_STRONG_L_DELIM: &str =
    r#"^(?:\*+(?:((?!\*)(?!~)[\p{P}\p{S}])|([^\s*]))?)|^_+(?:((?!_)(?!~)[\p{P}\p{S}])|([^\s_]))?"#;
/// marked's `inline.gfm.emStrongRDelimAst` (flags "gu").
pub(super) const INLINE_EM_STRONG_R_DELIM_AST: &str = r#"^[^_*]*?__[^_*]*?\*[^_*]*?(?=__)|[^*]+(?=[^*])|(?!\*)(?!~)[\p{P}\p{S}](\*+)(?=[\s]|$)|(?:[^\s\p{P}\p{S}]|~)(\*+)(?!\*)(?=(?!~)[\s\p{P}\p{S}]|$)|(?!\*)(?!~)[\s\p{P}\p{S}](\*+)(?=(?:[^\s\p{P}\p{S}]|~))|[\s](\*+)(?!\*)(?=(?!~)[\p{P}\p{S}])|(?!\*)(?!~)[\p{P}\p{S}](\*+)(?!\*)(?=(?!~)[\p{P}\p{S}])|(?:[^\s\p{P}\p{S}]|~)(\*+)(?=(?:[^\s\p{P}\p{S}]|~))"#;
/// marked's `inline.gfm.emStrongRDelimUnd` (flags "gu").
pub(super) const INLINE_EM_STRONG_R_DELIM_UND: &str = r#"^[^_*]*?\*\*[^_*]*?_[^_*]*?(?=\*\*)|[^_]+(?=[^_])|(?!_)[\p{P}\p{S}](_+)(?=[\s]|$)|[^\s\p{P}\p{S}](_+)(?!_)(?=[\s\p{P}\p{S}]|$)|(?!_)[\s\p{P}\p{S}](_+)(?=[^\s\p{P}\p{S}])|[\s](_+)(?!_)(?=[\p{P}\p{S}])|(?!_)[\p{P}\p{S}](_+)(?!_)(?=[\p{P}\p{S}])"#;
/// marked's `inline.gfm.escape` (flags "").
pub(super) const INLINE_ESCAPE: &str = r##"^\\([!"#$%&'()*+,\-./:;<=>?@\[\]\\^_`{|}~])"##;
/// marked's `inline.gfm.link` (flags "").
pub(super) const INLINE_LINK: &str = r#"^!?\[((?:\[(?:\\[\s\S]|[^\[\]\\])*\]|\\[\s\S]|`+(?!`)[^`]*?`+(?!`)|``+(?=\])|[^\[\]\\`])*?)\]\(\s*(<(?:\\.|[^\n<>\\])+>|[^ \t\n\x00-\x1f]*)(?:(?:[ \t]+(?:\n[ \t]*)?|\n[ \t]*)("(?:\\"?|[^"\\])*"|'(?:\\'?|[^'\\])*'|\((?:\\\)?|[^)\\])*\)))?\s*\)"#;
/// marked's `inline.gfm.nolink` (flags "").
pub(super) const INLINE_NOLINK: &str = r#"^!?\[((?!\s*\])(?:\\[\s\S]|[^\[\]\\])+)\](?:\[\])?"#;
/// marked's `inline.gfm.punctuation` (flags "u").
pub(super) const INLINE_PUNCTUATION: &str = r#"^((?![*_])[\s\p{P}\p{S}])"#;
/// marked's `inline.gfm.reflink` (flags "").
pub(super) const INLINE_REFLINK: &str = r#"^!?\[((?:\[(?:\\[\s\S]|[^\[\]\\])*\]|\\[\s\S]|`+(?!`)[^`]*?`+(?!`)|``+(?=\])|[^\[\]\\`])*?)\]\[((?!\s*\])(?:\\[\s\S]|[^\[\]\\])+)\]"#;
/// marked's `inline.gfm.reflinkSearch` (flags "g").
pub(super) const INLINE_REFLINK_SEARCH: &str = r#"!?\[((?:\[(?:\\[\s\S]|[^\[\]\\])*\]|\\[\s\S]|`+(?!`)[^`]*?`+(?!`)|``+(?=\])|[^\[\]\\`])*?)\]\[((?!\s*\])(?:\\[\s\S]|[^\[\]\\])+)\]|!?\[((?!\s*\])(?:\\[\s\S]|[^\[\]\\])+)\](?:\[\])?(?!\()"#;
/// marked's `inline.gfm.tag` (flags "").
pub(super) const INLINE_TAG: &str = r#"^<!--(?:-?>|[\s\S]*?-->)|^<\/[a-zA-Z][\w:-]*\s*>|^<[a-zA-Z][\w-]*(?:\s+[a-zA-Z:_][\w.:-]*(?:\s*=\s*"[^"]*"|\s*=\s*'[^']*'|\s*=\s*[^\s"'=<>`]+)?)*?\s*\/?>|^<\?[\s\S]*?\?>|^<![a-zA-Z]+\s[\s\S]*?>|^<!\[CDATA\[[\s\S]*?\]\]>"#;
/// marked's `inline.gfm.text` (flags "").
pub(super) const INLINE_TEXT: &str = r#"^([`~]+|[^`~])(?:(?= {2,}\n)|(?=[a-zA-Z0-9.!#$%&'*+\/=?_`{\|}~-]+@)|[\s\S]*?(?:(?=[\\<!\[`*~_]|\b_|[hH][tT][tT][pP][sS]?|[fF][tT][pP]:\/\/|www\.|$)|[^ ](?= {2,}\n)|[^a-zA-Z0-9.!#$%&'*+\/=?_`{\|}~-](?=[a-zA-Z0-9.!#$%&'*+\/=?_`{\|}~-]+@)))"#;
/// marked's `inline.gfm.url` (flags "").
pub(super) const INLINE_URL: &str = r#"^((?:[hH][tT][tT][pP][sS]?|[fF][tT][pP]):\/\/|www\.)(?:[a-zA-Z0-9\-]+\.?)+[^\s<]*|^[A-Za-z0-9._+-]+(@)[a-zA-Z0-9-_]+(?:\.[a-zA-Z0-9-_]*[a-zA-Z0-9])+(?![-_])"#;

/// Every rule source with its marked name and flags, for the golden test.
pub(super) const SOURCES: &[(&str, &str, &str)] = &[
    ("block.blockquote", BLOCK_BLOCKQUOTE, ""),
    ("block.code", BLOCK_CODE, ""),
    ("block.def", BLOCK_DEF, ""),
    ("block.fences", BLOCK_FENCES, ""),
    ("block.heading", BLOCK_HEADING, ""),
    ("block.hr", BLOCK_HR, ""),
    ("block.html", BLOCK_HTML, "i"),
    ("block.lheading", BLOCK_LHEADING, ""),
    ("block.list", BLOCK_LIST, ""),
    ("block.newline", BLOCK_NEWLINE, ""),
    ("block.paragraph", BLOCK_PARAGRAPH, ""),
    ("block.table", BLOCK_TABLE, ""),
    ("block.text", BLOCK_TEXT, ""),
    ("inline._backpedal", INLINE_BACKPEDAL, ""),
    ("inline.anyPunctuation", INLINE_ANY_PUNCTUATION, "gu"),
    ("inline.autolink", INLINE_AUTOLINK, ""),
    ("inline.blockSkip", INLINE_BLOCK_SKIP, "g"),
    ("inline.br", INLINE_BR, ""),
    ("inline.code", INLINE_CODE, ""),
    ("inline.del", INLINE_DEL, ""),
    ("inline.delLDelim", INLINE_DEL_L_DELIM, "u"),
    ("inline.delRDelim", INLINE_DEL_R_DELIM, "gu"),
    ("inline.emStrongLDelim", INLINE_EM_STRONG_L_DELIM, "u"),
    (
        "inline.emStrongRDelimAst",
        INLINE_EM_STRONG_R_DELIM_AST,
        "gu",
    ),
    (
        "inline.emStrongRDelimUnd",
        INLINE_EM_STRONG_R_DELIM_UND,
        "gu",
    ),
    ("inline.escape", INLINE_ESCAPE, ""),
    ("inline.link", INLINE_LINK, ""),
    ("inline.nolink", INLINE_NOLINK, ""),
    ("inline.punctuation", INLINE_PUNCTUATION, "u"),
    ("inline.reflink", INLINE_REFLINK, ""),
    ("inline.reflinkSearch", INLINE_REFLINK_SEARCH, "g"),
    ("inline.tag", INLINE_TAG, ""),
    ("inline.text", INLINE_TEXT, ""),
    ("inline.url", INLINE_URL, ""),
];

/// The start of the html rule's first alternative. Its `<\/\1>` is a
/// case-insensitive backreference in JavaScript; fancy-regex would compare
/// case-sensitively (we fold case by expanding ASCII letters), so the
/// alternative is split per tag name instead. Only group 1 is read from this
/// rule, and the split keeps the tag name in groups 1 to 4.
const HTML_RAW_TAGS: &str = r"<(script|pre|style|textarea)[\s>][\s\S]*?(?:<\/\1>[^\n]*\n+|$)";

fn html_rule() -> String {
    let split = ["script", "pre", "style", "textarea"]
        .map(|tag| format!(r"({tag})[\s>][\s\S]*?(?:<\/{tag}>[^\n]*\n+|$)"))
        .join("|");
    BLOCK_HTML.replacen(HTML_RAW_TAGS, &format!("<(?:{split})"), 1)
}

pub(super) struct Block {
    pub blockquote: JsRegex,
    pub code: JsRegex,
    pub def: JsRegex,
    pub fences: JsRegex,
    pub heading: JsRegex,
    pub hr: JsRegex,
    pub html: JsRegex,
    pub lheading: JsRegex,
    pub list: JsRegex,
    pub newline: JsRegex,
    pub paragraph: JsRegex,
    pub table: JsRegex,
    pub text: JsRegex,
}

pub(super) struct Inline {
    pub backpedal: JsRegex,
    pub any_punctuation: JsRegex,
    pub autolink: JsRegex,
    pub block_skip: JsRegex,
    pub br: JsRegex,
    pub code: JsRegex,
    pub del_l_delim: JsRegex,
    pub del_r_delim: JsRegex,
    pub em_strong_l_delim: JsRegex,
    pub em_strong_r_delim_ast: JsRegex,
    pub em_strong_r_delim_und: JsRegex,
    pub escape: JsRegex,
    pub link: JsRegex,
    pub nolink: JsRegex,
    pub punctuation: JsRegex,
    pub reflink: JsRegex,
    pub reflink_search: JsRegex,
    pub tag: JsRegex,
    pub text: JsRegex,
    pub url: JsRegex,
}

/// marked's `other` rules that the lexer uses.
pub(super) struct Other {
    pub code_remove_indent: JsRegex,
    pub output_link_replace: JsRegex,
    pub indent_code_compensation: JsRegex,
    pub beginning_space: JsRegex,
    pub multiple_space_global: JsRegex,
    pub blank_line: JsRegex,
    pub double_blank_line: JsRegex,
    pub blockquote_start: JsRegex,
    pub blockquote_setext_replace: JsRegex,
    pub blockquote_setext_replace2: JsRegex,
    pub list_is_task: JsRegex,
    pub list_replace_task: JsRegex,
    pub list_task_checkbox: JsRegex,
    pub any_line: JsRegex,
    pub href_brackets: JsRegex,
    pub table_delimiter: JsRegex,
    pub table_align_chars: JsRegex,
    pub table_row_blank_line: JsRegex,
    pub table_align_right: JsRegex,
    pub table_align_center: JsRegex,
    pub table_align_left: JsRegex,
    pub start_a_tag: JsRegex,
    pub end_a_tag: JsRegex,
    pub start_pre_script_tag: JsRegex,
    pub end_pre_script_tag: JsRegex,
    pub unicode_alpha_numeric: JsRegex,
    pub carriage_return: JsRegex,
}

pub(super) struct Rules {
    pub block: Block,
    pub inline: Inline,
    pub other: Other,
}

pub(super) static RULES: LazyLock<Rules> = LazyLock::new(|| Rules {
    block: Block {
        blockquote: JsRegex::new(BLOCK_BLOCKQUOTE, ""),
        code: JsRegex::new(BLOCK_CODE, ""),
        def: JsRegex::new(BLOCK_DEF, ""),
        fences: JsRegex::new(BLOCK_FENCES, ""),
        heading: JsRegex::new(BLOCK_HEADING, ""),
        hr: JsRegex::new(BLOCK_HR, ""),
        html: JsRegex::new(&html_rule(), "i"),
        lheading: JsRegex::new(BLOCK_LHEADING, ""),
        list: JsRegex::new(BLOCK_LIST, ""),
        newline: JsRegex::new(BLOCK_NEWLINE, ""),
        paragraph: JsRegex::new(BLOCK_PARAGRAPH, ""),
        table: JsRegex::new(BLOCK_TABLE, ""),
        text: JsRegex::new(BLOCK_TEXT, ""),
    },
    inline: Inline {
        backpedal: JsRegex::new(INLINE_BACKPEDAL, ""),
        any_punctuation: JsRegex::new(INLINE_ANY_PUNCTUATION, "gu"),
        autolink: JsRegex::new(INLINE_AUTOLINK, ""),
        block_skip: JsRegex::new(INLINE_BLOCK_SKIP, "g"),
        br: JsRegex::new(INLINE_BR, ""),
        code: JsRegex::new(INLINE_CODE, ""),
        del_l_delim: JsRegex::new(INLINE_DEL_L_DELIM, "u"),
        del_r_delim: JsRegex::new(INLINE_DEL_R_DELIM, "gu"),
        em_strong_l_delim: JsRegex::new(INLINE_EM_STRONG_L_DELIM, "u"),
        em_strong_r_delim_ast: JsRegex::new(INLINE_EM_STRONG_R_DELIM_AST, "gu"),
        em_strong_r_delim_und: JsRegex::new(INLINE_EM_STRONG_R_DELIM_UND, "gu"),
        escape: JsRegex::new(INLINE_ESCAPE, ""),
        link: JsRegex::new(INLINE_LINK, ""),
        nolink: JsRegex::new(INLINE_NOLINK, ""),
        punctuation: JsRegex::new(INLINE_PUNCTUATION, "u"),
        reflink: JsRegex::new(INLINE_REFLINK, ""),
        reflink_search: JsRegex::new(INLINE_REFLINK_SEARCH, "g"),
        tag: JsRegex::new(INLINE_TAG, ""),
        text: JsRegex::new(INLINE_TEXT, ""),
        url: JsRegex::new(INLINE_URL, ""),
    },
    other: Other {
        code_remove_indent: JsRegex::new(r"^(?: {1,4}| {0,3}\t)", "gm"),
        output_link_replace: JsRegex::new(r"\\([\[\]])", "g"),
        indent_code_compensation: JsRegex::new(r"^(\s+)(?:```)", ""),
        beginning_space: JsRegex::new(r"^\s+", ""),
        multiple_space_global: JsRegex::new(r"\s+", "g"),
        blank_line: JsRegex::new(r"^[ \t]*$", ""),
        double_blank_line: JsRegex::new(r"\n[ \t]*\n[ \t]*$", ""),
        blockquote_start: JsRegex::new(r"^ {0,3}>", ""),
        blockquote_setext_replace: JsRegex::new(r"\n {0,3}((?:=+|-+) *)(?=\n|$)", "g"),
        blockquote_setext_replace2: JsRegex::new(r"^ {0,3}>[ \t]?", "gm"),
        list_is_task: JsRegex::new(r"^\[[ xX]\] +\S", ""),
        list_replace_task: JsRegex::new(r"^\[[ xX]\] +", ""),
        list_task_checkbox: JsRegex::new(r"\[[ xX]\]", ""),
        any_line: JsRegex::new(r"\n.*\n", ""),
        href_brackets: JsRegex::new(r"^<(.*)>$", ""),
        table_delimiter: JsRegex::new(r"[:|]", ""),
        table_align_chars: JsRegex::new(r"^\||\| *$", "g"),
        table_row_blank_line: JsRegex::new(r"\n[ \t]*$", ""),
        table_align_right: JsRegex::new(r"^ *-+: *$", ""),
        table_align_center: JsRegex::new(r"^ *:-+: *$", ""),
        table_align_left: JsRegex::new(r"^ *:-+ *$", ""),
        start_a_tag: JsRegex::new(r"^<a ", "i"),
        end_a_tag: JsRegex::new(r"^<\/a>", "i"),
        start_pre_script_tag: JsRegex::new(r"^<(pre|code|kbd|script)(\s|>)", "i"),
        end_pre_script_tag: JsRegex::new(r"^<\/(pre|code|kbd|script)(\s|>)", "i"),
        unicode_alpha_numeric: JsRegex::new(r"[\p{L}\p{N}]", "u"),
        carriage_return: JsRegex::new(r"\r\n|\r", "g"),
    },
});

/// marked's `other.listItemRegex(bull)`.
pub(super) fn list_item_source(bull: &str) -> String {
    format!(r"^( {{0,3}}{bull})((?:[\t ][^\n]*)?(?:\n|$))")
}

/// The `other.*Regex(indent)` family that limits a list item's
/// continuation lines.
pub(super) fn indent_sources(indent: usize) -> [(String, &'static str); 6] {
    let n = 3.min(indent.saturating_sub(1));
    [
        (
            format!(r"^ {{0,{n}}}(?:[*+-]|\d{{1,9}}[.)])((?:[ \t][^\n]*)?(?:\n|$))"),
            "",
        ),
        (
            format!(r"^ {{0,{n}}}((?:- *){{3,}}|(?:_ *){{3,}}|(?:\* *){{3,}})(?:\n+|$)"),
            "",
        ),
        (format!(r"^ {{0,{n}}}(?:```|~~~)"), ""),
        (format!(r"^ {{0,{n}}}#"), ""),
        (format!(r"^ {{0,{n}}}<(?:[a-z].*>|!--)"), "i"),
        (format!(r"^ {{0,{n}}}>"), ""),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_rules_compile() {
        LazyLock::force(&RULES);
        assert_ne!(
            html_rule(),
            BLOCK_HTML,
            "the html rule's raw-tag alternative moved"
        );
        for indent in 1..6 {
            for (source, flags) in indent_sources(indent) {
                JsRegex::new(&source, flags);
            }
        }
        JsRegex::new(&list_item_source(r"\d{1,9}\."), "");
    }
}
