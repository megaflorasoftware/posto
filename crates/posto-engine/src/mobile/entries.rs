//! The form of one file, and entries that are made, renamed and deleted: with
//! the folder that is all of one, and its translations.

use super::EntryPlace;
use crate::data_entries::{
    create_data_document_entry, delete_data_document_entry, document_format, gone_message,
    save_data_document_over, MergedDocument,
};
use crate::entry_files::{self, deletion, rename_entries, translation_renames};
use crate::file_actions::{
    folder_on_disk, refresh_filename_template, rename_failed_message, rename_for_template,
    rename_open_filename, FilenameRename, TemplateRename,
};
use crate::file_groups::load_physical_groups;
use crate::form::{Form, FormNotice};
use crate::new_file::{
    build_filled_file, build_new_file, collection_format, new_file_folder, new_file_format,
    rename_target_for_content, EntryName, NewFile, NewFileSite,
};
use crate::page_links::{broken_links_text, linked_from, plan_link_updates, LinkPlan, LinkedSite};
use posto_backend::{fs, NativeIo};
use posto_core::project::adapter::ProjectAdapter;
use posto_core::project::data_document::parse_data_document;
use posto_core::project::detect::detect_project;
use posto_core::project::detect::ProjectType;
use posto_core::project::entry_identity::{find_entry, follow_edit, follow_entry};
use posto_core::project::registry::project_adapter;
use posto_core::project::routes::{RouteIndex, SiteFiles};
use posto_core::schema::inherited::for_file;
use posto_core::schema::matching::{match_entry, new_entry_folder, takes_entries};
use posto_core::{Collection, DataEntryRef, Field, FileEntry, FileGroup, SiteConfig};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// An entry of a data file, as it was last found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownEntry {
    pub entry: DataEntryRef,
    /// The text of the file that has it there. `None` for one that's just as
    /// [`super::list_site`] or a new entry's answer has it.
    pub text: Option<String>,
    /// The file only differs from that text by what was edited here.
    pub edited: bool,
}

impl KnownEntry {
    /// Where the entry is in `content`, or what to tell the user when it's gone
    /// or could be more than one.
    fn find(&self, path: &str, content: &str) -> Result<DataEntryRef, String> {
        let parse = |text: &str| parse_data_document(text, document_format(self.entry.format));
        let next = parse(content);
        let found = match &self.text {
            // The form says what's wrong with the file.
            _ if next.error.is_some() => Ok(self.entry.clone()),
            None => find_entry(&next, &self.entry),
            Some(text) if self.edited => follow_edit(&parse(text), &next, &self.entry),
            Some(text) => follow_entry(&parse(text), &next, &self.entry),
        };
        found.map_err(|problem| problem.message(&self.entry.id, path))
    }
}

/// What the form for one file shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormFields {
    /// They fit the values the file has: those of a collection can be guesses,
    /// which the file needn't follow. They also know what the file inherits.
    pub fields: Vec<Field>,
    /// Why the file can't be read.
    pub error: Option<String>,
    /// The entry of a data file, as it is in the content.
    pub data_entry: Option<DataEntryRef>,
    /// Why that can't be found. Nothing may be edited then.
    pub missing: Option<String>,
}

/// The form for one file, or for one entry of a data file.
pub fn form_fields(
    root: String,
    collection: Option<Collection>,
    path: String,
    content: String,
    data_entry: Option<KnownEntry>,
) -> FormFields {
    let found = data_entry.map(|known| known.find(&path, &content));
    let missing = found.as_ref().and_then(|found| found.clone().err());
    let data_entry = found.and_then(Result::ok);
    if missing.is_some() {
        return FormFields {
            fields: Vec::new(),
            error: None,
            data_entry,
            missing,
        };
    }
    let entry = collection.map(|entry| for_file(&entry, &root, &path));
    let form = match (entry, data_entry.clone()) {
        (Some(entry), Some(data_entry)) => Form::data(&path, &content, entry, data_entry),
        (entry, _) => Form::frontmatter(&path, &content, entry),
    };
    FormFields {
        fields: form.fields(),
        error: match form.notice() {
            Some(FormNotice::FrontmatterError(error)) => Some(error.summary()),
            Some(FormNotice::DataError(error)) => Some(error),
            Some(FormNotice::MissingEntry { .. }) | None => None,
        },
        data_entry,
        missing,
    }
}

/// A data file after an edit was saved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedDataFile {
    /// What it has now, with changes from elsewhere if there were any.
    pub content: String,
    /// The edited entry, as it is in there.
    pub data_entry: Option<DataEntryRef>,
    /// The same, in the content that was given.
    pub given_entry: Option<DataEntryRef>,
    /// What to tell the user when it's gone or can't be told from another. An
    /// edit of one that's gone isn't saved.
    pub problem: Option<String>,
}

