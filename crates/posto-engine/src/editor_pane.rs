//! The editor pane's header and notices: the filename field, the Raw
//! toggle, the schema notice and which editor fills the pane. Ported from
//! `EditorPane.tsx`.

use crate::editor_tabs::{editor_tabs_for_file, frontmatter_error, resolve_editor_tab, EditorTab};
use crate::file_actions::refresh_filename_template;
use crate::form::{named_error, Unsaved};
use crate::new_file::EntryName;
use posto_core::project::layout::SiteLayout;
use posto_core::{Collection, DataEntryRef, EntryType, FieldTemplateSchema, TemplateEditBehavior};

/// What fills the pane below the header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneContent {
    /// "Select a file to edit".
    Placeholder,
    Raw,
    /// [`Form::data`](crate::form::Form::data), keyed by path, collection
    /// and entry id.
    DataForm,
    /// [`Form::frontmatter`](crate::form::Form::frontmatter) with the body
    /// editor, keyed by path.
    Form,
}

/// The pane header for the open file.
#[derive(Clone, Debug, PartialEq)]
pub struct EditorHeader {
    /// A data entry's id, else the name of the file, or of the folder that is
    /// all of the entry.
    pub file_name: String,
    /// The collection's filename template.
    pub filename_schema: Option<FieldTemplateSchema>,
    /// Data entries, and files a controlled template names, can't be
    /// renamed by hand.
    pub filename_read_only: bool,
    /// The manual template "Regenerate Filename" applies.
    pub regenerate_filename: Option<String>,
    /// Shows the filename's template button (developer mode, collection
    /// files).
    pub filename_template_action: bool,
    pub tabs: Vec<EditorTab>,
    pub active_tab: EditorTab,
    /// "Show raw file" (developer mode, on the visual editor).
    pub show_raw_action: bool,
    /// "Show visual editor" (developer mode, on Raw).
    pub show_visual_action: bool,
    pub content: PaneContent,
    /// Why the file opens only in Raw, when its frontmatter is the reason.
    pub raw_notice: Option<String>,
}

/// The collection's filename schema: its `.posto` entry, else a controlled
/// one from its `filename`.
pub fn filename_schema(entry: Option<&Collection>) -> Option<FieldTemplateSchema> {
    let entry = entry?;
    let configured = entry
        .field_schemas
        .iter()
        .flatten()
        .find(|(name, _)| name == "filename")
        .map(|(_, schema)| schema.clone());
    configured.or_else(|| {
        entry
            .filename
            .as_ref()
            .filter(|filename| !filename.is_empty())
            .map(|filename| FieldTemplateSchema {
                template: Some(filename.clone()),
                edit_behavior: TemplateEditBehavior::Controlled,
                rows: None,
            })
    })
}

/// The header for `file_path` (`None` when no file is open). `raw_for_all`
/// offers the raw file to everyone, for one that the visual editor can't write
/// as it is.
#[allow(clippy::too_many_arguments)]
pub fn editor_header(
    root: &str,
    layout: &SiteLayout,
    file_path: Option<&str>,
    file_content: &str,
    entry: Option<&Collection>,
    data_entry: Option<&DataEntryRef>,
    requested_tab: EditorTab,
    developer_mode: bool,
    raw_for_all: bool,
) -> EditorHeader {
    let file_name = data_entry
        .map(|entry| entry.id.clone())
        .or_else(|| file_path.map(|path| EntryName::of(root, path, entry).name.to_string()))
        .unwrap_or_default();
    let schema = filename_schema(entry);
    let template = schema
        .as_ref()
        .and_then(|schema| schema.template.clone())
        .filter(|template| !template.is_empty());
    let behavior = schema.as_ref().map(|schema| schema.edit_behavior);
    // `.posto` names a collection that is one file, so renaming it loses it.
    let single_file = entry.is_some_and(|entry| entry.kind == EntryType::File);
    // Its name is what makes this the page of its folder.
    let section = layout.is_section_page(&file_name);
    let read_only = data_entry.is_some()
        || single_file
        || section
        || (template.is_some() && behavior == Some(TemplateEditBehavior::Controlled));
    let regenerate = template
        .clone()
        .filter(|_| !read_only && behavior == Some(TemplateEditBehavior::Manual))
        .filter(|template| {
            // Not where it would do nothing.
            let (path, entry) = file_path.zip(entry).unzip();
            path.zip(entry).is_some_and(|(path, entry)| {
                refresh_filename_template(root, path, file_content, entry, template) != Ok(None)
            })
        });
    let raw_action = developer_mode || raw_for_all;
    let tabs = editor_tabs_for_file(file_path, file_content, entry, raw_action);
    let active_tab = resolve_editor_tab(&tabs, requested_tab);
    let show_form = active_tab != EditorTab::Raw;
    let content = match (file_path, show_form, data_entry, entry) {
        (None, ..) => PaneContent::Placeholder,
        (_, false, ..) => PaneContent::Raw,
        (_, true, Some(_), Some(_)) => PaneContent::DataForm,
        _ => PaneContent::Form,
    };
    let raw_notice = file_path
        .filter(|_| tabs == [EditorTab::Raw])
        .and_then(|path| frontmatter_error(path, file_content, entry))
        .map(|error| format!("Form editing is unavailable: {}", error.summary()));
    EditorHeader {
        file_name,
        filename_template_action: developer_mode
            && entry.is_some()
            && data_entry.is_none()
            && !single_file,
        filename_schema: schema,
        filename_read_only: read_only,
        regenerate_filename: regenerate,
        show_raw_action: file_path.is_some() && raw_action && show_form,
        show_visual_action: file_path.is_some()
            && raw_action
            && !show_form
            && tabs.contains(&EditorTab::Content),
        tabs,
        active_tab,
        content,
        raw_notice,
    }
}

