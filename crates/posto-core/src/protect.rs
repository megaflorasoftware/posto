//! Keeping what isn't Markdown from formatters that take it for Markdown.
//!
//! Most of them know nothing of template tags, shortcodes and MDC. They make a
//! heading of `::card` with `---` below it, emphasis of a `*` in a tag, and part of a
//! list of the tag that's right below it, which then closes in there. [`is_kept`]
//! says whether that happened, and [`Protected`] puts something in the place of the
//! tags that every formatter leaves alone.

use crate::code::{is_module, meaning};
use regex::Regex;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::LazyLock;

fn pattern(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a pattern")
}

/// Tags of Hugo, Zola, Jekyll, Eleventy and other templates, and comments of MDX, which some
/// sites also have in other pages.
static TAGS: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"\{\{[\s\S]*?\}\}|\{%[\s\S]*?%\}|\{#[^\n]*?#\}|\{/\*[\s\S]*?\*/\}"));

/// Formulas, which some sites have. A `$` with a space next to it is money.
static MATH: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"\$\$[\s\S]+?\$\$|\$[^\s$](?:[^$\n]*[^\s$\\])?\$|\\\([^\n]+?\\\)|\\\[[\s\S]+?\\\]")
});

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

/// Those in a line: `[a](b){:target="_blank"}`.
static INLINE_ATTRIBUTES: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"\{(?:[:.#]|[\w-]+=)[^{}\n]*\}"));

static ROWS: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?m)^[ \t>]*\|"));

/// What's between the head of a table and its rows. Not everyone sees one that starts
/// without `|`.
static RULERS: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?m)^[ \t>]*(?:[-*+][ \t]+|\d+[.)][ \t]+)?(?:\|[ \t]*:?-+:?[ \t]*(?:\|[ \t]*:?-+:?[ \t]*)*\|?|:?-+:?[ \t]*(?:\|[ \t]*:?-+:?[ \t]*)+\|?)[ \t]*\r?$",
    )
});

/// The start of a line in a quote, and not the end of a shortcode, `>}}`.
static QUOTES: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?m)^[ \t]*(?:>[ \t]?)+([^}>]|\z)"));

/// All of the quotes that a line is in.
static QUOTE: LazyLock<Regex> = LazyLock::new(|| pattern(r"^[ \t]*(?:>[ \t]?)*>"));

/// The start or end of a piece of code.
static FENCES: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?m)^(?:[ \t>]|[-*+][ \t]|\d+[.)][ \t])*(?:`{3,}[^`\n]*|~{3,}.*)$"));

/// Signs that some make another of, unless there's a backslash before them.
static ESCAPES: LazyLock<Regex> = LazyLock::new(|| pattern(r#"\\(?:["'{}:$|^~=<&-]|\.\w?)"#));

/// What says which language code is in. Without knowing it, nothing formats that.
static LANGUAGES: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?m)^(?:[ \t>]|[-*+][ \t]|\d+[.)][ \t])*(?:`{3,}|~{3,})[ \t]*([^\s`][^`\n]*?)[ \t]*\r?$",
    )
});

static BLANK: LazyLock<Regex> = LazyLock::new(|| pattern(r"\r?\n[ \t]*\r?\n"));

/// Where imports and exports can start in MDX.
static MODULES: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?m)^(?:import|export)\b"));

/// `:name` by itself, which is a component in MDC, and no `:emoji:`.
static ALONE: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"(?m)^([ \t]*)(:[A-Za-z][\w-]*(?:\[[^\n]*?\])?(?:\{[^\n]*?\})?)[ \t]*\r?$")
});

/// The start of a list that's text right below other text.
static NO_ITEMS: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^[ \t>]*(?:(?:[*+]|\d+[.)])[ \t]*$|(?:0|[2-9]|1\d)\d*[.)][ \t])"));

static RULE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^[ \t>]*(?:(?:\*[ \t]*){3,}|(?:-[ \t]*){3,}|(?:_[ \t]*){3,})$"));

static ITEMS: LazyLock<Regex> = LazyLock::new(|| pattern(r"^[ \t>]*(?:[-*+]|\d+[.)])(?:[ \t]|$)"));

/// Where content goes in an MDC component: `#footer`.
static SLOTS: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?m)^([ \t]*)(#[\w-]+)[ \t]*\r?$"));

/// What else has to stay, wherever it is: components, and what makes a quote an alert.
static OTHERS: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"</?[A-Z][\w.]*|\[!\w+\][ \t]*(?:\r?\n|\z)"));

