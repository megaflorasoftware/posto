//! Keeping what isn't Markdown from formatters that take it for Markdown.
//!
//! Most of them know nothing of template tags, shortcodes and MDC. They make a
//! heading of `::card` with `---` below it, emphasis of a `*` in a tag, and part of a
//! list of the tag that's right below it, which then closes in there. [`is_kept`]
//! says whether that happened, and [`Protected`] puts something in the place of the
//! tags that every formatter leaves alone.

use regex::Regex;
use std::sync::LazyLock;

/// Tags of Hugo, Zola, Jekyll, Eleventy and other templates.
const TEMPLATE: &str = r"\{\{[\s\S]*?\}\}|\{%[\s\S]*?%\}|\{#[^\n]*?#\}";

static TEMPLATES: LazyLock<Regex> = LazyLock::new(|| Regex::new(TEMPLATE).expect("pattern"));

/// Lines that are for something else than Markdown as a whole: tags with nothing
/// beside them, the attributes that Jekyll takes for the block next to them, and
/// `::name` as in MDC and directives, which can have YAML below it.
static LINES: LazyLock<Regex> = LazyLock::new(|| {
    let tags = format!(r"(?:(?:{TEMPLATE})[ \t]*)+");
    let container = r":{2,}[^\n]*?(?:\r?\n[ \t]*---[ \t]*\r?\n(?:[^\n]*\n)*?[ \t]*---)?";
    let pattern = format!(r"(?m)^([ \t]*)({tags}|\{{:[^}}\n]*\}}|{container})[ \t]*\r?$");
    Regex::new(&pattern).expect("pattern")
});

/// Where content goes in an MDC component: `#footer`.
static SLOTS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^([ \t]*)(#[\w-]+)[ \t]*\r?$").expect("pattern"));

/// What else has to stay, wherever it is: components, and what makes a quote an alert.
static OTHERS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"</?[A-Z][\w.]*|\[!\w+\][ \t]*\r?\n").expect("pattern"));

/// The most that Markdown has before a line without it meaning anything.
const MARGIN: usize = 3;

/// A line that isn't Markdown.
#[derive(Debug, PartialEq)]
struct Line<'a> {
    start: usize,
    end: usize,
    indent: usize,
    text: &'a str,
}

impl Line<'_> {
    /// Attributes are for what they're next to.
    fn is_attributes(&self) -> bool {
        self.text.starts_with("{:")
    }

    fn is_container(&self) -> bool {
        self.text.starts_with([':', '#'])
    }

    /// Whether it's in something else at another place. Containers can be anywhere
    /// that isn't code.
    fn is_moved_to(&self, indent: usize) -> bool {
        match self.is_container() {
            true => self.indent <= MARGIN && indent > MARGIN,
            false => self.indent != indent,
        }
    }
}

fn lines(text: &str) -> Vec<Line<'_>> {
    let slots = text.contains("::").then(|| SLOTS.captures_iter(text));
    let found = LINES
        .captures_iter(text)
        .chain(slots.into_iter().flatten())
        .map(|found| {
            let (indent, line) = (found.get(1), found.get(2));
            let line = line.expect("in the pattern");
            Line {
                start: indent.map_or(line.start(), |indent| indent.start()),
                end: line.end(),
                indent: indent.map_or(0, |indent| indent.len()),
                text: line.as_str(),
            }
        });
    let mut lines: Vec<_> = found.collect();
    lines.sort_by_key(|line| line.start);
    // YAML in a component can have what looks like a slot, which is a comment.
    let mut end = 0;
    lines.retain(|line| {
        let is_own = line.start >= end;
        end = end.max(line.end);
        is_own
    });
    lines
}

/// Without what formatters may change in a tag.
fn plain(tag: &str) -> String {
    tag.chars()
        .filter(|ch| !ch.is_whitespace() && !matches!(ch, '"' | '\''))
        .collect()
}

fn all(pattern: &Regex, text: &str) -> Vec<String> {
    pattern
        .find_iter(text)
        .map(|found| plain(found.as_str()))
        .collect()
}

