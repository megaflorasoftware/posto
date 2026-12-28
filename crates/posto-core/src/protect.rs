//! Keeping what isn't Markdown from formatters that take it for Markdown.
//!
//! Most of them know nothing of template tags, shortcodes and MDC. They make a
//! heading of `::card` with `---` below it, emphasis of a `*` in a tag, and part of a
//! list of the tag that's right below it, which then closes in there. [`is_kept`]
//! says whether that happened, and [`Protected`] puts something in the place of the
//! tags that every formatter leaves alone.

use regex::Regex;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::LazyLock;

fn pattern(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a pattern")
}

/// Tags of Hugo, Zola, Jekyll, Eleventy and other templates.
static TAGS: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"\{\{[\s\S]*?\}\}|\{%[\s\S]*?%\}|\{#[^\n]*?#\}"));

/// The start of a tag that can have content which isn't Markdown, and its name.
static NAME: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^(?:\{\{<\s*(/?)\s*([\w./-]+)|\{%[-+]?\s*(end)?([\w-]+))"));

/// Tags with `{%` whose content is shown as it is. That of a shortcode with `{{<`
/// always goes to its template as it is.
const VERBATIM: [&str; 5] = ["highlight", "raw", "verbatim", "comment", "codeblock"];

/// `::name`, as in MDC and directives, which can have YAML below it.
static CONTAINERS: LazyLock<Regex> = LazyLock::new(|| {
    let yaml = r"\r?\n[ \t]*---[ \t]*\r?\n(?:[^\n]*\n)*?[ \t]*---";
    pattern(&format!(
        r"(?m)^([ \t]*)(:{{2,}}[^\n]*?(?:{yaml})?)[ \t]*\r?$"
    ))
});

/// Attributes for the block they're next to: `{: .note}` in Jekyll and `{.note}` in
/// Hugo.
static ATTRIBUTES: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?m)^([ \t]*)(\{(?:[:.#]|[\w-]+=)[^{}\n]*\})[ \t]*\r?$"));

/// Where content goes in an MDC component: `#footer`.
static SLOTS: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?m)^([ \t]*)(#[\w-]+)[ \t]*\r?$"));

/// What else has to stay, wherever it is: components, and what makes a quote an alert.
static OTHERS: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"</?[A-Z][\w.]*|\[!\w+\][ \t]*(?:\r?\n|\z)"));

/// `[name]: /address`, which can be anywhere, so some formatters sort them.
static DEFINITIONS: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?m)^ {0,3}\[[^\]\n]+\]:[ \t]*\S[^\n]*$"));

/// The line that code starts with.
static FENCE: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"^[ \t>]*(?:(?:[-*+]|\d{1,9}[.)])[ \t]+)*(`{3,}|~{3,})[ \t]*([^`\r]*?)[ \t]*\r?$")
});

/// The most that Markdown has before a line without it meaning anything.
const MARGIN: usize = 3;

/// A tag, or two that belong together with what's between them.
#[derive(Clone, Debug)]
struct Tag {
    range: Range<usize>,
    is_verbatim: bool,
}

fn tags(text: &str) -> Vec<Tag> {
    let found: Vec<_> = TAGS.find_iter(text).collect();
    // The last tags that opened, by name.
    let mut open: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut pairs = Vec::new();
    for (index, tag) in found.iter().enumerate() {
        let Some(captures) = NAME.captures(tag.as_str()) else {
            continue;
        };
        let name = captures
            .get(2)
            .or(captures.get(4))
            .map_or("", |m| m.as_str());
        let closes = captures.get(3).is_some() || captures.get(1).is_some_and(|m| !m.is_empty());
        let is_shortcode = captures.get(2).is_some();
        if !is_shortcode && !VERBATIM.contains(&name) {
            continue;
        }
        if closes {
            if let Some(opened) = open.get_mut(name).and_then(Vec::pop) {
                pairs.push((opened, index));
            }
        } else if !tag.as_str().ends_with("/>}}") {
            open.entry(name).or_default().push(index);
        }
    }
    pairs.sort_unstable_by_key(|(opened, closed)| (*opened, std::cmp::Reverse(*closed)));
    let mut pairs = pairs.into_iter().peekable();
    let mut tags = Vec::new();
    let mut index = 0;
    while let Some(tag) = found.get(index) {
        while pairs.next_if(|(opened, _)| *opened < index).is_some() {}
        let closed = pairs.next_if(|(opened, _)| *opened == index);
        let last = closed.map_or(index, |(_, closed)| closed);
        tags.push(Tag {
            range: tag.start()..found[last].end(),
            is_verbatim: closed.is_some(),
        });
        index = last + 1;
    }
    tags
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Tags,
    Container,
    Attributes,
}