/// The notice above the editor when a schema source can't be read.
pub fn config_error_notice(
    config_error: Option<&str>,
    has_derived_fallback: bool,
) -> Option<String> {
    let error = config_error?;
    let fallback = if has_derived_fallback {
        " (using the last available schemas)"
    } else {
        ""
    };
    Some(format!("Schema configuration issue{fallback} — {error}"))
}

/// The notice above a raw file that the visual editor would change more of than
/// what's edited. `line` is where that starts in the `body`, and `source` what's
/// on it.
pub fn body_loss_notice(content: &str, body: &str, line: usize, source: &str) -> String {
    const LONGEST: usize = 60;
    let above = content.strip_suffix(body).unwrap_or_default();
    let line = above.matches('\n').count() + line;
    let source = source.trim();
    let source = match source.char_indices().nth(LONGEST) {
        Some((end, _)) => format!("{}…", &source[..end]),
        None => source.to_string(),
    };
    let place = match source.is_empty() {
        true => format!("around line {line}"),
        false => format!("on line {line} ({source})"),
    };
    format!(
        "This file is shown as text because editing it visually could change the formatting {place}."
    )
}

/// What leaving the filename field does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FilenameCommit {
    Unchanged,
    /// Not a usable name: put the current one back.
    Reset,
    /// Rename to this (see [`crate::file_actions::rename_open_filename`]);
    /// put the current name back if it fails.
    Rename(String),
}

pub fn filename_commit(draft: &str, current: &str) -> FilenameCommit {
    let next = crate::date_values::js_trim(draft);
    if next == current {
        FilenameCommit::Unchanged
    } else if next.is_empty() || next.contains('/') || next == "." || next == ".." {
        FilenameCommit::Reset
    } else {
        FilenameCommit::Rename(next.to_string())
    }
}

/// `Title is required; Price: Must be at least 1`.
fn unsaved_list(unsaved: &[Unsaved]) -> Option<String> {
    let named = |field: &Unsaved| named_error(&field.label, &field.error);
    let fields: Vec<_> = unsaved.iter().map(named).collect();
    (!fields.is_empty()).then(|| fields.join("; "))
}

/// What the open file's fields show that isn't in the file.
pub fn unsaved_notice(unsaved: &[Unsaved]) -> Option<String> {
    unsaved_list(unsaved).map(|fields| format!("Not saved: {fields}"))
}

/// What to call the file at `path` beside those at `others`: its name, with as
/// many of its folders as tell it from them. The name of an index says nothing
/// without its folder.
fn name_among<'a>(layout: &SiteLayout, path: &'a str, others: &[&str]) -> &'a str {
    let ends: Vec<_> = path.rmatch_indices('/').map(|(at, _)| at + 1).collect();
    let file = &path[ends.first().copied().unwrap_or(0)..];
    let index = layout.is_index(file) || file.starts_with("_index.");
    let names = ends.iter().skip(usize::from(index)).map(|at| &path[*at..]);
    let is_shared = |name: &str| {
        let mut others = others.iter().filter(|other| **other != path);
        others.any(|other| {
            other
                .strip_suffix(name)
                .is_some_and(|folder| folder.ends_with('/'))
        })
    };
    let mut names = names.filter(|name| !is_shared(name));
    names.next().unwrap_or(path)
}

