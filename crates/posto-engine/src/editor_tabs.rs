//! Which views of the open file the editor offers: the form and body
//! ("content") or the file's raw text.

use posto_core::pagescms::frontmatter::parse_file;
use posto_core::{ContentEntry, DataEntryRef};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EditorTab {
    Content,
    Raw,
}

pub(crate) fn is_markdown(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [".md", ".mdx", ".markdown"]
        .iter()
        .any(|extension| lower.ends_with(extension))
}

/// The tab a newly opened file starts on.
pub fn default_editor_tab_for_file(
    file_path: &str,
    data_entry: Option<&DataEntryRef>,
) -> EditorTab {
    if data_entry.is_some() || is_markdown(file_path) {
        EditorTab::Content
    } else {
        EditorTab::Raw
    }
}

/// Tabs for the open file, in display order. Raw is normally a
/// developer-only escape hatch, but malformed frontmatter can't be repaired
/// through the form, so such files open only in Raw for everyone.
pub fn editor_tabs_for_file(
    file_path: Option<&str>,
    file_content: &str,
    entry: Option<&ContentEntry>,
    developer_mode: bool,
) -> Vec<EditorTab> {
    let Some(file_path) = file_path else {
        return Vec::new();
    };
    let markdown = is_markdown(file_path);
    if entry.is_none() && !markdown {
        return vec![EditorTab::Raw];
    }
    if markdown && parse_file(file_content).error.is_some() {
        return vec![EditorTab::Raw];
    }
    if developer_mode {
        vec![EditorTab::Content, EditorTab::Raw]
    } else {
        vec![EditorTab::Content]
    }
}

/// The requested tab when offered, else Content, else the first.
pub fn resolve_editor_tab(tabs: &[EditorTab], requested: EditorTab) -> EditorTab {
    if tabs.contains(&requested) {
        requested
    } else if tabs.contains(&EditorTab::Content) {
        EditorTab::Content
    } else {
        tabs.first().copied().unwrap_or(EditorTab::Raw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use posto_core::DataFormat;

    #[test]
    fn shows_raw_for_structured_files_only_in_developer_mode() {
        let content = "---\ntitle: Hello\n---\nBody";
        let tabs =
            |developer| editor_tabs_for_file(Some("/site/post.md"), content, None, developer);
        assert_eq!(tabs(false), [EditorTab::Content]);
        assert_eq!(tabs(true), [EditorTab::Content, EditorTab::Raw]);
    }

    #[test]
    fn defaults_each_newly_opened_structured_document_to_the_visual_editor() {
        assert_eq!(
            default_editor_tab_for_file("/site/post.md", None),
            EditorTab::Content
        );
        let entry = DataEntryRef {
            collection: "posts".into(),
            id: "first".into(),
            path: vec!["first".into()],
            format: DataFormat::Json,
        };
        assert_eq!(
            default_editor_tab_for_file("/site/content.json", Some(&entry)),
            EditorTab::Content
        );
        assert_eq!(
            default_editor_tab_for_file("/site/styles.css", None),
            EditorTab::Raw
        );
    }

    #[test]
    fn keeps_raw_only_files_editable_for_normal_users() {
        assert_eq!(
            editor_tabs_for_file(Some("/site/styles.css"), "body {}", None, false),
            [EditorTab::Raw]
        );
        assert!(editor_tabs_for_file(None, "", None, true).is_empty());
    }

    #[test]
    fn opens_malformed_markdown_frontmatter_directly_in_raw_mode_for_every_user() {
        let content = "---\ntitle: [broken\n---\nBody";
        for developer in [false, true] {
            assert_eq!(
                editor_tabs_for_file(Some("/site/post.mdx"), content, None, developer),
                [EditorTab::Raw]
            );
        }
    }

    #[test]
    fn resolves_to_an_offered_tab() {
        let tabs = [EditorTab::Content];
        assert_eq!(
            resolve_editor_tab(&tabs, EditorTab::Raw),
            EditorTab::Content
        );
        assert_eq!(resolve_editor_tab(&[], EditorTab::Content), EditorTab::Raw);
    }
}