/// Lines that mean something by how they start, to Hugo and Jekyll.
static STARTS: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^[ \t]*(?:[:~][ \t]+\S|\*\[[^\]\n]+\]:)"));

/// What Zola also takes for a definition.
static NEAR_STARTS: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?m)^[ \t]*[:~](?:[^:~\s]|[ \t]*$|:[ \t]+\S)"));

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
    add_math(text, &mut tags);
    tags
}

/// Adds the formulas that aren't in a tag.
fn add_math(text: &str, tags: &mut Vec<Tag>) {
    let mut math = Vec::new();
    for (index, end) in (0..=tags.len()).map(|index| (index, tags.get(index))) {
        let start = index.checked_sub(1).map_or(0, |last| tags[last].range.end);
        let end = end.map_or(text.len(), |tag| tag.range.start);
        math.extend(MATH.find_iter(&text[start..end]).map(|found| Tag {
            range: start + found.start()..start + found.end(),
            is_verbatim: true,
        }));
    }
    tags.extend(math);
    tags.sort_by_key(|tag| tag.range.start);
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Tags,
    Container,
    Attributes,
    /// Imports and exports in MDX.
    Module,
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

    /// What has to stay of it. Fields of a component have a meaning by how far in they are.
    fn meaning(&self, text: &str) -> String {
        let (first, fields) = match self.text(text).split_once('\n') {
            Some((first, fields)) if self.kind == Kind::Container => (first, fields),
            _ => return plain(self.text(text)),
        };
        let is_blank = |line: &&str| line.trim().is_empty();
        let own = |line: &str| {
            let margin = line.len() - line.trim_start().len();
            line[margin.min(self.indent)..].trim_end().to_string()
        };
        let lines: Vec<_> = fields.lines().collect();
        // The dashes around them can have blank lines next to them.
        let [open, inside @ .., close] = &lines[..] else {
            return plain(self.text(text));
        };
        let start = inside.iter().take_while(|line| is_blank(line)).count();
        let end = inside
            .iter()
            .rev()
            .take_while(|line| is_blank(line))
            .count();
        let inside = inside.get(start..inside.len() - end).unwrap_or_default();
        let lines = [open].into_iter().chain(inside).chain([close]);
        let lines: Vec<_> = lines.map(|line| own(line)).collect();
        format!("{}\n{}", plain(first), lines.join("\n"))
    }

    /// Whether it's in something else at another place. In MDC, a container ends where it's
    /// as far in as it started.
    fn is_moved_to(&self, indent: usize) -> bool {
        self.indent != indent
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
    add(&ALONE, Kind::Container);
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

/// Without what formatters may change in a tag: which quotes it has, and how much space
/// there is outside of them.
fn plain(tag: &str) -> String {
    let mut quote = None;
    let mut plain = String::with_capacity(tag.len());
    for ch in tag.chars() {
        match (quote, ch) {
            (Some(open), _) if ch == open => quote = None,
            (None, '"' | '\'' | '`') => quote = Some(ch),
            (None, _) if ch.is_ascii_whitespace() => {
                if !plain.ends_with(' ') {
                    plain.push(' ');
                }
                continue;
            }
            _ => {
                plain.push(ch);
                continue;
            }
        }
        plain.push(if ch == '`' { ch } else { '"' });
    }
    if quote.is_some() {
        // It's an apostrophe, or a mistake.
        return tag.trim().to_string();
    }
    // Only right inside of it, as `> }}` ends nothing.
    for (open, close) in [
        ("{{<", ">}}"),
        ("{{%", "%}}"),
        ("{%", "%}"),
        ("{#", "#}"),
        ("{{", "}}"),
        ("{", "}"),
    ] {
        let inside = plain.strip_prefix(open);
        if let Some(inside) = inside.and_then(|rest| rest.strip_suffix(close)) {
            let inside = match open {
                // It can also be an object in a component.
                "{{" => meaning(inside),
                _ => inside.trim().to_string(),
            };
            return format!("{open}{inside}{close}");
        }
    }
    plain.trim().to_string()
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

/// The letters of a text. Formatters change quotes and marks, but no words.
fn letters(text: &str) -> impl Iterator<Item = char> + '_ {
    let letters = text.chars().filter(|ch| ch.is_alphabetic());
    letters.flat_map(char::to_lowercase)
}

/// What Hugo and Jekyll have beside Markdown that goes by how lines start: definitions
/// with their term and all that's indented below them, `: Like this`, and
/// abbreviations, `*[HTML]: like this`.
fn definitions(text: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    let is_blank = |line: &str| line.trim().is_empty();
    let is_start = |line: &str| STARTS.is_match(line);
    let mut found = Vec::new();
    for (at, line) in lines.iter().enumerate().filter(|(_, line)| is_start(line)) {
        // The term, or what's above that can't go on in this line.
        let above = lines[..at].iter().rev().find(|line| !is_blank(line));
        let mut own: String = letters(above.map_or("", |above| above)).collect();
        own.push(':');
        if above.is_some_and(|above| above.ends_with('\\')) {
            own.push('\\');
        }
        // How far in it is says whether it's one, and what it's in.
        let margin = &line[..line.len() - line.trim_start().len()];
        let width: usize = margin
            .chars()
            .map(|ch| if ch == '\t' { 4 } else { 1 })
            .sum();
        own += &width.to_string();
        // With two blank lines between them, some take it for text.
        let blank = lines[..at].iter().rev().take_while(|line| is_blank(line));
        own.push_str(&".".repeat(blank.count().min(2)));
        own.extend(letters(line));
        let below = lines[at + 1..].iter();
        let below = below
            .take_while(|line| is_blank(line) || line.starts_with("  ") || line.starts_with('\t'));
        below.for_each(|line| own.extend(line.chars().filter(|ch| ch.is_alphanumeric())));
        found.push(own.to_lowercase());
    }
    found
}

/// How many lines of text there are right below a table, which are rows of it, and how
/// many right below text only look like a list. Parsers don't agree on these.
fn borders(text: &str) -> (usize, usize) {
    let is_text = |line: &str| !line.trim().is_empty() && !line.starts_with([' ', '\t']);
    let (mut rows, mut no_items) = (0, 0);
    // How far in the table starts that this is in.
    let mut table = None;
    let mut above = "";
    for line in text.lines() {
        let margin = line.len() - line.trim_start().len();
        let starts = ROWS.is_match(line) || RULERS.is_match(line);
        table = table
            .or(starts.then_some(margin))
            .filter(|_| !line.trim().is_empty());
        // One that's far in is code to some.
        let is_far = |table: usize| margin > table + MARGIN || line[..margin].contains('\t');
        let is_other = table.is_some_and(|table| !line.contains('|') || is_far(table));
        rows += usize::from(is_other);
        let follows = is_text(above) && !ITEMS.is_match(above);
        no_items += usize::from(follows && NO_ITEMS.is_match(line));
        above = line;
    }
    (rows, no_items)
}

/// How many headings, containers and pieces of HTML have a blank line above them. Without
/// it, some take them for a part of what's there.
fn apart(text: &str) -> usize {
    static BLOCKS: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"^[ \t>]*(?:#{1,6}[ \t]|:{2,}\w|<[!/\w])"));
    let mut is_apart = true;
    let mut count = 0;
    for line in text.lines() {
        count += usize::from(is_apart && BLOCKS.is_match(line));
        is_apart = line.trim_matches([' ', '\t', '>', '\r']).is_empty();
    }
    count
}