/// Lines that aren't Markdown.
#[derive(Clone, Debug)]
struct Line {
    /// From the start of the first line, with its indentation.
    range: Range<usize>,
    indent: usize,
    kind: Kind,
}

impl Line {
    fn text<'a>(&self, text: &'a str) -> &'a str {
        &text[self.range.start + self.indent..self.range.end]
    }

    /// Whether it's in something else at another place. Containers can be anywhere
    /// that isn't code.
    fn is_moved_to(&self, indent: usize) -> bool {
        match self.kind {
            Kind::Container => self.indent <= MARGIN && indent > MARGIN,
            _ => self.indent != indent,
        }
    }
}

fn is_space(text: &str) -> bool {
    text.bytes().all(|byte| matches!(byte, b' ' | b'\t'))
}

/// Tags with nothing beside them.
fn tag_lines(text: &str, tags: &[Tag]) -> Vec<Line> {
    let same_line = |a: &Tag, b: &Tag| is_space(&text[a.range.end..b.range.start]);
    let groups = tags.chunk_by(same_line);
    let line = |tags: &[Tag]| {
        let (first, last) = (tags.first()?, tags.last()?);
        let start = text[..first.range.start].rfind('\n').map_or(0, |at| at + 1);
        let rest = text[last.range.end..].split('\n').next().unwrap_or("");
        let margin = &text[start..first.range.start];
        let is_alone = is_space(margin) && is_space(rest.trim_end_matches('\r'));
        is_alone.then_some(Line {
            range: start..last.range.end,
            indent: margin.len(),
            kind: Kind::Tags,
        })
    };
    groups.filter_map(line).collect()
}

fn lines(text: &str, tags: &[Tag]) -> Vec<Line> {
    let mut lines = tag_lines(text, tags);
    let mut add = |pattern: &Regex, kind: Kind| {
        lines.extend(pattern.captures_iter(text).filter_map(|found| {
            let (indent, line) = (found.get(1)?, found.get(2)?);
            Some(Line {
                range: indent.start()..line.end(),
                indent: indent.len(),
                kind,
            })
        }));
    };
    add(&ATTRIBUTES, Kind::Attributes);
    if text.contains("::") {
        add(&CONTAINERS, Kind::Container);
        add(&SLOTS, Kind::Container);
    }
    // What's in the content of a tag, or in the YAML of a component, is part of that.
    let verbatim = tags.iter().filter(|tag| tag.is_verbatim);
    let verbatim: Vec<_> = verbatim.map(|tag| &tag.range).collect();
    lines.sort_by_key(|line| (line.range.start, line.kind != Kind::Tags));
    let mut end = 0;
    lines.retain(|line| {
        let at = verbatim.partition_point(|range| range.end <= line.range.start);
        let in_tag = verbatim.get(at).is_some_and(|range| {
            range.start < line.range.start + line.indent && line.kind != Kind::Tags
        });
        let is_own = line.range.start >= end && !in_tag;
        if is_own {
            end = line.range.end;
        }
        is_own
    });
    lines
}

/// Without what formatters may change in a tag: which quotes it has, and the space
/// outside of them.
fn plain(tag: &str) -> String {
    let mut quote = None;
    let mut plain = String::with_capacity(tag.len());
    for ch in tag.chars() {
        match (quote, ch) {
            (Some(open), _) if ch == open => {
                quote = None;
                plain.push('"');
            }
            (None, '"' | '\'') => {
                quote = Some(ch);
                plain.push('"');
            }
            (None, _) if ch.is_whitespace() => {}
            _ => plain.push(ch),
        }
    }
    plain
}

fn is_same_tag((before, a): (&str, &Tag), (after, b): (&str, &Tag)) -> bool {
    let (was, is) = (&before[a.range.clone()], &after[b.range.clone()]);
    if a.is_verbatim || b.is_verbatim {
        let unified = |text: &str| text.replace("\r\n", "\n");
        return a.is_verbatim == b.is_verbatim && unified(was) == unified(is);
    }
    // Hugo reads no parameters that go on in the next line.
    plain(was) == plain(is) && is.matches('\n').count() <= was.matches('\n').count()
}

/// Whether there's a line of text right above and below `line`.
fn neighbors(text: &str, line: &Line) -> (bool, bool) {
    let is_text = |line: Option<&str>| line.is_some_and(|line| !line.trim().is_empty());
    let above = text[..line.range.start].strip_suffix('\n');
    let below = text[line.range.end..]
        .split_once('\n')
        .map(|(_, below)| below);
    (
        is_text(above.and_then(|above| above.rsplit('\n').next())),
        is_text(below.and_then(|below| below.split('\n').next())),
    )
}

