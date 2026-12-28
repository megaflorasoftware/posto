//! What only Jekyll makes of a page. Its parser, kramdown, takes some Markdown for text that
//! others don't, and the other way around, mostly where there's no blank line.

use regex::Regex;
use std::sync::LazyLock;

/// What kramdown has another meaning for, or takes as it is, and others don't. `None` if
/// there's something that can't be compared.
pub fn own_meaning(text: &str) -> Option<Vec<String>> {
    static HTML: LazyLock<Regex> = LazyLock::new(|| {
        let names = "address|article|aside|blockquote|body|center|dd|details|dialog|dir|div|dl|dt|\
            fieldset|figcaption|figure|footer|form|h[1-6]|header|iframe|li|main|menu|nav|noscript|\
            object|ol|p|pre|script|section|style|summary|table|tbody|td|tfoot|th|thead|tr|ul|video";
        Regex::new(&format!(r"(?mi)^[ \t]*<({names})\b[^>]*>")).expect("a pattern")
    });
    // `^` ends a list, a line of `---|` can start a table, and an empty item right below a
    // text is part of it, or makes a heading of it. Options are about all the rest.
    static OTHERS: LazyLock<Regex> = LazyLock::new(|| {
        let others = [
            r"^[ \t>]*\^[ \t]*$",
            r"^[ \t>]*(?:[-*+]|\d+[.)])[ \t]*$",
            r"^[ \t]*>[ ]?\t",
            r"^[ \t]*:[ \t]+$",
            r"\{::options\b",
            r"(?:\A|\n[ \t]*\n)[ \t]*\|[-+=:| \t]*[-=][-+=:| \t]*(?:\n|\z)",
        ];
        Regex::new(&format!("(?m){}", others.join("|"))).expect("a pattern")
    });
    // Items of both kinds, without a blank line between them.
    static NUMBERED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[ \t>]*\d+[.)][ \t]").expect("a pattern"));
    static DOTTED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[ \t>]*[-*+][ \t]").expect("a pattern"));
    static CODE_TAGS: LazyLock<Regex> = LazyLock::new(|| {
        let tags = ["code", "kbd", "samp", "var", "option", "tt"];
        let tags = tags.map(|tag| format!(r"<{tag}\b[^>]*>[\s\S]*?</{tag}>"));
        Regex::new(&tags.join("|")).expect("a pattern")
    });
    static COMMENTS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"<!--[\s\S]*?-->").expect("a pattern"));
    static DEFINITIONS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?m)^ {0,3}\[[^\]\n]+\]:[ \t]+\S").expect("a pattern"));
    static EXTENSIONS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\{::[^}]*[^}/]\}[\s\S]*?\{:/[^}]*\}").expect("a pattern"));
    static RULE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:[ \t]*>)* {0,3}(?:(?:\*[ \t]*){3,}|(?:-[ \t]*){3,}|(?:_[ \t]*){3,})$")
            .expect("a pattern")
    });
    let (text, mut found) = without_code(text);
    let text = text.as_str();
    let lines: Vec<_> = text.lines().collect();
    let is_mixed = lines.windows(2).any(|pair| {
        let margin = |line: &str| line.len() - line.trim_start().len();
        let text = NUMBERED.find(pair[0]).map_or(0, |marker| marker.end());
        NUMBERED.is_match(pair[0]) && DOTTED.is_match(pair[1]) && margin(pair[1]) < text
            || DOTTED.is_match(pair[0]) && NUMBERED.is_match(pair[1])
            // What's right below HTML, and a table right below a text.
            || pair[0].trim_start().starts_with("</") && (DOTTED.is_match(pair[1]) || NUMBERED.is_match(pair[1]))
            || pair[1].trim_start().starts_with('|')
                && !pair[0].trim().is_empty()
                && !pair[0].contains('|')
    });
    let is_inside = |line: &str| line.starts_with("    ") || line.starts_with('\t');
    // It's code there, and text to others.
    let is_defined = lines.windows(2).any(|pair| {
        DEFINITIONS.is_match(pair[0]) && is_inside(pair[1]) && !pair[1].trim().is_empty()
    });
    if is_mixed || is_defined || OTHERS.is_match(text) {
        return None;
    }
    let extensions = EXTENSIONS.find_iter(text);
    found.extend(extensions.map(|extension| extension.as_str().to_string()));
    // What's right below these is part of them there.
    let is_quote = |line: &str| line.trim_start().starts_with('>');
    let is_item = |line: &str| NUMBERED.is_match(line) || DOTTED.is_match(line);
    let is_block = |line: &str| line.starts_with("```") || line.starts_with(['~', '#', '<', '>']);
    let joined = lines.windows(2).filter(|pair| {
        let (above, line) = (pair[0], pair[1]);
        let is_text = !above.trim().is_empty() && !line.trim().is_empty();
        let is_code = is_inside(above) && !is_inside(line);
        let is_below_text = !above.trim_matches([' ', '\t', '>']).is_empty();
        is_text
            && (RULE.is_match(line) && is_below_text
                || is_quote(above) && !is_quote(line)
                || is_code && !is_item(above) && !is_item(line)
                || is_block(line) && (is_item(above) || above.starts_with([' ', ':']))
                || is_item(line) && above.starts_with(':'))
    });
    found.push(joined.count().to_string());
    // A comment in a text is part of it, with what's below. So is one that a text starts with.
    found.extend(COMMENTS.find_iter(text).map(|comment| {
        let above = text[..comment.start()].trim_end_matches([' ', '\t']);
        let above = above.strip_suffix('\n').unwrap_or(above);
        let below = text[comment.end()..].trim_start_matches([' ', '\t']);
        let below = below.strip_prefix('\n').unwrap_or(below);
        let has_above = above
            .lines()
            .next_back()
            .is_some_and(|line| !line.trim().is_empty());
        let has_below = below
            .lines()
            .next()
            .is_some_and(|line| !line.trim().is_empty());
        let is_inside = has_above && !above.ends_with('\n') && has_below;
        let mut rest = text[comment.end()..]
            .lines()
            .map(|line| !line.trim().is_empty());
        let is_first = text[..comment.start()]
            .rsplit('\n')
            .next()
            .is_some_and(|line| line.trim().is_empty());
        let goes_on = is_first && rest.next() == Some(true) && rest.next() == Some(true);
        format!("{is_inside} {goes_on}")
    }));
    found.push(DEFINITIONS.find_iter(text).count().to_string());
    // HTML at the start of a line isn't in the text above it.
    let html = lines
        .iter()
        .filter(|line| line.trim_start().starts_with('<'));
    found.push(html.count().to_string());
    // Notes, headings with a line of dashes, and tables have to be apart from what's there.
    let is_text = |line: &str| !line.trim().is_empty();
    let is_ruler = |line: &str| {
        let line = line.trim();
        !line.is_empty() && (line.trim_matches('=').is_empty() || line.trim_matches('-').is_empty())
    };
    let near = (1..lines.len()).filter(|at| {
        let first = at.checked_sub(2).map_or("", |first| lines[first]);
        let (above, line) = (lines[at - 1], lines[*at]);
        let has_cells = |line: &str| line.contains('|');
        let has_math = above.trim_end().ends_with("$$") || line.trim_start().starts_with("$$");
        is_text(first) && is_text(above) && is_ruler(line)
            || is_text(above) && line.starts_with("[^")
            || above.starts_with("[^")
                && above.contains("]:")
                && line.starts_with(|ch: char| !ch.is_whitespace())
            || is_text(above) && is_text(line) && (has_cells(above) || has_cells(line) || has_math)
            || above.trim_start().starts_with("```") && is_item(line)
    });
    found.push(near.count().to_string());
    // Formatters write one before what's no mark to them.
    found.push(text.matches("\\*").count().to_string());
    // Marks in these are part of the text there.
    found.extend(
        CODE_TAGS
            .find_iter(text)
            .map(|tag| tag.as_str().to_string()),
    );
    // Code can have `|` in it there.
    let lines = lines.iter().filter(|line| has_cells_in_code(line));
    found.extend(lines.map(|line| line.trim().to_string()));
    let mut at = 0;
    while let Some(tag) = HTML.captures_at(text, at) {
        let (whole, name) = (tag.get(0)?, tag.get(1)?.as_str());
        let end = match whole.as_str().contains("markdown=") {
            true => whole.end(),
            false => end_of_element(text, whole.start(), name),
        };
        found.push(without_blank_lines(&text[whole.start()..end]));
        at = end.max(whole.start() + 1);
    }
    Some(found)
}

