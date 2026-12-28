//! What the iOS and Android apps ask about a site. Their interface runs in
//! JavaScript, so each call takes and returns plain JSON, keeps no state, and
//! answers for a whole list or form at once.
//!
//! `src-tauri` and `apps/ios/native` expose these functions as commands of the
//! same names. All of them block.

mod entries;
mod media;
mod references;
mod sidebar;
mod themes;

pub use entries::*;
pub use media::*;
pub use references::*;
pub use sidebar::*;
pub use themes::*;

use crate::changes;
use crate::field_templates::{update_settings_file, write_field_template};
use crate::file_groups::{load_data_groups, load_physical_groups};
use crate::new_file::EntryName;
use crate::notices::{site_notices, Notice};
use crate::schemas::Schemas;
use crate::sidebar_tree::with_folder_entries;
use crate::site_url::resolve_site_url;
use crate::spotlight::find_favicon;
use posto_backend::settings::get_work_dir;
use posto_backend::{Backend, NativeIo};
use posto_core::frontmatter::FrontmatterFormat;
use posto_core::mdx::import_bindings;
use posto_core::posto::config::{
    expand_entry_name, parse_posto_collection, update_posto_collection_source,
    update_posto_index_source, PostoCollectionSettings,
};
use posto_core::project::adapter::{
    ComponentFields, ComponentRef, ComponentSchemaSource, InvalidationScope,
};
use posto_core::project::detect::{detect_project, ProjectInfo, ProjectType};
use posto_core::project::folders::watch_ignores;
use posto_core::project::routes::{FileRoute, RouteIndex, SiteFiles};
use posto_core::project::workspace::{
    decide_workspace, scan_workspace, workspace_files, workspace_projects, ProjectCandidate,
    WorkspaceDecision,
};
use posto_core::project::{Project, SiteView};
use posto_core::schema::matching::{
    match_collection_for_dir, match_entry, new_entry_folder, takes_entries,
};
use posto_core::shortcodes::TagForm;
use posto_core::{
    Collection, CollectionSort, FieldTemplateSchema, FileEntry, FileGroup, ProjectIo, SiteConfig,
};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::BTreeMap;

/// A site as the apps need it: what it is, and its schemas.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadedProject {
    pub project: ProjectInfo,
    /// The framework's collections with `.posto/` merged on top.
    pub config: SiteConfig,
    /// Where new entries go, by collection, relative to the site.
    pub new_entry_folders: BTreeMap<String, String>,
    /// What couldn't be read. The config lacks it then.
    pub error: Option<String>,
    /// What to tell the user about the site.
    pub notices: Vec<Notice>,
    /// Whether the framework's own schemas were found.
    pub has_derived: bool,
    pub capabilities: ProjectCapabilities,
    /// The frontmatter format of new files where nothing else decides.
    pub frontmatter: FrontmatterFormat,
    /// Those with media, for people to browse. New files go in the first.
    pub static_folders: Vec<StaticMediaFolder>,
    pub templates: TemplateTags,
    /// Those of collections that have others, by name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub collection_templates: BTreeMap<String, TemplateTags>,
    pub watch: WatchRules,
}

/// The template tags that Markdown files can have, which editors keep as they
/// are.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateTags {
    /// How they begin. The rest is only text.
    pub openings: Vec<String>,
    /// Those whose content isn't Markdown either.
    pub verbatim: Vec<String>,
    /// Syntax that nobody here knows, which is kept as it is too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unknown: Option<UnknownTags>,
}

/// As in [`UnknownSyntax`](posto_core::body_syntax::UnknownSyntax).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnknownTags {
    pub blocks: Vec<String>,
    pub inline: Vec<String>,
}

impl TemplateTags {
    fn of(project: &Project, site: &SiteView, collection: Option<&Collection>) -> Self {
        let body = project.collection_syntax(site, collection, "page.md");
        let texts = |texts: &[&str]| texts.iter().map(ToString::to_string).collect();
        let unknown = body.unknown.map(|unknown| UnknownTags {
            blocks: texts(unknown.blocks),
            inline: texts(unknown.inline),
        });
        let syntax = body.templates;
        let openings = [
            ("{{<", syntax.shortcodes),
            ("{{%", syntax.shortcodes),
            ("{{{", syntax.output),
            ("{{", syntax.output),
            ("{%", syntax.tags),
            ("{#", syntax.comments),
        ];
        let used = openings.into_iter().filter(|(_, used)| *used);
        Self {
            openings: used.map(|(opening, _)| opening.to_string()).collect(),
            verbatim: texts(syntax.verbatim),
            unknown,
        }
    }
}

