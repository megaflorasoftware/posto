//! The sidebar as the apps draw it. Its order, labels and folders are those of
//! the desktop app ([`crate::sidebar_tree`]).

use super::SiteGroup;
use crate::sidebar_tree::{
    can_create_file_in_group, directory_key, is_pinned, orderable_collections,
    sidebar_display_tree, sidebar_file_label, DisplayGroupNode,
};
use posto_core::{FileGroup, SiteConfig};
use serde::{Deserialize, Serialize};

/// The site's files, and how they're listed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SiteListing {
    pub groups: Vec<SiteGroup>,
    pub sidebar: Sidebar,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sidebar {
    /// In order. Files outside of any folder are in nodes without a label.
    pub nodes: Vec<SidebarNode>,
    /// Those whose order can be changed, as it is now.
    pub collections: Vec<SidebarCollection>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidebarCollection {
    pub name: String,
    pub label: String,
}

/// A folder, or a data file with its entries.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidebarNode {
    /// Identifies it from one listing to the next.
    pub key: String,
    pub label: String,
    pub path: String,
    pub kind: Option<String>,
    /// The collection whose entries are in the data file.
    pub data_collection: Option<String>,
    /// The collection that this is all of, which has settings.
    pub collection: Option<SidebarCollection>,
    /// It takes new files.
    pub can_create: bool,
    /// How it starts out.
    pub open: bool,
    pub files: Vec<SidebarFile>,
    pub children: Vec<SidebarNode>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidebarFile {
    /// Its key among the listed files.
    pub key: String,
    pub path: String,
    pub name: String,
    pub label: String,
    pub pinned: bool,
}

impl Sidebar {
    /// `groups` are as the backend lists them.
    pub(super) fn new(root: &str, config: &SiteConfig, groups: &[FileGroup]) -> Self {
        let tree = sidebar_display_tree(groups, Some(config), root);
        let collections = orderable_collections(Some(config)).into_iter();
        Self {
            nodes: tree.iter().map(|node| shown(root, config, node)).collect(),
            collections: collections.map(named).collect(),
        }
    }
}

fn named(collection: &posto_core::Collection) -> SidebarCollection {
    SidebarCollection {
        name: collection.name.clone(),
        label: (collection.label.clone()).unwrap_or_else(|| collection.name.clone()),
    }
}

fn shown(root: &str, config: &SiteConfig, node: &DisplayGroupNode) -> SidebarNode {
    let (display, group) = (&node.display, &node.display.group);
    let collection = display.collection.as_deref();
    let files = group.files.iter().map(|file| SidebarFile {
        key: file.key().to_string(),
        path: file.path.clone(),
        name: file.name.clone(),
        label: sidebar_file_label(file, collection),
        pinned: is_pinned(file, collection),
    });
    SidebarNode {
        key: directory_key(display),
        label: group.label.clone(),
        path: group.path.clone(),
        kind: group.kind.clone(),
        data_collection: group.data_collection.clone(),
        collection: collection.filter(|_| display.exact).map(named),
        can_create: can_create_file_in_group(root, &config.layout, display),
        open: node.depth == 0,
        files: files.collect(),
        children: (node.children.iter())
            .map(|child| shown(root, config, child))
            .collect(),
    }
}
