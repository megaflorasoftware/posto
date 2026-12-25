//! The app's file commands: new file, rename (by hand or by template) and
//! the follow-ups to a delete. Ported from `createNewFile`,
//! `renameForTemplate`, `renameOpenFilename`, `refreshFilenameTemplate` and
//! `deleteFile` in the old desktop app.
//!
//! Renames and deletes of the open file go through
//! [`CurrentFile`](crate::current_file::CurrentFile), which orders them with
//! saves; these functions decide what to do and what to tell the user.
//!
//! ```ignore
//! // After FileEvent::Saved { path, content }:
//! match rename_for_template(root, file.file_path(), &path, &content, &config, &groups) {
//!     TemplateRename::Rename { from, to } => { file.rename_open_file(&from, &to); }
//!     TemplateRename::Conflict(message) => notify_error(message),
//!     TemplateRename::None => {}
//! }
//! // After FileEvent::RenameFinished { result: Ok(()), to, .. }: refresh the
//! // sidebar and move the preview to `to`.
//! ```

use crate::data_entries::create_data_document_entry;
use crate::new_file::{
    build_new_file, new_file_folder, new_file_format, rename_target_for_content,
};
use posto_core::frontmatter::parse_file;
use posto_core::schema::filename::renamed_filename;
use posto_core::schema::matching::match_entry;
use posto_core::{Collection, FileEntry, FileGroup, SiteConfig};
use serde_json::Value;

/// What "New file" made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CreatedFile {
    /// Open it; start on the visual editor when `content_tab` is set (a
    /// Markdown file with a schema).
    File { path: String, content_tab: bool },
    /// An entry in a data document: refresh the data groups, then open it
    /// with [`find_data_entry`].
    DataEntry { collection: String, id: String },
}

/// "New file" in a sidebar group: an "Untitled" entry with the collection's
/// defaults, created at once. `Ok(None)` when the group's data collection
/// is no longer configured. Blocks.
///
/// A data entry is written into a document that may be open; run this as
/// [`CurrentFile::run_exclusive`](crate::current_file::CurrentFile::run_exclusive)
/// work, then reload the open file.
pub fn create_new_file(
    root: &str,
    group: &FileGroup,
    config: &SiteConfig,
) -> Result<Option<CreatedFile>, String> {
    if let Some(name) = &group.data_collection {
        let Some(collection) = config.content.iter().find(|entry| entry.name == *name) else {
            return Ok(None);
        };
        let id = create_data_document_entry(group, collection, None)?;
        return Ok(Some(CreatedFile::DataEntry {
            collection: name.clone(),
            id,
        }));
    }
    let path = new_file_folder(root, &group.path, config);
    // The sidebar shows a folder's files by collection, so ask the disk which
    // names are taken.
    let files = posto_backend::fs::list_dir_files_optional(path.clone(), Vec::new())?
        .unwrap_or_default()
        .into_iter()
        .filter(|file| file.path.rsplit_once('/').map(|(dir, _)| dir) == Some(&path))
        .collect();
    let folder = FileGroup {
        path,
        files,
        ..FileGroup::default()
    };
    let format = new_file_format(root, &folder.path, config);
    let created = build_new_file(root, &folder, config, format);
    posto_backend::fs::create_text_file(created.path.clone(), created.content)?;
    let lower = created.path.to_ascii_lowercase();
    let content_tab = (lower.ends_with(".md") || lower.ends_with(".mdx"))
        && match_entry(config, root, &created.path).is_some();
    Ok(Some(CreatedFile::File {
        path: created.path,
        content_tab,
    }))
}

/// A data entry in the refreshed sidebar groups.
pub fn find_data_entry(groups: &[FileGroup], collection: &str, id: &str) -> Option<FileEntry> {
    groups
        .iter()
        .find(|group| group.data_collection.as_deref() == Some(collection))?
        .files
        .iter()
        .find(|file| file.data_entry.as_ref().is_some_and(|entry| entry.id == id))
        .cloned()
}