/// The letters of a text. Formatters number lists and change quotes, but no words.
fn letters(text: &str) -> impl Iterator<Item = char> + '_ {
    let letters = text.chars().filter(|ch| ch.is_alphabetic());
    letters.flat_map(char::to_lowercase)
}

/// The same for link definitions, whatever their order, and for the rest.
fn words(text: &str) -> (Vec<String>, String) {
    let definitions = DEFINITIONS.find_iter(text);
    let mut definitions: Vec<String> = definitions
        .map(|found| letters(found.as_str()).collect())
        .collect();
    definitions.sort_unstable();
    let rest = DEFINITIONS.replace_all(text, "");
    (definitions, letters(&rest).collect())
}

/// Blocks of code: what's behind the fence, and the letters in them, as some
/// formatters also format code.
fn code(text: &str) -> Vec<(String, String)> {
    let mut blocks = Vec::new();
    let mut open: Option<&str> = None;
    for line in text.split('\n') {
        match open {
            Some(fence) => {
                let line = line.trim_start_matches([' ', '\t', '>']).trim_end();
                let mark = &fence[..1];
                if line.len() >= fence.len() && line.trim_start_matches(mark).is_empty() {
                    open = None;
                } else if let Some((_, content)) = blocks.last_mut() {
                    let content: &mut String = content;
                    content.extend(letters(line));
                }
            }
            None => {
                let Some(found) = FENCE.captures(line) else {
                    continue;
                };
                open = found.get(1).map(|fence| fence.as_str());
                let info = found.get(2).map_or("", |info| info.as_str());
                blocks.push((plain(info), String::new()));
            }
        }
    }
    blocks
}

/// Whether everything that isn't Markdown is as it was, and where it was, after
/// `before` was formatted as `after`. All words have to be there as well.
pub fn is_kept(before: &str, after: &str) -> bool {
    let others = |text: &str| -> Vec<String> {
        let found = OTHERS.find_iter(text);
        found.map(|found| plain(found.as_str())).collect()
    };
    if words(before) != words(after)
        || code(before) != code(after)
        || others(before) != others(after)
    {
        return false;
    }
    let (were, are) = (tags(before), tags(after));
    let mut pairs = were.iter().zip(&are);
    if were.len() != are.len() || !pairs.all(|(a, b)| is_same_tag((before, a), (after, b))) {
        return false;
    }
    let mut left = lines(after, &are).into_iter();
    // Wrapping can leave a tag of a text on a line by itself, so there can be more.
    lines(before, &were).iter().all(|line| {
        let was = plain(line.text(before));
        let same = left.find(|other| plain(other.text(after)) == was);
        same.is_some_and(|other| {
            let is_attributes = line.kind == Kind::Attributes;
            !line.is_moved_to(other.indent)
                && (!is_attributes || neighbors(before, line) == neighbors(after, &other))
        })
    })
}

/// What a block of lines has to stay next to.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Anywhere,
    /// It has the attributes of what's above it.
    Below,
    /// Or of what's below it.
    Above,
}

#[derive(Debug)]
struct Block {
    text: String,
    indent: usize,
    place: Place,
}

/// A text with something else in the place of what isn't Markdown.
#[derive(Debug)]
pub struct Protected {
    /// What to format.
    pub text: String,
    blocks: Vec<Block>,
    tags: Vec<String>,
}

/// Every formatter keeps comments, and none takes one for part of a text or a list.
const COMMENT: &str = "<!--posto-";
const WORD: &str = "PostoTag";

fn comment(index: usize) -> String {
    format!("{COMMENT}{index}-->")
}

fn word(index: usize) -> String {
    format!("{WORD}{index}Q")
}

/// Lines that follow each other, with the kinds of the first and the last.
fn blocks(text: &str, tags: &[Tag]) -> Vec<(Line, Kind)> {
    let mut blocks: Vec<(Line, Kind)> = Vec::new();
    for line in lines(text, tags) {
        let follows = |(last, _): &&mut (Line, Kind)| {
            let between = &text[last.range.end..line.range.start];
            between.trim().is_empty() && between.matches('\n').count() == 1
        };
        match blocks.last_mut().filter(follows) {
            Some((block, last)) => {
                block.range.end = line.range.end;
                *last = line.kind;
            }
            None => {
                let kind = line.kind;
                blocks.push((line, kind));
            }
        }
    }
    blocks
}

