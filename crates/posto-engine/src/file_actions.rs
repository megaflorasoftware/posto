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
//! match rename_for_template(root, file.file_path(), &path, &content, &config, &groups, project) {
//!     TemplateRename::Rename { from, to } => { file.rename_open_file(&from, &to); }
//!     TemplateRename::Conflict(message) => notify_error(message),
//!     TemplateRename::None => {}
//! }
//! // After FileEvent::RenameFinished { result: Ok(()), to, .. }: refresh the
//! // sidebar and move the preview to `to`.
//! ```

use crate::data_entries::create_data_document_entry;
use crate::file_groups::named_scalars;
use crate::new_file::{
    build_new_file, new_file_folder, new_file_format, rename_target_for_content, same_entry,
    template_name, EntryName, NewFileSite,
};
use posto_backend::NativeIo;
use posto_core::frontmatter::parse_entry;
use posto_core::project::data_document::data_document_format;
use posto_core::project::layout::SiteLayout;
use posto_core::project::Project;
use posto_core::schema::matching::{match_entry, path_in_collection};
use posto_core::{Collection, DataEntryRef, FileEntry, FileGroup, SiteConfig};
use serde_json::Value;
use std::collections::BTreeMap;

/// What "New file" made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CreatedFile {
    /// Open it; start on the visual editor when `content_tab` is set (a
    /// Markdown file with a schema).
    File {
        path: String,
        content_tab: bool,
        /// What to tell the user about it.
        notices: Vec<String>,
    },
    /// An entry in a data document: refresh the data groups, then open it
    /// with [`find_data_entry`].
    DataEntry(DataEntryRef),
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
    project: &Project,
) -> Result<Option<CreatedFile>, String> {
    if let Some(name) = &group.data_collection {
        let Some(collection) = config.content.iter().find(|entry| entry.name == *name) else {
            return Ok(None);
        };
        let created = create_data_document_entry(&group.path, collection, None)?;
        return Ok(Some(CreatedFile::DataEntry(created)));
    }
    let path = new_file_folder(root, &group.path, config);
    let folder = folder_on_disk(path, &config.layout);
    let format = new_file_format(root, &folder.path, config);
    let site = NewFileSite {
        root,
        config,
        project,
        io: &NativeIo,
    };
    let created = build_new_file(site, &folder, format)?;
    created.create()?;
    let lower = created.path.to_ascii_lowercase();
    let is_data = data_document_format(&lower).is_some();
    let content_tab = (is_data || lower.ends_with(".md") || lower.ends_with(".mdx"))
        && match_entry(config, root, &created.path).is_some();
    Ok(Some(CreatedFile::File {
        path: created.path,
        content_tab,
        notices: created.notices,
    }))
}

/// A folder with the names taken in it, by files, folders and the index files
/// of those. The sidebar
/// shows a folder's files by collection, so this asks the disk. Blocks.
pub(crate) fn folder_on_disk(path: String, layout: &SiteLayout) -> FileGroup {
    let names = posto_backend::fs::names_in(&path);
    // An entry can be a folder with an index.
    let pages = names.iter().filter(|name| !name.contains('.'));
    let pages = pages.flat_map(|folder| {
        let mut inside = posto_backend::fs::names_in(&format!("{path}/{folder}"));
        inside.retain(|name| layout.is_index(name));
        inside
            .into_iter()
            .map(move |name| format!("{folder}/{name}"))
    });
    let pages: Vec<_> = pages.collect();
    let files = names.into_iter().chain(pages).map(|name| FileEntry {
        path: format!("{path}/{name}"),
        name,
        ..FileEntry::default()
    });
    FileGroup {
        files: files.collect(),
        path,
        ..FileGroup::default()
    }
}

/// A data entry in the refreshed sidebar groups, if it's sure to be the same.
pub fn find_data_entry(groups: &[FileGroup], entry: &DataEntryRef) -> Option<FileEntry> {
    let group = groups
        .iter()
        .find(|group| group.data_collection.as_deref() == Some(&entry.collection))?;
    let listed = |file: &&FileEntry| file.data_entry.as_ref() == Some(entry);
    let same = |file: &&FileEntry| {
        let other = file.data_entry.as_ref();
        other.is_some_and(|other| other.identity.is_same(&entry.identity))
    };
    let mut others = group.files.iter().filter(same);
    let one = others.next().filter(|_| others.next().is_none());
    group.files.iter().find(listed).or(one).cloned()
}

