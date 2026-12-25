//! Whether an address in a site's text is one that a redirect leads away from.
//! Every framework, host and plugin has its own way to write those, in a config
//! or in a page's frontmatter, so this goes by the names around the address.
//! The `_redirects` and `_headers` files of Netlify and Cloudflare Pages have
//! lines of addresses instead.

use crate::media::addresses::Rewritten;
use regex::Regex;
use std::ops::Range;
use std::sync::LazyLock;

/// What a page's address is there for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Purpose {
    /// It leads to the page, or has a redirect lead there.
    Link,
    /// A redirect leads away from it, so it stays what it was.
    Former,
    Unclear,
}

const QUOTES: [char; 3] = ['"', '\'', '`'];

/// The name of what's set to a value that starts after `before`: `from` for
/// `"from": ` and for `from = `.
fn name_of_value(before: &str) -> Option<&str> {
    let before = before.trim_end();
    let name = before.strip_suffix([':', '='])?.trim_end();
    if let Some(name) = name.strip_suffix(QUOTES) {
        return name.rfind(QUOTES).map(|start| &name[start + 1..]);
    }
    let start = name.rfind(|c: char| !(c.is_alphanumeric() || "_-$".contains(c)));
    Some(start.map_or(name, |start| {
        let next = name[start..].chars().next().map_or(0, char::len_utf8);
        &name[start + next..]
    }))
}

/// Where the bracket is that's still open at the end of `before`.
fn opening(before: &str) -> Option<usize> {
    let mut depth = 0;
    let mut end = before.len();
    while let Some((at, c)) = before[..end].char_indices().next_back() {
        end = at;
        match c {
            ']' | '}' | ')' => depth += 1,
            '[' | '{' | '(' if depth == 0 => return Some(at),
            '[' | '{' | '(' => depth -= 1,
            // What's in quotes is skipped. An apostrophe has no other one.
            _ if QUOTES.contains(&c) => {
                let line = before[..at].rfind('\n').map_or(0, |line| line + 1);
                end = before[line..at].rfind(c).map_or(at, |quote| line + quote);
            }
            _ => {}
        }
    }
    None
}

fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |line| line + 1)
}