impl Protected {
    /// `None` when there's nothing to protect, or no way to.
    pub fn new(text: &str) -> Option<Self> {
        if text.contains(COMMENT) || text.contains(WORD) {
            return None;
        }
        let tags = tags(text);
        let mut protected = Self {
            text: String::new(),
            blocks: Vec::new(),
            tags: Vec::new(),
        };
        let mut at = 0;
        for (line, last) in blocks(text, &tags) {
            let place = match neighbors(text, &line) {
                (true, _) if line.kind == Kind::Attributes => Place::Below,
                (_, true) if last == Kind::Attributes => Place::Above,
                _ => Place::Anywhere,
            };
            // Something between the items of a list would change all of it.
            if place != Place::Anywhere && line.indent > 0 {
                continue;
            }
            protected.push(text, at..line.range.start + line.indent, &tags);
            // Of its own, whatever it's next to. It goes back there afterwards.
            if place == Place::Below {
                protected.text.push('\n');
            }
            protected.text += &comment(protected.blocks.len());
            if place == Place::Above {
                protected.text.push('\n');
            }
            protected.blocks.push(Block {
                text: text[line.range.clone()].to_string(),
                indent: line.indent,
                place,
            });
            at = line.range.end;
        }
        protected.push(text, at..text.len(), &tags);
        let is_any = !protected.blocks.is_empty() || !protected.tags.is_empty();
        is_any.then_some(protected)
    }

    /// Adds part of the text, with other tags in it.
    fn push(&mut self, text: &str, part: Range<usize>, tags: &[Tag]) {
        let mut at = part.start;
        let first = tags.partition_point(|tag| tag.range.start < part.start);
        let inside = tags[first..]
            .iter()
            .take_while(|tag| tag.range.end <= part.end);
        for tag in inside {
            self.text += &text[at..tag.range.start];
            self.text += &word(self.tags.len());
            self.tags.push(text[tag.range.clone()].to_string());
            at = tag.range.end;
        }
        self.text += &text[at..part.end];
    }