/// The lines of a text that look like items of a list.
#[derive(Debug, Default, PartialEq)]
struct Items {
    count: usize,
    /// The signs of those that are empty.
    empty: Vec<char>,
    /// How many are right below one with another sign.
    changed: usize,
    /// Whether the lists above and below each container have other signs. Those are two
    /// lists, and otherwise it can be one.
    around: Vec<bool>,
}

impl Items {
    fn new(text: &str) -> Self {
        let mut items = Self::default();
        let mut last = None;
        let mut has_container = false;
        // The item in the line above, with its margin.
        let mut above = None;
        for line in text.lines() {
            let Some(item) = ITEMS.find(line).filter(|_| !RULE.is_match(line)) else {
                has_container |= line.starts_with(':') || line.starts_with('{');
                above = None;
                continue;
            };
            let marker = item.as_str().trim_end();
            let sign = marker.chars().last().unwrap_or_default();
            let margin = marker.trim_end_matches(|ch: char| !ch.is_whitespace() && ch != '>');
            let here = (margin.len(), sign);
            let is_changed = |above: &(usize, char)| above.0 == here.0 && above.1 != here.1;
            items.changed +=
                usize::from(above.replace(here).is_some_and(|above| is_changed(&above)));
            items.count += 1;
            if line[item.end()..].trim().is_empty() {
                items.empty.push(sign);
            }
            if line.starts_with(|ch: char| !ch.is_whitespace() && ch != '>') {
                let is_apart = last.replace(sign).is_some_and(|last| last != sign);
                if std::mem::take(&mut has_container) {
                    items.around.push(is_apart);
                }
            }
        }
        items
    }

