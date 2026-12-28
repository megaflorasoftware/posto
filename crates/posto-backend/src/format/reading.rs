//! Whether a page is still the same one after it was formatted, by the parser that
//! Astro, Next.js, Nuxt and others have: micromark, of which `markdown` is a port.
//!
//! Formatters read Markdown in ways of their own. Prettier's MDX parser is an old one:
//! it makes `2 _ 3 _ 4` of `2 * 3 * 4`, and a line of text of a list in a component.
//! So nothing is taken for granted: every block, item, link and character of text has
//! to be the same, and what can't be read can't be formatted.

use markdown::mdast::{AttributeContent, AttributeValue, Node};
use markdown::{to_mdast, Constructs, MdxSignal, ParseOptions};
use posto_core::code::{is_module, meaning, steps};
use posto_core::frontmatter::parse_file;
use posto_core::protect::without_tags;
use posto_core::yaml::parse_value;
use regex::Regex;
use std::sync::LazyLock;

/// Template tags that show nothing by themselves.
static TAGS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{\{?%[\s\S]*?%\}\}?|\{#[^\n]*?#\}").expect("a pattern"));

/// Those with nothing beside them, which can stand for the start or end of something.
static TAG_LINES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^([ \t]*)(?:\{\{?%[^\n]*?%\}\}?[ \t]*)+$").expect("a pattern")
});

/// The lines that start and end directives and components in MDC.
static CONTAINERS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^([ \t]*):{2,}[^\n]*$").expect("a pattern"));

/// The same with some that are in something else.
static INDENTED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^[ \t]+:{2,}").expect("a pattern"));

static SPREADS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^<[^>]*\n\s*\{\s*\.\.\.").expect("a pattern"));

fn options(is_mdx: bool, has_math: bool) -> ParseOptions {
    let base = match is_mdx {
        true => Constructs::mdx(),
        false => Constructs::default(),
    };
    ParseOptions {
        constructs: Constructs {
            gfm_autolink_literal: true,
            gfm_footnote_definition: true,
            gfm_label_start_footnote: true,
            gfm_strikethrough: true,
            gfm_table: true,
            gfm_task_list_item: true,
            math_flow: has_math,
            math_text: has_math,
            ..base
        },
        // One with a blank line in it goes on after that.
        mdx_esm_parse: Some(Box::new(|source| match is_module(source) {
            true => MdxSignal::Ok,
            false => MdxSignal::Eof(
                "it isn't whole".to_string(),
                Box::new("posto".to_string()),
                Box::new("module".to_string()),
            ),
        })),
        ..ParseOptions::default()
    }
}

/// What a site reads its pages as.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Dialect {
    pub is_mdx: bool,
    /// Jekyll's. It takes some for the same that others tell apart, and the other way
    /// around.
    pub is_kramdown: bool,
}

/// Whether the bodies `before` and `after` read the same.
pub fn is_same(before: &str, after: &str, dialect: Dialect) -> bool {
    let is_mdx = dialect.is_mdx;
    let read = |text: &str, options: &ParseOptions| {
        let tree = to_mdast(text, options).ok()?;
        Some(outline(&tree, text, dialect.is_kramdown))
    };
    let [before, after] = [before, after].map(|text| text.replace("\r\n", "\n"));
    if before == after {
        return true;
    }
    let same = |before: &str, after: &str, options: &ParseOptions| {
        read(before, options).is_some_and(|was| read(after, options) == Some(was))
    };
    let plain = options(is_mdx, false);
    // To those who know directives and components, their lines are no text.
    let has_containers = !is_mdx && CONTAINERS.is_match(&before);
    if !has_containers && !same(&before, &after, &plain) {
        return false;
    }
    if !has_containers && before.contains('$') {
        let math = options(is_mdx, true);
        // A `$` can be the start of what makes no sense in MDX. Then it's money.
        if read(&before, &math).is_some_and(|was| read(&after, &math) != Some(was)) {
            return false;
        }
    }
    if is_mdx {
        return true;
    }
    let same_without = |pattern: &Regex, with: &str| {
        let [before, after] = [&before, &after].map(|text| pattern.replace_all(text, with));
        same(&before, &after, &plain)
    };
    let same_with = |with: Option<&str>| {
        let [before, after] = [&before, &after].map(|text| {
            let text = without_tags(text, with);
            CONTAINERS.replace_all(&text, "\n<!-- -->\n").into_owned()
        });
        same(&before, &after, &plain)
    };
    let has_tags = before.contains("{{") || before.contains("{%");
    (!has_tags || same_with(None) && same_with(Some("")))
        && (!TAGS.is_match(&before) || same_without(&TAGS, ""))
        && (!TAG_LINES.is_match(&before) || same_without(&TAG_LINES, "\n$1<!-- -->\n"))
        && (!has_containers || same_without(&CONTAINERS, "\n<!-- -->\n"))
        && (!has_containers
            || !INDENTED.is_match(&before)
            || same_without(&CONTAINERS, "\n$1<!-- -->\n"))
}

