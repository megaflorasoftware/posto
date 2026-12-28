//! Whether a page is still the same one after it was formatted, by the parser that
//! Astro, Next.js, Nuxt and others have: micromark, of which `markdown` is a port.
//!
//! Formatters read Markdown in ways of their own. Prettier's MDX parser is an old one:
//! it makes `2 _ 3 _ 4` of `2 * 3 * 4`, and a line of text of a list in a component.
//! So nothing is taken for granted: every block, item, link and character of text has
//! to be the same.

use markdown::mdast::{AttributeContent, AttributeValue, Node};
use markdown::{to_mdast, Constructs, MdxSignal, ParseOptions};
use posto_core::frontmatter::parse_file;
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
        // Where it ends is all there is to know.
        mdx_esm_parse: Some(Box::new(|_| MdxSignal::Ok)),
        ..ParseOptions::default()
    }
}

/// Whether the bodies `before` and `after` read the same.
pub fn is_same(before: &str, after: &str, is_mdx: bool) -> bool {
    let same = |before: &str, after: &str, options: &ParseOptions| {
        // What can't be read as MDX has no meaning that could change.
        let Ok(was) = to_mdast(before, options) else {
            return to_mdast(after, options).is_err();
        };
        to_mdast(after, options).is_ok_and(|is| outline(&was) == outline(&is))
    };
    let [before, after] = [before, after].map(|text| text.replace("\r\n", "\n"));
    let plain = options(is_mdx, false);
    // To those who know directives and components, their lines are no text.
    let has_containers = !is_mdx && CONTAINERS.is_match(&before);
    if !has_containers && !same(&before, &after, &plain) {
        return false;
    }
    if !has_containers && before.contains('$') && !same(&before, &after, &options(is_mdx, true)) {
        return false;
    }
    if is_mdx {
        return true;
    }
    let same_without = |pattern: &Regex, with: &str| {
        let [before, after] = [&before, &after].map(|text| pattern.replace_all(text, with));
        same(&before, &after, &plain)
    };
    (!TAGS.is_match(&before) || same_without(&TAGS, ""))
        && (!TAG_LINES.is_match(&before) || same_without(&TAG_LINES, "\n$1<!-- -->\n"))
        && (!has_containers || same_without(&CONTAINERS, "\n<!-- -->\n"))
        && (!has_containers
            || !INDENTED.is_match(&before)
            || same_without(&CONTAINERS, "\n$1<!-- -->\n"))
}

/// Without what formatters change in code: space, quotes, commas and the like.
fn letters(source: &str) -> String {
    let changes = |ch: char| ch.is_whitespace() || "\"'`;,()".contains(ch);
    source.chars().filter(|ch| !changes(*ch)).collect()
}

