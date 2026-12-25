//! What the iOS and Android apps ask about a site. Their interface runs in
//! JavaScript, so each call takes and returns plain JSON, keeps no state, and
//! answers for a whole list or form at once.
//!
//! `src-tauri` and `apps/ios/native` expose these functions as commands of the
//! same names. All of them block.

use crate::data_entries::{
    create_data_document_entry, delete_data_document_entry, document_format, save_data_document,
    save_data_document_over,
};
use crate::file_actions::folder_on_disk;
use crate::file_groups::{load_data_groups, load_physical_groups};
use crate::new_file::{
    build_filled_file, build_new_file, collection_format, new_file_folder, new_file_format,
    rename_target_for_content, NewFile, NewFileSite,
};
use crate::schemas::Schemas;
use crate::site_url::resolve_site_url;
use posto_backend::save::SaveOutcome;
use posto_backend::NativeIo;
use posto_core::frontmatter::FrontmatterFormat;
use posto_core::mdx::import_bindings;
use posto_core::posto::config::{
    parse_posto_collection, update_posto_collection_source, update_posto_field_template_source,
    update_posto_index_source, PostoCollectionSettings, POSTO_DIR,
};
use posto_core::project::adapter::{
    invalidation_scopes_for_paths, ComponentFields, ComponentRef, ComponentSchemaSource,
    InvalidationScope,
};
use posto_core::project::data_document::parse_data_document;
use posto_core::project::detect::{detect_project, ProjectInfo, ProjectType};
use posto_core::project::entry_identity::{find_entry, follow_entry};
use posto_core::project::folders::watch_ignores;
use posto_core::project::registry::project_adapter;
use posto_core::project::routes::{RouteIndex, SiteFiles};
use posto_core::project::workspace::{
    decide_workspace, scan_workspace, workspace_files, workspace_projects, ProjectCandidate,
    WorkspaceDecision,
};
use posto_core::schema::matching::{
    belongs, collection_folder, match_collection_for_dir, match_entry, new_entry_folder,
    path_in_collection, takes_entries,
};
use posto_core::shortcodes::TagForm;
use posto_core::{
    Collection, CollectionSort, DataEntryRef, FieldTemplateSchema, FileEntry, FileGroup, ProjectIo,
    SiteConfig,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// A site as the apps need it: what it is, and its schemas.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadedProject {
    pub project: ProjectInfo,
    /// The framework's collections with `.posto/` merged on top.
    pub config: SiteConfig,
    /// Per collection with a folder, by name.
    pub folders: BTreeMap<String, CollectionFolder>,
    /// What couldn't be read. The config lacks it then.
    pub error: Option<String>,
    /// Whether the framework's own schemas were found.
    pub has_derived: bool,
    pub capabilities: ProjectCapabilities,
    /// The frontmatter format of new files where nothing else decides.
    pub frontmatter: FrontmatterFormat,
    pub watch: WatchRules,
}

/// Folders of a collection, relative to the site.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectionFolder {
    /// The one all of its entries are in.
    pub folder: String,
    /// The one a new entry goes to, if it takes any.
    pub new_entries: Option<String>,
}

