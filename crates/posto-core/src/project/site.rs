//! A site's framework and content sources together. This is what the rest of
//! the code asks. What's about a file goes to the source that has its
//! collection, and what's about the site to the framework.

use crate::body_syntax::{BodySyntax, TemplateSyntax};
use crate::paths::{below, literal};
use crate::posto::config::POSTO_INDEX_PATH;
use crate::posto::site::SiteSettings;
use crate::project::adapter::{
    BaseUse, ComponentFields, ComponentRef, ComponentSchemaSource, DerivedConfig, IgnoreRule,
    InvalidationRule, InvalidationScope, ProjectAdapter, SiteComponents,
};
use crate::project::content_source::{
    BodyFile, ContentSource, NewEntry, SchemaSources, StartingContent,
};
use crate::project::data_document::data_document_format;
use crate::project::described::Output;
use crate::project::detect::{Marker, ProjectInfo, ProjectType};
use crate::project::dev_server::FrameworkServer;
use crate::project::entry_ids::{EntryIdSource, EntryIds, PATH_ENTRY_IDS};
use crate::project::layout::SiteLayout;
use crate::project::page_names::PageNames;
use crate::project::registry::{project_adapter, CONTENT_LIBRARIES};
use crate::project::routes::{FileRoute, PageList, SiteFiles};
use crate::schema::matching::{belongs, match_entry};
use crate::shortcodes::TagForm;
use crate::types::{Collection, Diagnostic, EntryType, Origin, ProjectIo, SiteConfig};
use chrono::{DateTime, FixedOffset};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Clone, Deserialize)]
#[serde(from = "ProjectInfo")]
pub struct Project {
    framework: &'static dyn ProjectAdapter,
    /// The framework's own first, if it is one.
    sources: Vec<&'static dyn ContentSource>,
}

/// A site as it was last read.
#[derive(Clone, Copy)]
pub struct SiteView<'a> {
    pub root: &'a str,
    pub config: &'a SiteConfig,
    pub io: &'a dyn ProjectIo,
}

impl SiteView<'_> {
    fn collection_of(&self, path: &str) -> Option<&Collection> {
        match_entry(self.config, self.root, path)
    }
}

/// What a site's sources say of its collections.
#[derive(Clone, Debug, Default)]
pub struct Derived {
    /// By source, in the project's order.
    pub parts: Vec<Option<SiteConfig>>,
    /// All of it. `None` when no source says anything.
    pub config: Option<SiteConfig>,
    /// Every source that has collections has said which.
    pub complete: bool,
}

/// The components of each of a site's sources, by the source's name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProjectComponents(HashMap<&'static str, SiteComponents>);

impl std::fmt::Debug for Project {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let sources = self.sources.iter().map(|source| source.name());
        formatter
            .debug_struct("Project")
            .field("kind", &self.kind())
            .field("sources", &sources.collect::<Vec<_>>())
            .finish()
    }
}

impl From<ProjectType> for Project {
    /// A framework's site without content libraries.
    fn from(kind: ProjectType) -> Self {
        Self::new(project_adapter(kind), [])
    }
}

impl From<&ProjectInfo> for Project {
    fn from(info: &ProjectInfo) -> Self {
        let libraries = CONTENT_LIBRARIES.iter().copied();
        let libraries = libraries.filter(|source| {
            let mut found = info.sources.iter();
            found.any(|name| name == source.name())
        });
        Self::new(project_adapter(info.kind), libraries)
    }
}

impl From<ProjectInfo> for Project {
    fn from(info: ProjectInfo) -> Self {
        Self::from(&info)
    }
}

/// A diagnostic is there twice when it's in the config too.
fn without_repeats(diagnostics: impl Iterator<Item = Diagnostic>) -> Vec<Diagnostic> {
    let mut seen = HashSet::new();
    let new = diagnostics.filter(|diagnostic| {
        seen.insert((
            diagnostic.feature.clone(),
            diagnostic.collection.clone().unwrap_or_default(),
            diagnostic.code.clone(),
            diagnostic.message.clone(),
        ))
    });
    new.collect()
}