/// Whether there's a `|` in the code of a line.
fn has_cells_in_code(line: &str) -> bool {
    let mut rest = line;
    while let Some(start) = rest.find('`') {
        let code = rest[start..].trim_start_matches('`');
        let sign = &rest[start..rest.len() - code.len()];
        // As many as it starts with, and no more.
        let ends = code
            .match_indices(sign)
            .map(|(at, _)| at)
            .find(|at| !code[..*at].ends_with('`') && !code[at + sign.len()..].starts_with('`'));
        let Some(end) = ends else {
            rest = code;
            continue;
        };
        if code[..end].contains('|') {
            return true;
        }
        rest = &code[end + sign.len()..];
    }
    false
}

/// An element without what it doesn't show: blank lines, and how far in its lines are.
fn without_blank_lines(element: &str) -> String {
    static EXACT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)<(?:pre|textarea|script|style)\b|\{%-?\s*(?:highlight|raw)\b")
            .expect("a pattern")
    });
    if EXACT.is_match(element) {
        return element.to_string();
    }
    // How far in it starts counts.
    let mut lines = element.lines();
    let first = lines.next().unwrap_or_default();
    let rest = lines.map(str::trim).filter(|line| !line.is_empty());
    let lines: Vec<_> = std::iter::once(first).chain(rest).collect();
    lines.join("\n")
}