fn indentation(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// The lines above the last one of `before`, from the nearest, without comments
/// and blank ones.
fn lines_above(before: &str) -> impl Iterator<Item = &str> {
    let above = &before[..line_start(before, before.len())];
    let lines = above.lines().rev().map(|line| match line.split_once(" #") {
        Some((line, _)) => line.trim_end(),
        None => line.trim_end(),
    });
    lines.filter(|line| !line.is_empty() && !line.trim_start().starts_with('#'))
}

/// The name of the list that has a value after `before` as an item.
fn name_of_list(before: &str) -> Option<&str> {
    let line = &before[line_start(before, before.len())..];
    if line.trim() == "-" {
        let depth = indentation(line);
        let mut above = lines_above(before);
        let list = above.find(|line| {
            let is_item = line.trim_start().starts_with('-');
            indentation(line) < depth || (indentation(line) == depth && !is_item)
        });
        return name_of_value(list?.trim_start_matches([' ', '-']));
    }
    let mut before = before;
    while before.trim_end().ends_with(['[', ',']) {
        let list = opening(before).filter(|at| before[*at..].starts_with('['))?;
        before = &before[..list];
        if let Some(name) = name_of_value(before) {
            return Some(name);
        }
    }
    None
}

/// Whether what has a key after `before` in it is called redirects.
fn is_in_redirects(before: &str) -> bool {
    let says_so = |line: &str| line.to_lowercase().contains("redirect");
    let mut inside = before;
    while let Some(at) = opening(inside) {
        if says_so(&inside[line_start(inside, at)..at]) {
            return true;
        }
        inside = &inside[..at];
    }
    let mut depth = indentation(&before[line_start(before, before.len())..]);
    for line in lines_above(before) {
        let is_table = line.starts_with('[') && line.ends_with(']');
        if is_table || (indentation(line) < depth && line.ends_with(':')) {
            if is_table || says_so(line) {
                return says_so(line);
            }
            depth = indentation(line);
        }
    }
    false
}

/// The record with a value between `before` and `after`: what's in the same
/// braces, or in the lines around it.
fn record(before: &str, after: &str) -> (usize, usize) {
    let start = opening(before).filter(|at| before[*at..].starts_with('{'));
    if let Some(start) = start {
        let mut depth = 0;
        let end = after.find(|c| {
            depth += i32::from(c == '{') - i32::from(c == '}');
            depth < 0
        });
        return (start, end.unwrap_or(after.len()));
    }
    let is_first = |line: &str| line.trim_start().starts_with(['-', '[']);
    let mut start = line_start(before, before.len());
    while start > 0 && !is_first(&before[start..]) {
        let above = line_start(before, start - 1);
        if before[above..start].trim().is_empty() {
            break;
        }
        start = above;
    }
    let mut end = 0;
    for (number, line) in after.split_inclusive('\n').enumerate() {
        if number > 0 && (line.trim().is_empty() || is_first(line)) {
            break;
        }
        end += line.len();
    }
    (start, end)
}

/// What the address between `before` and `after` is there for. A quote around it
/// is in those.
pub(crate) fn purpose(before: &str, after: &str) -> Purpose {
    static DESTINATION: LazyLock<Regex> = LazyLock::new(|| {
        let names =
            "destination|to|toPath|target|redirect|redirectTo|redirect_to|status|statusCode";
        Regex::new(&format!(r#"(?i)(?:^|[\s{{,"'])(?:{names})["']?\s*[:=]"#)).expect("destinations")
    });
    static REDIRECT: LazyLock<Regex> = LazyLock::new(|| {
        let names = "destination|redirect|redirectTo|redirect_to";
        Regex::new(&format!(r#"(?i)(?:^|[\s{{,"'])(?:{names})["']?\s*[:=]"#)).expect("redirects")
    });
    let quote = before.chars().next_back().filter(|c| QUOTES.contains(c));
    let before = quote.map_or(before, |_| &before[..before.len() - 1]);
    let (rest, after) = match quote {
        Some(quote) => after.split_once(quote).unwrap_or((after, "")),
        None => after.split_at(after.find(char::is_whitespace).unwrap_or(after.len())),
    };

    // Not the middle of `a ? '/b' : '/c'`.
    let line = before[line_start(before, before.len())..].trim_end();
    let can_be_key = line.is_empty() || line.ends_with(['{', ',', '-']);
    let value = match quote {
        Some(_) => after.trim_start().strip_prefix([':', '=']),
        None => rest.ends_with(':').then_some(after),
    };
    if let Some(value) = value.filter(|_| can_be_key) {
        if is_in_redirects(before) {
            return Purpose::Former;
        }
        let value = value.trim_start_matches([' ', '\t']);
        if let Some(inside) = value.strip_prefix('{') {
            let (_, end) = record("{", inside);
            return match DESTINATION.is_match(&inside[..end]) {
                true => Purpose::Former,
                false => Purpose::Link,
            };
        }
        let value = value.trim_start_matches(QUOTES);
        return match value.starts_with('/') || value.starts_with("http") {
            true => Purpose::Unclear,
            false => Purpose::Link,
        };
    }

    let Some(name) = name_of_value(before).or_else(|| name_of_list(before)) else {
        return Purpose::Link;
    };
    let has = |names: &Regex| {
        let (start, end) = record(before, after);
        names.is_match(&before[start..]) || names.is_match(&after[..end])
    };
    match name.to_lowercase().replace(['_', '-'], "").as_str() {
        "alias" | "aliases" | "redirectfrom" => Purpose::Former,
        "source" | "from" | "frompath" if has(&DESTINATION) => Purpose::Former,
        "source" | "from" | "frompath" | "redirects" => Purpose::Unclear,
        // Those of a router.
        "route" | "path" if has(&REDIRECT) => Purpose::Former,
        _ => Purpose::Link,
    }
}

/// A file with an address or two on each line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HostFile {
    Redirects,
    Headers,
}

/// What a line's address is after a rename.
pub(crate) enum Follow {
    Moved(String),
    Unsure,
}

impl HostFile {
    pub fn of(path: &str) -> Option<Self> {
        match path.rsplit('/').next()? {
            "_redirects" => Some(Self::Redirects),
            "_headers" => Some(Self::Headers),
            _ => None,
        }
    }

    /// Changes where redirects lead by `follow`, which knows the addresses from
    /// the top of the site that are about something else now. What it says of
    /// the rest of a line is only reported.
    pub fn rewrite(self, text: &str, follow: impl Fn(&str) -> Option<Follow>) -> Rewritten {
        let mut rewritten = Rewritten::default();
        let mut done = 0;
        let mut start = 0;
        for line in text.split_inclusive('\n') {
            let words = words(line);
            let address = match self {
                Self::Redirects => destination(line, &words),
                // Those with a space in front are headers.
                Self::Headers => words.first().filter(|word| word.start == 0),
            };
            let at = start;
            start += line.len();
            let Some(address) = address else { continue };
            let (origin, path) = split_origin(&line[address.clone()]);
            let next = match follow(path) {
                None => continue,
                Some(Follow::Moved(next)) if origin.is_empty() && self == Self::Redirects => next,
                Some(_) => {
                    rewritten.unsure = true;
                    continue;
                }
            };
            if is_same_page(&line[words[0].clone()], &next) {
                rewritten.unsure = true;
                continue;
            }
            rewritten.text.push_str(&text[done..at + address.start]);
            rewritten.text.push_str(&next);
            rewritten.count += 1;
            done = at + address.end;
        }
        rewritten.text.push_str(&text[done..]);
        rewritten
    }
}

/// The words of a line before any comment.
fn words(line: &str) -> Vec<Range<usize>> {
    let mut words = Vec::new();
    let mut end = 0;
    for word in line.split_whitespace() {
        let start = end + line[end..].find(word).unwrap_or(0);
        end = start + word.len();
        if word.starts_with('#') {
            break;
        }
        words.push(start..end);
    }
    words
}

/// Where a redirect leads: the first address after the one it leads from. What
/// can be in between are parameters, such as `id=:id`.
fn destination<'w>(line: &str, words: &'w [Range<usize>]) -> Option<&'w Range<usize>> {
    let is_address = |word: &&Range<usize>| {
        let (origin, path) = split_origin(&line[(*word).clone()]);
        !origin.is_empty() || path.starts_with('/')
    };
    words.iter().skip(1).find(is_address)
}

/// `https://example.org` and `/first/` of `https://example.org/first/`.
fn split_origin(address: &str) -> (&str, &str) {
    let is_url = address.starts_with("http://") || address.starts_with("https://");
    let host = address.find("://").filter(|_| is_url).map(|at| at + 3);
    let end = host.map_or(0, |host| {
        address[host..]
            .find('/')
            .map_or(address.len(), |end| host + end)
    });
    address.split_at(end)
}

/// Whether a redirect from `from` to `to` would lead to itself.
fn is_same_page(from: &str, to: &str) -> bool {
    let page = |address: &str| {
        let end = address.find(['?', '#']).unwrap_or(address.len());
        let address = address[..end].trim_end_matches('*').trim_end_matches('/');
        let address = address.strip_suffix(".html").unwrap_or(address);
        address
            .strip_suffix("/index")
            .unwrap_or(address)
            .to_string()
    };
    page(from) == page(to)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(text: &str) -> Purpose {
        let (before, after) = text.split_once("/old").expect("the address");
        purpose(before, after)
    }

    #[test]
    fn tells_where_a_redirect_starts() {
        for former in [
            r#"{ "source": "/old", "destination": "/new" }"#,
            r#"{ "destination": "/new", "source": "/old/" }"#,
            r#"[{ "route": "/old", "redirect": "/new" }]"#,
            "{ path: '/old', redirect: { name: 'new' } }",
            "routeRules: { '/old': { redirect: '/new' } }",
            "redirects: {\n  // It's new.\n  '/a': '/b',\n  '/old': '/new',\n}",
            "const redirects: Record<string, string> = { '/old': '/new' }",
            "[redirects]\n\"/a\" = \"/b\"\n\"/old\" = \"/new\"\n",
            "redirects:\n  /a: /b\n  /old/: /new\n",
            "[[redirects]]\n  to = \"/new\"\n  from = \"/old\"\n",
            "- from: /old\n  to: /new\n",
            "aliases: [/a, \"/b\", /old]\n",
            "aliases = [\n  '/a',\n  '/old',\n]\n",
            "aliases:\n- /a\n# b\n- /old\n",
            "redirect_from:\n    - /a\n    - \"/old\"\n",
            "redirect_from: /old\n",
        ] {
            assert_eq!(of(former), Purpose::Former, "{former}");
        }
    }

    #[test]
    fn other_addresses_are_links() {
        for link in [
            r#"{ "source": "/a", "destination": "/old" }"#,
            r#"{ "/old": "Old" }"#,
            r#"{ "url": "/old", "label": "Old" }"#,
            "{ path: '/old', component: Old }",
            "redirects: { '/a': '/old' }",
            "redirects: { '/a': { status: 301, destination: '/old' } }",
            "redirects:\n  /a: /old\n",
            "[[redirects]]\nfrom = \"/a\"\nto = \"/old\"\n",
            "redirect_to: /old\n",
            "aliases: [/a]\nnext: /old\n",
            "aliases:\n  - /a\nlinks:\n  - /old\n",
            "const to = open ? '/old' : '/a';",
            "[a](/old)",
            "[a]: /old",
            "<a href=\"/old\">",
            "import a from '/old'",
            "if (from === '/old') go('/old')",
        ] {
            assert_eq!(of(link), Purpose::Link, "{link}");
        }
    }

    #[test]
    fn says_when_it_cannot_tell() {
        for unclear in [
            "{ from: '/old' }",
            "{ '/old': '/images/a.png' }",
            "redirects: [['/a', '/b'], ['/old', '/c']]",
            "redirects: [/old]",
        ] {
            assert_eq!(of(unclear), Purpose::Unclear, "{unclear}");
        }
    }
}