    /// Puts everything back in the formatted text. `None` if not all of it is there.
    pub fn restore(&self, formatted: &str) -> Option<String> {
        let newline = match formatted.contains("\r\n") {
            true => "\r\n",
            false => "\n",
        };
        let mut text = String::with_capacity(formatted.len());
        let mut rest = formatted;
        for (index, block) in self.blocks.iter().enumerate() {
            let (before, after) = rest.split_once(&comment(index))?;
            let start = before.rfind('\n').map_or(0, |at| at + 1);
            let margin = &before[start..];
            // In a list its place depends on the list.
            let is_moved = block.indent > MARGIN && margin.len() != block.indent;
            if !margin.trim().is_empty() || is_moved {
                return None;
            }
            text += &before[..start];
            if block.place == Place::Below {
                text.truncate(text.trim_end().len());
                text += newline;
            }
            text += &block.text;
            rest = after;
            if block.place == Place::Above {
                rest = rest.trim_start_matches(['\r', '\n']);
                text += newline;
            }
        }
        text += rest;
        let mut restored = String::with_capacity(text.len());
        let mut rest = text.as_str();
        for (index, tag) in self.tags.iter().enumerate() {
            let (before, after) = rest.split_once(&word(index))?;
            restored += before;
            restored += tag;
            rest = after;
        }
        restored += rest;
        let is_whole = !restored.contains(COMMENT) && !restored.contains(WORD);
        is_whole.then_some(restored)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn same(before: &str, after: &str) {
        assert!(is_kept(before, after), "{after}");
    }

    #[track_caller]
    fn other(before: &str, after: &str) {
        assert!(!is_kept(before, after), "{after}");
    }

    #[test]
    fn formatting_may_change_the_markdown() {
        same("* a *b*\n", "- a _b_\n");
        same(
            "{{< figure src='a.jpg'   title=\"It *is*\" >}}\n",
            "{{< figure src=\"a.jpg\" title=\"It *is*\" >}}\n",
        );
        same(
            "::card\n  :::a\n  B\n  :::\n::\n",
            "::card\n\n:::a\nB\n:::\n\n::\n",
        );
        // One in a text can end up on a line of its own.
        same("Some text {{ here }} is.\n", "Some text\n{{ here }}\nis.\n");
        same(":::note\n* a\n:::\n", ":::note\n\n- a\n  :::\n");
        same("{: .note }\nText\n", "{: .note}\nText\n");
        same(
            "{% if a %}\n* a\n{% endif %}\n",
            "{% if a %}\n\n- a\n\n{% endif %}\n",
        );
        same("```js\na = 'b'\n```\n", "```js\na = \"b\";\n```\n");
        same("[b]: /b\n[a]: /a\n\nText\n", "Text\n\n[a]: /a\n[b]: /b\n");
        same("> [!NOTE]", "> [!NOTE]\n");
    }

    #[test]
    fn it_may_not_change_the_rest() {
        other(
            "{{% a %}}\n* b\n{{% /a %}}\n",
            "{{% a %}}\n\n- b\n  {{% /a %}}\n",
        );
        other("{% image 'Alt *x*' %}\n", "{% image 'Alt _x_' %}\n");
        other(
            "::card\n---\na: 1\n---\n::\n",
            "## ::card\n\n## a: 1\n\n::\n",
        );
        other(
            "::card\n#footer\nMore\n::\n",
            "::card\n\n## footer\n\nMore\n::\n",
        );
        other("Text\n{: .big}\n", "Text\n\n{: .big}\n");
        other("* a\n{: .big}\n", "- a\n  {: .big}\n");
        other("* a\n{.big}\n", "- a\n  {.big}\n");
        other(
            "|a|\n|-|\n{.big}\n",
            "| a       |\n| ------- |\n| {.big} |\n",
        );
        other("> [!NOTE]\n> Text\n", "> [!NOTE] Text\n");
        other("<Card>a</Card>\n", "a\n");
        other("All of it\n", "All it\n");
        other(
            "A {{< b title=\"One two\" >}}\n",
            "A {{< b title=\"One\ntwo\" >}}\n",
        );
        other("{{ a \"b  c\" }}\n", "{{ a \"b c\" }}\n");
        // Code that isn't in a fence.
        for (open, close) in [
            ("{% highlight py %}", "{% endhighlight %}"),
            ("{% raw %}", "{% endraw %}"),
            ("{{< mermaid >}}", "{{< /mermaid >}}"),
        ] {
            let text = format!("{open}\ndef a():\n    b(\"c  d\")\n{close}\n");
            same(&text, &text);
            other(&text, &text.replace("    b", "b"));
            other(&text, &text.replace("c  d", "c d"));
        }
        // The first fence doesn't close any more.
        other(
            "```\na\n```\n\nText\n\n```py\nb\n```\n",
            "````\na\n``` x\n\nText\n\n```py\nb\n````\n"
                .replace(" x", "")
                .as_str(),
        );
    }

    #[test]
    fn attributes_stay_with_their_text() {
        for (text, expected) in [
            ("{: .a }\nText\n", "<!--posto-0-->\n\nText\n"),
            ("## A\n{: #b}\n\nC\n", "## A\n\n<!--posto-0-->\n\nC\n"),
            ("* c\n* d\n{.e}\n", "* c\n* d\n\n<!--posto-0-->\n"),
            ("|a|\n|-|\n{: .b}\n", "|a|\n|-|\n\n<!--posto-0-->\n"),
            ("```\na\n```\n{: .b}\n", "```\na\n```\n\n<!--posto-0-->\n"),
            ("{% e %}\n{: .f}\n", "<!--posto-0-->\n"),
        ] {
            let protected = Protected::new(text).unwrap();
            assert_eq!(protected.text, expected);
            let restored = protected.restore(&protected.text).unwrap();
            assert_eq!(restored, text);
            assert!(is_kept(text, &restored));
        }
    }

    #[test]
    fn what_is_protected_comes_back() {
        for text in [
            "{{% a %}}\n* b\n{{% /a %}}\n",
            "{{< tabs >}}\n{{< tab \"One\" >}}\nText\n{{< /tab >}}\n{{< /tabs >}}\n",
            "::a\n---\nb: 1\n# note\n---\n#footer\nMore {{ x }}\n::\n\n[a]({% b c_d %})\n",
            "- a\n\n  {{< b >}}\n",
            "A {{< b >}}*c*{{< /b >}} d {{< e >}} é\n",
            "{% raw %}\n::a\n{: .b}\n{{ c }}\n{% endraw %}\n",
        ] {
            let protected = Protected::new(text).expect("something to protect");
            assert!(!protected.text.contains(['{', ':']), "{}", protected.text);
            assert_eq!(protected.restore(&protected.text).as_deref(), Some(text));
            assert_eq!(protected.restore("Nothing\n"), None);
        }
        assert!(Protected::new("# Only\n\n*Markdown*\n").is_none());
        // Closing tags stay out of lists, wherever a formatter has the comment.
        let list = Protected::new("* b\n{% end %}\n").unwrap();
        assert_eq!(list.text, "* b\n<!--posto-0-->\n");
        let restored = list.restore("- b\n\n<!--posto-0-->\n");
        assert_eq!(restored.as_deref(), Some("- b\n\n{% end %}\n"));
    }
}
