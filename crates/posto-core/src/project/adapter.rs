//! What each framework adapter provides: derived config, invalidation rules,
//! preview routes, site URLs and optional capabilities. Adapters are
//! stateless; `registry` hands out `&'static dyn ProjectAdapter`.

use crate::body_syntax::BodySyntax;
use crate::frontmatter::FrontmatterFormat;
use crate::js::ast::Import;
use crate::project::detect::{project_markers, Marker, ProjectType};
use crate::project::dev_server::FrameworkServer;
use crate::project::entry_ids::EntryIdSource;
use crate::project::layout::SiteLayout;
use crate::project::page_names::PageNames;
use crate::project::routes::{FileRoute, PageList, SiteFiles};
use crate::shortcodes::{Content, Shortcodes, TagForm};
use crate::types::{Collection, Diagnostic, Field, ProjectIo, SiteConfig};
use chrono::{DateTime, FixedOffset};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::Arc;

pub type ProjectDiagnostic = Diagnostic;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DerivedConfig {
    pub config: SiteConfig,
    pub diagnostics: Vec<ProjectDiagnostic>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InvalidationScope {
    DerivedConfig,
    ComponentSchemas,
    MediaLibraries,
    DataDocuments,
    SiteUrl,
    /// Which page each file makes.
    Routes,
    ProjectType,
    WorkspaceLayout,
}

/// What to read again after a change to any of some files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvalidationRule {
    pub refresh: InvalidationScope,
    /// Relative to the site. `*` stands for part of a name, and `**` for
    /// anything, so `**.html` is every such file.
    pub paths: Vec<String>,
}

impl InvalidationRule {
    pub fn new<S: Into<String>>(
        refresh: InvalidationScope,
        paths: impl IntoIterator<Item = S>,
    ) -> Self {
        Self {
            refresh,
            paths: paths.into_iter().map(Into::into).collect(),
        }
    }
}

/// A file or folder to leave alone, relative to the site, except for some
/// paths directly in it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IgnoreRule {
    pub path: String,
    pub except: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComponentRef {
    /// A name to use for it: a JavaScript identifier with a leading capital.
    pub name: String,
    /// Empty for one that comes with the framework.
    pub path: String,
    /// The name the file exports it by. `None` is the default export.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub export: Option<String>,
}

/// A component's editable props, from its source.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComponentFields {
    pub fields: Vec<Field>,
    pub diagnostics: Vec<ProjectDiagnostic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slots: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_default_slot: Option<bool>,
    /// It takes content that isn't Markdown, such as code.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub verbatim_content: bool,
}

impl ComponentFields {
    pub fn of_shortcode(fields: Vec<Field>, content: Content) -> Self {
        Self {
            fields,
            slots: Some(Vec::new()),
            has_default_slot: Some(content == Content::Markdown),
            verbatim_content: content == Content::Verbatim,
            ..Self::default()
        }
    }

    fn content(&self) -> Content {
        match (self.verbatim_content, self.has_default_slot) {
            (true, _) => Content::Verbatim,
            (false, Some(true)) => Content::Markdown,
            _ => Content::None,
        }
    }
}

/// The components that every document of a site can use without importing them,
/// by name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SiteComponents {
    pub fields: HashMap<String, ComponentFields>,
    pub shortcodes: Arc<Shortcodes>,
}

impl SiteComponents {
    pub fn load(
        source: Option<&dyn ComponentSchemaSource>,
        root: &str,
        config: &SiteConfig,
        io: &dyn ProjectIo,
    ) -> Self {
        let Some(source) = source.filter(|source| source.form() != TagForm::Jsx) else {
            return Self::default();
        };
        let mut fields = HashMap::new();
        for component in source.list_components(root, io).unwrap_or_default() {
            // One that can't be read stays as it is in the text.
            if let Ok(Some(own)) = source.component_fields(&component, io, Some(config)) {
                fields.insert(component.name, own);
            }
        }
        let contents = fields
            .iter()
            .map(|(name, own)| (name.clone(), own.content()));
        Self {
            shortcodes: Arc::new(contents.collect()),
            fields,
        }
    }
}