fn collection_folders(config: &SiteConfig) -> BTreeMap<String, CollectionFolder> {
    let folders = config.content.iter().filter_map(|entry| {
        let folder = CollectionFolder {
            folder: collection_folder(entry)?,
            new_entries: new_entry_folder(entry).filter(|_| takes_entries(entry)),
        };
        Some((entry.name.clone(), folder))
    });
    folders.collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectCapabilities {
    pub derives_collections: bool,
    pub component_blocks: bool,
    pub entry_ids: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchRules {
    /// Files at the top of the repository that decide which projects it has.
    pub workspace: Vec<String>,
    pub ignore: Vec<WatchIgnore>,
}

/// A file or folder to leave alone, relative to the site, except for some
/// paths directly in it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchIgnore {
    pub path: String,
    pub except: Vec<String>,
}

/// Detects the project at `root` and reads its schemas.
pub fn load_project(root: String) -> Result<LoadedProject, String> {
    load_project_from(&root, &NativeIo)
}

pub fn load_project_from(root: &str, io: &dyn ProjectIo) -> Result<LoadedProject, String> {
    let project = detect_project(root, io)?;
    let adapter = project_adapter(project.kind);
    let schemas = Schemas::load(root, adapter, io, None);
    let capabilities = adapter.capabilities();
    let ignore = watch_ignores(adapter, root, io).into_iter();
    Ok(LoadedProject {
        has_derived: schemas.has_derived(),
        capabilities: ProjectCapabilities {
            derives_collections: capabilities.derives_collections,
            component_blocks: imported_from(project.kind).is_some(),
            entry_ids: capabilities.entry_ids.is_some(),
        },
        frontmatter: schemas.config.frontmatter.unwrap_or_default(),
        watch: WatchRules {
            workspace: workspace_files().into_iter().map(String::from).collect(),
            ignore: ignore
                .map(|rule| WatchIgnore {
                    path: rule.path,
                    except: rule.except,
                })
                .collect(),
        },
        folders: collection_folders(&schemas.config),
        config: (*schemas.config).clone(),
        error: schemas.error,
        project,
    })
}

/// The projects in a repository, and which one to open.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepositoryProjects {
    /// The repository's own folder first.
    pub projects: Vec<ProjectCandidate>,
    pub decision: WorkspaceDecision,
}

pub fn repository_projects(root: String) -> Result<RepositoryProjects, String> {
    let inventory = posto_backend::workspace::scan_projects(root.clone())?;
    let scan = scan_workspace(&root, &inventory);
    Ok(RepositoryProjects {
        projects: workspace_projects(&root, &scan),
        decision: decide_workspace(&root, &scan),
    })
}

/// What has to be read again after `paths` changed.
pub fn affected_by(
    root: String,
    project: ProjectType,
    config: SiteConfig,
    paths: Vec<String>,
) -> Vec<InvalidationScope> {
    let mut scopes =
        invalidation_scopes_for_paths(project_adapter(project), &root, &paths, Some(&config));
    let preferences = format!("{root}/{POSTO_DIR}/");
    if !scopes.contains(&InvalidationScope::DerivedConfig)
        && paths.iter().any(|path| path.starts_with(&preferences))
    {
        scopes.push(InvalidationScope::DerivedConfig);
    }
    scopes
}

/// A folder in the sidebar, or a data file with its entries.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SiteGroup {
    pub label: String,
    pub path: String,
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_collection: Option<String>,
    /// The collection a new file in it would join, by name.
    pub collection: Option<String>,
    pub files: Vec<SiteEntry>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SiteEntry {
    #[serde(flatten)]
    pub file: FileEntry,
    /// The collection it belongs to, by name.
    pub collection: Option<String>,
}

fn name_of(collection: Option<&Collection>) -> Option<String> {
    collection.map(|entry| entry.name.clone())
}

/// The site's files and the entries of its data files, each with the
/// collection it belongs to.
pub fn list_site(root: String, config: SiteConfig) -> Result<Vec<SiteGroup>, String> {
    let mut groups = load_physical_groups(&root)?;
    groups.extend(load_data_groups(&root, Some(&config)));
    let group = |group: FileGroup| {
        // One data file can hold several collections' entries, one group each.
        let data = group.data_collection.clone();
        let owner = |path: &str| {
            data.clone()
                .or_else(|| name_of(match_entry(&config, &root, path)))
        };
        SiteGroup {
            collection: data
                .clone()
                .or_else(|| name_of(match_collection_for_dir(&config, &root, &group.path))),
            files: group
                .files
                .into_iter()
                .map(|file| SiteEntry {
                    collection: owner(&file.path),
                    file,
                })
                .collect(),
            label: group.label,
            path: group.path,
            kind: group.kind,
            data_collection: group.data_collection,
        }
    };
    Ok(groups.into_iter().map(group).collect())
}