fn config_of(derived: DerivedConfig) -> SiteConfig {
    let mut config = derived.config;
    let own = config.diagnostics.take().into_iter().flatten();
    let diagnostics = without_repeats(own.chain(derived.diagnostics));
    config.diagnostics = (!diagnostics.is_empty()).then_some(diagnostics);
    config
}

/// The names of a config's collections, also of those that are only a schema or
/// an image library.
fn collection_names(config: &SiteConfig) -> BTreeSet<String> {
    let content = config.content.iter().map(|entry| &entry.name);
    let schemas = config.collection_schemas.iter().flatten();
    let libraries = config.media_libraries.iter().flatten();
    content
        .chain(schemas.map(|schema| &schema.name))
        .chain(libraries.map(|library| &library.collection))
        .cloned()
        .collect()
}

/// Gives collections other names, wherever a source's config has them.
fn rename_collections(config: &mut SiteConfig, names: &BTreeMap<String, String>) {
    let rename = |name: &mut String| {
        if let Some(new) = names.get(name) {
            name.clone_from(new);
        }
    };
    config
        .content
        .iter_mut()
        .for_each(|entry| rename(&mut entry.name));
    let schemas = config.collection_schemas.iter_mut().flatten();
    schemas.for_each(|schema| rename(&mut schema.name));
    let libraries = config.media_libraries.iter_mut().flatten();
    libraries.for_each(|library| rename(&mut library.collection));
    config.for_each_field(&mut |field| {
        field.options.collection.iter_mut().for_each(rename);
    });
    for diagnostic in config.diagnostics.iter_mut().flatten() {
        let Some(name) = &mut diagnostic.collection else {
            continue;
        };
        // It can say which file to write.
        let file = |name: &str| format!(".posto/collections/{name}.json");
        let old = file(name);
        rename(name);
        diagnostic.message = diagnostic.message.replace(&old, &file(name));
    }
}

/// Adds what's in `more` to a list, unless it's there.
fn add_new<T: PartialEq>(list: &mut Vec<T>, more: impl IntoIterator<Item = T>) {
    for item in more {
        if !list.contains(&item) {
            list.push(item);
        }
    }
}

fn add_all<T>(list: &mut Option<Vec<T>>, more: Option<Vec<T>>) {
    if let Some(more) = more {
        list.get_or_insert_default().extend(more);
    }
}

impl Project {
    /// `libraries` are the site's sources besides the framework's own.
    pub fn new(
        framework: &'static dyn ProjectAdapter,
        libraries: impl IntoIterator<Item = &'static dyn ContentSource>,
    ) -> Self {
        let own = framework.content().into_iter();
        Self {
            framework,
            sources: own.chain(libraries).collect(),
        }
    }

    pub fn kind(&self) -> ProjectType {
        self.framework.kind()
    }