pub trait ComponentSchemaSource: Send + Sync {
    /// How they're written in a document. Only those in JSX are imported.
    fn form(&self) -> TagForm;
    fn list_components(&self, root: &str, io: &dyn ProjectIo) -> Result<Vec<ComponentRef>, String>;
    /// `None` when the framework doesn't own a schema for this component.
    fn component_fields(
        &self,
        component: &ComponentRef,
        io: &dyn ProjectIo,
        config: Option<&SiteConfig>,
    ) -> Result<Option<ComponentFields>, String>;
    /// The statement that imports a component into a document as `local`, if it
    /// has to be.
    fn import_for(
        &self,
        _component: &ComponentRef,
        _document_path: &str,
        _local: &str,
        _io: &dyn ProjectIo,
    ) -> Option<String> {
        None
    }
    /// The component an import in a document binds, or `None` when it binds
    /// something else or its file can't be found.
    fn imported_component(
        &self,
        _document_path: &str,
        _import: &Import,
        _io: &dyn ProjectIo,
    ) -> Option<ComponentRef> {
        None
    }
}

#[derive(Clone, Copy, Default)]
pub struct Capabilities {
    /// Whether the framework's own collections become the site's schemas, once
    /// it has generated or declared them.
    pub derives_collections: bool,
    pub component_blocks: Option<&'static dyn ComponentSchemaSource>,
    pub entry_ids: Option<&'static dyn EntryIdSource>,
}

impl std::fmt::Debug for Capabilities {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Capabilities")
            .field("derives_collections", &self.derives_collections)
            .field("component_blocks", &self.component_blocks.is_some())
            .field("entry_ids", &self.entry_ids.is_some())
            .finish()
    }
}

/// Where a framework keeps a site's collection schemas, relative to the site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SchemaSources {
    /// The files that can define them.
    pub definitions: Vec<String>,
    /// The folder it generates them in, for a device that can't run it.
    pub generated: &'static str,
}

/// An entry about to be made. Its name and place are settled, by the
/// collection's filename template.
pub struct NewEntry<'a> {
    pub root: &'a str,
    pub config: &'a SiteConfig,
    pub collection: Option<&'a Collection>,
    /// The entry's file, relative to the site.
    pub path: &'a str,
    /// What it's to say: at least a title, or all that the user filled in.
    pub values: &'a Map<String, Value>,
    /// The format for its frontmatter, unless a template of the site's has
    /// another.
    pub format: FrontmatterFormat,
    pub now: DateTime<FixedOffset>,
}

/// What a new entry's file starts with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StartingContent {
    /// The whole file. Values the user gave are written over its own.
    pub content: String,
    /// Files to put beside it: from where, and to where, relative to the site.
    pub files: Vec<(String, String)>,
    /// What to tell the user, such as what couldn't be filled in.
    pub notices: Vec<String>,
}