fn exists(groups: &[FileGroup], path: &str) -> bool {
    groups
        .iter()
        .any(|group| group.files.iter().any(|file| file.path == path))
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TemplateRename {
    None,
    /// Another entry has the name; keep ours until the fields change.
    Conflict(String),
    Rename {
        from: String,
        to: String,
    },
}

/// After a save, whether the open file's name should follow its frontmatter
/// (the collection's filename template).
pub fn rename_for_template(
    root: &str,
    open_path: Option<&str>,
    saved_path: &str,
    content: &str,
    config: &SiteConfig,
    groups: &[FileGroup],
) -> TemplateRename {
    if open_path != Some(saved_path) {
        return TemplateRename::None;
    }
    let Some(target) = rename_target_for_content(root, saved_path, content, config) else {
        return TemplateRename::None;
    };
    if exists(groups, &target) {
        return TemplateRename::Conflict(format!(
            "A file named {} already exists.",
            file_name(&target)
        ));
    }
    TemplateRename::Rename {
        from: saved_path.to_string(),
        to: target,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FilenameRename {
    /// Not a name that can be used; the field goes back to the old one.
    Rejected,
    /// Already the name.
    Unchanged,
    /// Another file has it. The message is for the user.
    Conflict(String),
    Rename {
        from: String,
        to: String,
    },
}

/// The user typed a new filename for the open file.
pub fn rename_open_filename(
    open_path: Option<&str>,
    filename: &str,
    groups: &[FileGroup],
) -> FilenameRename {
    let Some(from) = open_path else {
        return FilenameRename::Rejected;
    };
    if filename.contains('/') {
        return FilenameRename::Rejected;
    }
    let slash = from.rfind('/').map_or(0, |slash| slash + 1);
    let target = format!("{}{filename}", &from[..slash]);
    if target == from {
        return FilenameRename::Unchanged;
    }
    if exists(groups, &target) {
        return FilenameRename::Conflict(format!("A file named {filename} already exists."));
    }
    FilenameRename::Rename {
        from: from.to_string(),
        to: target,
    }
}

/// What to tell the user when a filename rename fails on disk.
pub fn rename_failed_message(filename: &str) -> String {
    format!("Could not rename the file to {filename}.")
}

/// The filename the template gives the open file now ("Regenerate
/// Filename"), to pass to [`rename_open_filename`]. `Ok(None)` when the name
/// is already right or a field it needs is empty; `Err` is for the user.
pub fn refresh_filename_template(
    open_path: &str,
    content: &str,
    entry: &Collection,
    template: &str,
) -> Result<Option<String>, String> {
    let parsed = parse_file(content);
    let values = match parsed.doc.to_value() {
        Value::Object(values) if parsed.error.is_none() => values,
        _ => return Err("Fix the file's frontmatter before refreshing its filename.".to_string()),
    };
    Ok(renamed_filename(
        template,
        entry,
        &values,
        file_name(open_path),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use posto_backend::paths::PathExt as _;
    use serde_json::json;

    fn groups(paths: &[&str]) -> Vec<FileGroup> {
        vec![FileGroup {
            path: "/site/posts".into(),
            files: paths
                .iter()
                .map(|path| FileEntry {
                    name: file_name(path).into(),
                    path: path.to_string(),
                    ..FileEntry::default()
                })
                .collect(),
            ..FileGroup::default()
        }]
    }

    fn config() -> SiteConfig {
        serde_json::from_value(json!({"media": [], "content": [{
            "name": "posts", "type": "collection", "path": "posts", "filename": "{fields.title|slug}.md",
            "fields": [{"name": "title", "type": "string"}]
        }]}))
        .expect("config")
    }

    #[test]
    fn template_renames_only_the_open_file_and_never_onto_another() {
        let content = "---\ntitle: Taken\n---\n";
        let open = Some("/site/posts/untitled.md");
        assert_eq!(
            rename_for_template(
                "/site",
                open,
                "/site/posts/untitled.md",
                content,
                &config(),
                &groups(&[])
            ),
            TemplateRename::Rename {
                from: "/site/posts/untitled.md".into(),
                to: "/site/posts/taken.md".into()
            }
        );
        assert_eq!(
            rename_for_template(
                "/site",
                open,
                "/site/posts/untitled.md",
                content,
                &config(),
                &groups(&["/site/posts/taken.md"])
            ),
            TemplateRename::Conflict("A file named taken.md already exists.".into())
        );
        assert_eq!(
            rename_for_template(
                "/site",
                Some("/site/other.md"),
                "/site/posts/untitled.md",
                content,
                &config(),
                &[]
            ),
            TemplateRename::None
        );
    }

    #[test]
    fn filename_renames_check_the_name() {
        let open = Some("/site/posts/a.md");
        assert_eq!(
            rename_open_filename(open, "b/c.md", &[]),
            FilenameRename::Rejected
        );
        assert_eq!(
            rename_open_filename(None, "b.md", &[]),
            FilenameRename::Rejected
        );
        assert_eq!(
            rename_open_filename(open, "a.md", &[]),
            FilenameRename::Unchanged
        );
        assert_eq!(
            rename_open_filename(open, "b.md", &groups(&["/site/posts/b.md"])),
            FilenameRename::Conflict("A file named b.md already exists.".into())
        );
        assert_eq!(
            rename_open_filename(open, "b.md", &[]),
            FilenameRename::Rename {
                from: "/site/posts/a.md".into(),
                to: "/site/posts/b.md".into()
            }
        );
    }

    /// Finding F2: a template renamed bundles, sections and translations.
    #[test]
    fn templates_leave_index_files_and_languages_alone() {
        let content = "---\ntitle: Taken\n---\n";
        let config = config();
        let (entry, template) = (&config.content[0], "{fields.title|slug}.md");
        for (name, expected) in [
            ("trip/index.md", None),
            ("trip/index.fr.md", None),
            ("_index.md", None),
            ("first.fr.md", Some("taken.fr.md")),
        ] {
            let path = format!("/site/posts/{name}");
            let automatic = rename_target_for_content("/site", &path, content, &config);
            let expected_path = expected.map(|name| format!("/site/posts/{name}"));
            assert_eq!(automatic, expected_path);
            let regenerated = refresh_filename_template(&path, content, entry, template);
            assert_eq!(regenerated, Ok(expected.map(str::to_string)));
        }
    }

    #[test]
    fn refreshing_a_filename_needs_valid_frontmatter() {
        let entry = &config().content[0];
        assert_eq!(
            refresh_filename_template(
                "/site/posts/a.md",
                "---\ntitle: Hello\n---\n",
                entry,
                "{fields.title|slug}.md"
            ),
            Ok(Some("hello.md".into()))
        );
        assert!(refresh_filename_template(
            "/site/posts/a.md",
            "---\ntitle: [\n---\n",
            entry,
            "{x}.md"
        )
        .is_err());
        assert_eq!(
            refresh_filename_template(
                "/site/posts/hello.md",
                "---\ntitle: Hello\n---\n",
                entry,
                "{fields.title|slug}.md"
            ),
            Ok(None)
        );
    }

    #[test]
    fn creates_files_and_data_entries_on_disk() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().to_text();
        std::fs::create_dir_all(format!("{root}/posts")).expect("posts dir");
        std::fs::create_dir_all(format!("{root}/data")).expect("data dir");
        std::fs::write(
            format!("{root}/data/authors.json"),
            "[\n  {\n    \"id\": \"ada\"\n  }\n]\n",
        )
        .expect("data file");
        let config: SiteConfig = serde_json::from_value(json!({"media": [], "content": [
            {"name": "posts", "type": "collection", "path": "posts", "filename": "{fields.title|slug}.md",
             "fields": [{"name": "title", "type": "string"}]},
            {"name": "authors", "type": "collection", "path": "data", "dataFile": {"format": "json", "path": "data/authors.json"},
             "fields": [{"name": "name", "type": "string"}]}
        ]}))
        .expect("config");

        let posts = FileGroup {
            path: format!("{root}/posts"),
            ..FileGroup::default()
        };
        let created = create_new_file(&root, &posts, &config).expect("created");
        assert_eq!(
            created,
            Some(CreatedFile::File {
                path: format!("{root}/posts/untitled.md"),
                content_tab: true
            })
        );
        assert_eq!(
            std::fs::read_to_string(format!("{root}/posts/untitled.md")).expect("new file"),
            "---\ntitle: \"Untitled\"\n---\n"
        );

        let authors = FileGroup {
            path: format!("{root}/data/authors.json"),
            data_collection: Some("authors".into()),
            files: vec![FileEntry {
                name: "ada".into(),
                ..FileEntry::default()
            }],
            ..FileGroup::default()
        };
        let created = create_new_file(&root, &authors, &config).expect("created");
        assert_eq!(
            created,
            Some(CreatedFile::DataEntry {
                collection: "authors".into(),
                id: "untitled".into()
            })
        );
        let written =
            std::fs::read_to_string(format!("{root}/data/authors.json")).expect("data file");
        assert!(written.contains("\"id\": \"untitled\""), "{written}");
        assert!(written.contains("\"name\": \"Untitled\""), "{written}");
    }
}