/// Whether a sample of code has something that is for some of its lines, by their numbers
/// or by what's above them.
fn is_by_line(meta: &str, code: &str) -> bool {
    let markers = ["[!code", "highlight-", "diff-", "focus-", "error-line"];
    meta.contains(|ch: char| ch.is_ascii_digit())
        || markers.into_iter().any(|marker| code.contains(marker))
}

/// What has to stay of code. Formatters also format some languages. In all others,
/// such as diagrams, space can mean anything.
fn meaning_of_code(language: &str, meta: &str, code: &str) -> String {
    const FORMATTED: [&str; 24] = [
        "js",
        "jsx",
        "mjs",
        "cjs",
        "javascript",
        "ts",
        "tsx",
        "mts",
        "cts",
        "typescript",
        "css",
        "scss",
        "less",
        "json",
        "json5",
        "jsonc",
        "html",
        "vue",
        "svelte",
        "astro",
        "graphql",
        "gql",
        "hbs",
        "handlebars",
    ];
    let language = language.to_ascii_lowercase();
    let is_by_line = is_by_line(meta, code);
    if FORMATTED.contains(&language.as_str()) {
        let meaning = match is_by_line {
            true => code
                .split('\n')
                .map(meaning)
                .collect::<Vec<_>>()
                .join("\u{5}"),
            false => meaning(code),
        };
        return exactly(&format!("{} {meaning}", steps(code)));
    }
    if let ("yaml" | "yml", false, Ok(value)) = (language.as_str(), is_by_line, parse_value(code)) {
        return exactly(&format!("{value} {}", meaning(code)));
    }
    if let ("md" | "markdown" | "mdx", false) = (language.as_str(), is_by_line) {
        let page = parse_file(code);
        let mut options = options(language == "mdx", false);
        let read = |options: &ParseOptions| {
            let tree = to_mdast(&page.body, options).ok()?;
            let outline = outline(&tree, &page.body, false);
            Some(format!(
                "{} {} {outline:?}",
                steps(code),
                page.doc.to_value()
            ))
        };
        let outline = read(&options);
        options.constructs = Constructs::gfm();
        if let Some(outline) = outline.or_else(|| read(&options)) {
            return outline;
        }
    }
    let lines: Vec<_> = code.lines().map(str::trim_end).collect();
    exactly(&lines.join("\n"))
}

/// With space as something else, so that all of it counts.
fn exactly(text: &str) -> String {
    text.replace(' ', "\u{4}")
        .replace('\n', "\u{5}")
        .replace('\t', "\u{6}")
}

/// With one space wherever there is any.
fn spaced(text: &str) -> String {
    // One that doesn't break isn't the same.
    text.split_ascii_whitespace().collect::<Vec<_>>().join(" ")
}

/// A page as one text that says what everything in it is, and its definitions, which
/// can be anywhere.
fn outline(node: &Node, source: &str, is_kramdown: bool) -> (String, Vec<String>) {
    let mut outline = Outline::new(source, is_kramdown);
    outline.add(node);
    outline.definitions.sort_unstable();
    outline.definitions.push(outline.code);
    (spaced(&outline.text), outline.definitions)
}

struct Outline<'a> {
    source: &'a str,
    is_kramdown: bool,
    text: String,
    definitions: Vec<String>,
    /// Imports and exports, which can have blank lines between them or not.
    code: String,
}

fn is_component(node: &Node) -> bool {
    matches!(
        node,
        Node::MdxJsxTextElement(_) | Node::MdxJsxFlowElement(_)
    )
}

fn is_space(node: &Node) -> bool {
    matches!(node, Node::Text(text) if text.value.trim().is_empty())
}

