//! Whether a page is still the same one after it was formatted, by the parser that
//! Astro, Next.js, Nuxt and others have: micromark, of which `markdown` is a port.
//!
//! Formatters read Markdown in ways of their own. Prettier's MDX parser is an old one:
//! it makes `2 _ 3 _ 4` of `2 * 3 * 4`, and a line of text of a list in a component.
//! So nothing is taken for granted: every block, item, link and character of text has
//! to be the same, and what can't be read can't be formatted.

use super::kramdown;
use markdown::mdast::{AttributeContent, AttributeValue, Node, ReferenceKind};
use markdown::{to_mdast, Constructs, MdxSignal, ParseOptions};
use posto_core::code::{is_module, meaning, steps};
use posto_core::protect::without_tags;
use posto_core::yaml::parse_value;
use regex::Regex;
use std::cmp::Ordering;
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
    /// Nuxt's, which doesn't take `[a]` for a link.
    pub is_mdc: bool,
    /// Jekyll's. It takes some for the same that others tell apart, and the other way
    /// around.
    pub is_kramdown: bool,
    /// Hugo's. Before 0.150, the signs in a heading are part of its address.
    pub is_hugo: bool,
}

/// Signs that are written as `&#8217;`, which are part of the address of a heading.
static ENTITIES: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"&(?:#\w+|[A-Za-z]\w*);").expect("a pattern"));

/// A tag in a quote that goes on in the next line. The `>` there can be taken for its end.
static QUOTED_TAGS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^[ \t]*>.*<[A-Za-z/][^<>\n]*\n[ \t]*>").expect("a pattern"));

/// Whether what's right below each component that has a line for itself is further in than
/// the component, or less. MDC doesn't take it for more of the same text, as others do.
fn below_components(text: &str) -> Vec<Ordering> {
    static ALONE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[ \t]*:[A-Za-z][\w-]*(?:\[.*\])?(?:\{.*\})?[ \t]*$").expect("a pattern")
    });
    let margin = |line: &str| line.len() - line.trim_start().len();
    let lines: Vec<_> = text.lines().collect();
    let pairs = lines.windows(2);
    let below = pairs.filter(|pair| ALONE.is_match(pair[0]) && !pair[1].trim().is_empty());
    below
        .map(|pair| margin(pair[1]).cmp(&margin(pair[0])))
        .collect()
}

