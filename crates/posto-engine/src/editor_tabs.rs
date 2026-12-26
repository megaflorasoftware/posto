//! Which views of the open file the editor offers: the form and body
//! ("content") or the file's raw text.

use posto_core::frontmatter::{
    can_have_frontmatter, entry_can_have_fields, parse_entry, FrontmatterError,
};
use posto_core::project::data_document::data_document_format;
use posto_core::{Collection, DataEntryRef};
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
    // One that isn't an entry has no other tab.
    let is_data = data_entry.is_some() || data_document_format(file_path).is_some();
    if is_data || is_markdown(file_path) {
        EditorTab::Content
    } else {
        EditorTab::Raw
    }
}

/// Why the open file's frontmatter can't be edited as fields.
pub fn frontmatter_error(
    file_path: &str,
    file_content: &str,
    entry: Option<&Collection>,
) -> Option<FrontmatterError> {
    let data_file = entry.is_some_and(|entry| entry.data_file.is_some());
    let whole = entry.is_some() && data_document_format(file_path).is_some();
    if data_file || !(whole || can_have_frontmatter(file_path)) {
        return None;
    }
    parse_entry(file_path, file_content).error
}

/// Whether a file of a type that Posto doesn't know has nothing for a form: it
/// doesn't start with frontmatter.
fn is_plain_text(file_path: &str, file_content: &str) -> bool {
    let unknown = entry_can_have_fields(file_path)
        && !can_have_frontmatter(file_path)
        && data_document_format(file_path).is_none();
    let has_fields = || {
        let parsed = parse_entry(file_path, file_content);
        parsed.had_frontmatter && parsed.error.is_none()
    };
    unknown && !has_fields()
}

/// Tabs for the open file, in display order. Raw is normally a
/// developer-only escape hatch, but frontmatter Posto can't read can't be
/// edited through the form, so such files open only in Raw for everyone.
pub fn editor_tabs_for_file(
    file_path: Option<&str>,
    file_content: &str,
    entry: Option<&Collection>,
    developer_mode: bool,
) -> Vec<EditorTab> {
    let Some(file_path) = file_path else {
        return Vec::new();
    };
    let markdown = is_markdown(file_path);
    if entry.is_none() && !markdown {
        return vec![EditorTab::Raw];
    }
    if frontmatter_error(file_path, file_content, entry).is_some()
        || is_plain_text(file_path, file_content)
    {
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
            identity: Default::default(),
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
    fn opens_unreadable_frontmatter_in_raw_mode_for_every_user() {
        let entry: Collection = serde_json::from_value(serde_json::json!({
            "name": "pages", "type": "collection", "path": "pages",
            "fields": [{"name": "title", "type": "string"}]
        }))
        .expect("entry");
        for (path, content) in [
            ("/site/pages/a.md", "---js\n{ a: 1 }\n---\n"),
            ("/site/pages/a.njk", "---\ntitle: x\n"),
        ] {
            assert_eq!(
                editor_tabs_for_file(Some(path), content, Some(&entry), false),
                [EditorTab::Raw]
            );
        }
        let data = Collection {
            data_file: Some(posto_core::DataFile {
                path: "pages.yml".into(),
                format: DataFormat::Yaml,
                positional: None,
            }),
            ..entry
        };
        assert_eq!(
            editor_tabs_for_file(Some("/site/pages.yml"), "---\na: 1\n", Some(&data), false),
            [EditorTab::Content]
        );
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