/// Where the element ends that starts at `start`, with all that's in it.
fn end_of_element(text: &str, start: usize, name: &str) -> usize {
    let name = name.to_ascii_lowercase();
    let lower = text[start..].to_ascii_lowercase();
    let mut depth = 0_usize;
    for (at, _) in lower.match_indices(&name) {
        let ends = !lower[at + name.len()..].starts_with(|ch: char| ch.is_alphanumeric());
        if !ends {
            continue;
        }
        if lower[..at].ends_with("</") {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                let close = lower[at..]
                    .find('>')
                    .map_or(lower.len(), |close| at + close + 1);
                return start + close;
            }
        } else if lower[..at].ends_with('<') {
            depth += 1;
        }
    }
    text.len()
}

/// The text with blank lines in the place of code, and the code that isn't any there, as it
/// has more than a language in its first line.
fn without_code(text: &str) -> (String, Vec<String>) {
    static OPENS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[ \t>]*(?:`{3,}[^`]*|~{3,}.*)$").expect("a pattern"));
    let sign = |line: &str| {
        let line = line.trim_start_matches([' ', '\t', '>']);
        let first = line.chars().next().unwrap_or(' ');
        let rest = line.trim_start_matches(first);
        (first, line.len() - rest.len(), rest.trim().to_string())
    };
    let mut lines: Vec<&str> = text.lines().collect();
    let mut found = Vec::new();
    let mut at = 0;
    while at < lines.len() {
        if !OPENS.is_match(lines[at]) {
            at += 1;
            continue;
        }
        let (mark, length, language) = sign(lines[at]);
        let closes = |line: &&str| {
            let (own, count, rest) = sign(line);
            own == mark && count >= length && rest.is_empty()
        };
        let Some(end) = lines[at + 1..].iter().position(closes) else {
            break;
        };
        let end = at + 1 + end;
        if language.contains([' ', '\t']) {
            found.push(format!("{mark}{length}{language}"));
            found.push(lines[at + 1..=end].join("\n"));
            let is_text = |at: Option<usize>| {
                at.and_then(|at| lines.get(at))
                    .is_some_and(|line| !line.trim().is_empty())
            };
            let near = (is_text(at.checked_sub(1)), is_text(Some(end + 1)));
            found.push(format!("{near:?}"));
        }
        lines[at + 1..end].fill("");
        at = end + 1;
    }
    (lines.join("\n"), found)
}