    pub fn source_names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.sources.iter().map(|source| source.name())
    }

    // The site.

    /// The time by the site's own clock, for new entries.
    pub fn now(&self, root: &str, io: &dyn ProjectIo) -> DateTime<FixedOffset> {
        self.framework.now(root, io)
    }

    pub fn layout(&self, root: &str, io: &dyn ProjectIo) -> SiteLayout {
        let settings = SiteSettings::read(root, io);
        let layout = self.described_layout(&settings, root, io);
        let mut written = self.generated_paths(root, io);
        written.extend(self.followed_output(&settings, root, io));
        match written.is_empty() {
            true => layout,
            false => layout.outside(&written),
        }
    }

    /// The framework's layout with what `.posto/` says instead.
    fn described_layout(
        &self,
        settings: &SiteSettings,
        root: &str,
        io: &dyn ProjectIo,
    ) -> SiteLayout {
        let mut layout = self.framework.layout(root, io);
        if let Some(folders) = &settings.static_folders {
            layout.static_folders.clone_from(folders);
            layout.files.clear();
            layout = layout.outside(&self.framework.output_paths(root, io));
        }
        match (&settings.base, self.base_use(root, io).in_text) {
            (_, false) => layout.base.clear(),
            (Some(base), true) => layout.base.clone_from(base),
            (None, true) => {}
        }
        layout
    }

    /// Where the site's base path is needed: a library can add it to addresses in
    /// its documents, whatever the framework does.
    fn base_use(&self, root: &str, io: &dyn ProjectIo) -> BaseUse {
        let use_of_framework = self.framework.base_use(root, io);
        let is_added = self.sources.iter().any(|source| source.adds_base());
        BaseUse {
            in_text: use_of_framework.in_text && !is_added,
            ..use_of_framework
        }
    }

    /// What `.posto/` says the build writes, sorted by whether that can be.
    pub(crate) fn site_output(
        &self,
        settings: &SiteSettings,
        root: &str,
        io: &dyn ProjectIo,
    ) -> Output {
        if settings.output.is_empty() {
            return Output::default();
        }
        // Where a tool that nobody knows has its files is only a guess, which
        // isn't worth more than what's said.
        let is_known = settings.static_folders.is_some() || !self.framework.guesses_layout();
        let layout = is_known.then(|| self.described_layout(settings, root, io));
        self.described_output(settings, layout.as_ref(), root, io)
    }

    fn followed_output(
        &self,
        settings: &SiteSettings,
        root: &str,
        io: &dyn ProjectIo,
    ) -> Vec<String> {
        self.site_output(settings, root, io).followed
    }

    pub fn dev_server(&self, root: &str, io: &dyn ProjectIo) -> Result<FrameworkServer, String> {
        let mut server = self.framework.dev_server(root, io)?;
        if let Some(base) = SiteSettings::read(root, io).base {
            if self.base_use(root, io).in_preview {
                server.base_path = base;
            }
        }
        Ok(server)
    }

    pub fn site_address(&self, root: &str, io: &dyn ProjectIo) -> Option<String> {
        let described = SiteSettings::read(root, io).address;
        described.or_else(|| self.framework.site_address(root, io))
    }

    pub fn page_list(&self, root: &str, io: &dyn ProjectIo) -> Option<PageList> {
        self.framework.page_list(root, io)
    }

    pub fn package_folders(&self, root: &str, io: &dyn ProjectIo) -> Vec<String> {
        self.framework.package_folders(root, io)
    }

    pub fn has_pages_in(&self, root: &str, name: &str, io: &dyn ProjectIo) -> bool {
        self.framework.has_pages_in(root, name, io)
    }

    fn generated_paths(&self, root: &str, io: &dyn ProjectIo) -> Vec<String> {
        let sources = self.sources.iter();
        let paths = sources.flat_map(|source| source.generated_paths(root, io));
        paths.collect()
    }

    /// What the site's tools write when it's built, relative to the site.
    pub fn output_paths(&self, root: &str, io: &dyn ProjectIo) -> Vec<String> {
        let mut paths = self.framework.output_paths(root, io);
        add_new(&mut paths, self.generated_paths(root, io));
        let settings = SiteSettings::read(root, io);
        add_new(&mut paths, self.followed_output(&settings, root, io));
        paths
    }

    pub fn watch_ignores(&self) -> Vec<IgnoreRule> {
        self.framework.watch_ignores()
    }

    /// What a change to the site's files affects.
    pub fn invalidations(&self, config: Option<&SiteConfig>) -> Vec<InvalidationRule> {
        let mut rules = self.framework.invalidations(config);
        for source in &self.sources {
            rules.extend(source.content_invalidations(config));
        }
        rules.push(InvalidationRule::new(
            InvalidationScope::SiteUrl,
            [POSTO_INDEX_PATH],
        ));
        rules
    }

    /// The pages that the site's files make. For a file with several, the
    /// likeliest comes first.
    pub fn file_routes(&self, site: &SiteFiles) -> Vec<FileRoute> {
        let mut routes = self.framework.file_routes(site);
        for source in &self.sources {
            routes.extend(source.entry_routes(site));
        }
        self.describe_routes(site, &mut routes);
        routes
    }

    // The collections.

    /// Reads what every source says. One that can't be read keeps what it said
    /// before, in `previous`, and adds to `errors`.
    pub fn derive(
        &self,
        root: &str,
        io: &dyn ProjectIo,
        previous: Option<&Derived>,
        errors: &mut Vec<String>,
    ) -> Derived {
        let known = |at: usize| previous?.parts.get(at)?.clone();
        let read = |(at, source): (usize, &&'static dyn ContentSource)| {
            let loaded = source.load_derived_config(root, io);
            loaded
                .map(|loaded| loaded.map(config_of))
                .unwrap_or_else(|error| {
                    errors.push(error);
                    known(at)
                })
        };
        let parts: Vec<_> = self.sources.iter().enumerate().map(read).collect();
        let mut said = self.sources.iter().zip(&parts);
        Derived {
            complete: said
                .all(|(source, part)| part.is_some() || !source.capabilities().derives_collections),
            config: self.joined(&parts, root, io),
            parts,
        }
    }

    /// The sources' configs as one. A collection whose name another source has
    /// already gets its own source's name in front.
    fn joined(
        &self,
        parts: &[Option<SiteConfig>],
        root: &str,
        io: &dyn ProjectIo,
    ) -> Option<SiteConfig> {
        let mut joined: Option<SiteConfig> = None;
        // Those of a part that names no folders for media are the site's. Those that
        // a library names come after them.
        let several = parts.iter().flatten().count() > 1;
        let settings = SiteSettings::read(root, io);
        let own_media =
            (settings.static_folders.is_some()).then(|| self.framework.layout(root, io).media());
        for (source, part) in self.sources.iter().zip(parts) {
            let Some(mut part) = part.clone() else {
                continue;
            };
            // What a framework says of its static folders isn't so anymore.
            let is_replaced = own_media.as_ref() == Some(&part.media);
            let of_library = match self.is_own(*source) {
                true => Vec::new(),
                false => std::mem::take(&mut part.media),
            };
            if is_replaced || (several && part.media.is_empty()) || !of_library.is_empty() {
                part.media = self.described_layout(&settings, root, io).media();
                add_new(&mut part.media, of_library);
            }
            let own = collection_names(&part);
            let taken = joined.as_ref().map(collection_names).unwrap_or_default();
            let mut names = BTreeMap::new();
            for name in own.intersection(&taken) {
                let mut new = format!("{}-{name}", source.name());
                while taken.contains(&new) || own.contains(&new) {
                    new = format!("{}-{new}", source.name());
                }
                names.insert(name.clone(), new);
            }
            rename_collections(&mut part, &names);
            if !self.is_own(*source) {
                part.sources = own
                    .into_iter()
                    .map(|name| {
                        let new = names.get(&name).cloned();
                        let origin = Origin {
                            source: source.name().to_string(),
                            name: new.is_some().then(|| name.clone()),
                        };
                        (new.unwrap_or(name), origin)
                    })
                    .collect();
            }
            let Some(all) = &mut joined else {
                joined = Some(part);
                continue;
            };
            add_new(&mut all.media, part.media);
            all.content.extend(part.content);
            add_all(&mut all.collection_schemas, part.collection_schemas);
            add_all(&mut all.media_libraries, part.media_libraries);
            add_all(&mut all.diagnostics, part.diagnostics);
            all.usual_frontmatter = all.usual_frontmatter.or(part.usual_frontmatter);
            add_new(&mut all.languages, part.languages);
            add_new(&mut all.name_languages, part.name_languages);
            all.sources.extend(part.sources);
        }
        joined
    }

    /// Settles what depends on where the collections are, once `.posto/` has
    /// had its say about that.
    pub fn settle(&self, root: &str, config: &mut SiteConfig, io: &dyn ProjectIo) {
        self.leave_out_settings(config);
        if let ([own], true) = (&self.sources[..], config.sources.is_empty()) {
            return own.settle(root, config, io);
        }
        for source in &self.sources {
            let before = config.clone();
            source.settle(root, config, io);
            self.keep_others(*source, config, &before);
        }
    }

    /// Keeps the framework's own config out of collections whose globs would take
    /// it, such as `*.toml` in the site's own folder.
    fn leave_out_settings(&self, config: &mut SiteConfig) {
        let markers = self.framework.markers().into_iter();
        let sources = self.sources.iter().flat_map(|source| source.markers());
        let names = markers.chain(sources).filter_map(|marker| match marker {
            Marker::Config(name) | Marker::SharedConfig(name, _) => Some(name),
            _ => None,
        });
        for name in names.filter(|name| data_document_format(name).is_some()) {
            for entry in config.content.iter_mut() {
                let is_wide = |glob: &String| glob.rsplit('/').next() != Some(name);
                let takes = entry.kind == EntryType::Collection
                    && entry.data_file.is_none()
                    && entry.include.iter().flatten().all(is_wide)
                    && belongs(entry, "", &format!("/{name}"));
                let inside = below(&entry.path, name).filter(|_| takes);
                if let Some(inside) = inside {
                    entry.exclude.get_or_insert_default().push(literal(inside));
                }
            }
        }
    }

    /// Undoes what `source` did to collections that aren't its own.
    fn keep_others(
        &self,
        source: &dyn ContentSource,
        config: &mut SiteConfig,
        before: &SiteConfig,
    ) {
        let is_others = |name: &str| {
            let of = self.source_of(before, name);
            of.is_none_or(|of| of.name() != source.name())
        };
        for entry in config.content.iter_mut() {
            let mut known = before.content.iter();
            if let Some(known) =
                known.find(|known| known.name == entry.name && is_others(&known.name))
            {
                entry.clone_from(known);
            }
        }
        for schema in config.collection_schemas.iter_mut().flatten() {
            let mut known = before.collection_schemas.iter().flatten();
            if let Some(known) =
                known.find(|known| known.name == schema.name && is_others(&known.name))
            {
                schema.clone_from(known);
            }
        }
        for library in config.media_libraries.iter_mut().flatten() {
            let mut known = before.media_libraries.iter().flatten();
            let same = |known: &&crate::MediaLibrary| {
                known.collection == library.collection && is_others(&known.collection)
            };
            if let Some(known) = known.find(same) {
                library.clone_from(known);
            }
        }
        if let Some(found) = &mut config.diagnostics {
            let known = before.diagnostics.as_deref().unwrap_or_default();
            found.retain(|found| {
                let about = found.collection.as_deref();
                known.contains(found) || !about.is_some_and(is_others)
            });
        }
    }

    /// Where the sources keep the collections' schemas, for those that have
    /// any.
    pub fn schema_sources(&self, root: &str, io: &dyn ProjectIo) -> Vec<SchemaSources> {
        let sources = self.sources.iter();
        let found = sources.filter_map(|source| source.schema_sources(root, io));
        found.collect()
    }

    /// Whether any source has collections of its own.
    pub fn derives_collections(&self) -> bool {
        let mut sources = self.sources.iter();
        sources.any(|source| source.capabilities().derives_collections)
    }

    fn is_own(&self, source: &dyn ContentSource) -> bool {
        let own = self.framework.content();
        own.is_some_and(|own| own.name() == source.name())
    }

    /// The source that has a collection. One that isn't from any, such as what
    /// `.posto/` defines, is the framework's, if that is a source.
    fn source_of(
        &self,
        config: &SiteConfig,
        collection: &str,
    ) -> Option<&'static dyn ContentSource> {
        match config.sources.get(collection) {
            Some(origin) => {
                let mut sources = self.sources.iter().copied();
                sources.find(|source| source.name() == origin.source)
            }
            None => self.framework.content(),
        }
    }

    // Files.

    /// The source that has the file at `path`. One in no collection is the
    /// framework's, if that is a source.
    fn source_at(&self, site: &SiteView, path: &str) -> Option<&'static dyn ContentSource> {
        match site.collection_of(path) {
            Some(collection) => self.source_of(site.config, &collection.name),
            None => self.framework.content(),
        }
    }

    /// What in the body of the file at `path` isn't Markdown.
    pub fn body_syntax(
        &self,
        site: &SiteView,
        path: &str,
        components: &ProjectComponents,
    ) -> BodySyntax {
        self.syntax_in(self.source_at(site, path), site, path, components)
    }

    /// The same for any file at `path` in a collection, or in none.
    pub fn collection_syntax(
        &self,
        site: &SiteView,
        collection: Option<&Collection>,
        path: &str,
    ) -> BodySyntax {
        let source = match collection {
            Some(collection) => self.source_of(site.config, &collection.name),
            None => self.framework.content(),
        };
        self.syntax_in(source, site, path, &ProjectComponents::default())
    }

    fn syntax_in(
        &self,
        source: Option<&'static dyn ContentSource>,
        site: &SiteView,
        path: &str,
        components: &ProjectComponents,
    ) -> BodySyntax {
        let syntax = |source: &dyn ContentSource| {
            let own = components.0.get(source.name());
            source.body_syntax(&BodyFile {
                root: site.root,
                path,
                shortcodes: &own.map(|own| own.shortcodes.clone()).unwrap_or_default(),
                io: site.io,
            })
        };
        source.map(syntax).unwrap_or_else(|| {
            let mut libraries = self.sources.iter();
            BodySyntax {
                // A library can use the file all the same, where Posto couldn't
                // tell that it does.
                unknown: libraries.find_map(|source| syntax(*source).unknown),
                // Whatever the site is built with, templates are more than text.
                ..BodySyntax::for_markdown(path, TemplateSyntax::ANY, None)
            }
        })
    }

    /// The components that documents can use without importing them. Blocks.
    pub fn components(&self, site: &SiteView) -> ProjectComponents {
        let own = self.sources.iter().map(|source| {
            let components = source.capabilities().component_blocks;
            let read = SiteComponents::load(components, site.root, site.config, site.io);
            (source.name(), read)
        });
        ProjectComponents(own.collect())
    }

    /// Those that the file at `path` can use.
    pub fn components_at<'c>(
        &self,
        site: &SiteView,
        path: &str,
        components: &'c ProjectComponents,
    ) -> Option<&'c SiteComponents> {
        components.0.get(self.source_at(site, path)?.name())
    }

    /// Where the components are that the file at `path` can use.
    pub fn component_source(
        &self,
        site: &SiteView,
        path: &str,
    ) -> Option<&'static dyn ComponentSchemaSource> {
        self.source_at(site, path)?.capabilities().component_blocks
    }

    /// Whether some documents of the site can import components.
    pub fn imports_components(&self) -> bool {
        self.imported_components().next().is_some()
    }

    fn imported_components(&self) -> impl Iterator<Item = &'static dyn ComponentSchemaSource> + '_ {
        let sources = self.sources.iter();
        let sources = sources.filter_map(|source| source.capabilities().component_blocks);
        sources.filter(|source| source.form() == TagForm::Jsx)
    }

    /// The props of a component that documents import, from the first source
    /// that knows it.
    pub fn component_fields(
        &self,
        component: &ComponentRef,
        config: &SiteConfig,
        io: &dyn ProjectIo,
    ) -> Option<ComponentFields> {
        self.imported_components()
            .find_map(|source| source.component_fields(component, io, Some(config)).ok()?)
    }

    pub fn starting_content(
        &self,
        entry: &NewEntry,
        io: &dyn ProjectIo,
    ) -> Result<Option<StartingContent>, String> {
        let source = match entry.collection {
            Some(collection) => self.source_of(entry.config, &collection.name),
            None => self.framework.content(),
        };
        source.map_or(Ok(None), |source| source.starting_content(entry, io))
    }

    /// The name the entry at `path` gets when the user asks for `wanted`.
    pub fn entry_name(&self, site: (&str, &SiteConfig), path: &str, wanted: &str) -> String {
        let (root, config) = site;
        let source = match match_entry(config, root, path) {
            Some(collection) => self.source_of(config, &collection.name),
            None => self.framework.content(),
        };
        let inside = path.strip_prefix(root).unwrap_or(path);
        source.map_or_else(
            || wanted.to_string(),
            |source| source.entry_name(inside.trim_start_matches('/'), wanted),
        )
    }

    // Names.

    /// How links in the site's documents name its pages.
    pub fn page_names(&self, root: &str, io: &dyn ProjectIo) -> Vec<PageNames> {
        let sources = self.sources.iter();
        let names = sources.filter_map(|source| source.page_names(root, io));
        names.collect()
    }

    /// Whether any source has IDs for its entries.
    pub fn has_entry_ids(&self) -> bool {
        let mut sources = self.sources.iter();
        sources.any(|source| source.capabilities().entry_ids.is_some())
    }

    /// The IDs of a collection's entries. `None` when its source has none.
    pub fn entry_ids<'a>(
        &self,
        root: &'a str,
        config: &'a SiteConfig,
        collection: &'a Collection,
    ) -> Option<EntryIds<'a>> {
        let source = self.source_of(config, &collection.name)?;
        Some(EntryIds {
            source: source.capabilities().entry_ids?,
            root,
            config,
            collection,
        })
    }

    /// Whether the source of a collection has IDs for its entries, also of one
    /// that's only an image library.
    pub fn names_entries(&self, config: &SiteConfig, collection: &str) -> bool {
        let source = self.source_of(config, collection);
        source.is_some_and(|source| source.capabilities().entry_ids.is_some())
    }

    /// How the entries of an image library are named: by their paths, unless
    /// its source says otherwise.
    pub fn library_ids(&self, config: &SiteConfig, library: &str) -> &'static dyn EntryIdSource {
        let source = self.source_of(config, library);
        let own = source.and_then(|source| source.capabilities().entry_ids);
        own.unwrap_or(&PATH_ENTRY_IDS)
    }

    /// The entries that code asks for, by the collection's name in the config
    /// and where in the text their ID is.
    pub fn entry_calls(
        &self,
        config: &SiteConfig,
        code: &str,
    ) -> Vec<(String, std::ops::Range<usize>)> {
        let mut found = Vec::new();
        for source in &self.sources {
            let calls = source.capabilities().entry_ids.map(|ids| ids.calls());
            for call in calls.unwrap_or_default().iter() {
                for call in call.captures_iter(code) {
                    let (Some(name), Some(id)) = (call.name("collection"), call.name("id")) else {
                        continue;
                    };
                    let known = self.named_by(*source, config, name.as_str());
                    found.extend(known.map(|name| (name, id.range())));
                }
            }
        }
        found
    }

    /// The name in the config of what a source calls `name`.
    fn named_by(
        &self,
        source: &dyn ContentSource,
        config: &SiteConfig,
        name: &str,
    ) -> Option<String> {
        let mut others = config.sources.iter();
        let other = others.find(|(known, origin)| {
            origin.source == source.name() && origin.name.as_ref().unwrap_or(known) == name
        });
        match other {
            Some((known, _)) => Some(known.clone()),
            None => self.is_own(source).then(|| name.to_string()),
        }
    }
}