    /// Whether `after` still has them.
    fn are_in(&self, after: &Self) -> bool {
        let mut around = self.around.iter().zip(&after.around);
        self.count <= after.count
            && self.empty == after.empty
            && self.changed == after.changed
            && around.all(|(was, is)| !was || *is)
    }
}

/// How many lines of text start further to the left than the heading or so above them, which
/// can be out of the list that's in, or not. Parsers have that wrong now and then.
fn dedents(text: &str) -> usize {
    // A text goes on in the next line, wherever that starts.
    static CLOSED: LazyLock<Regex> = LazyLock::new(|| {
        pattern(r"^\s*(?:-+|=+|\*{3,}|_{3,}|#{1,6}(?:\s.*)?|\|.*|(?:```|~~~).*)\s*$")
    });
    let mut above = None;
    let mut dedents = 0;
    for line in text.lines() {
        let margin = line.len() - line.trim_start().len();
        let is_text = !line.trim().is_empty() && !ITEMS.is_match(line);
        dedents += usize::from(is_text && above.is_some_and(|above| above > margin));
        above = CLOSED.is_match(line).then_some(margin);
    }
    dedents
}

/// Where the attributes of blocks are: in how many quotes, and how much further in than
/// what's above them, as in a list they can be for that or for its last item. Shortcodes
/// that are Markdown go by the same.
fn places(text: &str) -> Vec<(usize, isize)> {
    let mut above = 0;
    let mut places = Vec::new();
    // Tags in a list, for what's below them.
    let mut is_tag = false;
    for line in text.lines() {
        let quote = QUOTE.find(line).map_or("", |quote| quote.as_str());
        let rest = &line[quote.len()..];
        let margin = &rest[..rest.len() - rest.trim_start().len()];
        let width: usize = margin
            .chars()
            .map(|ch| if ch == '\t' { 4 } else { 1 })
            .sum();
        let width = isize::try_from(width).unwrap_or(isize::MAX);
        if ATTRIBUTES.is_match(rest) {
            places.push((quote.matches('>').count(), width - above));
        }
        if line.trim().is_empty() {
            continue;
        }
        if std::mem::replace(
            &mut is_tag,
            width > 0 && rest.trim_start().starts_with("{{%"),
        ) {
            places.push((0, width - above));
        }
        above = width;
    }
    places
}

/// `text` with something else for each tag, and for what's in those that aren't Markdown:
/// `None` for a word, as a template can make any text of it.
pub fn without_tags(text: &str, with: Option<&str>) -> String {
    let mut replaced = String::with_capacity(text.len());
    let mut at = 0;
    for (index, tag) in tags(text).into_iter().enumerate() {
        replaced += &text[at..tag.range.start];
        match with {
            Some(with) => replaced += with,
            None => replaced += &word(index),
        }
        at = tag.range.end;
    }
    replaced + &text[at..]
}

/// How often each sign has a backslash before it.
fn escapes(text: &str) -> HashMap<&str, usize> {
    let mut escapes = HashMap::new();
    for found in ESCAPES.find_iter(text) {
        *escapes.entry(found.as_str()).or_default() += 1;
    }
    escapes
}

/// What formatting `before` as `after` did harm to, of all that isn't Markdown.
pub fn harm(before: &str, after: &str) -> Option<&'static str> {
    // The same can be in a quote.
    let unquoted = || {
        let [before, after] = [before, after].map(|text| QUOTES.replace_all(text, "$1"));
        harm_outside(&before, &after)
    };
    let harm = harm_outside(before, after);
    harm.or_else(|| QUOTES.is_match(before).then(unquoted).flatten())
}

