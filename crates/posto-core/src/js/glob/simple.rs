//! Globs of only names, `*` and `**`, which is most of them, matched without a
//! regex. Large sites ask this of every file for every collection.

/// Whether a glob matches; `None` for one that takes picomatch's rules in
/// full.
pub(super) fn is_match(pattern: &str, path: &str) -> Option<bool> {
    let plain = |c: char| !"\\?[]{}()!+@|$^\"'".contains(c) && c.is_ascii_graphic();
    if !pattern.chars().all(plain) || path.contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
        return None;
    }
    let mut globstars = 0;
    let mut previous = "";
    for segment in pattern.split('/') {
        let wild = segment.contains('*');
        let odd = segment.is_empty()
            || segment == "."
            || segment == ".."
            || (wild && segment.starts_with('.'))
            || (segment != "**" && segment.contains("**"))
            || (segment == "**" && previous == "**");
        if odd {
            return None;
        }
        globstars += usize::from(segment == "**");
        previous = segment;
    }
    // More of them could take long to try.
    if globstars > 2
        || path
            .split('/')
            .any(|segment| matches!(segment, "" | "." | ".."))
    {
        return None;
    }
    Some(matches(pattern, path))
}

fn split(text: &str) -> (&str, Option<&str>) {
    match text.split_once('/') {
        Some((first, rest)) => (first, Some(rest)),
        None => (text, None),
    }
}

fn matches(pattern: &str, path: &str) -> bool {
    let (glob, more_globs) = split(pattern);
    if glob == "**" {
        let mut path = Some(path);
        loop {
            // What's left of the path, after as many folders as it took.
            match (more_globs, path) {
                (None, None) => return true,
                (Some(globs), Some(path)) if matches(globs, path) => return true,
                (Some(_), None) => return false,
                _ => {}
            }
            let (segment, rest) = split(path.unwrap_or_default());
            if segment.starts_with('.') {
                return false;
            }
            path = rest;
        }
    }
    let (segment, more_segments) = split(path);
    if !segment_matches(glob, segment) {
        return false;
    }
    match (more_globs, more_segments) {
        (None, None) => true,
        // `blog/**` is `blog` too.
        (Some("**"), None) => true,
        (Some(globs), Some(rest)) => matches(globs, rest),
        _ => false,
    }
}

fn segment_matches(glob: &str, segment: &str) -> bool {
    let Some((start, rest)) = glob.split_once('*') else {
        return glob == segment;
    };
    // A leading star takes no hidden file, nor no name at all.
    if start.is_empty() && (segment.starts_with('.') || segment.is_empty()) {
        return false;
    }
    let Some(mut segment) = segment.strip_prefix(start) else {
        return false;
    };
    let mut parts = rest.split('*').peekable();
    while let Some(part) = parts.next() {
        if parts.peek().is_none() {
            return segment.ends_with(part);
        }
        match segment.find(part) {
            Some(at) => segment = &segment[at + part.len()..],
            None => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::super::{compiled, regex_js};
    use super::*;

    #[test]
    fn agrees_with_picomatch() {
        let globs = [
            "**",
            "*",
            "*.*",
            "*.md",
            "**/*.md",
            "**/_index.*",
            "blog/**",
            "blog/*",
            "blog/**/*.md",
            "en/blog/**",
            "*/index.*",
            "*/**/_index.*",
            "**/index.md",
            "blog/a*.md",
            "a*b*c.md",
            "**/blog/**",
            "blog",
            "blog/*/x",
            "*a",
            "a*",
            "**/a",
            ".hidden/*.md",
            "blog/.a.md",
            "**/*",
            "*/*",
            "blog/**/a.md",
            "**/b/*.*",
            "x/**/y/**",
        ];
        let paths = [
            "a.md",
            "blog",
            "blog/a.md",
            "blog/_index.md",
            "_index.md",
            "_index.fr.md",
            "blog/2024/a.md",
            "blog/.a.md",
            ".hidden/a.md",
            "blog/.x/a.md",
            "en/blog/a.md",
            "en/blog",
            "index.md",
            "blog/index.html",
            "blog/b/c/index.md",
            "ab.c.md",
            "axbxc.md",
            "a",
            "b/a",
            "blog/x/x",
            "x/y",
            "x/y/z",
            "x/1/y/2/3",
            "x/1/2/y",
            "blog/a",
            ".a",
            "md",
            "blog/index.",
            "a.b/c.d",
        ];
        for glob in globs {
            let regex = compiled(glob).expect("a glob");
            for path in paths {
                let expected = path == glob || regex.is_match(&regex_js::code_units(path)).unwrap();
                let simple = is_match(glob, path).expect("a simple glob");
                assert_eq!(simple, expected, "{glob} {path}");
            }
        }
        for glob in [
            "a\\*", "{a,b}", "!a", "a?", "a//b", "./a", "***", "a**", ".*", "é*",
        ] {
            assert_eq!(is_match(glob, "a"), None, "{glob}");
        }
    }
}