/// Saves a data file with an edit of `entry`, which is where it says in `base`,
/// the text that `content` was made from. What changed elsewhere stays, but the
/// user's edit wins in the values that both changed.
pub fn save_data_entry(
    path: String,
    base: String,
    content: String,
    entry: DataEntryRef,
) -> Result<SavedDataFile, String> {
    let known = |entry: DataEntryRef, text: &str, edited| KnownEntry {
        entry,
        text: Some(text.to_string()),
        edited,
    };
    let saved = save_data_document_over(&path, &base, &content, &entry)?;
    let mut found = known(entry, &base, true).find(&path, &content);
    let given_entry = found.clone().ok();
    let content = match saved {
        None => content,
        Some(MergedDocument { text, gone }) => {
            found = match gone {
                true => Err(gone_message(&path)),
                false => found.and_then(|entry| known(entry, &content, false).find(&path, &text)),
            };
            text
        }
    };
    Ok(SavedDataFile {
        content,
        problem: found.as_ref().err().cloned(),
        data_entry: found.ok(),
        given_entry,
    })
}

/// An entry that was made.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedEntry {
    pub path: String,
    /// The entry in a data file.
    pub data_entry: Option<DataEntryRef>,
    /// What to tell the user about it.
    pub notices: Vec<String>,
}

fn create(file: NewFile) -> Result<CreatedEntry, String> {
    file.create()?;
    Ok(CreatedEntry {
        path: file.path,
        data_entry: None,
        notices: file.notices,
    })
}

/// Adds an entry to a collection's data file.
fn create_data_entry(
    root: &str,
    entry: &Collection,
    values: Option<&Map<String, Value>>,
) -> Result<CreatedEntry, String> {
    let file = entry.data_file.as_ref();
    let file = file.ok_or_else(|| format!("{} isn't a data file", entry.name))?;
    let path = format!("{root}/{}", file.path);
    Ok(CreatedEntry {
        data_entry: Some(create_data_document_entry(&path, entry, values)?),
        path,
        notices: Vec::new(),
    })
}

fn collection_named<'a>(config: &'a SiteConfig, name: &str) -> Result<&'a Collection, String> {
    let mut entries = config.content.iter();
    let found = entries.find(|entry| entry.name == name);
    found.ok_or_else(|| format!("Unknown collection {name}"))
}

/// "New file" in a sidebar folder, in the format the files there have, or for
/// a data file.
pub fn create_file(
    root: String,
    project: ProjectType,
    config: SiteConfig,
    group: FileGroup,
) -> Result<CreatedEntry, String> {
    if let Some(collection) = &group.data_collection {
        return create_data_entry(&root, collection_named(&config, collection)?, None);
    }
    let group = folder_on_disk(new_file_folder(&root, &group.path, &config));
    let format = new_file_format(&root, &group.path, &config);
    let site = NewFileSite {
        root: &root,
        config: &config,
        adapter: project_adapter(project),
        io: &NativeIo,
    };
    create(build_new_file(site, &group, format)?)
}

/// A new entry of `collection` with the values the user gave it.
pub fn create_entry(
    root: String,
    project: ProjectType,
    config: SiteConfig,
    collection: String,
    values: Map<String, Value>,
) -> Result<CreatedEntry, String> {
    let entry = collection_named(&config, &collection)?;
    if entry.data_file.is_some() {
        return create_data_entry(&root, entry, Some(&values));
    }
    if !takes_entries(entry) {
        return Err(format!("{collection} takes no new files"));
    }
    let folder = new_entry_folder(entry).unwrap_or_default();
    let group = folder_on_disk(format!("{root}/{folder}").trim_end_matches('/').to_string());
    let format = collection_format(&root, entry, &config);
    let site = NewFileSite {
        root: &root,
        config: &config,
        adapter: project_adapter(project),
        io: &NativeIo,
    };
    create(build_filled_file(site, entry, &group, &values, format)?)
}

/// An entry after a rename.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenamedEntry {
    /// Its file: the one from before, unless it was renamed.
    pub path: String,
    #[serde(flatten)]
    pub place: EntryPlace,
    /// What went wrong, for the user.
    pub problem: Option<String>,
}

/// Moves the entry at `from` to `to`, with the folder that is all of it, its
/// translations, and the links to them. `Err` is why it has to keep its name.
fn rename(
    root: &str,
    config: &SiteConfig,
    adapter: &dyn ProjectAdapter,
    from: String,
    to: Result<Option<String>, String>,
    groups: &[FileGroup],
) -> RenamedEntry {
    let at = |path: String, problem| RenamedEntry {
        place: EntryPlace::of(root, config, &path),
        path,
        problem,
    };
    let to = match to {
        Ok(Some(to)) => to,
        Ok(None) => return at(from, None),
        Err(problem) => return at(from, Some(problem)),
    };
    let translations = translation_renames(root, config, adapter, &from, &to, groups);
    let renames = [&[(from.clone(), to.clone())], &translations[..]].concat();
    let links = plan_links(root, config, groups, &renames);
    if entry_files::rename_entry(&from, &to).is_err() {
        let name = EntryName::of(root, &to, match_entry(config, root, &to)).name;
        let problem = rename_failed_message(name);
        return at(from, Some(problem));
    }
    let (translated, _) = rename_entries(&translations);
    let mut broken = links.left_behind().to_vec();
    let followed = links.apply(root).map(|outdated| broken.extend(outdated));
    let broken = (!broken.is_empty()).then(|| broken_links_text(&broken));
    at(to, translated.err().or(followed.err()).or(broken))
}