/// Whether the bodies `before` and `after` read the same.
pub fn is_same(before: &str, after: &str, dialect: Dialect) -> bool {
    let is_mdx = dialect.is_mdx;
    let read = |text: &str, options: &ParseOptions| {
        let tree = to_mdast(text, options).ok()?;
        Some(outline(&tree, text, dialect))
    };
    let [before, after] = [before, after].map(|text| text.replace("\r\n", "\n"));
    if before == after {
        return true;
    }
    if dialect.is_kramdown {
        let was = kramdown::own_meaning(&before);
        if was.is_none() || was != kramdown::own_meaning(&after) {
            return false;
        }
    }
    if dialect.is_mdc && below_components(&before) != below_components(&after) {
        return false;
    }
    if is_mdx && QUOTED_TAGS.find_iter(&before).count() < QUOTED_TAGS.find_iter(&after).count() {
        return false;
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

/// Texts in the first line of a code sample that say what to highlight in it, and how often
/// they're there.
fn marked(meta: &str, code: &str) -> String {
    static TEXTS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#""([^"]+)"|'([^']+)'|/([^/]+)/"#).expect("a pattern"));
    let texts = TEXTS.captures_iter(meta);
    let texts = texts.filter_map(|text| (1..=3).find_map(|at| text.get(at)));
    let counts = texts.map(|text| code.matches(text.as_str()).count().to_string());
    counts.collect::<Vec<_>>().join(",")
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
    /// As in twoslash, which points at what's above it.
    static POINTERS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?m)^\s*(?://|#|/\*|<!--).*\^").expect("a pattern"));
    let language = language.to_ascii_lowercase();
    let is_by_line = is_by_line(meta, code);
    if FORMATTED.contains(&language.as_str()) && !POINTERS.is_match(code) {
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
    let lines: Vec<_> = code.lines().map(str::trim_end).collect();
    exactly(&lines.join("\n"))
}

/// With space as something else, so that all of it counts.
fn exactly(text: &str) -> String {
    // Not the signs that are between the parts of code.
    text.replace(' ', "\u{6}")
        .replace('\n', "\u{7}")
        .replace('\t', "\u{8}")
}

/// With one space wherever there is any.
fn spaced(text: &str) -> String {
    // One that doesn't break isn't the same.
    text.split_ascii_whitespace().collect::<Vec<_>>().join(" ")
}

/// A page as one text that says what everything in it is, and its definitions, which
/// can be anywhere.
fn outline(node: &Node, source: &str, dialect: Dialect) -> (String, Vec<String>) {
    let mut outline = Outline::new(source, dialect);
    outline.add(node);
    outline.definitions.sort_unstable();
    outline.definitions.append(&mut outline.notes);
    outline.definitions.push(outline.code);
    // What isn't a break to this parser can be one to others, as after an address.
    let slashes = source.lines().filter(|line| line.ends_with('\\')).count();
    let others = slashes.saturating_sub(outline.breaks);
    outline.definitions.push(others.to_string());
    (spaced(&outline.text), outline.definitions)
}

struct Outline<'a> {
    source: &'a str,
    is_mdc: bool,
    is_kramdown: bool,
    is_hugo: bool,
    is_in_heading: bool,
    /// How many lines end with a `\` that breaks them.
    breaks: usize,
    /// Whether each item of a list can have paragraphs or not, by itself. So it is in
    /// Jekyll, and in Hugo next to a list of definitions.
    is_by_item: bool,
    text: String,
    definitions: Vec<String>,
    /// Footnotes, which are shown in the order they're in on some sites.
    notes: Vec<String>,
    /// Where the text of the item starts that it's in.
    column: usize,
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

/// What a note or address is called. Not everyone has the same rules for which of them are
/// the same.
fn label(label: &Option<String>) -> String {
    spaced(label.as_deref().unwrap_or_default())
}

/// Whether a text has more than one space in one place, or goes on in another line.
fn has_wide_space(node: &Node) -> bool {
    match node {
        Node::Text(text) => text.value.contains(['\n', '\t']) || text.value.contains("  "),
        _ => node
            .children()
            .is_some_and(|nodes| nodes.iter().any(has_wide_space)),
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
    fn new(source: &'a str, dialect: Dialect) -> Self {
        static DEFINITIONS: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(?m)^[ \t]*[:~][ \t]+\S").expect("a pattern"));
        let is_kramdown = dialect.is_kramdown;
        Self {
            source,
            is_mdc: dialect.is_mdc,
            is_kramdown,
            is_hugo: dialect.is_hugo,
            is_in_heading: false,
            breaks: 0,
            is_by_item: is_kramdown || DEFINITIONS.is_match(source),
            text: String::new(),
            definitions: Vec::new(),
            notes: Vec::new(),
            column: 1,
            code: String::new(),
        }
    }

    /// How a node is written.
    fn written(&self, node: &Node) -> &'a str {
        let place = node.position().map(|at| at.start.offset..at.end.offset);
        place.and_then(|place| self.source.get(place)).unwrap_or("")
    }

    /// The sign of a marked text where that counts: Jekyll doesn't take `_` for one inside a
    /// word, and turns quotes by what's next to them. For Hugo, see [`Dialect`].
    fn own_sign(&self, node: &Node) -> &'a str {
        let written = self.written(node);
        if self.is_hugo && self.is_in_heading {
            return written.get(..1).unwrap_or_default();
        }
        let Some(place) = node.position().filter(|_| self.is_kramdown) else {
            return "";
        };
        let before = self.source.get(..place.start.offset).unwrap_or_default();
        let after = self.source.get(place.end.offset..).unwrap_or_default();
        let inside = written.trim_matches(['*', '_']);
        let is_near =
            |ch: Option<char>| ch.is_some_and(|ch| ch.is_alphanumeric() || "-\"'_*".contains(ch));
        let has_quote = inside.starts_with(['"', '\'']) || inside.ends_with(['"', '\'']);
        // One that starts with more stars than it ends with has some that are text.
        let opens = written.len() - written.trim_start_matches('*').len();
        let closes = written.len() - written.trim_end_matches('*').len();
        let counts = opens != closes
            || is_near(before.chars().last())
            || is_near(after.chars().next())
            || has_quote;
        written.get(..1).filter(|_| counts).unwrap_or_default()
    }

    /// How many backslashes the address of a link has, which Hugo keeps in it.
    fn slashes(&self, node: &Node) -> usize {
        let written = self.written(node);
        let address = written.rsplit("](").next().unwrap_or_default();
        let address = address.split_whitespace().next().unwrap_or_default();
        address.matches('\\').count()
    }

    /// Whether a list has `1)` and not `1.`.
    fn has_bracket(&self, list: &Node) -> bool {
        let marker = self.written(list).trim_start();
        let marker = marker.trim_start_matches(|ch: char| ch.is_ascii_digit());
        marker.starts_with(')')
    }

    /// Which of the nodes have a blank line below them, if that's by item.
    fn own_gaps(&self, nodes: &[Node]) -> String {
        let gaps = gaps(nodes).filter(|_| self.is_by_item);
        gaps.map(|gap| if gap { '+' } else { '-' }).collect()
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
            // A comment can need the line that ends after it.
            _ => {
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
                if self.is_kramdown && self.written(node).contains('|') {
                    // It can be a table.
                    let lines = self.written(node).lines().map(str::trim);
                    let lines = exactly(&lines.collect::<Vec<_>>().join("\n"));
                    self.leaf("lines", &lines);
                }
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
                // Its space counts for its address.
                let is_long = heading.children.iter().any(has_wide_space);
                let start = node.position().map_or(0, |at| at.start.offset);
                let line = self.source.get(..start).unwrap_or_default();
                let is_inside = !line.is_empty() && !line.ends_with('\n');
                if self.is_kramdown && (is_inside || self.written(node).starts_with(' ')) {
                    // It only counts at the start of the line.
                    self.leaf("lines", &exactly(self.written(node)));
                }
                // So does how a sign is written.
                let signs = ENTITIES.find_iter(self.written(node)).count();
                self.is_in_heading = true;
                self.block(
                    &format!("h{}{is_long}{signs}", heading.depth),
                    &heading.children,
                );
                self.is_in_heading = false;
            }
            Node::Blockquote(quote) => self.block("quote", &quote.children),
            Node::List(list) => {
                let is_loose = is_loose(&list.children);
                let start = list.start.filter(|_| list.ordered);
                let mut name = format!("list{start:?}{is_loose}");
                // Some take one that starts like this for text.
                let is_first = start.is_none_or(|start| start == 1);
                if (self.is_kramdown || !is_first) && self.has_bracket(node) {
                    name.push(')');
                }
                name += &self.own_gaps(&list.children);
                self.block(&name, &list.children);
            }
            Node::ListItem(item) => {
                let gaps = self.own_gaps(&item.children);
                let first = item.children.first().and_then(Node::position);
                let column = first.map_or(self.column, |at| at.start.column);
                let outer = std::mem::replace(&mut self.column, column);
                self.block(&format!("item{:?}{gaps}", item.checked), &item.children);
                self.column = outer;
            }
            Node::Table(table) => self.block(&format!("table{:?}", table.align), &table.children),
            Node::TableRow(row) => self.block("row", &row.children),
            Node::TableCell(cell) => self.block("cell", &cell.children),
            Node::ThematicBreak(_) => {
                // In a list, which item it's in depends on where it starts.
                let column = node.position().filter(|_| self.is_kramdown);
                let column = column.map_or(1, |at| at.start.column);
                self.leaf("rule", &column.to_string());
            }
            Node::Code(code) => {
                let language = code.lang.as_deref().unwrap_or_default();
                let meta = code.meta.as_deref().unwrap_or_default();
                let mut value = meaning_of_code(language, meta, &code.value);
                value += &marked(meta, &code.value);
                // The parser doesn't count tabs in lists as others do.
                let written = self.written(node);
                let column = code.position.as_ref().map_or(1, |at| at.start.column);
                let is_inside = column > 1;
                if self.is_kramdown && is_inside {
                    // How far it's in from the text of its item is part of it there.
                    value += &column.saturating_sub(self.column).to_string();
                }
                let has_tabs = |line: &str| {
                    let margin = &line[..line.len() - line.trim_start().len()];
                    margin.contains('\t')
                };
                let (from, to) = lines(node);
                let own = self.source.lines().skip(from.saturating_sub(1));
                let own: Vec<_> = own.take((to + 1).saturating_sub(from)).collect();
                if is_inside && (written.starts_with('\t') || own.iter().any(|line| has_tabs(line)))
                {
                    value += &exactly(&own.join("\n"));
                }
                self.leaf(&format!("code|{language}|{}", exactly(meta)), &value);
            }
            Node::Math(math) => self.leaf("math", &exactly(&math.value)),
            Node::Html(html) => {
                let lines = html.value.trim().lines().map(str::trim_end);
                let lines = exactly(&lines.collect::<Vec<_>>().join("\n"));
                self.text += &format!("\u{1}html\u{2}{lines}\u{3}");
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
                let is_slash = self.written(node).starts_with('\\');
                self.breaks += usize::from(is_slash);
                let is_own = is_slash && self.is_kramdown;
                self.leaf(if is_own { "slash" } else { "break" }, "");
            }
            Node::InlineCode(code) => {
                // A line that ends in it is a space.
                let code = exactly(&code.value.replace('\n', " "));
                self.text += &format!("\u{1}code\u{2}{code}\u{3}");
                // Jekyll doesn't take `` ` a ` `` for code.
                let written = self.written(node);
                if self.is_kramdown && written.starts_with("` ") {
                    self.text += &exactly(written);
                }
            }
            Node::InlineMath(math) => {
                self.text += &format!("\u{1}math\u{2}{}\u{3}", exactly(&math.value));
            }
            Node::Emphasis(marked) => {
                self.mark(&format!("em{}", self.own_sign(node)), &marked.children);
            }
            Node::Strong(marked) => {
                self.mark(&format!("strong{}", self.own_sign(node)), &marked.children);
            }
            Node::Delete(marked) => {
                // With one `~`, only some take it for that.
                let is_double = self.written(node).starts_with("~~");
                self.mark(&format!("del{is_double}"), &marked.children);
            }
            Node::Link(link) => {
                // Only some have links of addresses in the text.
                let kind = self.written(node).chars().next();
                let kind = kind.filter(|ch| matches!(ch, '[' | '<'));
                let slashes = self.slashes(node);
                let name = format!("link{kind:?} {} {:?} {slashes}", link.url, link.title);
                self.mark(&name, &link.children);
            }
            Node::LinkReference(link) => {
                // `[a][]` and `[a][a]` are the same to all.
                let is_short = self.is_mdc && link.reference_kind == ReferenceKind::Shortcut;
                let label = label(&link.label).to_lowercase();
                self.mark(&format!("link {label} {is_short}"), &link.children);
            }
            Node::Image(image) => {
                let alt = exactly(&image.alt.replace('\n', " "));
                let slashes = self.slashes(node);
                let name = format!("image {} {:?} {alt} {slashes}", image.url, image.title);
                self.mark(&name, &[]);
                if self.is_kramdown {
                    // Marks in it are part of the text there, and so are backslashes.
                    self.text += &self.written(node).matches('\\').count().to_string();
                    let written = self.written(node).split("](").next();
                    self.text += &spaced(written.unwrap_or_default());
                }
            }
            Node::ImageReference(image) => {
                let label = label(&image.label).to_lowercase();
                self.mark(&format!("image {label} {}", image.alt), &[]);
            }
            Node::FootnoteReference(note) => {
                self.mark(&format!("note {}", label(&note.label)), &[]);
            }
            Node::Definition(definition) => {
                // Jekyll only sees those in one line.
                let is_long = self.is_kramdown && self.written(node).trim().contains('\n');
                self.definitions.push(format!(
                    "{} {} {:?} {is_long}",
                    label(&definition.label).to_lowercase(),
                    definition.url,
                    definition.title
                ));
            }
            Node::FootnoteDefinition(note) => {
                let mut inside = Outline::new(
                    self.source,
                    Dialect {
                        is_mdx: false,
                        is_mdc: self.is_mdc,
                        is_kramdown: self.is_kramdown,
                        is_hugo: self.is_hugo,
                    },
                );
                inside.all(&note.children);
                self.breaks += inside.breaks;
                let text = format!("{} {}", label(&note.label), spaced(&inside.text));
                self.notes.push(text);
                self.notes.append(&mut inside.notes);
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
        is_mdc: false,
        is_kramdown: false,
        is_hugo: false,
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
            (
                "::a\n---\nb: 1\n---\n  :::c\n  d\n  :::\n::\n",
                "::a\n---\n\nb: 1\n---\n\n:::c\nd\n:::\n\n::\n",
            ),
            (":::a\n* b\n:::\n", ":::a\n\n- b\n\n:::\n"),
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
            ("https://a.b/c\\\nd\n", "https://a.b/c\\ d\n"),
            ("a\\\\\nb\n", "a\\\\ b\n"),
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
            ("a\nb\n===\n", "# a b\n"),
            ("## a  b\n", "## a b\n"),
            ("## [a  b](/c)\n", "## [a b](/c)\n"),
            ("## a&#8217;b\n", "## a’b\n"),
            ("```md\n* a *b*\n```\n", "```md\n- a _b_\n```\n"),
            ("  6. a\n", "  6) a\n"),
            ("[a](https://b.c/d+e)\n", "[a](https://b.c/d\\+e)\n"),
            ("[a][b-c]\n\n[b-c]: /d\n", "[a][b- c]\n\n[b- c]: /d\n"),
            (
                "a[^b] c[^d]\n\n[^b]: e\n\n[^d]: f\n",
                "a[^b] c[^d]\n\n[^d]: f\n\n[^b]: e\n",
            ),
            ("a[^b]\n\n[^b]: c\n", "a[^B]\n\n[^B]: c\n"),
            (
                "```ts\nconst {a} = b\n//     ^?\n```\n",
                "```ts\nconst { a } = b;\n//     ^?\n```\n",
            ),
            (
                "```js \"a('b')\"\na('b')\n```\n",
                "```js \"a('b')\"\na(\"b\");\n```\n",
            ),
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
    fn a_tag_in_a_quote_stays_in_its_line() {
        let (before, after) = ("> a <B c=\"d\" />\n", "> a <B\n> c=\"d\" />\n");
        assert!(!is_same(before, after, true));
        assert!(is_same("> *a* <B />\n", "> _a_ <B />\n", true));
    }

    #[test]
    fn nuxt_takes_no_short_references() {
        let (before, after) = ("[a][]\n\n[a]: /b\n", "[a]\n\n[a]: /b\n");
        let mdc = Dialect {
            is_mdc: true,
            ..MARKDOWN
        };
        assert!(super::is_same(before, after, MARKDOWN));
        assert!(!super::is_same(before, after, mdc));
        assert!(super::is_same(before, "[a][a]\n\n[a]: /b\n", mdc));
        // It takes a component for the end of a text.
        let (before, after) = ("- a\n  :b{c}\nd\n", "- a\n  :b{c}\n  d\n");
        assert!(super::is_same(before, after, MARKDOWN));
        assert!(!super::is_same(before, after, mdc));
    }

    #[test]
    fn a_comment_ends_with_its_line() {
        for (before, after) in [
            ("{\n  // a\n}\n", "{ // a }\n"),
            ("a {b // c\n} d\n", "a {b // c} d\n"),
            ("<A b={c // d\n} />\n", "<A b={c // d} />\n"),
        ] {
            assert!(!is_same(before, after, true), "{after}");
        }
        assert!(is_same("{\n// a\n}\n", "{\n  // a\n}\n", true));
    }

    #[test]
    fn hugo_has_the_signs_of_headings_in_their_addresses() {
        let hugo = Dialect {
            is_hugo: true,
            ..MARKDOWN
        };
        for (before, after) in [
            ("## *a* b\n", "## _a_ b\n"),
            ("## __a__ b\n", "## **a** b\n"),
        ] {
            assert!(super::is_same(before, after, MARKDOWN), "{after}");
            assert!(!super::is_same(before, after, hugo), "{after}");
        }
        assert!(super::is_same("## a\n\n*b*\n", "## a\n\n_b_\n", hugo));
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
            ("[a]: /b\n\n[a]\n", "[a]:\n  /b\n\n[a]\n"),
            ("a\nb | c\n", "a b | c\n"),
            ("- a\n\n^\n\n* b\n", "- a\n\n^\n\n- b\n"),
            ("- a\n  - b\n\n- c\n", "- a\n\n  - b\n\n- c\n"),
            ("- a\n-\n- b\n", "* a\n*\n* b\n"),
            ("1. a\n- b\n", "1. a\n\n- b\n"),
            ("non-*b* c\n", "non-_b_ c\n"),
            ("*\"b\"* c\n", "_\"b\"_ c\n"),
            (" ## a\n", "## a\n"),
            ("a\nb[^1]\n[^1]: c\n", "a\nb[^1]\n\n[^1]: c\n"),
            ("a\n===\nb\n---\n", "a\n===\n\nb\n---\n"),
            ("a | b\n# c\n", "a | b\n\n# c\n"),
            ("|---+---|\n| *a* | b |\n", "|---+---|\n| _a_ | b |\n"),
            ("1. a\n2. \n", "1. a\n2.\n"),
            ("- a\n  b\n> c\n", "- a\n  b\n\n> c\n"),
            ("a\n <!--b-->\nc\n", "a\n <!--b-->\n\nc\n"),
            ("**0.6*(a) + 0.4*(b)**\n", "_*0.6*(a) + 0.4_(b)**\n"),
            ("a\n: b\n- c\n", "a\n: b\n\n- c\n"),
            ("$$\na\n$$\n```\nb\n```\n", "$$\na\n$$\n\n```\nb\n```\n"),
            ("a[^1]\n\n[^1]: b\nc\n", "a[^1]\n\n[^1]:\n    b\n    c\n"),
            ("a <code>__b__</code>\n", "a <code>**b**</code>\n"),
            ("```js {1}\na( b )\n```\n", "```js {1}\na(b);\n```\n"),
            ("a\n```js {1}\nb\n```\n", "a\n\n```js {1}\nb\n```\n"),
            ("- a\n  ```\n  b\n  ```\n", "- a\n    ```\n    b\n    ```\n"),
            ("**「b」**c\n", "\\*\\*「b」\\*\\*c\n"),
            ("` a ` b\n", "`a` b\n"),
            ("- a\n  - b\n\n    ***\n", "- a\n    - b\n\n      ***\n"),
            ("a\n***\nb\n", "a\n\n---\n\nb\n"),
            ("> a\n1. b\n", "> a\n\n1. b\n"),
            (
                "{::comment}\na *b*\n{:/comment}\n",
                "{::comment}\na _b_\n{:/comment}\n",
            ),
            ("a  \nb\n", "a\\\nb\n"),
            ("<!-- a --> b\nc\n", "<!-- a --> b\n\nc\n"),
            ("[a]: /b\n    *c*\n", "[a]: /b\n\n_c_\n"),
            ("> a\n> ***\n", "> a\n>\n> ---\n"),
        ] {
            assert!(super::is_same(before, after, MARKDOWN), "{after}");
            assert!(!super::is_same(before, after, kramdown), "{after}");
        }
        for (before, after) in [
            (
                "| a |\n|---|\n| `b || c` |\n",
                "| a |\n| --- |\n| `b |  | c` |\n",
            ),
            (
                "<div>\n\n    <p>a</p>\n\n</div>\n",
                "<div>\n\n```\n<p>a</p>\n```\n\n</div>\n",
            ),
            ("<div>\n\n*a*\n\n</div>\n", "<div>\n\n_a_\n\n</div>\n"),
        ] {
            assert!(!super::is_same(before, after, kramdown), "{after}");
        }
        let (before, after) = ("a *_config.yml* b\n", "a _\\_config.yml_ b\n");
        assert!(super::is_same(before, after, kramdown));
        let markdown = "<div markdown=\"1\">\n\n*a*\n\n</div>\n";
        assert!(super::is_same(
            markdown,
            &markdown.replace('*', "_"),
            kramdown
        ));
        // Code can look like anything else, and lines of cells can have code in more of them.
        let code =
            "```sql\n+---+\n| a |\n-\n```\n\n```js {1}\nb\n```\n\n<div>\n\n<p>a</p>\n</div>\n\n";
        let (before, after) = (
            "<div>\n\n\n<p>a</p>\n</div>\n\n``` js {1}\na\n```\n\n|a|\n|-|\n|`b`|`c`|\n",
            "<div>\n\n<p>a</p>\n</div>\n\n```js {1}\na\n```\n\n| a |\n| --- |\n| `b` | `c` |\n",
        );
        assert!(super::is_same(before, after, kramdown));
        assert!(super::is_same(
            &format!("{code}* a\n"),
            &format!("{code}- a\n"),
            kramdown
        ));
        let (before, after) = ("* a\n* b\n\n* c  \nd\n", "- a\n- b\n\n- c  \n  d\n");
        assert!(super::is_same(before, after, kramdown));
    }
}