/// The names of the collections that files belong to, in the order they were
/// asked for.
pub fn match_files(root: String, config: SiteConfig, paths: Vec<String>) -> Vec<Option<String>> {
    paths
        .iter()
        .map(|path| name_of(match_entry(&config, &root, path)))
        .collect()
}

/// A file that a reference may name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EntryFile {
    pub path: String,
    /// Its own `slug`, which some frameworks take for the ID.
    pub slug: Option<String>,
}

/// A page of the site.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    /// Its path as in an address, without the one all the site's pages are
    /// under.
    pub route: String,
    /// It's sure to be there.
    pub certain: bool,
}

/// Which page each file makes, by the framework's conventions: a phone can't
/// ask the framework itself.
fn route_index(
    root: &str,
    project: ProjectType,
    config: &SiteConfig,
) -> Result<RouteIndex, String> {
    let mut groups = load_physical_groups(root)?;
    groups.extend(load_data_groups(root, Some(config)));
    let routes = project_adapter(project).file_routes(&SiteFiles {
        root,
        config,
        groups: &groups,
        io: &NativeIo,
    });
    Ok(RouteIndex::new(routes, &[]))
}

/// The likeliest page of the file with this key, if it makes one.
pub fn page_of_file(
    root: String,
    project: ProjectType,
    config: SiteConfig,
    file: String,
) -> Result<Option<Page>, String> {
    let index = route_index(&root, project, &config)?;
    let route = index.routes_of(&file).into_iter().next();
    Ok(route.map(|route| Page {
        route: route.route,
        certain: route.certain,
    }))
}

/// The key of the file whose page is at `route`.
pub fn file_of_page(
    root: String,
    project: ProjectType,
    config: SiteConfig,
    route: String,
) -> Result<Option<String>, String> {
    let index = route_index(&root, project, &config)?;
    Ok(index.file_at(&route).map(str::to_string))
}

/// A file a reference to a collection can name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReferenceEntry {
    pub path: String,
    /// The ID the framework gives it, where it gives one.
    pub id: Option<String>,
}

/// The files among `files` that a reference to `collection` can name.
pub fn reference_entries(
    root: String,
    project: ProjectType,
    collection: Collection,
    files: Vec<EntryFile>,
) -> Vec<ReferenceEntry> {
    let ids = project_adapter(project)
        .capabilities()
        .entry_ids
        .filter(|_| collection.opaque_entry_ids != Some(true));
    files
        .into_iter()
        .filter(|file| belongs(&collection, &root, &file.path))
        .map(|file| ReferenceEntry {
            id: ids.and_then(|ids| {
                let inner = path_in_collection(&collection, &root, &file.path)?;
                Some(ids.derive(inner, file.slug.as_deref()))
            }),
            path: file.path,
        })
        .collect()
}

/// The site's address, as its own files give it.
pub fn site_url(root: String, project: ProjectType) -> Result<Option<String>, String> {
    resolve_site_url(&root, project_adapter(project), &NativeIo)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InsertableComponent {
    #[serde(flatten)]
    pub component: ComponentRef,
    /// The statement that imports it into the document.
    pub import: String,
}

/// Where a site's components are, if documents import them. Mobile's editor
/// doesn't know shortcodes, and keeps them as they are.
fn imported_from(project: ProjectType) -> Option<&'static dyn ComponentSchemaSource> {
    let source = project_adapter(project).capabilities().component_blocks;
    source.filter(|source| source.form() == TagForm::Jsx)
}

/// The components that can be inserted into a document.
pub fn list_components(
    root: String,
    project: ProjectType,
    document_path: String,
) -> Result<Vec<InsertableComponent>, String> {
    list_components_from(&root, project, &document_path, &NativeIo)
}

pub fn list_components_from(
    root: &str,
    project: ProjectType,
    document_path: &str,
    io: &dyn ProjectIo,
) -> Result<Vec<InsertableComponent>, String> {
    let Some(source) = imported_from(project) else {
        return Ok(Vec::new());
    };
    let components = source.list_components(root, io)?.into_iter();
    Ok(components
        .filter_map(|component| {
            Some(InsertableComponent {
                import: source.import_for(&component, document_path, &component.name, io)?,
                component,
            })
        })
        .collect())
}