fn lines(node: &Node) -> (usize, usize) {
    let position = node.position();
    let own = position.map_or((0, 0), |at| (at.start.line, at.end.line));
    // The lines below lists and items count as theirs.
    match node {
        Node::List(_) | Node::ListItem(_) | Node::FootnoteDefinition(_) => {
            let last = node.children().and_then(|children| children.last());
            (own.0, last.map_or(own.0, |last| lines(last).1))
        }
        _ => own,
    }
}

/// Whether each of the nodes has a blank line after it, but for the last.
fn gaps(nodes: &[Node]) -> impl Iterator<Item = bool> + '_ {
    let pairs = nodes.windows(2);
    pairs.map(|pair| lines(&pair[1]).0 > lines(&pair[0]).1 + 1)
}

/// Whether a list has paragraphs in its items: it has a blank line between two of
/// them, or between two blocks in one. The parser also says so for one that's
/// followed by two.
fn is_loose(items: &[Node]) -> bool {
    let inside = |item: &Node| {
        item.children()
            .is_some_and(|nodes| gaps(nodes).any(|gap| gap))
    };
    gaps(items).any(|gap| gap) || items.iter().any(inside)
}

impl<'a> Outline<'a> {
    fn new(source: &'a str, is_kramdown: bool) -> Self {
        Self {
            source,
            is_kramdown,
            text: String::new(),
            definitions: Vec::new(),
            code: String::new(),
        }
    }