/// Whether an entry's new path is another's. A folder is taken by anything in
/// it.
fn exists(groups: &[FileGroup], from: &str, to: &str) -> bool {
    let folder = |path: &str| {
        path.rsplit_once('/')
            .map(|(folder, _)| format!("{folder}/"))
    };
    let folder = folder(to).filter(|new| folder(from).as_ref() != Some(new));
    groups.iter().flat_map(|group| &group.files).any(|file| {
        let mut folder = folder.iter();
        file.path == to || folder.any(|folder| file.path.starts_with(folder.as_str()))
    })
}

fn taken_message(name: &str, is_folder: bool) -> String {
    let kind = if is_folder { "folder" } else { "file" };
    format!("A {kind} named {name} already exists.")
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

/// Why the entry at `from` can't move to `to`, for the user.
fn conflict(
    root: &str,
    config: &SiteConfig,
    groups: &[FileGroup],
    project: &Project,
    (from, to): (&str, &str),
    fields: Option<&BTreeMap<String, String>>,
) -> Option<String> {
    let entry = match_entry(config, root, to);
    let name = EntryName::of(root, to, entry);
    if exists(groups, from, to) {
        return Some(taken_message(name.name, name.is_folder()));
    }
    let others = groups.iter().filter(|group| group.kind.is_none());
    let others = others.flat_map(|group| &group.files);
    let site = (root, config);
    let other = same_entry(site, project, Some(from), to, fields, others)?;
    let path = entry.and_then(|entry| path_in_collection(entry, root, &other.path));
    Some(format!(
        "{} already goes by the name {}.",
        path.unwrap_or(&other.name),
        name.name.split('.').next().unwrap_or(name.name)
    ))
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
    project: &Project,
) -> TemplateRename {
    if open_path != Some(saved_path) {
        return TemplateRename::None;
    }
    let Some(target) = rename_target_for_content(root, saved_path, content, config) else {
        return TemplateRename::None;
    };
    let values = parse_entry(saved_path, content).doc.plain_values();
    let fields = named_scalars(&values);
    let paths = (saved_path, target.as_str());
    if let Some(message) = conflict(root, config, groups, project, paths, Some(&fields)) {
        return TemplateRename::Conflict(message);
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

/// The user typed a new name for the open file, or for the folder that is all
/// of it.
pub fn rename_open_filename(
    root: &str,
    open_path: Option<&str>,
    filename: &str,
    config: &SiteConfig,
    groups: &[FileGroup],
    project: &Project,
) -> FilenameRename {
    let Some(from) = open_path else {
        return FilenameRename::Rejected;
    };
    let entry = match_entry(config, root, from);
    let current = EntryName::of(root, from, entry);
    let filename = &project.entry_name((root, config), from, filename);
    if filename.contains(['/', '\\']) {
        return FilenameRename::Rejected;
    }
    let target = current.renamed(filename);
    if target == from {
        return FilenameRename::Unchanged;
    }
    let mut files = groups.iter().flat_map(|group| &group.files);
    let own = files.find(|file| file.path == from);
    let fields = own.and_then(|file| file.frontmatter.as_ref());
    if let Some(message) = conflict(root, config, groups, project, (from, &target), fields) {
        return FilenameRename::Conflict(message);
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
    root: &str,
    open_path: &str,
    content: &str,
    entry: &Collection,
    template: &str,
) -> Result<Option<String>, String> {
    let parsed = parse_entry(open_path, content);
    let values = match parsed.doc.to_value() {
        Value::Object(values) if parsed.error.is_none() => values,
        _ if parsed.is_data() => {
            return Err("Fix the file before refreshing its filename.".to_string())
        }
        _ => return Err("Fix the file's frontmatter before refreshing its filename.".to_string()),
    };
    Ok(template_name(root, open_path, entry, template, &values))
}

#[cfg(test)]
mod tests {
    use super::*;
    use posto_backend::paths::PathExt as _;
    use posto_core::project::detect::ProjectType;
    use serde_json::json;

    fn file_name(path: &str) -> &str {
        path.rsplit('/').next().unwrap_or(path)
    }

    fn rename(open: Option<&str>, name: &str, groups: &[FileGroup]) -> FilenameRename {
        rename_open_filename(
            "/site",
            open,
            name,
            &config(),
            groups,
            &ProjectType::Generic.into(),
        )
    }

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
                &groups(&[]),
                &ProjectType::Generic.into()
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
                &groups(&["/site/posts/taken.md"]),
                &ProjectType::Generic.into()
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
                &[],
                &ProjectType::Generic.into()
            ),
            TemplateRename::None
        );
    }

    #[test]
    fn filename_renames_check_the_name() {
        let open = Some("/site/posts/a.md");
        assert_eq!(rename(open, "b/c.md", &[]), FilenameRename::Rejected);
        assert_eq!(rename(None, "b.md", &[]), FilenameRename::Rejected);
        assert_eq!(rename(open, "a.md", &[]), FilenameRename::Unchanged);
        assert_eq!(
            rename(open, "b.md", &groups(&["/site/posts/b.md"])),
            FilenameRename::Conflict("A file named b.md already exists.".into())
        );
        assert_eq!(
            rename(open, "b.md", &[]),
            FilenameRename::Rename {
                from: "/site/posts/a.md".into(),
                to: "/site/posts/b.md".into()
            }
        );
    }

    /// Jekyll leaves out a post without a date in its name.
    #[test]
    fn a_jekyll_post_keeps_its_date_when_renamed() {
        let project = &Project::from(ProjectType::Jekyll);
        let from = "/site/_posts/2024-01-05-a.md";
        let renamed = rename_open_filename("/site", Some(from), "b.md", &config(), &[], project);
        let expected = FilenameRename::Rename {
            from: from.into(),
            to: "/site/_posts/2024-01-05-b.md".into(),
        };
        assert_eq!(renamed, expected);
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
            ("first.fr.md", Some("taken.fr.md")),
        ] {
            let path = format!("/site/posts/{name}");
            let automatic = rename_target_for_content("/site", &path, content, &config);
            let expected_path = expected.map(|name| format!("/site/posts/{name}"));
            assert_eq!(automatic, expected_path);
            let regenerated = refresh_filename_template("/site", &path, content, entry, template);
            assert_eq!(regenerated, Ok(expected.map(str::to_string)));
        }
        let mut config = config.clone();
        for (section_pages, expected) in [(true, None), (false, Some("/site/posts/taken.md"))] {
            config.layout.section_pages = section_pages;
            let path = "/site/posts/_index.md";
            let automatic = rename_target_for_content("/site", path, content, &config);
            assert_eq!(automatic.as_deref(), expected);
        }
    }

    #[test]
    fn refreshing_a_filename_needs_valid_frontmatter() {
        let entry = &config().content[0];
        assert_eq!(
            refresh_filename_template(
                "/site",
                "/site/posts/a.md",
                "---\ntitle: Hello\n---\n",
                entry,
                "{fields.title|slug}.md"
            ),
            Ok(Some("hello.md".into()))
        );
        assert!(refresh_filename_template(
            "/site",
            "/site/posts/a.md",
            "---\ntitle: [\n---\n",
            entry,
            "{x}.md"
        )
        .is_err());
        assert_eq!(
            refresh_filename_template(
                "/site",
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
        let created =
            create_new_file(&root, &posts, &config, &ProjectType::Generic.into()).expect("created");
        assert_eq!(
            created,
            Some(CreatedFile::File {
                path: format!("{root}/posts/untitled.md"),
                content_tab: true,
                notices: Vec::new()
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
        let created = create_new_file(&root, &authors, &config, &ProjectType::Generic.into())
            .expect("created");
        let Some(CreatedFile::DataEntry(entry)) = created else {
            panic!("not an entry: {created:?}");
        };
        assert_eq!((&*entry.collection, &*entry.id), ("authors", "untitled"));
        let written =
            std::fs::read_to_string(format!("{root}/data/authors.json")).expect("data file");
        assert!(written.contains("\"id\": \"untitled\""), "{written}");
        assert!(written.contains("\"name\": \"Untitled\""), "{written}");
    }
}