/// The same once the file at `path` is no longer shown.
pub fn left_unsaved_notice(layout: &SiteLayout, path: &str, unsaved: &[Unsaved]) -> Option<String> {
    let name = name_among(layout, path, &[]);
    let fields = unsaved_list(unsaved)?;
    Some(format!(
        "Not saved in {name}: {fields}. Open it again before you quit Posto to finish."
    ))
}

/// What would be lost with a window: for each file, by its path, the values
/// that couldn't be saved, and the files that couldn't be written.
pub fn lost_notice(
    layout: &SiteLayout,
    files: &[(String, Vec<Unsaved>)],
    unwritten: &[String],
) -> Option<String> {
    let paths = files.iter().map(|(path, _)| path).chain(unwritten);
    let paths: Vec<_> = paths.map(String::as_str).collect();
    let names: Vec<_> = unwritten
        .iter()
        .map(|path| name_among(layout, path, &paths))
        .collect();
    let unwritten = (!names.is_empty()).then(|| {
        format!(
            "Saving failed, so your last edits aren't in {}.",
            names.join(", ")
        )
    });
    let lines: Vec<_> = files
        .iter()
        .filter_map(|(path, unsaved)| {
            let name = name_among(layout, path, &paths);
            Some(format!("{name}: {}.", unsaved_list(unsaved)?))
        })
        .collect();
    let values = (!lines.is_empty()).then(|| {
        format!(
            "These values don't fit their fields, so they aren't in the files:\n{}",
            lines.join("\n")
        )
    });
    let notices: Vec<_> = unwritten.into_iter().chain(values).collect();
    (!notices.is_empty()).then(|| notices.join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hugo() -> SiteLayout {
        SiteLayout {
            section_pages: true,
            ..SiteLayout::default()
        }
    }
    use posto_core::DataFormat;

    fn entry(filename: Option<&str>, schema: Option<FieldTemplateSchema>) -> Collection {
        Collection {
            name: "posts".into(),
            filename: filename.map(str::to_string),
            field_schemas: schema.map(|schema| vec![("filename".to_string(), schema)]),
            ..Collection::default()
        }
    }

    #[test]
    fn says_which_values_would_be_lost() {
        let unsaved = |label: &str, error: &str| Unsaved {
            key: label.into(),
            label: label.into(),
            error: error.into(),
        };
        let files = [
            (
                "/site/a.md".to_string(),
                vec![
                    unsaved("Title", "Title is required"),
                    unsaved("Price", "Must be at least 1"),
                ],
            ),
            ("/site/b.md".to_string(), Vec::new()),
        ];
        assert_eq!(
            lost_notice(&SiteLayout::default(), &files, &[]).as_deref(),
            Some("These values don't fit their fields, so they aren't in the files:\na.md: Title is required; Price: Must be at least 1.")
        );
        assert_eq!(lost_notice(&SiteLayout::default(), &files[1..], &[]), None);
        assert_eq!(
            lost_notice(&SiteLayout::default(), &files[1..], &["/site/b.md".into()]).as_deref(),
            Some("Saving failed, so your last edits aren't in b.md.")
        );
    }

    #[test]
    fn files_are_named_so_that_they_can_be_told_apart() {
        let paths = [
            "/site/posts/one/index.md",
            "/site/posts/two/index.md",
            "/site/pages/two/index.md",
            "/site/posts/a.md",
            "/site/pages/a.md",
            "/site/pages/b.md",
            // An entry of a data file.
            "/site/data/people.json/ada",
        ];
        let layout = SiteLayout::default();
        assert_eq!(
            paths.map(|path| name_among(&layout, path, &paths)),
            [
                "one/index.md",
                "posts/two/index.md",
                "pages/two/index.md",
                "posts/a.md",
                "pages/a.md",
                "b.md",
                "ada"
            ]
        );
        assert_eq!(name_among(&layout, "index.md", &paths), "index.md");
        let page = "/site/src/routes/one/+page.md";
        assert_eq!(name_among(&layout, page, &[]), "+page.md");
        let layout = SiteLayout {
            index_names: vec!["+page".into()],
            ..layout
        };
        assert_eq!(name_among(&layout, page, &[]), "one/+page.md");
    }

    #[test]
    fn controlled_templates_make_the_filename_read_only() {
        let posts = entry(Some("{fields.title|slug}.md"), None);
        let header = editor_header(
            "/site",
            &hugo(),
            Some("/site/posts/a.md"),
            "",
            Some(&posts),
            None,
            EditorTab::Content,
            false,
            false,
        );
        assert!(header.filename_read_only);
        assert_eq!(header.regenerate_filename, None);
        assert_eq!(header.file_name, "a.md");
        assert_eq!(header.content, PaneContent::Form);
    }

    #[test]
    fn manual_templates_offer_regenerating() {
        let manual = FieldTemplateSchema {
            template: Some("{fields.title}.md".into()),
            edit_behavior: TemplateEditBehavior::Manual,
            rows: None,
        };
        let posts = entry(Some("{x}.md"), Some(manual));
        let header = editor_header(
            "/site",
            &hugo(),
            Some("/site/posts/a.md"),
            "---\ntitle: B\n---\n",
            Some(&posts),
            None,
            EditorTab::Content,
            true,
            false,
        );
        assert!(!header.filename_read_only);
        assert_eq!(
            header.regenerate_filename.as_deref(),
            Some("{fields.title}.md")
        );
        assert!(header.filename_template_action);
        assert!(header.show_raw_action);
    }

    #[test]
    fn data_entries_show_their_id_and_the_data_form() {
        let authors = Collection {
            data_file: Some(posto_core::DataFile {
                format: DataFormat::Json,
                path: "authors.json".into(),
                positional: None,
            }),
            ..entry(None, None)
        };
        let data = DataEntryRef {
            collection: "authors".into(),
            id: "ada".into(),
            path: vec![0.into()],
            format: DataFormat::Json,
            identity: Default::default(),
        };
        let header = editor_header(
            "/site",
            &hugo(),
            Some("/site/authors.json"),
            "[]",
            Some(&authors),
            Some(&data),
            EditorTab::Content,
            true,
            false,
        );
        assert_eq!(header.file_name, "ada");
        assert!(header.filename_read_only);
        assert!(!header.filename_template_action);
        assert_eq!(header.content, PaneContent::DataForm);
    }

    #[test]
    fn files_the_visual_editor_would_change_offer_raw() {
        let header = |tab| {
            let content = "---\ntitle: a\n---\nBody";
            editor_header(
                "/site",
                &hugo(),
                Some("/site/a.md"),
                content,
                None,
                None,
                tab,
                false,
                true,
            )
        };
        assert_eq!(header(EditorTab::Raw).content, PaneContent::Raw);
        assert!(header(EditorTab::Raw).show_visual_action);
        assert_eq!(header(EditorTab::Content).content, PaneContent::Form);
        assert!(header(EditorTab::Content).show_raw_action);

        let notice = body_loss_notice("---\na: b\n---\nx\n  <y>\n", "x\n  <y>\n", 2, "  <y>");
        assert!(
            notice.ends_with("the formatting on line 5 (<y>)."),
            "{notice}"
        );
        let notice = body_loss_notice("x", "x", 1, "");
        assert!(notice.ends_with("around line 1."), "{notice}");
    }

    #[test]
    fn raw_files_and_no_file() {
        let header = editor_header(
            "/site",
            &hugo(),
            Some("/site/styles.css"),
            "body {}",
            None,
            None,
            EditorTab::Content,
            true,
            false,
        );
        assert_eq!(header.content, PaneContent::Raw);
        assert!(!header.show_visual_action);
        let header = editor_header(
            "/site",
            &hugo(),
            None,
            "",
            None,
            None,
            EditorTab::Content,
            true,
            false,
        );
        assert_eq!(header.content, PaneContent::Placeholder);
        assert!(!header.show_raw_action);
    }

    #[test]
    fn a_file_that_opens_only_in_raw_says_why() {
        let header = |content| {
            let path = Some("/site/posts/a.md");
            editor_header(
                "/site",
                &hugo(),
                path,
                content,
                None,
                None,
                EditorTab::Content,
                false,
                false,
            )
        };
        let unreadable = header("---js\n{ a: 1 }\n---\n");
        assert_eq!(unreadable.content, PaneContent::Raw);
        assert_eq!(
            unreadable.raw_notice.as_deref(),
            Some(
                "Form editing is unavailable: the frontmatter is JavaScript (---js), which \
                 Posto doesn't change."
            )
        );
        assert_eq!(header("+++\na = 1\n+++\n").raw_notice, None);
    }

    #[test]
    fn notices_and_filename_commits() {
        assert_eq!(
            config_error_notice(Some("bad yaml"), true).as_deref(),
            Some("Schema configuration issue (using the last available schemas) — bad yaml")
        );
        assert_eq!(config_error_notice(None, true), None);
        assert_eq!(filename_commit(" a.md ", "a.md"), FilenameCommit::Unchanged);
        assert_eq!(filename_commit("..", "a.md"), FilenameCommit::Reset);
        assert_eq!(filename_commit("x/y.md", "a.md"), FilenameCommit::Reset);
        assert_eq!(
            filename_commit(" b.md", "a.md"),
            FilenameCommit::Rename("b.md".into())
        );
    }
}