/// What has to stay of code. Formatters also format some languages. In all others,
/// such as diagrams, space can mean anything.
fn meaning_of_code(language: &str, code: &str) -> String {
    const BRACES: [&str; 24] = [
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
    if BRACES.contains(&language.as_str()) {
        // Deno sorts what's imported.
        let is_word = |ch: char| ch.is_alphanumeric() || ch == '_' || ch == '$';
        let words = code
            .split(|ch| !is_word(ch))
            .filter(|word| !word.is_empty());
        let mut words: Vec<_> = words.collect();
        words.sort_unstable();
        return words.join("\u{4}");
    }
    if let ("yaml" | "yml", Ok(value)) = (language.as_str(), parse_value(code)) {
        return exactly(&format!("{value} {}", letters(code)));
    }
    if let "md" | "markdown" | "mdx" = language.as_str() {
        let page = parse_file(code);
        let mut options = options(language == "mdx", false);
        if let Ok(tree) = to_mdast(&page.body, &options) {
            return format!("{} {:?}", page.doc.to_value(), outline(&tree));
        }
        options.constructs = Constructs::gfm();
        if let Ok(tree) = to_mdast(&page.body, &options) {
            return format!("{} {:?}", page.doc.to_value(), outline(&tree));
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
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A page as one text that says what everything in it is, and its definitions, which
/// can be anywhere.
fn outline(node: &Node) -> (String, Vec<String>) {
    let mut outline = Outline {
        text: String::new(),
        definitions: Vec::new(),
        code: String::new(),
    };
    outline.add(node);
    outline.definitions.sort_unstable();
    outline.definitions.push(outline.code);
    (spaced(&outline.text), outline.definitions)
}

struct Outline {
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

/// Whether a list has paragraphs in its items: it has a blank line between two of
/// them, or between two blocks in one. The parser also says so for one that's
/// followed by two.
fn is_loose(items: &[Node]) -> bool {
    let has_gap = |nodes: &[Node]| {
        let mut pairs = nodes.windows(2);
        pairs.any(|pair| lines(&pair[1]).0 > lines(&pair[0]).1 + 1)
    };
    let inside = |item: &Node| item.children().is_some_and(|nodes| has_gap(nodes));
    has_gap(items) || items.iter().any(inside)
}

impl Outline {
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
        for node in nodes {
            self.add(node);
        }
    }

    fn expression(&mut self, code: &str) {
        match letters(code) {
            // Prettier writes a space at the end of a line as `{" "}`.
            code if code.is_empty() => self.text.push(' '),
            code => self.leaf("{", &code),
        }
    }

    fn component(&mut self, name: Option<&str>, attributes: &[AttributeContent], inside: &[Node]) {
        let mut tag = format!("<{}", name.unwrap_or_default());
        for attribute in attributes {
            tag += &match attribute {
                AttributeContent::Expression(code) => format!("|{}", letters(&code.value)),
                AttributeContent::Property(property) => match &property.value {
                    None => format!("|{}", property.name),
                    Some(AttributeValue::Literal(text)) => {
                        format!("|{}={}", property.name, exactly(text))
                    }
                    Some(AttributeValue::Expression(code)) => {
                        format!("|{}={{{}}}", property.name, letters(&code.value))
                    }
                },
            };
        }
        // To a component, one paragraph is the same as text.
        let content: Vec<_> = inside.iter().filter(|node| !is_space(node)).collect();
        let inside = match content[..] {
            [Node::Paragraph(only)] => &only.children,
            _ => inside,
        };
        self.block(&tag, inside);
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
                    true => self.all(nodes),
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
                self.block(&format!("list{start:?}{is_loose}"), &list.children);
            }
            Node::ListItem(item) => self.block(&format!("item{:?}", item.checked), &item.children),
            Node::Table(table) => self.block(&format!("table{:?}", table.align), &table.children),
            Node::TableRow(row) => self.block("row", &row.children),
            Node::TableCell(cell) => self.block("cell", &cell.children),
            Node::ThematicBreak(_) => self.leaf("rule", ""),
            Node::Code(code) => {
                let language = code.lang.as_deref().unwrap_or_default();
                let meta = letters(code.meta.as_deref().unwrap_or_default());
                let value = meaning_of_code(language, &code.value);
                self.leaf(&format!("code|{language}|{meta}"), &value);
            }
            Node::Math(math) => self.leaf("math", &exactly(&math.value)),
            Node::Html(html) => {
                self.text += &format!("\u{1}html\u{2}{}\u{3}", spaced(&html.value));
            }
            Node::MdxjsEsm(code) => self.code += &letters(&code.value),
            Node::MdxFlowExpression(code) => self.expression(&code.value),
            Node::MdxTextExpression(code) => self.expression(&code.value),
            Node::MdxJsxFlowElement(element) => {
                let name = element.name.as_deref();
                self.component(name, &element.attributes, &element.children);
            }
            Node::MdxJsxTextElement(element) => {
                let name = element.name.as_deref();
                self.component(name, &element.attributes, &element.children);
            }
            Node::Text(text) => self.text += &text.value,
            Node::Break(_) => self.leaf("break", ""),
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
            Node::Delete(marked) => self.mark("del", &marked.children),
            Node::Link(link) => {
                self.mark(
                    &format!("link {} {:?}", link.url, link.title),
                    &link.children,
                );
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
                let mut inside = Outline {
                    text: String::new(),
                    definitions: Vec::new(),
                    code: String::new(),
                };
                inside.all(&note.children);
                let text = format!("{} {}", note.identifier, spaced(&inside.text));
                self.definitions.push(text);
                self.definitions.append(&mut inside.definitions);
            }
            // Fields aren't part of a body.
            Node::Yaml(fields) => self.leaf("fields", &letters(&fields.value)),
            Node::Toml(fields) => self.leaf("fields", &letters(&fields.value)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_same;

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
            ("<A b='c'>\ntext *d*\n</A>\n", "<A b=\"c\">text _d_</A>\n"),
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
        ] {
            assert!(!is_same(before, after, true), "{after}");
        }
    }
}