fn harm_outside(before: &str, after: &str) -> Option<&'static str> {
    let others = |text: &str| -> Vec<String> {
        let found = OTHERS.find_iter(text);
        found.map(|found| plain(found.as_str())).collect()
    };
    let (were, are) = (tags(before), tags(after));
    let same_tags = || {
        let mut pairs = were.iter().zip(&are);
        were.len() == are.len() && pairs.all(|(a, b)| is_same_tag((before, a), (after, b)))
    };
    let same_places = || {
        let mut left = lines(after, &are).into_iter();
        // Wrapping can leave a tag of a text on a line by itself, so there can be more.
        lines(before, &were).iter().all(|line| {
            let was = line.meaning(before);
            let same = left.find(|other| other.meaning(after) == was);
            same.is_some_and(|other| {
                let is_attributes = line.kind == Kind::Attributes;
                !line.is_moved_to(other.indent)
                    && (!is_attributes || neighbors(before, line) == neighbors(after, &other))
            })
        })
    };
    let attributes = |text: &str| -> Vec<String> {
        let found = INLINE_ATTRIBUTES.find_iter(text);
        found.map(|found| plain(found.as_str())).collect()
    };
    // Goldmark has a table right below a list, which others take for its text.
    let rows = |text: &str| ROWS.find_iter(text).count();
    // With their head right above them.
    let rulers = |text: &str| {
        let found = RULERS.find_iter(text);
        let is_apart = |at: usize| {
            text[..at]
                .lines()
                .last()
                .is_none_or(|line| line.trim().is_empty())
        };
        let found: Vec<bool> = found.map(|ruler| is_apart(ruler.start())).collect();
        found
    };
    // Spaces that aren't like others, and signs that can't be seen.
    let spaces = |text: &str| {
        let is_other = |ch: &char| {
            !ch.is_ascii() && ch.is_whitespace()
                || matches!(ch, '\u{200b}'..='\u{200f}' | '\u{2060}')
        };
        text.chars().filter(is_other).count()
    };
    let keeps_escapes = || {
        let (was, is) = (escapes(before), escapes(after));
        let kept = |(sign, count): (&&str, &usize)| is.get(*sign).is_some_and(|now| now >= count);
        // Where they're made into other signs, or are part of an address, a new one also
        // changes that.
        let is_new = |sign: &&str| {
            let counts =
                matches!(sign.as_bytes()[1], b'-' | b':' | b'<' | b'"' | b'\'') || sign.len() > 2;
            counts && is[*sign] > was.get(*sign).copied().unwrap_or_default()
        };
        was.iter().all(kept) && !is.keys().any(is_new)
    };
    let count = |pattern: &Regex, text: &str| pattern.find_iter(text).count();
    let checks: [(&str, &dyn Fn() -> bool); 16] = [
        ("backslashes", &keeps_escapes),
        ("spaces", &|| spaces(before) == spaces(after)),
        // One that's still open is closed at the end of the page, where it wasn't meant to be.
        ("lines that start like definitions", &|| {
            count(&NEAR_STARTS, before) == count(&NEAR_STARTS, after)
        }),
        ("fences", &|| {
            count(&FENCES, before) == count(&FENCES, after)
        }),
        // Wrapping can put one on a line of its own.
        ("components", &|| {
            count(&ALONE, before) >= count(&ALONE, after)
        }),
        ("blank lines", &|| apart(before) <= apart(after)),
        ("the end of lists", &|| dedents(before) >= dedents(after)),
        ("definitions", &|| definitions(before) == definitions(after)),
        ("attributes", &|| attributes(before) == attributes(after)),
        ("tables", &|| {
            rows(before) <= rows(after) && rulers(before) == rulers(after)
        }),
        ("lists", &|| Items::new(before).are_in(&Items::new(after))),
        ("the place of attributes", &|| {
            places(before) == places(after)
        }),
        ("lines below a table or text", &|| {
            borders(before) == borders(after)
        }),
        ("components or alerts", &|| others(before) == others(after)),
        ("template tags", &same_tags),
        ("the place of tags", &same_places),
    ];
    let failed = checks.into_iter().find(|(_, is_same)| !is_same());
    failed.map(|(what, _)| what)
}

/// Whether everything that isn't Markdown is as it was, and where it was, after
/// `before` was formatted as `after`.
pub fn is_kept(before: &str, after: &str) -> bool {
    harm(before, after).is_none()
}