pub trait ProjectAdapter: Send + Sync {
    fn kind(&self) -> ProjectType;
    /// The time by the site's own clock, for new entries.
    fn now(&self, _root: &str, _io: &dyn ProjectIo) -> DateTime<FixedOffset> {
        chrono::Local::now().fixed_offset()
    }
    /// What its sites are recognized by.
    fn markers(&self) -> Vec<Marker>;
    /// Folders in its sites that can look like sites themselves, as a theme
    /// does with its own config.
    fn own_folders(&self) -> &'static [&'static str] {
        &[]
    }
    /// Where the site keeps its static files and images. It has nothing in it
    /// that the framework's builds write.
    fn layout(&self, root: &str, io: &dyn ProjectIo) -> SiteLayout;
    /// `None` when the framework doesn't say, or hasn't yet, which collections
    /// there are.
    fn load_derived_config(
        &self,
        _root: &str,
        _io: &dyn ProjectIo,
    ) -> Result<Option<DerivedConfig>, String> {
        Ok(None)
    }
    /// Settles what depends on where the site's collections are, once `.posto/`
    /// has had its say about that: how new entries are named, and what fields
    /// can refer to.
    fn settle(&self, _root: &str, _config: &mut SiteConfig, _io: &dyn ProjectIo) {}
    /// What in a file's body isn't Markdown. `shortcodes` are the site's, from
    /// [`ComponentSchemaSource`].
    fn body_syntax(&self, path: &str, shortcodes: &Arc<Shortcodes>) -> BodySyntax;
    /// `None` when the framework has no schemas.
    fn schema_sources(&self, _root: &str, _io: &dyn ProjectIo) -> Option<SchemaSources> {
        None
    }
    /// What a change to the site's files affects, besides what kind of project
    /// it is.
    fn invalidations(&self, config: Option<&SiteConfig>) -> Vec<InvalidationRule>;
    /// The pages that the site's files make, as far as the framework's
    /// conventions and the site's settings tell. For a file with several, the
    /// likeliest comes first.
    fn file_routes(&self, site: &SiteFiles) -> Vec<FileRoute>;
    /// How the framework lists its pages itself, if it can.
    fn page_list(&self, _root: &str, _io: &dyn ProjectIo) -> Option<PageList> {
        None
    }
    /// The site's public address in the framework's config, as written there.
    fn site_address(&self, _root: &str, _io: &dyn ProjectIo) -> Option<String> {
        None
    }
    fn dev_server(&self, root: &str, io: &dyn ProjectIo) -> Result<FrameworkServer, String>;
    /// Files and folders that the framework's builds and installs write,
    /// relative to the site. They aren't source: they're left out when
    /// listing, watching and, unless the site commits them, publishing.
    fn output_paths(&self, root: &str, io: &dyn ProjectIo) -> Vec<String>;
    /// Whether files in the folder `name` at the top of the site can be pages.
    /// It's asked about folders with names that are mostly for build output.
    fn has_pages_in(&self, _root: &str, _name: &str, _io: &dyn ProjectIo) -> bool {
        false
    }
    /// What else the framework writes by itself, such as its state. It's
    /// neither watched nor published.
    fn watch_ignores(&self) -> Vec<IgnoreRule> {
        Vec::new()
    }
    /// What the framework, or the site for it, starts new entries with. `None`
    /// leaves it to the defaults of the collection's fields.
    fn starting_content(
        &self,
        _entry: &NewEntry,
        _io: &dyn ProjectIo,
    ) -> Result<Option<StartingContent>, String> {
        Ok(None)
    }
    /// The name the entry at `path`, relative to the site, gets when the user
    /// asks for `wanted`, where part of it means something, such as the date of
    /// a Jekyll post.
    fn entry_name(&self, _path: &str, wanted: &str) -> String {
        wanted.to_string()
    }
    /// How links in the site's documents name its pages, if the framework has
    /// a way of its own.
    fn page_names(&self, _root: &str, _io: &dyn ProjectIo) -> Option<PageNames> {
        None
    }
    /// Folders that hold packages, such as themes: a folder each, relative to
    /// the site. One that's fetched rather than part of the site isn't listed.
    fn package_folders(&self, _root: &str, _io: &dyn ProjectIo) -> Vec<String> {
        Vec::new()
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities::default()
    }
}

/// Whether a rule's glob takes a path. These run for every file that a pull
/// changes, so they aren't compiled.
fn takes(glob: &[u8], path: &[u8]) -> bool {
    match glob {
        [] => path.is_empty(),
        [b'*', b'*', rest @ ..] => (0..=path.len()).any(|at| takes(rest, &path[at..])),
        [b'*', rest @ ..] => {
            let name = path.iter().take_while(|byte| **byte != b'/').count();
            (0..=name).any(|at| takes(rest, &path[at..]))
        }
        [first, rest @ ..] => path.first() == Some(first) && takes(rest, &path[1..]),
    }
}

/// The scopes to read again after a change to these paths, relative to the
/// site, in the order of the rules.
pub fn invalidation_scopes_for_rules<S: AsRef<str>>(
    rules: &[InvalidationRule],
    paths: &[S],
) -> Vec<InvalidationScope> {
    let mut scopes = Vec::new();
    for rule in rules {
        let is_hit = |path: &S| {
            let path = path.as_ref().as_bytes();
            rule.paths.iter().any(|glob| takes(glob.as_bytes(), path))
        };
        if !scopes.contains(&rule.refresh) && paths.iter().any(is_hit) {
            scopes.push(rule.refresh);
        }
    }
    scopes
}

/// The scopes to read again in the site at `root` after a change to these
/// absolute paths.
pub fn invalidation_scopes_for_paths<S: AsRef<str>>(
    adapter: &dyn ProjectAdapter,
    root: &str,
    paths: &[S],
    config: Option<&SiteConfig>,
) -> Vec<InvalidationScope> {
    let paths = paths.iter().map(AsRef::as_ref);
    let inside: Vec<&str> = paths
        .filter_map(|path| path.strip_prefix(root)?.strip_prefix('/'))
        .collect();
    if inside.is_empty() {
        return Vec::new();
    }
    let markers = project_markers().into_iter().map(|marker| marker.path);
    let mut rules = vec![InvalidationRule::new(
        InvalidationScope::ProjectType,
        markers,
    )];
    rules.extend(adapter.invalidations(config));
    invalidation_scopes_for_rules(&rules, &inside)
}
