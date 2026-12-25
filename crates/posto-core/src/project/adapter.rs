//! What each framework adapter provides: derived config, invalidation rules,
//! preview routes, site URLs and optional capabilities. Adapters are
//! stateless; `registry` hands out `&'static dyn ProjectAdapter`.

use crate::frontmatter::FrontmatterFormat;
use crate::js::ast::Import;
use crate::project::detect::ProjectType;
use crate::project::dev_server::FrameworkServer;
use crate::project::entry_ids::EntryIdSource;
use crate::project::layout::SiteLayout;
use crate::project::routes::{FileRoute, PageList, SiteFiles};
use crate::types::{Collection, Diagnostic, Field, ProjectIo, SiteConfig};
use chrono::{DateTime, FixedOffset};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashSet;

pub type ProjectDiagnostic = Diagnostic;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DerivedConfig {
    pub config: SiteConfig,
    pub diagnostics: Vec<ProjectDiagnostic>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathMatcher {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exact: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glob: Option<String>,
}

impl PathMatcher {
    pub fn exact(path: impl Into<String>) -> Self {
        Self {
            exact: Some(path.into()),
            ..Self::default()
        }
    }

    pub fn prefix(path: impl Into<String>) -> Self {
        Self {
            prefix: Some(path.into()),
            ..Self::default()
        }
    }

    pub fn glob(pattern: impl Into<String>) -> Self {
        Self {
            glob: Some(pattern.into()),
            ..Self::default()
        }
    }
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvalidationRule {
    pub paths: Vec<PathMatcher>,
    pub refresh: InvalidationScope,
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
}

pub trait ComponentSchemaSource: Send + Sync {
    fn list_components(&self, root: &str, io: &dyn ProjectIo) -> Result<Vec<ComponentRef>, String>;
    /// `None` when the framework doesn't own a schema for this component.
    fn component_fields(
        &self,
        component: &ComponentRef,
        io: &dyn ProjectIo,
        config: Option<&SiteConfig>,
    ) -> Result<Option<ComponentFields>, String>;
    /// The statement that imports a component into a document as `local`.
    fn import_for(
        &self,
        component: &ComponentRef,
        document_path: &str,
        local: &str,
        io: &dyn ProjectIo,
    ) -> String;
    /// The component an import in a document binds, or `None` when it binds
    /// something else or its file can't be found.
    fn imported_component(
        &self,
        document_path: &str,
        import: &Import,
        io: &dyn ProjectIo,
    ) -> Option<ComponentRef>;
}

#[derive(Clone, Copy)]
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
    /// Where the site keeps its static files and images. It has nothing in it
    /// that the framework's builds write.
    fn layout(&self, root: &str, io: &dyn ProjectIo) -> SiteLayout;
    fn load_derived_config(
        &self,
        root: &str,
        io: &dyn ProjectIo,
    ) -> Result<Option<DerivedConfig>, String>;
    /// `None` when the framework has no schemas.
    fn schema_sources(&self, root: &str, io: &dyn ProjectIo) -> Option<SchemaSources>;
    fn invalidations(&self, root: &str, config: Option<&SiteConfig>) -> Vec<InvalidationRule>;
    /// The pages that the site's files make, as far as the framework's
    /// conventions and the site's settings tell. For a file with several, the
    /// likeliest comes first.
    fn file_routes(&self, site: &SiteFiles) -> Vec<FileRoute>;
    /// How the framework lists its pages itself, if it can.
    fn page_list(&self, root: &str, io: &dyn ProjectIo) -> Option<PageList>;
    /// The site's public address in the framework's config, as written there.
    fn site_address(&self, root: &str, io: &dyn ProjectIo) -> Option<String>;
    fn dev_server(&self, root: &str, io: &dyn ProjectIo) -> Result<FrameworkServer, String>;
    /// Files and folders that the framework's builds and installs write,
    /// relative to the site. They aren't source: they're left out when
    /// listing, watching and, unless the site commits them, publishing.
    fn output_paths(&self, root: &str, io: &dyn ProjectIo) -> Vec<String>;
    /// What else the framework writes by itself, such as its state. It's
    /// neither watched nor published.
    fn watch_ignores(&self) -> Vec<IgnoreRule>;
    /// What the framework, or the site for it, starts new entries with. `None`
    /// leaves it to the defaults of the collection's fields.
    fn starting_content(
        &self,
        _entry: &NewEntry,
        _io: &dyn ProjectIo,
    ) -> Result<Option<StartingContent>, String> {
        Ok(None)
    }
    /// The name an entry gets when the user asks for `wanted`, where part of
    /// it means something, such as the date of a Jekyll post.
    fn entry_name(&self, _collection: &Collection, _current: &str, wanted: &str) -> String {
        wanted.to_string()
    }
    /// Folders that hold packages, such as themes: a folder each, relative to
    /// the site. One that's fetched rather than part of the site isn't listed.
    fn package_folders(&self, _root: &str, _io: &dyn ProjectIo) -> Vec<String> {
        Vec::new()
    }
    fn capabilities(&self) -> Capabilities;
}

/// A glob as a regular expression.
fn glob_pattern(glob: &str) -> String {
    // JavaScript's `.` stops at line terminators.
    const ANY: &str = "[^\\n\\r\\u{2028}\\u{2029}]";
    let mut pattern = String::from("^");
    let mut chars = glob.chars().peekable();
    while let Some(char) = chars.next() {
        match char {
            '*' if chars.peek() == Some(&'*') => {
                chars.next();
                pattern.push_str(ANY);
                pattern.push('*');
            }
            '*' => pattern.push_str("[^/]*"),
            '?' => pattern.push_str("[^/]"),
            char => pattern.push_str(&regex::escape(&char.to_string())),
        }
    }
    pattern.push('$');
    pattern
}

/// Whether any of the paths matches any of the matchers.
fn any_match<S: AsRef<str>>(paths: &[S], matchers: &[PathMatcher]) -> bool {
    let given = |text: &Option<String>| text.clone().filter(|text| !text.is_empty());
    let exact: HashSet<_> = matchers.iter().filter_map(|m| given(&m.exact)).collect();
    let prefixes: Vec<_> = matchers.iter().filter_map(|m| given(&m.prefix)).collect();
    let plain = paths
        .iter()
        .map(AsRef::as_ref)
        .any(|path| exact.contains(path) || prefixes.iter().any(|prefix| path.starts_with(prefix)));
    if plain {
        return true;
    }
    // Compiling takes far longer than matching, so it's done once for all paths.
    let globs = matchers.iter().filter_map(|matcher| given(&matcher.glob));
    let mut globs = globs.filter_map(|glob| Regex::new(&glob_pattern(&glob)).ok());
    globs.any(|glob| paths.iter().any(|path| glob.is_match(path.as_ref())))
}

/// Refresh scopes for the rules some changed path matches, de-duplicated in
/// rule order.
pub fn invalidation_scopes_for_rules<S: AsRef<str>>(
    rules: &[InvalidationRule],
    paths: &[S],
) -> Vec<InvalidationScope> {
    let mut scopes = Vec::new();
    for rule in rules {
        if !scopes.contains(&rule.refresh) && any_match(paths, &rule.paths) {
            scopes.push(rule.refresh);
        }
    }
    scopes
}

/// Resolves changed paths to a de-duplicated set of adapter refresh scopes.
pub fn invalidation_scopes_for_paths<S: AsRef<str>>(
    adapter: &dyn ProjectAdapter,
    root: &str,
    paths: &[S],
    config: Option<&SiteConfig>,
) -> Vec<InvalidationScope> {
    if paths.is_empty() {
        return Vec::new();
    }
    invalidation_scopes_for_rules(&adapter.invalidations(root, config), paths)
}