#[derive(Debug)]
struct Block {
    text: String,
    indent: usize,
    /// Whether text was right above and below it. That can mean something, so it's
    /// there again afterwards, whatever a formatter puts between them.
    above: bool,
    below: bool,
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

/// The imports and exports of a page in MDX, which go on until a blank line after which
/// they're whole.
fn modules(text: &str) -> Vec<Line> {
    let mut modules: Vec<Line> = Vec::new();
    for found in MODULES.find_iter(text) {
        let start = found.start();
        let follows = modules.last().is_none_or(|last| last.range.end <= start);
        let is_first = text[..start]
            .lines()
            .last()
            .is_none_or(|line| line.trim().is_empty());
        if !follows || !is_first {
            continue;
        }
        let rest = &text[start..];
        let mut ends = BLANK.find_iter(rest).map(|blank| blank.start());
        let whole = ends.find(|end| is_module(&rest[..*end]));
        let end = whole.or_else(|| is_module(rest).then(|| rest.trim_end().len()));
        modules.extend(end.map(|end| Line {
            range: start..start + end,
            indent: 0,
            kind: Kind::Module,
        }));
    }
    modules
}

/// Lines that follow each other, with the kinds of the first and the last.
fn blocks(text: &str, tags: &[Tag], modules: Vec<Line>) -> Vec<(Line, Kind)> {
    let mut lines = lines(text, tags);
    lines.retain(|line| {
        let is_in = |module: &Line| module.range.contains(&line.range.start);
        !modules.iter().any(is_in)
    });
    lines.extend(modules);
    lines.sort_by_key(|line| line.range.start);
    let mut blocks: Vec<(Line, Kind)> = Vec::new();
    for line in lines {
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
    pub fn new(text: &str, is_mdx: bool) -> Option<Self> {
        if text.contains(COMMENT) || text.contains(WORD) {
            return None;
        }
        let mut tags = tags(text);
        let languages = LANGUAGES
            .captures_iter(text)
            .filter_map(|found| found.get(1));
        let languages = languages.map(|found| Tag {
            range: found.range(),
            is_verbatim: false,
        });
        let is_apart = |language: &Tag| {
            let at = tags.partition_point(|tag| tag.range.end <= language.range.start);
            tags.get(at)
                .is_none_or(|tag| tag.range.start >= language.range.end)
        };
        let languages: Vec<_> = languages.filter(is_apart).collect();
        let found = tags.clone();
        tags.extend(languages);
        tags.sort_by_key(|tag| tag.range.start);
        let modules = if is_mdx { modules(text) } else { Vec::new() };
        let mut protected = Self {
            text: String::new(),
            blocks: Vec::new(),
            tags: Vec::new(),
        };
        let mut at = 0;
        for (line, last) in blocks(text, &found, modules) {
            let (above, below) = neighbors(text, &line);
            // Attributes would become part of the table or the code that they're for.
            let ends = above && line.kind == Kind::Attributes;
            let starts = !above && below && last == Kind::Attributes;
            // Space between the items of a list would change all of it.
            if (ends || starts) && line.indent > 0 {
                continue;
            }
            protected.push(text, at..line.range.start + line.indent, &tags);
            if ends {
                protected.text.push('\n');
            }
            protected.text += &comment(protected.blocks.len());
            if starts {
                protected.text.push('\n');
            }
            protected.blocks.push(Block {
                text: text[line.range.clone()].to_string(),
                indent: line.indent,
                above,
                below,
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
            // What's in a list goes by how far that is indented now.
            let is_moved = block.indent > 0 && margin.len() > block.indent
                || block.indent > MARGIN && margin.len() != block.indent;
            if !margin.trim().is_empty() || is_moved {
                return None;
            }
            text += &before[..start];
            if block.above {
                text.truncate(text.trim_end().len());
                text += newline;
            }
            text += &block.text;
            rest = after;
            if block.below {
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
            "::card\n\n  :::a\n  B\n  :::\n\n::\n",
        );
        // One in a text can end up on a line of its own.
        same("Some text {{ here }} is.\n", "Some text\n{{ here }}\nis.\n");
        same(":::note\n* a\n:::\n", ":::note\n\n- a\n\n:::\n");
        same("{: .note }\nText\n", "{: .note}\nText\n");
        same(
            "{% if a %}\n* a\n{% endif %}\n",
            "{% if a %}\n\n- a\n\n{% endif %}\n",
        );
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
        other(
            "A {{< b title=\"One two\" >}}\n",
            "A {{< b title=\"One\ntwo\" >}}\n",
        );
        other("{{ a \"b  c\" }}\n", "{{ a \"b c\" }}\n");
        other("::a\n* b\n::\n", "::a\n\n- b\n  ::\n");
        other("Term\n: One\n: Two\n", "Term : One : Two\n");
        other("A\n*[B]: C\n", "A *[B]: C\n");
        same("Term\n:   One *a*\n", "Term\n: One _a_\n");
        other("$a*b*c$ and\n", "$a_b_c$ and\n");
        other("$$\na*b*c\n$$\n", "$$\na_b_c\n$$\n");
        same("$5 and $6 *a*\n", "$5 and $6 _a_\n");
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
        let code = |indent: &str| format!("Term\n: One\n\n{indent}```\n{indent}a\n{indent}```\n");
        other(&code("  "), &code(""));
        same(&code("  "), &code("    "));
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
            let protected = Protected::new(text, false).unwrap();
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
            let protected = Protected::new(text, false).expect("something to protect");
            assert!(!protected.text.contains(['{', ':']), "{}", protected.text);
            assert_eq!(protected.restore(&protected.text).as_deref(), Some(text));
            assert_eq!(protected.restore("Nothing\n"), None);
        }
        assert!(Protected::new("# Only\n\n*Markdown*\n", false).is_none());
        let item = Protected::new("- a\n\n  {% b %}\n", false).unwrap();
        assert_eq!(item.restore("-    a\n\n     <!--posto-0-->\n"), None);
        // Closing tags stay out of lists, wherever a formatter has the comment.
        let list = Protected::new("* b\n{% end %}\n", false).unwrap();
        assert_eq!(list.text, "* b\n<!--posto-0-->\n");
        let restored = list.restore("- b\n\n<!--posto-0-->\n");
        assert_eq!(restored.as_deref(), Some("- b\n{% end %}\n"));
    }

    #[test]
    fn formatters_break_shortcodes_and_attributes() {
        other("{{< img\n  a=true\n>}}\n", "{{< img a=true\n\n> }}\n");
        other("{{< img a=true\n>}}\n", "{{< img a=true > }}\n");
        other("{{< a b c >}}\n", "{{< a bc >}}\n");
        same("{{< img\n  a=true\n>}}\n", "{{< img a=true >}}\n");
        same("<A b={{c:'d'}} />\n", "<A b={{ c: \"d\" }} />\n");
        other("[a](b){:c=\"_d\"}\n", "[a](b){:c=\"\\_d\"}\n");
        other("## T {#_a_b}\n", "## T {#\\_a_b}\n");
        other(
            "2. b\n:::note\n\nText\n\n:::\n",
            "2. b\n   :::note\n\nText\n\n:::\n",
        );
        other("- a\n| b |\n|---|\n", "- a | b | |---|\n");
        other("a\n:br\nb\n", "a :br b\n");
        same("a\n:br\nb\n", "a\n:br\nb\n");
        other("| a |\n|---|\nb\n", "| a |\n| --- |\n\nb\n");
        other("| a |\n|---|\nb\nc\n", "| a |\n| - |\nb c\n");
        other("a\n2. b\n", "a\n\n2. b\n");
        other("a\n1.\n", "a\n\n1.\n");
        same("1. a\n1. b\n", "1. a\n2. b\n");
        other("1. a\n   ---\n   b\n", "1. a\n   ---\n b\n");
        same("  :::a\n  b\n  :::\n", "  :::a\nb\n  :::\n");
        other("a\n\n<!-- b -->\n", "a\n<!-- b -->\n");
        other("a\n\n```\nb\n", "a\n\n```\nb\n```\n");
        same("~~~\nb\n~~~\n", "```\nb\n```\n");
        other("a :b{c=\"d e\"}\n", "a\n:b{c=\"d e\"}\n");
        other("a [b]{c=\"d e\"}\n", "a [b]{c=\"d\ne\"}\n");
        other("a :b\n", "a\n:b c\n");
        same("# A\n:b:`c`\n", "# A\n\n:b:`c`\n");
        other("a wouldn't\n", "a wouldn\\'t\n");
        other("https://a.b\n", "https://a\\.b\n");
        same("In 1986.\n", "In 1986\\.\n");
        other("a\n\n\n: b\n", "a\n\n: b\n");
        other("a|b\n-|-\n", "a|b\n\n-|-\n");
        other("|\u{a0}|\n", "| |\n");
        other("a\n    ---\n", "a\n\\---\n");
        same("* a\n\n* * *\n", "- a\n\n---\n");
        other("</A>\n3) a\n4) b\n", "</A>\n3) a 4) b\n");
        other("a\n\n*\n", "a\n\n-\n");
        other("+ a\n::b\n\n::\n\n* c\n", "- a\n::b\n\n::\n\n- c\n");
        other(
            "| a |\n|---|\n| b |\n    | c |\n",
            "| a |\n| --- |\n| b |\n\n    | c |\n",
        );
        other("a :\n", "a\n:\n");
        other("a :: b\n", "a\n:: b\n");
        other("a  \n: b\n", "a\\\n: b\n");
        same("a | b\n-|-\n", "| a | b |\n| --- | --- |\n");
    }

    #[test]
    fn components_of_mdc_stay_as_they_are() {
        let fields = "::a\n---\nb:\n  c: 'd'\n  e: |\n    f\n     g\n---\n::\n";
        same(fields, fields);
        same(fields, &fields.replace("---\nb", "---\n\nb"));
        other(fields, &fields.replace("  c", "c"));
        other(fields, &fields.replace("     g", "    g"));
        let nested = "::a\n\n  ::b\n  x\n\n    ::c\n    y\n    ::\n  ::\n::\n";
        other(nested, &nested.replace("  ::b\n  x", "::b\nx"));
        other("::a{b='c\"}\n::\n", "::a{b=\"c\"}\n::\n");
        let protected = Protected::new(fields, false).unwrap();
        assert_eq!(protected.restore(&protected.text).as_deref(), Some(fields));
        other("## A {/*b*/}\n", "## A {/_b_/}\n");
    }

    #[test]
    fn what_is_in_a_quote_is_kept_too() {
        other("> Text\n> {: .note}\n", "> Text {: .note}\n");
        other("> * a\n> {.x}\n", "> - a\n>   {.x}\n");
        other("> > q\n> {.x}\n", "> > q\n> > {.x}\n");
        other("- a\n\n    * b\n    {.x}\n", "- a\n\n  - b\n    {.x}\n");
        other("> Term\n> : Def\n", "> Term : Def\n");
        other("> :::note\n> Text\n> :::\n", "> :::note Text :::\n");
        other(
            "- Term\n\n    : Def\n    : Two\n",
            "- Term\n\n  : Def : Two\n",
        );
        same("> * a\n> * b\n", "> - a\n> - b\n");
    }

    #[test]
    fn tables_and_backslashes_stay() {
        other("`a`|b\n---|---\n`c`|d\n", "`a`|b ---|--- `c`|d\n");
        same(
            "`a`|b\n---|---\n`c`|d\n",
            "| `a` | b |\n| --- | --- |\n| `c` | d |\n",
        );
        other(
            "`a`|b\n---|---\nText\n{.c}\n",
            "| `a` | b |\n| --- | --- |\n\nText\n{.c}\n",
        );
        other("- a\n+ b\n", "- a\n\n* b\n");
        other(":::a\n1. b\n:::\n", ":::a\n\n1. b\n   :::\n");
        other("\\--flag \\\"a\\\"\n", "--flag \"a\"\n");
        same("a_b\n", "a\\_b\n");
    }

    #[test]
    fn code_and_modules_are_protected() {
        let text = "import A from 'a'\n\nexport const b = () => {\n  const c = 1\n\n  return c\n}\n\n- d\n\n  ```js {3} e\n  f\n  ```\n";
        let protected = Protected::new(text, true).unwrap();
        let expected = "<!--posto-0-->\n\n<!--posto-1-->\n\n- d\n\n  ```PostoTag0Q\n  f\n  ```\n";
        assert_eq!(protected.text, expected);
        assert_eq!(protected.restore(expected).as_deref(), Some(text));
        // What isn't whole stays what it is, as does a text that starts like one.
        assert!(Protected::new("export const a = {\n", true).is_none());
        assert!(Protected::new("import taxes\n", false).is_none());
    }
}