fn new_entry_folders(config: &SiteConfig) -> BTreeMap<String, String> {
    let taking = config.content.iter().filter(|entry| takes_entries(entry));
    taking
        .filter_map(|entry| Some((entry.name.clone(), new_entry_folder(entry)?)))
        .collect()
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
    let info = detect_project(root, io)?;
    let project = Project::from(&info);
    let schemas = Schemas::load(root, &project, io, None);
    let ignore = watch_ignores(&project, root, io).into_iter();
    let site = SiteView {
        root,
        config: &schemas.config,
        io,
    };
    let templates = TemplateTags::of(&project, &site, None);
    let others = schemas.config.content.iter().filter_map(|entry| {
        let own = TemplateTags::of(&project, &site, Some(entry));
        (own != templates).then(|| (entry.name.clone(), own))
    });
    Ok(LoadedProject {
        notices: site_notices(
            &info,
            &schemas,
            &described_pages(root, &project, &schemas.config),
        ),
        has_derived: schemas.has_derived(),
        capabilities: ProjectCapabilities {
            derives_collections: project.derives_collections(),
            component_blocks: project.imports_components(),
            entry_ids: project.has_entry_ids(),
        },
        frontmatter: (schemas.config.frontmatter)
            .or(schemas.config.usual_frontmatter)
            .unwrap_or_default(),
        collection_templates: others.collect(),
        templates,
        watch: WatchRules {
            workspace: workspace_files().into_iter().map(String::from).collect(),
            ignore: ignore
                .map(|rule| WatchIgnore {
                    path: rule.path,
                    except: rule.except,
                })
                .collect(),
        },
        static_folders: static_media_folders(&schemas.config),
        new_entry_folders: new_entry_folders(&schemas.config),
        config: (*schemas.config).clone(),
        error: schemas.error,
        project: info,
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
    project: Project,
    config: SiteConfig,
    paths: Vec<String>,
) -> Vec<InvalidationScope> {
    changes::affected_by(&root, &project, &config, &paths)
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
    /// What the collection's template for labels calls it.
    pub label: Option<String>,
}

/// Where a file belongs.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryPlace {
    /// The collection it's in, by name.
    pub collection: Option<String>,
    /// The folder that is all of the entry, which goes by its name.
    pub folder: Option<String>,
}

impl EntryPlace {
    fn of(root: &str, config: &SiteConfig, path: &str) -> Self {
        let entry = match_entry(config, root, path);
        Self {
            collection: name_of(entry),
            folder: EntryName::of(root, path, entry).folder(),
        }
    }
}

fn name_of(collection: Option<&Collection>) -> Option<String> {
    collection.map(|entry| entry.name.clone())
}

/// The site's files and the entries of its data files, each with the
/// collection it belongs to. An entry that is a folder is listed as one file in
/// the folder above, by the folder's name.
pub fn list_site(root: String, config: SiteConfig) -> Result<SiteListing, String> {
    let mut groups = load_physical_groups(&root, &config)?;
    groups.extend(load_data_groups(&root, Some(&config)));
    let sidebar = Sidebar::new(&root, &config, &groups);
    if let Some(shown) = with_folder_entries(&groups, &config, &root) {
        groups = shown.into_iter().map(Cow::into_owned).collect();
    }
    let group = |group: FileGroup| {
        // One data file can hold several collections' entries, one group each.
        let data = group.data_collection.clone();
        let listed = |file: FileEntry| {
            let EntryPlace { collection, folder } = match &data {
                Some(name) => EntryPlace {
                    collection: Some(name.clone()),
                    folder: None,
                },
                None => EntryPlace::of(&root, &config, &file.path),
            };
            let entry = config
                .content
                .iter()
                .find(|entry| Some(&entry.name) == collection.as_ref());
            let template = entry.and_then(|entry| entry.entry_name.as_deref());
            SiteEntry {
                label: template
                    .and_then(|template| expand_entry_name(template, file.frontmatter.as_ref())),
                collection,
                file: FileEntry { folder, ..file },
            }
        };
        SiteGroup {
            files: group.files.into_iter().map(listed).collect(),
            collection: data
                .clone()
                .or_else(|| name_of(match_collection_for_dir(&config, &root, &group.path))),
            label: group.label,
            path: group.path,
            kind: group.kind,
            data_collection: group.data_collection,
        }
    };
    Ok(SiteListing {
        groups: groups.into_iter().map(group).collect(),
        sidebar,
    })
}

/// Where files belong, in the order they were asked for.
pub fn match_files(root: String, config: SiteConfig, paths: Vec<String>) -> Vec<EntryPlace> {
    let place = |path: &String| EntryPlace::of(&root, &config, path);
    paths.iter().map(place).collect()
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
fn route_index(root: &str, project: &Project, config: &SiteConfig) -> Result<RouteIndex, String> {
    Ok(RouteIndex::new(pages_of_site(root, project, config)?, &[]))
}

fn pages_of_site(
    root: &str,
    project: &Project,
    config: &SiteConfig,
) -> Result<Vec<FileRoute>, String> {
    let mut groups = load_physical_groups(root, config)?;
    groups.extend(load_data_groups(root, Some(config)));
    Ok(project.file_routes(&SiteFiles {
        root,
        config,
        groups: &groups,
        io: &NativeIo,
    }))
}

/// The site's pages, if `.posto/` has a route that can be wrong about them.
fn described_pages(root: &str, project: &Project, config: &SiteConfig) -> Vec<FileRoute> {
    let mut content = config.content.iter();
    match content.any(|collection| collection.route.is_some()) {
        true => pages_of_site(root, project, config).unwrap_or_default(),
        false => Vec::new(),
    }
}

/// The likeliest page of the file with this key, if it makes one.
pub fn page_of_file(
    root: String,
    project: Project,
    config: SiteConfig,
    file: String,
) -> Result<Option<Page>, String> {
    let index = route_index(&root, &project, &config)?;
    let route = index.routes_of(&file).into_iter().next();
    Ok(route.map(|route| Page {
        route: route.route,
        certain: route.certain,
    }))
}

/// The key of the file whose page is at `route`.
pub fn file_of_page(
    root: String,
    project: Project,
    config: SiteConfig,
    route: String,
) -> Result<Option<String>, String> {
    let index = route_index(&root, &project, &config)?;
    Ok(index.file_at(&route).map(str::to_string))
}

/// The picture of a downloaded repository's site, if it has one.
pub fn favicon(backend: &Backend, root: String) -> Option<String> {
    let work_dir = get_work_dir(backend, root.clone()).unwrap_or(root);
    find_favicon(&work_dir)
}

/// The site's address, as its own files give it.
pub fn site_url(root: String, project: ProjectType) -> Result<Option<String>, String> {
    resolve_site_url(&root, &project.into(), &NativeIo)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InsertableComponent {
    #[serde(flatten)]
    pub component: ComponentRef,
    /// The statement that imports it into the document.
    pub import: String,
}

/// Where the components are that a document can import. Mobile's editor doesn't
/// know shortcodes, and keeps them as they are.
fn imported_from(
    project: &Project,
    site: &SiteView,
    document_path: &str,
) -> Option<&'static dyn ComponentSchemaSource> {
    let source = project.component_source(site, document_path);
    source.filter(|source| source.form() == TagForm::Jsx)
}

/// The components that can be inserted into a document.
pub fn list_components(
    root: String,
    project: Project,
    config: SiteConfig,
    document_path: String,
) -> Result<Vec<InsertableComponent>, String> {
    list_components_from(&root, &project, &config, &document_path, &NativeIo)
}

pub fn list_components_from(
    root: &str,
    project: &Project,
    config: &SiteConfig,
    document_path: &str,
    io: &dyn ProjectIo,
) -> Result<Vec<InsertableComponent>, String> {
    let site = SiteView { root, config, io };
    let Some(source) = imported_from(project, &site, document_path) else {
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
    root: String,
    project: Project,
    config: SiteConfig,
    document_path: String,
    statements: Vec<String>,
) -> BTreeMap<String, ImportedComponent> {
    let site = SiteView {
        root: &root,
        config: &config,
        io: &NativeIo,
    };
    let Some(source) = imported_from(&project, &site, &document_path) else {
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
    project: Project,
    config: SiteConfig,
    components: Vec<ComponentRef>,
) -> Vec<Option<ComponentFields>> {
    component_fields_from(&project, &config, &components, &NativeIo)
}

pub fn component_fields_from(
    project: &Project,
    config: &SiteConfig,
    components: &[ComponentRef],
    io: &dyn ProjectIo,
) -> Vec<Option<ComponentFields>> {
    components
        .iter()
        .map(|component| project.component_fields(component, config, io))
        .collect()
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

/// Gives a collection's `.posto` file other preferences. The rest of it stays.
pub fn save_collection_preferences(
    root: String,
    collection: String,
    preferences: CollectionPreferences,
) -> Result<(), String> {
    let settings = PostoCollectionSettings {
        display_name: preferences.display_name,
        entry_name: preferences.entry_name,
        sort: preferences.sort,
        pinned: preferences.pinned,
        ..PostoCollectionSettings::default()
    };
    update_settings_file(&root, Some(&collection), |file| {
        update_posto_collection_source(file, &settings)
    })
}

/// Gives the field at `path`, the names of the objects it's in and its own,
/// another template in a collection's `.posto` file, or none. The rest of the field's definition stays.
pub fn save_field_template(
    root: String,
    collection: String,
    path: Vec<String>,
    schema: Option<FieldTemplateSchema>,
) -> Result<(), String> {
    write_field_template(&root, &collection, &path, schema.as_ref())
}

/// Gives `.posto/index.json` another order of collections.
pub fn save_collection_order(root: String, order: Vec<String>) -> Result<(), String> {
    update_settings_file(&root, None, |file| update_posto_index_source(file, &order))
}
