//! A collection's `.posto` preferences applied to a list of its files.

use posto_core::posto::config::{
    compare_by_sort, compare_sort_values, expand_entry_name, sort_comparison_mode, sort_value,
    LABEL_SORT,
};
use posto_core::{ContentEntry, FileEntry};

/// Templated entry labels, then the frontmatter sort, then pinned entries on
/// top, in the order they are pinned. Shared by the sidebar and by menus
/// offering a collection's entries, so every list of one shows the same labels
/// in the same order.
pub fn apply_collection_prefs(files: &[FileEntry], collection: &ContentEntry) -> Vec<FileEntry> {
    let mut files = files.to_vec();
    if let Some(template) = collection
        .entry_name
        .as_deref()
        .filter(|name| !name.is_empty())
    {
        for file in &mut files {
            if let Some(label) = expand_entry_name(template, file.frontmatter.as_ref()) {
                file.title = Some(label);
            }
        }
    }
    if let Some(sort) = &collection.sort {
        // Labels are sorted after they are expanded above, so entries are
        // ordered by what they display as.
        if sort.by == LABEL_SORT {
            let labels: Vec<&str> = files.iter().map(file_title).collect();
            let mode = sort_comparison_mode(&labels);
            files.sort_by(|a, b| {
                compare_sort_values(file_title(a), file_title(b), sort.direction, Some(mode))
            });
        } else {
            let values: Vec<String> = files
                .iter()
                .map(|file| sort_value(file.frontmatter.as_ref(), sort))
                .collect();
            let mode = sort_comparison_mode(&values);
            files.sort_by(|a, b| {
                compare_by_sort(
                    a.frontmatter.as_ref(),
                    b.frontmatter.as_ref(),
                    sort,
                    Some(mode),
                )
            });
        }
    }
    if let Some(pinned) = &collection.pinned {
        let rank = |file: &FileEntry| {
            pinned
                .iter()
                .rposition(|name| *name == file.name)
                .unwrap_or(usize::MAX)
        };
        files.sort_by_key(rank);
    }
    files
}

fn file_title(file: &FileEntry) -> &str {
    file.title.as_deref().unwrap_or(&file.name)
}