/// Whether there's a line of text right above and below `line`.
fn neighbors(text: &str, line: &Line) -> (bool, bool) {
    let is_text = |line: Option<&str>| line.is_some_and(|line| !line.trim().is_empty());
    let above = text[..line.start].strip_suffix('\n');
    let below = text[line.end..].split_once('\n').map(|(_, below)| below);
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

/// Whether everything that isn't Markdown is as it was, and where it was, after
/// `before` was formatted as `after`. All words have to be there as well.
pub fn is_kept(before: &str, after: &str) -> bool {
    if !letters(before).eq(letters(after))
        || all(&TEMPLATES, before) != all(&TEMPLATES, after)
        || all(&OTHERS, before) != all(&OTHERS, after)
    {
        return false;
    }
    let mut left = lines(after).into_iter();
    // Wrapping can leave a tag of a text on a line by itself, so there can be more.
    lines(before).iter().all(|line| {
        let same = left.find(|other| plain(other.text) == plain(line.text));
        same.is_some_and(|other| {
            !line.is_moved_to(other.indent)
                && (!line.is_attributes() || neighbors(before, line) == neighbors(after, &other))
        })
    })
}

/// Which side of Jekyll's attributes their text is on, if they can be in its line.
fn place_of(text: &str, line: &Line) -> Option<Place> {
    let (above, below) = neighbors(text, line);
    let next = text[line.end..]
        .split_once('\n')
        .map_or("", |(_, below)| below);
    match (above, below) {
        (true, _) => Some(Place::Below),
        // A word before it would make a text of a heading or a list.
        (false, true) if next.starts_with(char::is_alphabetic) => Some(Place::Above),
        _ => None,
    }
}

/// A text with something else in the place of what isn't Markdown.
#[derive(Debug)]
pub struct Protected {
    /// What to format.
    pub text: String,
    /// Lines that follow each other, and how far the first is indented.
    lines: Vec<(String, usize)>,
    tags: Vec<Tag>,
}

#[derive(Debug)]
struct Tag {
    text: String,
    place: Place,
}

/// Where a tag goes in the line that has the word for it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Inside,
    /// On the line below, as the attributes of what's in this one.
    Below,
    Above,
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

impl Protected {
    /// `None` when there's nothing to protect, or no way to.
    pub fn new(text: &str) -> Option<Self> {
        if text.contains(COMMENT) || text.contains(WORD) {
            return None;
        }
        // Lines right below each other stay that way.
        let mut groups: Vec<Line> = Vec::new();
        for line in lines(text) {
            let follows = |last: &&mut Line| {
                let between = &text[last.end..line.start];
                between.trim().is_empty() && between.matches('\n').count() == 1
            };
            match groups.last_mut().filter(follows) {
                Some(last) => last.end = line.end,
                None => groups.push(line),
            }
        }
        let mut protected = Self {
            text: String::new(),
            lines: Vec::new(),
            tags: Vec::new(),
        };
        let mut at = 0;
        for group in groups {
            let kept = &text[group.start..group.end];
            let is_attributes = kept.lines().all(|line| line.trim_start().starts_with("{:"));
            if let Some(place) = is_attributes.then(|| place_of(text, &group)).flatten() {
                // Together with its text, so that nothing gets between them.
                let gap = &text[at..group.start];
                protected.push(match place {
                    Place::Below => gap.strip_suffix('\n').unwrap_or(gap),
                    _ => gap,
                });
                let word = protected.word_for(kept, place);
                match place {
                    Place::Below => protected.text += &format!(" {word}"),
                    _ => protected.text += &format!("{word} "),
                }
                at = match place {
                    Place::Above => group.end + text[group.end..].find('\n').map_or(0, |at| at + 1),
                    _ => group.end,
                };
                continue;
            }
            protected.push(&text[at..group.start + group.indent]);
            protected.text += &comment(protected.lines.len());
            protected.lines.push((kept.to_string(), group.indent));
            at = group.end;
        }
        protected.push(&text[at..]);
        let is_any = !protected.lines.is_empty() || !protected.tags.is_empty();
        is_any.then_some(protected)
    }

    /// Adds text with other tags in it.
    fn push(&mut self, text: &str) {
        let mut at = 0;
        for tag in TEMPLATES.find_iter(text) {
            self.text += &text[at..tag.start()];
            let word = self.word_for(tag.as_str(), Place::Inside);
            self.text += &word;
            at = tag.end();
        }
        self.text += &text[at..];
    }

    fn word_for(&mut self, text: &str, place: Place) -> String {
        let text = text.to_string();
        self.tags.push(Tag { text, place });
        word(self.tags.len() - 1)
    }

    /// Puts everything back in the formatted text. `None` if not all of it is there.
    pub fn restore(&self, formatted: &str) -> Option<String> {
        let mut text = String::with_capacity(formatted.len());
        let mut rest = formatted;
        for (index, (kept, indent)) in self.lines.iter().enumerate() {
            let (before, after) = rest.split_once(&comment(index))?;
            let start = before.rfind('\n').map_or(0, |at| at + 1);
            let margin = &before[start..];
            // In a list its place depends on the list.
            let is_moved = *indent > MARGIN && margin.len() != *indent;
            if !margin.trim().is_empty() || is_moved {
                return None;
            }
            text += &before[..start];
            text += kept;
            rest = after;
        }
        text += rest;
        for (index, tag) in self.tags.iter().enumerate() {
            let (before, after) = text.split_once(&word(index))?;
            let kept = &tag.text;
            text = match tag.place {
                Place::Inside => format!("{before}{kept}{after}"),
                Place::Below => format!("{}\n{kept}{after}", before.trim_end()),
                Place::Above => format!("{before}{kept}\n{}", after.trim_start()),
            };
        }
        (!text.contains(COMMENT) && !text.contains(WORD)).then_some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatting_may_change_the_markdown() {
        let same = |before: &str, after: &str| assert!(is_kept(before, after), "{after}");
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
            "{% raw %}\n* a\n{% endraw %}\n",
            "{% raw %}\n\n- a\n\n{% endraw %}\n",
        );
    }

    #[test]
    fn it_may_not_change_the_rest() {
        let other = |before: &str, after: &str| assert!(!is_kept(before, after), "{after}");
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
        other("> [!NOTE]\n> Text\n", "> [!NOTE] Text\n");
        other("<Card>a</Card>\n", "a\n");
        other("All of it\n", "All it\n");
    }

    #[test]
    fn attributes_stay_with_their_text() {
        let text = "{: .note }\nText\n\n## A\n{: #b}\n\n* c\n{: .d}\n\n{% e %}\n{: .f}\n";
        let protected = Protected::new(text).unwrap();
        assert_eq!(
            protected.text,
            "PostoTag0Q Text\n\n## A PostoTag1Q\n\n* c PostoTag2Q\n\n<!--posto-0-->\n"
        );
        assert_eq!(protected.restore(&protected.text).as_deref(), Some(text));
        let formatted = protected.text.replace("* c ", "- c\n");
        let restored = protected.restore(&formatted).unwrap();
        assert_eq!(restored, text.replace("* c", "- c"));
        assert!(is_kept(text, &restored));
    }

    #[test]
    fn what_is_protected_comes_back() {
        for text in [
            "{{% a %}}\n* b\n{{% /a %}}\n",
            "{{< tabs >}}\n{{< tab \"One\" >}}\nText\n{{< /tab >}}\n{{< /tabs >}}\n",
            "::a\n---\nb: 1\n# note\n---\n#footer\nMore {{ x }}\n::\n\n[a]({% b c_d %})\n",
            "- a\n\n  {{< b >}}\n",
        ] {
            let protected = Protected::new(text).expect("something to protect");
            assert!(lines(&protected.text).is_empty(), "{}", protected.text);
            assert!(!protected.text.contains('{'), "{}", protected.text);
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
