//! Whether a change to a site's files can change which pages there are. Having
//! the framework list them again can take as long as a build.

use super::{routes_equal, FileRoute};
use crate::types::{FileEntry, FileGroup};
use std::collections::HashMap;

/// Fields that hold what a page says. An address can be made of them too, but
/// then it isn't where the file's name puts it.
const WORDS: &[&str] = &["title", "description", "summary", "excerpt", "subtitle"];

fn by_key(groups: &[FileGroup]) -> HashMap<&str, &FileEntry> {
    let files = groups.iter().flat_map(|group| &group.files);
    files.map(|file| (file.key(), file)).collect()
}

fn by_file(pages: &[FileRoute]) -> HashMap<&str, Vec<&str>> {
    let mut files: HashMap<&str, Vec<&str>> = HashMap::new();
    for page in pages {
        files.entry(&page.file).or_default().push(&page.route);
    }
    files
}

/// Whether the framework may list other pages than `listed`, now that the
/// site's files are `after`. Both have their conventional pages with them,
/// which are up to date.
pub fn pages_may_change(
    before: (&[FileGroup], &[FileRoute]),
    after: (&[FileGroup], &[FileRoute]),
    listed: &[FileRoute],
) -> bool {
    if before.1 != after.1 {
        return true;
    }
    let (old, new) = (by_key(before.0), by_key(after.0));
    if old.len() != new.len() || new.keys().any(|key| !old.contains_key(key)) {
        return true;
    }
    let mut changed = new
        .iter()
        .filter(|(key, file)| old[*key] != **file)
        .peekable();
    if changed.peek().is_none() {
        return false;
    }
    let (conventional, listed) = (by_file(after.1), by_file(listed));
    changed.any(|(key, file)| {
        let only_words = only_words_differ(old[key], file);
        // The framework puts it where its name does, so it isn't made of them.
        let is_named = match (conventional.get(key), listed.get(key)) {
            (Some(named), Some(listed)) => match (&named[..], &listed[..]) {
                ([named], [listed]) => routes_equal(named, listed),
                _ => false,
            },
            _ => false,
        };
        !(only_words && is_named)
    })
}

fn only_words_differ(old: &FileEntry, new: &FileEntry) -> bool {
    let empty = Default::default();
    let old = old.frontmatter.as_ref().unwrap_or(&empty);
    let new = new.frontmatter.as_ref().unwrap_or(&empty);
    let mut keys = old.keys().chain(new.keys());
    keys.all(|key| old.get(key) == new.get(key) || WORDS.contains(&key.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(files: &[(&str, &[(&str, &str)])]) -> Vec<FileGroup> {
        let files = files.iter().map(|(path, fields)| FileEntry {
            path: path.to_string(),
            frontmatter: Some(
                fields
                    .iter()
                    .map(|(key, value)| (key.to_string(), value.to_string()))
                    .collect(),
            ),
            ..FileEntry::default()
        });
        vec![FileGroup {
            files: files.collect(),
            ..FileGroup::default()
        }]
    }

    #[test]
    fn typing_a_title_only_counts_where_it_makes_the_address() {
        let named = [FileRoute::new("a.md", "/a/", false)];
        let titled = [FileRoute::new("a.md", "/hello/", false)];
        let before = site(&[("a.md", &[("title", "Hello")])]);
        let after = site(&[("a.md", &[("title", "Hello you")])]);
        let check = |after: &[FileGroup], pages: &[FileRoute], listed: &[FileRoute]| {
            pages_may_change((&before, &named), (after, pages), listed)
        };
        assert!(!check(&after, &named, &named));
        // The page is named after its title, or nobody knows.
        assert!(check(&after, &named, &titled));
        assert!(check(&after, &named, &[]));
        // Its permalink was changed.
        assert!(check(&after, &titled, &named));
        // Such as a category that gets a page of its own.
        let other = site(&[("a.md", &[("title", "Hello"), ("category", "news")])]);
        assert!(check(&other, &named, &named));
        let more = site(&[("a.md", &[("title", "Hello")]), ("b.md", &[])]);
        assert!(check(&more, &named, &named));
        assert!(!check(&before, &named, &named));
    }
}
