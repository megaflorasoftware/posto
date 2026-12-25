//! The "Open file" and "Open recent" palettes: their items and how a search
//! ranks them. Ported from `OpenFileSpotlight.tsx`,
//! `RecentProjectsSpotlight.tsx` and Mantine Spotlight's default filter.

use crate::date_values::js_trim;
use crate::sidebar_tree::sidebar_display_groups;
use posto_backend::NativeIo;
use posto_core::project::detect::detect_project;
use posto_core::project::layout::SiteLayout;
use posto_core::project::registry::project_adapter;
use posto_core::{FileEntry, FileGroup, SiteConfig};
use regex::RegexBuilder;
use std::ops::Range;
use std::path::Path;

/// One palette row.
#[derive(Clone, Debug, PartialEq)]
pub struct SpotlightItem<T> {
    pub id: String,
    pub label: String,
    pub description: String,
    /// What choosing it opens.
    pub target: T,
}

impl<T> SpotlightItem<T> {
    /// The same row, opening something else.
    pub fn map<U>(self, change: impl FnOnce(T) -> U) -> SpotlightItem<U> {
        SpotlightItem {
            id: self.id,
            label: self.label,
            description: self.description,
            target: change(self.target),
        }
    }
}

/// Items whose label contains the query, then those whose description does
/// (ignoring case and surrounding spaces). An empty query keeps everything.
pub fn spotlight_filter<'a, T>(
    query: &str,
    items: &'a [SpotlightItem<T>],
) -> Vec<&'a SpotlightItem<T>> {
    let query = js_trim(query).to_lowercase();
    let (labels, descriptions): (Vec<_>, Vec<_>) = items
        .iter()
        .filter(|item| {
            item.label.to_lowercase().contains(&query)
                || item.description.to_lowercase().contains(&query)
        })
        .partition(|item| item.label.to_lowercase().contains(&query));
    labels.into_iter().chain(descriptions).collect()
}

/// Exactly the files the sidebar shows, in its order, labeled by title and
/// described by group and path.
pub fn open_file_items(
    root: &str,
    groups: &[FileGroup],
    config: Option<&SiteConfig>,
) -> Vec<SpotlightItem<FileEntry>> {
    let prefix = format!("{root}/");
    let prefix = prefix.as_str();
    sidebar_display_groups(groups, config, root)
        .into_iter()
        .enumerate()
        .flat_map(|(group_index, display)| {
            let group = display.group;
            let group_label = if group.label.is_empty() {
                "Project".to_string()
            } else {
                group.label.clone()
            };
            group
                .files
                .into_iter()
                .enumerate()
                .map(move |(file_index, file)| {
                    let relative = file
                        .path
                        .strip_prefix(prefix)
                        .unwrap_or(&file.path)
                        .to_string();
                    SpotlightItem {
                        id: format!("{group_index}:{file_index}:{}", file.key()),
                        label: file.title.clone().unwrap_or_else(|| file.name.clone()),
                        description: format!("{group_label} · {relative}"),
                        target: file,
                    }
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Favicons a recent project's row tries, in order (the Astro default
/// first), in its static folders.
const FAVICON_CANDIDATES: [&str; 4] = [
    "favicon.svg",
    "favicon.ico",
    "favicon.png",
    "apple-touch-icon.png",
];

/// Paths to try for a project's favicon.
fn favicon_paths(work_dir: &str, layout: &SiteLayout) -> Vec<String> {
    FAVICON_CANDIDATES
        .iter()
        .flat_map(|name| layout.files_at(work_dir, &format!("/{name}")))
        .collect()
}

/// The favicon of the site at `work_dir`, if it has one. Blocks.
pub fn find_favicon(work_dir: &str) -> Option<String> {
    let project = detect_project(work_dir, &NativeIo).ok()?;
    let layout = project_adapter(project.kind).layout(work_dir, &NativeIo);
    let mut paths = favicon_paths(work_dir, &layout).into_iter();
    paths.find(|path| Path::new(path).is_file())
}

/// Recently opened repositories, newest first: all but the open one, at
/// most ten, labeled by folder name.
pub fn recent_project_items(
    roots: &[String],
    current_root: Option<&str>,
) -> Vec<SpotlightItem<String>> {
    roots
        .iter()
        .filter(|root| Some(root.as_str()) != current_root)
        .take(10)
        .map(|root| SpotlightItem {
            id: root.clone(),
            label: root
                .split('/')
                .rfind(|segment| !segment.is_empty())
                .unwrap_or(root)
                .to_string(),
            description: root.clone(),
            target: root.clone(),
        })
        .collect()
}

/// Where a row's label matches the query, to highlight, as Mantine's
/// `Highlight` finds them: every place the trimmed query appears, ignoring
/// case. Byte ranges into `label`.
pub fn highlight_ranges(label: &str, query: &str) -> Vec<Range<usize>> {
    let query = js_trim(query);
    if query.is_empty() {
        return Vec::new();
    }
    let Ok(pattern) = RegexBuilder::new(&regex::escape(query))
        .case_insensitive(true)
        .build()
    else {
        return Vec::new();
    };
    pattern
        .find_iter(label)
        .map(|found| found.range())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, title: Option<&str>) -> FileEntry {
        FileEntry {
            name: name.into(),
            path: format!("/site/posts/{name}"),
            title: title.map(str::to_string),
            ..FileEntry::default()
        }
    }

    #[test]
    fn ranks_label_matches_before_description_matches() {
        let groups = vec![FileGroup {
            label: "Posts".into(),
            path: "/site/posts".into(),
            files: vec![
                file("hello.md", Some("Greetings")),
                file("other.md", Some("Hello again")),
            ],
            ..FileGroup::default()
        }];
        let items = open_file_items("/site", &groups, None);
        assert_eq!(items[0].description, "Posts · posts/hello.md");
        let found: Vec<_> = spotlight_filter(" HELLO", &items)
            .into_iter()
            .map(|item| item.label.as_str())
            .collect();
        assert_eq!(found, ["Hello again", "Greetings"]);
        assert_eq!(spotlight_filter("", &items).len(), 2);
        assert!(spotlight_filter("nothing", &items).is_empty());
    }

    #[test]
    fn recent_projects_skip_the_open_one() {
        let roots: Vec<String> = (0..12)
            .map(|index| format!("/code/site-{index}/"))
            .collect();
        let items = recent_project_items(&roots, Some("/code/site-0/"));
        assert_eq!(items.len(), 10);
        assert_eq!(items[0].label, "site-1");
        assert_eq!(
            favicon_paths("/w", &SiteLayout::default())[0],
            "/w/public/favicon.svg"
        );
    }

    #[test]
    fn highlights_every_match_of_the_trimmed_query_ignoring_case() {
        let found = |label, query| -> Vec<(usize, usize)> {
            highlight_ranges(label, query)
                .into_iter()
                .map(|range| (range.start, range.end))
                .collect()
        };
        assert_eq!(found("Hello hello", " HELLO "), [(0, 5), (6, 11)]);
        assert_eq!(found("a.b (c)", ".b ("), [(1, 5)]);
        assert!(highlight_ranges("Getting started", "x").is_empty());
        assert!(highlight_ranges("Anything", "  ").is_empty());
        assert_eq!(found("Über uns", "über"), [(0, 5)]);
    }
}