/// A component that a document imports.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImportedComponent {
    pub path: String,
    /// `None` when the framework doesn't own its schema, or it can't be read.
    pub schema: Option<ComponentFields>,
}

/// The components a document's import statements name, by the names they have
/// in it.
pub fn imported_components(
    project: ProjectType,
    config: SiteConfig,
    document_path: String,
    statements: Vec<String>,
) -> BTreeMap<String, ImportedComponent> {
    let Some(source) = imported_from(project) else {
        return BTreeMap::new();
    };
    let imports = statements.iter().flat_map(|text| import_bindings(text));
    imports
        .filter_map(|import| {
            let component = source.imported_component(&document_path, &import, &NativeIo)?;
            let schema = source.component_fields(&component, &NativeIo, Some(&config));
            let imported = ImportedComponent {
                path: component.path,
                schema: schema.ok().flatten(),
            };
            Some((import.local, imported))
        })
        .collect()
}

/// The editable props of several components. `null` for one whose schema the
/// framework doesn't own, or whose source can't be read.
pub fn component_fields(
    project: ProjectType,
    config: SiteConfig,
    components: Vec<ComponentRef>,
) -> Vec<Option<ComponentFields>> {
    component_fields_from(project, &config, &components, &NativeIo)
}

pub fn component_fields_from(
    project: ProjectType,
    config: &SiteConfig,
    components: &[ComponentRef],
    io: &dyn ProjectIo,
) -> Vec<Option<ComponentFields>> {
    let source = imported_from(project);
    components
        .iter()
        .map(|component| {
            source?
                .component_fields(component, io, Some(config))
                .ok()
                .flatten()
        })
        .collect()
}

/// A file to create.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedFile {
    pub path: String,
    pub content: String,
}

impl From<NewFile> for PlannedFile {
    fn from(file: NewFile) -> Self {
        Self {
            path: file.path,
            content: file.content,
        }
    }
}

/// The file "New file" makes in a sidebar folder, in the format the ones
/// beside it have.
pub fn plan_new_file(
    root: String,
    config: SiteConfig,
    group: FileGroup,
) -> Result<PlannedFile, String> {
    let group = folder_on_disk(new_file_folder(&root, &group.path, &config));
    let format = new_file_format(&root, &group.path, &config);
    let site = NewFileSite {
        root: &root,
        config: &config,
        adapter: project_adapter(detect_project(&root, &NativeIo)?.kind),
        io: &NativeIo,
    };
    build_new_file(site, &group, format).map(PlannedFile::from)
}

/// A new entry of `collection` with the values the user gave it.
pub fn plan_new_entry(
    root: String,
    config: SiteConfig,
    collection: String,
    values: Map<String, Value>,
) -> Result<PlannedFile, String> {
    let entry = config
        .content
        .iter()
        .find(|entry| entry.name == collection)
        .filter(|entry| entry.data_file.is_none() && takes_entries(entry))
        .ok_or_else(|| format!("{collection} takes no new files"))?;
    let folder = new_entry_folder(entry).unwrap_or_default();
    let group = folder_on_disk(format!("{root}/{folder}").trim_end_matches('/').to_string());
    let format = collection_format(&root, entry, &config);
    let site = NewFileSite {
        root: &root,
        config: &config,
        adapter: project_adapter(detect_project(&root, &NativeIo)?.kind),
        io: &NativeIo,
    };
    build_filled_file(site, entry, &group, &values, format).map(PlannedFile::from)
}

/// Adds an entry to the data file of `collection`, with the values the user gave
/// it or those of a new one.
pub fn create_data_entry(
    root: String,
    config: SiteConfig,
    collection: String,
    values: Option<Map<String, Value>>,
) -> Result<DataEntryRef, String> {
    let entry = config.content.iter().find(|entry| entry.name == collection);
    let entry = entry.and_then(|entry| Some((entry, entry.data_file.as_ref()?)));
    let (entry, file) = entry.ok_or_else(|| format!("{collection} has no data file"))?;
    create_data_document_entry(&format!("{root}/{}", file.path), entry, values.as_ref())
}