    /// How a node is written.
    fn written(&self, node: &Node) -> &'a str {
        let place = node.position().map(|at| at.start.offset..at.end.offset);
        place.and_then(|place| self.source.get(place)).unwrap_or("")
    }

    /// Whether a list has `1)` and not `1.`.
    fn has_bracket(&self, list: &Node) -> bool {
        let marker = self.written(list);
        let marker = marker.trim_start_matches(|ch: char| ch.is_ascii_digit());
        marker.starts_with(')')
    }

    /// Jekyll has paragraphs in the items that have a blank line below them, not in all,
    /// and a list with `1)` is none.
    fn kramdown_list(&self, list: &Node, items: &[Node]) -> String {
        let gaps: String = gaps(items).map(|gap| if gap { '+' } else { '-' }).collect();
        format!("{}{gaps}", self.has_bracket(list))
    }

    /// A block. The space around it means nothing.
    fn block(&mut self, name: &str, children: &[Node]) {
        self.text += &format!(" \n{name}( ");
        self.all(children);
        self.text += " ) ";
    }

    fn leaf(&mut self, name: &str, value: &str) {
        self.text += &format!(" {name}( {value} ) ");
    }

    /// Something in a text, around which space counts.
    fn mark(&mut self, name: &str, children: &[Node]) {
        self.text += &format!("\u{1}{name}\u{2}");
        self.all(children);
        self.text.push('\u{3}');
    }

    fn all(&mut self, nodes: &[Node]) {
        let place = |node: &Node| node.position().map(|at| (at.start.offset, at.end.offset));
        let mut last = None;
        for node in nodes {
            let place = place(node);
            // In a component, the parser forgets lines that end after another one.
            let gap = last
                .zip(place)
                .and_then(|(end, (start, _))| self.source.get(end..start));
            if gap.is_some_and(|gap| !gap.is_empty() && gap.trim().is_empty()) {
                self.text.push(' ');
            }
            last = place.map(|(_, end)| end);
            self.add(node);
        }
    }

    fn expression(&mut self, code: &str) {
        match code.trim() {
            // Prettier writes a space at the end of a line as `{" "}`.
            "" | "\" \"" | "' '" => self.text.push(' '),
            code => {
                let code = exactly(&meaning(code));
                self.text += &format!("\u{1}{{\u{2}{code}\u{3}");
            }
        }
    }

    fn component(&mut self, name: Option<&str>, attributes: &[AttributeContent], inside: &[Node]) {
        let mut tag = format!("<{}", name.unwrap_or_default());
        for attribute in attributes {
            tag += &match attribute {
                AttributeContent::Expression(code) => {
                    format!("|{}", exactly(&meaning(&code.value)))
                }
                AttributeContent::Property(property) => match &property.value {
                    None => format!("|{}", property.name),
                    Some(AttributeValue::Literal(text)) => {
                        format!("|{}={}", property.name, exactly(text))
                    }
                    Some(AttributeValue::Expression(code)) => {
                        format!("|{}={{{}}}", property.name, exactly(&meaning(&code.value)))
                    }
                },
            };
        }
        self.mark(&tag, inside);
    }

    fn add(&mut self, node: &Node) {
        match node {
            Node::Root(root) => self.all(&root.children),
            Node::Paragraph(paragraph) => {
                // MDX has no paragraph around components by themselves.
                let nodes = &paragraph.children;
                let only = nodes
                    .iter()
                    .all(|node| is_component(node) || is_space(node));
                match only {
                    true => nodes
                        .iter()
                        .filter(|node| !is_space(node))
                        .for_each(|node| {
                            self.text.push(' ');
                            self.add(node);
                            self.text.push(' ');
                        }),
                    false => self.block("p", nodes),
                }
            }
            Node::Heading(heading) => {
                self.block(&format!("h{}", heading.depth), &heading.children);
            }
            Node::Blockquote(quote) => self.block("quote", &quote.children),
            Node::List(list) => {
                let is_loose = is_loose(&list.children);
                let start = list.start.filter(|_| list.ordered);
                let mut name = format!("list{start:?}{is_loose}");
                // Some take one that starts like this for text.
                if start.is_some_and(|start| start != 1) && self.has_bracket(node) {
                    name.push(')');
                }
                if self.is_kramdown {
                    name += &self.kramdown_list(node, &list.children);
                }
                self.block(&name, &list.children);
            }
            Node::ListItem(item) => self.block(&format!("item{:?}", item.checked), &item.children),
            Node::Table(table) => self.block(&format!("table{:?}", table.align), &table.children),
            Node::TableRow(row) => self.block("row", &row.children),
            Node::TableCell(cell) => self.block("cell", &cell.children),
            Node::ThematicBreak(_) => self.leaf("rule", ""),
            Node::Code(code) => {
                let language = code.lang.as_deref().unwrap_or_default();
                let meta = code.meta.as_deref().unwrap_or_default();
                let value = meaning_of_code(language, meta, &code.value);
                self.leaf(&format!("code|{language}|{}", exactly(meta)), &value);
            }
            Node::Math(math) => self.leaf("math", &exactly(&math.value)),
            Node::Html(html) => {
                self.text += &format!("\u{1}html\u{2}{}\u{3}", spaced(&html.value));
            }
            Node::MdxjsEsm(code) => {
                // Between two of them, a line always ends.
                self.code += &format!("{}\u{5}", meaning(&code.value));
            }
            Node::MdxFlowExpression(code) => self.expression(&code.value),
            Node::MdxTextExpression(code) => self.expression(&code.value),
            Node::MdxJsxFlowElement(element) => {
                let name = element.name.as_deref();
                self.text.push(' ');
                self.component(name, &element.attributes, &element.children);
                self.text.push(' ');
            }
            Node::MdxJsxTextElement(element) => {
                let name = element.name.as_deref();
                // In a text, MDX itself can't read these at the start of a line.
                if SPREADS.is_match(self.written(node)) {
                    self.leaf("spread", "");
                }
                self.component(name, &element.attributes, &element.children);
            }
            Node::Text(text) => self.text += &text.value,
            Node::Break(_) => {
                let is_slash = self.is_kramdown && self.written(node).starts_with('\\');
                self.leaf(if is_slash { "slash" } else { "break" }, "");
            }
            Node::InlineCode(code) => {
                // A line that ends in it is a space.
                let code = exactly(&code.value.replace('\n', " "));
                self.text += &format!("\u{1}code\u{2}{code}\u{3}");
            }
            Node::InlineMath(math) => {
                self.text += &format!("\u{1}math\u{2}{}\u{3}", exactly(&math.value));
            }
            Node::Emphasis(marked) => self.mark("em", &marked.children),
            Node::Strong(marked) => self.mark("strong", &marked.children),
            Node::Delete(marked) => {
                // With one `~`, only some take it for that.
                let is_double = self.written(node).starts_with("~~");
                self.mark(&format!("del{is_double}"), &marked.children);
            }
            Node::Link(link) => {
                // Only some have links of addresses in the text.
                let kind = self.written(node).chars().next();
                let kind = kind.filter(|ch| matches!(ch, '[' | '<'));
                let name = format!("link{kind:?} {} {:?}", link.url, link.title);
                self.mark(&name, &link.children);
            }
            Node::LinkReference(link) => {
                self.mark(&format!("link {}", link.identifier), &link.children);
            }
            Node::Image(image) => {
                let name = format!("image {} {:?} {}", image.url, image.title, image.alt);
                self.mark(&name, &[]);
            }
            Node::ImageReference(image) => {
                self.mark(&format!("image {} {}", image.identifier, image.alt), &[]);
            }
            Node::FootnoteReference(note) => self.mark(&format!("note {}", note.identifier), &[]),
            Node::Definition(definition) => self.definitions.push(format!(
                "{} {} {:?}",
                definition.identifier, definition.url, definition.title
            )),
            Node::FootnoteDefinition(note) => {
                let mut inside = Outline::new(self.source, self.is_kramdown);
                inside.all(&note.children);
                let text = format!("{} {}", note.identifier, spaced(&inside.text));
                self.definitions.push(text);
                self.definitions.append(&mut inside.definitions);
            }
            // Fields aren't part of a body.
            Node::Yaml(fields) => self.leaf("fields", &exactly(&fields.value)),
            Node::Toml(fields) => self.leaf("fields", &exactly(&fields.value)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Dialect;

    const MARKDOWN: Dialect = Dialect {
        is_mdx: false,
        is_kramdown: false,
    };

    fn is_same(before: &str, after: &str, is_mdx: bool) -> bool {
        super::is_same(before, after, Dialect { is_mdx, ..MARKDOWN })
    }

    #[test]
    fn another_layout_is_the_same_page() {
        for (before, after) in [
            ("* a *b*\n* c", "- a _b_\n- c\n"),
            ("- a\n- b\n\n\nc\n", "- a\n- b\n\nc\n"),
            ("- a\n\n\n- b\n", "- a\n\n- b\n"),
            ("A\n===\n\n***\n", "# A\n\n---\n"),
            (
                "|a|b|\n|-|:-|\n|c|d|",
                "| a | b |\n| --- | :-- |\n| c | d |\n",
            ),
            ("One two\nthree.\n", "One\ntwo three.\n"),
            (
                "[b]: /b\n[a]: /a\n\n[a] [b]\n",
                "[a] [b]\n\n[a]: /a\n[b]: /b\n",
            ),
            ("```js\na( 'b' )\n```\n", "```js\na(\"b\");\n```\n"),
            ("```yaml\na:   [1,2]\n```\n", "```yaml\na: [1, 2]\n```\n"),
            ("```md\n* a *b*\n```\n", "```md\n- a _b_\n```\n"),
            (
                "::a\n---\nb: 1\n---\n  :::c\n  d\n  :::\n::\n",
                "::a\n---\n\nb: 1\n---\n\n:::c\nd\n:::\n\n::\n",
            ),
            (":::a\n* b\n:::\n", ":::a\n\n- b\n  :::\n"),
        ] {
            assert!(is_same(before, after, false), "{after}");
        }
        for (before, after) in [
            (
                "<A b='c'>\ntext *d*\n</A>\n",
                "<A b=\"c\">\n  text _d_\n</A>\n",
            ),
            ("<A b={[1,2]} />\n", "<A b={[1, 2]} />\n"),
            (
                "export const a = {\n  b: 1,\n\n  c: 2\n}\n\n# B\n",
                "export const a = {\n  b: 1,\n\n  c: 2,\n};\n\n# B\n",
            ),
            ("<A>\n\n* b\n* c\n\n</A>\n", "<A>\n  - b\n  - c\n</A>\n"),
            (
                "import a from 'a'\n\n# B\n",
                "import a from \"a\";\n\n# B\n",
            ),
        ] {
            assert!(is_same(before, after, true), "{after}");
        }
    }

    #[test]
    fn harm_is_noticed() {
        for (before, after) in [
            ("a\n\nb\n", "a b\n"),
            ("- a\n  {% b %}\n", "-    a\n  {% b %}\n"),
            ("a  \nb\n", "a\nb\n"),
            ("* a\n* b\n", "* a\n\n* b\n"),
            ("- a\n- b\n\n- c\n\n::d\n", "- a\n- b\n- c\n\n::d\n"),
            ("- a\n\n  b\n- c\n", "- a\n  b\n- c\n"),
            ("3. a\n", "1. a\n"),
            ("- a\n\nb\n", "- a\n\n  b\n"),
            ("*a* b\n", "*a*b\n"),
            ("```goat\n   .\n  / \\\n```\n", "```goat\n.\n  / \\\n```\n"),
            (
                "```md\n---\na: b\n---\n```\n",
                "```md\n---\n\n## a: b\n```\n",
            ),
            ("a\n\n    \tb\n", "a\n\n    b\n"),
            (
                "```makefile\na:\n\tb\n```\n",
                "```makefile\na:\n    b\n```\n",
            ),
            ("`a  b`\n", "`a b`\n"),
            ("```js\na._b\n```\n", "```js\na.\\_b\n```\n"),
            (
                "```js\na {\n  b {\n    c\n```\n",
                "```js\na {\nb {\nc\n```\n",
            ),
            (
                "```js {3}\na(b, c)\nd\ne\n```\n",
                "```js {3}\na(\n  b, c)\nd\ne\n```\n",
            ),
            (
                "```js\n// [!code highlight]\na(b, c)\n```\n",
                "```js\n// [!code highlight]\na(\n  b, c)\n```\n",
            ),
            ("~a~\n", "~~a~~\n"),
            ("3) a\n4) b\n", "3. a\n4. b\n"),
            // A tag can be any text.
            ("{% a %}\n- - -\n", "{% a %}\n---\n"),
            (
                "{{< a >}}\n* b\n{{< /a >}}\n3) c\n",
                "{{< a >}}\n* b\n{{< /a >}}\n3. c\n",
            ),
            ("```md\na\n  b\n```\n", "```md\na\nb\n```\n"),
            ("https://a.b\n", "<https://a.b>\n"),
            ("a\u{a0}b\n", "a b\n"),
            ("```yaml\na:\n  b: 1\n```\n", "```yaml\na:\nb: 1\n```\n"),
            ("```py\nif a:\n    b\n```\n", "```py\nif a:\nb\n```\n"),
            (
                "- a\n\n  :::b\n  c\n  :::\nd\n",
                "- a\n\n  :::b\n  c\n  :::\n  d\n",
            ),
            ("a\n\n    b\n      c\n", "a\n\n    b\n    c\n"),
            // Starlight and Docusaurus have these lists apart.
            (
                ":::a\n1. b\n:::\n\n0. c\n",
                ":::a\n\n1. b\n   :::\n\n2. c\n",
            ),
            (
                "{% a %}\n* a\n{% b %}\n\n- b\n",
                "{% a %}\n- a\n{% b %}\n\n- b\n",
            ),
        ] {
            assert!(!is_same(before, after, false), "{after}");
        }
        for (before, after) in [
            ("2 * 3 * 4 = 24\n", "2 _ 3 _ 4 = 24\n"),
            ("<A>\n  - b\n  c\n</A>\n", "<A>- b c</A>\n"),
            ("<A>b</A>\n", "<A>b</A\n"),
            ("<A b=\"c  d\" />\n", "<A b=\"c d\" />\n"),
            // It has a paragraph in it, or none.
            ("<A>\nb\n</A>\n", "<A>b</A>\n"),
            ("<b>x</b> a\n<b>c</b>\n", "<b>x</b> a<b>c</b>\n"),
            ("<b>x </b><i>y</i>\n", "<b>x</b><i>y</i>\n"),
            ("a <b {...c}>d</b>\n", "a <b\n{...c}>d</b>\n"),
            ("<a>a <b/>\nc</a>\n", "<a>a <b/>c</a>\n"),
            // What can't be read.
            (
                "Use {'{'} and __init__ in {\n",
                "Use {'{'} and **init** in {\n",
            ),
            (
                "export const a = () => {\n  const b = 2\n\n  return a\n}\n",
                "export const a = () => {\n  const b = 2 return a\n}\n",
            ),
            (
                "export const a = {\n  b: 1,\n\n  c: __d\n}\n",
                "export const a = {\n  b: 1,\n\n  c: \\_\\_d\n}\n",
            ),
            (
                "export const a = `\n\n* b\n`\n",
                "export const a = `\n\n- b\n`\n",
            ),
        ] {
            assert!(!is_same(before, after, true), "{after}");
        }
    }

    #[test]
    fn jekyll_reads_some_of_it_in_another_way() {
        let kramdown = Dialect {
            is_kramdown: true,
            ..MARKDOWN
        };
        for (before, after) in [
            ("- a\n- b\n\n- c\n", "- a\n\n- b\n\n- c\n"),
            ("1) a\n", "1. a\n"),
            ("a  \nb\n", "a\\\nb\n"),
        ] {
            assert!(super::is_same(before, after, MARKDOWN), "{after}");
            assert!(!super::is_same(before, after, kramdown), "{after}");
        }
        let (before, after) = ("* a\n* b\n\n* c  \nd\n", "- a\n- b\n\n- c  \n  d\n");
        assert!(super::is_same(before, after, kramdown));
    }
}
