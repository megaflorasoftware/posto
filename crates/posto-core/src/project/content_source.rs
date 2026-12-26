//! What a site's entries are: which collections there are, what their files
//! have in them, and what they're called. A framework can be a source itself,
//! as Hugo is, and a site can have more from content libraries.

use crate::body_syntax::BodySyntax;
use crate::frontmatter::FrontmatterFormat;
use crate::project::adapter::{ComponentSchemaSource, DerivedConfig, InvalidationRule};
use crate::project::detect::Marker;
use crate::project::entry_ids::EntryIdSource;
use crate::project::page_names::PageNames;
use crate::project::routes::{FileRoute, SiteFiles};
use crate::shortcodes::Shortcodes;
use crate::types::{Collection, ProjectIo, SiteConfig};
use chrono::{DateTime, FixedOffset};
use serde_json::{Map, Value};
use std::sync::Arc;

#[derive(Clone, Copy, Default)]
pub struct Capabilities {
    /// Whether the source's own collections become the site's schemas, once it
    /// has generated or declared them.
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

/// Where a source keeps a site's collection schemas, relative to the site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SchemaSources {
    /// The files that can define them.
    pub definitions: Vec<String>,
    /// The folder it generates them in, for a device that can't run it. `None`
    /// when it generates none that Posto reads.
    pub generated: Option<&'static str>,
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

/// A document whose body is about to be read.
pub struct BodyFile<'a> {
    /// The site's folder.
    pub root: &'a str,
    pub path: &'a str,
    /// The source's own shortcodes, from its [`ComponentSchemaSource`].
    pub shortcodes: &'a Arc<Shortcodes>,
    pub io: &'a dyn ProjectIo,
}

/// Where a site's collections come from. A [`Project`](crate::project::Project)
/// only asks a source about its own, so none has to look out for others. In a
/// config they can have another name than the source gave them:
/// [`SiteConfig::own_name`] tells.
pub trait ContentSource: Send + Sync {
    /// As in `sources` of the site's [`ProjectInfo`], and in front of the names
    /// of collections that another source has too. So it has to be good in a
    /// file's name.
    ///
    /// [`ProjectInfo`]: crate::project::detect::ProjectInfo
    fn name(&self) -> &'static str;
    /// What says that a site has it. A framework's own source is there anyway.
    fn markers(&self) -> Vec<Marker> {
        Vec::new()
    }
    /// The source's collections, by its own names for them. `None` when it
    /// doesn't say, or hasn't yet, which there are.
    fn load_derived_config(
        &self,
        _root: &str,
        _io: &dyn ProjectIo,
    ) -> Result<Option<DerivedConfig>, String> {
        Ok(None)
    }
    /// Settles what depends on where the site's collections are, once `.posto/`
    /// has had its say about that: how new entries are named, and what fields
    /// can refer to. What it does to other sources' collections is undone.
    fn settle(&self, _root: &str, _config: &mut SiteConfig, _io: &dyn ProjectIo) {}
    /// What in a file's body isn't Markdown.
    fn body_syntax(&self, file: &BodyFile) -> BodySyntax;
    /// Whether it puts the path that the site is under before the images in a
    /// document, so that their addresses there don't have it.
    fn adds_base(&self) -> bool {
        false
    }
    /// `None` when it has no schemas.
    fn schema_sources(&self, _root: &str, _io: &dyn ProjectIo) -> Option<SchemaSources> {
        None
    }
    /// What a new entry starts with. `None` leaves it to the defaults of the
    /// collection's fields.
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
    /// How links in the site's documents name its pages, if it has a way of its
    /// own.
    fn page_names(&self, _root: &str, _io: &dyn ProjectIo) -> Option<PageNames> {
        None
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities::default()
    }

    // For a library. A framework says these as a `ProjectAdapter`.

    /// The pages of its entries, if it has conventions for that.
    fn entry_routes(&self, _site: &SiteFiles) -> Vec<FileRoute> {
        Vec::new()
    }
    /// What a change to the site's files affects.
    fn content_invalidations(&self, _config: Option<&SiteConfig>) -> Vec<InvalidationRule> {
        Vec::new()
    }
    /// What it writes when the site is built or served, relative to the site.
    fn generated_paths(&self, _root: &str, _io: &dyn ProjectIo) -> Vec<String> {
        Vec::new()
    }
}