/// Removes an entry that [`list_site`] listed from its data file, wherever it is
/// by now. Fails when that can't be told.
pub fn delete_data_entry(file: FileEntry) -> Result<(), String> {
    delete_data_document_entry(&file)
}

/// Where an entry is in the text of its data file. With the text it was last
/// found in, `before`, also when it was edited since. Fails with what to tell
/// the user when it's gone or could be more than one.
pub fn find_data_entry(
    before: Option<String>,
    content: String,
    entry: DataEntryRef,
) -> Result<DataEntryRef, String> {
    let parse = |text: &str| parse_data_document(text, document_format(entry.format));
    let next = parse(&content);
    if let Some(error) = next.error {
        return Err(error);
    }
    let found = match before {
        Some(before) => follow_entry(&parse(&before), &next, &entry),
        None => find_entry(&next, &entry),
    };
    found.map_err(|problem| problem.message(&entry.id, &entry.collection))
}

/// What saving a data file did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "outcome", content = "content")]
pub enum SavedDataFile {
    Saved,
    /// It had changed elsewhere too, and has both changes now: this text.
    Merged(String),
    /// Something else has a value that was edited, or the entry is gone.
    /// Nothing was written; the file has this text.
    Conflict(String),
}

/// Saves a data file with an edit of `entry`, made from the text `base`. With
/// `keep_ours`, a value that was changed elsewhere too isn't asked about.
pub fn save_data_entry(
    path: String,
    base: String,
    content: String,
    entry: DataEntryRef,
    keep_ours: bool,
) -> Result<SavedDataFile, String> {
    if keep_ours {
        save_data_document_over(&path, &base, &content, &entry)?;
        return posto_backend::fs::read_text_file(path).map(SavedDataFile::Merged);
    }
    let saved = save_data_document(&path, &base, &content, &entry)?;
    Ok(match saved {
        SaveOutcome::Saved => SavedDataFile::Saved,
        SaveOutcome::Merged(text) => SavedDataFile::Merged(text),
        SaveOutcome::Conflict(text) => SavedDataFile::Conflict(text),
    })
}

/// Where a saved file moves to when its name follows its fields.
pub fn rename_target(
    root: String,
    config: SiteConfig,
    path: String,
    content: String,
) -> Option<String> {
    rename_target_for_content(&root, &path, &content, &config)
}

/// The settings that the collection dialog owns.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CollectionPreferences {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sort: Option<CollectionSort>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pinned: Option<Vec<String>>,
}

/// The preferences a `.posto` collection file has. A malformed one has none.
pub fn collection_preferences(source: String) -> CollectionPreferences {
    let settings = parse_posto_collection(&source).unwrap_or_default();
    CollectionPreferences {
        display_name: settings.display_name,
        entry_name: settings.entry_name,
        sort: settings.sort,
        pinned: settings.pinned,
    }
}

/// A `.posto` collection file with other preferences. The rest of it stays.
pub fn update_collection_preferences(
    source: Option<String>,
    preferences: CollectionPreferences,
) -> String {
    let settings = PostoCollectionSettings {
        display_name: preferences.display_name,
        entry_name: preferences.entry_name,
        sort: preferences.sort,
        pinned: preferences.pinned,
        ..PostoCollectionSettings::default()
    };
    update_posto_collection_source(source.as_deref(), &settings)
}

/// A `.posto` collection file with another template for the field at `path`,
/// or without one. The rest of the field's definition stays.
pub fn update_field_template(
    source: Option<String>,
    path: String,
    schema: Option<FieldTemplateSchema>,
) -> String {
    update_posto_field_template_source(source.as_deref(), &path, schema.as_ref())
}

/// `.posto/index.json` with another order of collections.
pub fn update_collection_order(source: Option<String>, order: Vec<String>) -> String {
    update_posto_index_source(source.as_deref(), &order)
}
