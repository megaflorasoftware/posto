//! Whether the lists of files in other tools' configuration have a file.

use crate::js::glob_match;

/// Whether one of these globs, files and folders has the file at `path`, which is
/// relative to where they're listed.
pub fn is_listed(patterns: &[String], path: &str) -> bool {
    patterns.iter().any(|pattern| {
        let pattern = pattern.trim_start_matches("./").trim_end_matches('/');
        let inside = path.strip_prefix(pattern);
        pattern.is_empty()
            || pattern == "."
            || inside.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            || glob_match(pattern, path)
            || glob_match(&format!("{pattern}/**"), path)
    })
}

/// Whether a regular expression finds something in `path`, as pre-commit has them.
/// One that can't be read finds nothing.
pub fn finds(pattern: &str, path: &str) -> bool {
    let pattern = fancy_regex::Regex::new(pattern);
    pattern.is_ok_and(|pattern| pattern.is_match(path).unwrap_or(false))
}

/// JSON without its comments. What's left can have commas too many, which YAML allows.
pub fn without_comments(source: &str) -> String {
    let mut text = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(ch) = rest.chars().next() {
        let length = if ch == '"' {
            let mut escaped = false;
            let end = rest[1..].find(|ch| {
                let ends = ch == '"' && !escaped;
                escaped = ch == '\\' && !escaped;
                ends
            });
            end.map_or(rest.len(), |end| end + 2)
        } else if rest.starts_with("//") {
            rest = rest.find('\n').map_or("", |end| &rest[end..]);
            continue;
        } else if rest.starts_with("/*") {
            rest = rest.find("*/").map_or("", |end| &rest[end + 2..]);
            continue;
        } else {
            ch.len_utf8()
        };
        text += &rest[..length];
        rest = &rest[length..];
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_have_files_and_folders() {
        let has = |pattern: &str, path: &str| is_listed(&[pattern.to_string()], path);
        assert!(has("./docs/", "docs/a/b.md"));
        assert!(has("a.md", "a.md"));
        assert!(has("**/*.gen.md", "a/b.gen.md"));
        assert!(has("content/*", "content/a.md"));
        assert!(!has("docs", "docs2/a.md"));
        assert!(!has("*.md", "a/b.md"));
    }

    #[test]
    fn expressions_find_parts_of_paths() {
        assert!(finds("^vendor/", "vendor/a.md"));
        assert!(finds("(?x)^(\n  a/b\\.md|\n  c/.*\n)$", "c/d.md"));
        assert!(!finds("^$", "a.md"));
        assert!(!finds("(", "a.md"));
    }

    #[test]
    fn comments_go_and_strings_stay() {
        let source = "{ // a \"b\"\n \"c\": \"http://d/* \\\" */\", /* é */ \"f\": 1, }";
        let expected = "{ \n \"c\": \"http://d/* \\\" */\",  \"f\": 1, }";
        assert_eq!(without_comments(source), expected);
        assert_eq!(without_comments("\"a"), "\"a");
    }
}