fn plan_links(
    root: &str,
    config: &SiteConfig,
    groups: &[FileGroup],
    renames: &[(String, String)],
) -> LinkPlan {
    let plan = |site: &LinkedSite| plan_link_updates(site, renames);
    with_links(root, config, groups, plan).unwrap_or_default()
}

/// Looks at the links of a site. A phone can't ask the framework for its pages.
fn with_links<T>(
    root: &str,
    config: &SiteConfig,
    groups: &[FileGroup],
    look: impl Fn(&LinkedSite) -> T,
) -> Option<T> {
    let project = detect_project(root, &NativeIo).ok()?;
    let adapter = project_adapter(project.kind);
    let routes = adapter.file_routes(&SiteFiles {
        root,
        config,
        groups,
        io: &NativeIo,
    });
    Some(look(&LinkedSite {
        root,
        config,
        adapter,
        groups,
        routes: &RouteIndex::new(routes, &[]),
        io: &NativeIo,
    }))
}

/// Has a saved entry's name follow its fields, where a template says so.
pub fn follow_filename_template(
    root: String,
    config: SiteConfig,
    path: String,
    content: String,
) -> Result<RenamedEntry, String> {
    if rename_target_for_content(&root, &path, &content, &config).is_none() {
        let adapter = project_adapter(ProjectType::Generic);
        return Ok(rename(&root, &config, adapter, path, Ok(None), &[]));
    }
    let adapter = project_adapter(detect_project(&root, &NativeIo)?.kind);
    let groups = load_physical_groups(&root)?;
    let open = Some(path.as_str());
    let to = match rename_for_template(&root, open, &path, &content, &config, &groups, adapter) {
        TemplateRename::None => Ok(None),
        TemplateRename::Conflict(problem) => Err(problem),
        TemplateRename::Rename { to, .. } => Ok(Some(to)),
    };
    Ok(rename(&root, &config, adapter, path, to, &groups))
}

/// Gives an entry the name the user typed.
pub fn rename_entry(
    root: String,
    project: ProjectType,
    config: SiteConfig,
    path: String,
    filename: String,
) -> Result<RenamedEntry, String> {
    let groups = load_physical_groups(&root)?;
    let adapter = project_adapter(project);
    let to = match rename_open_filename(&root, Some(&path), &filename, &config, &groups, adapter) {
        FilenameRename::Unchanged => Ok(None),
        FilenameRename::Rejected => Err("A filename can't contain “/”.".to_string()),
        FilenameRename::Conflict(problem) => Err(problem),
        FilenameRename::Rename { to, .. } => Ok(Some(to)),
    };
    Ok(rename(&root, &config, adapter, path, to, &groups))
}

/// "Regenerate Filename": gives an entry the name that `template` makes of its
/// fields.
pub fn regenerate_filename(
    root: String,
    project: ProjectType,
    config: SiteConfig,
    path: String,
    content: String,
    template: String,
) -> Result<RenamedEntry, String> {
    let name = match match_entry(&config, &root, &path) {
        Some(entry) => refresh_filename_template(&root, &path, &content, entry, &template),
        None => Ok(None),
    };
    match name {
        Ok(Some(name)) => rename_entry(root, project, config, path, name),
        other => {
            let adapter = project_adapter(project);
            Ok(rename(&root, &config, adapter, path, other, &[]))
        }
    }
}

/// What deleting an entry takes with it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryDeletion {
    /// The folder that goes, if that is all of the entry.
    pub folder: Option<String>,
    /// What to ask first, if more goes than the entry's own file.
    pub question: Option<DeletionQuestion>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeletionQuestion {
    pub title: String,
    pub message: String,
}

pub fn entry_deletion(root: String, config: SiteConfig, file: FileEntry) -> EntryDeletion {
    let mut found = deletion(&root, &config, &file);
    let groups = load_physical_groups(&root).unwrap_or_default();
    let links = |site: &LinkedSite| linked_from(site, &found.file);
    found.linked_from = with_links(&root, &config, &groups, links).unwrap_or_default();
    let question = found.question();
    EntryDeletion {
        folder: found.file.folder,
        question: question.map(|(title, message)| DeletionQuestion { title, message }),
    }
}

/// Deletes an entry: from its data file, wherever it is in that by now, or its own file with all of `folder`
/// if [`entry_deletion`] said that goes too.
pub fn delete_entry(file: FileEntry, folder: Option<String>) -> Result<(), String> {
    match folder {
        _ if file.data_entry.is_some() => delete_data_document_entry(&file),
        Some(folder) => fs::delete_entry_folder(&folder, &file.path),
        None => fs::delete_file(file.path),
    }
}
