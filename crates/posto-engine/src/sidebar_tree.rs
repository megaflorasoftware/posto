//! The sidebar's files: the backend's flat list of directories, with collection
//! settings applied, as a tree.

use crate::collection_prefs::apply_collection_prefs;
use crate::entry_files::{language_in_name, without_language};
use crate::new_file::EntryName;
use posto_core::js::{locale_compare_with, CompareOptions, Sensitivity};
use posto_core::posto::config::expand_entry_name;
use posto_core::project::layout::{SiteLayout, StaticFolder};
use posto_core::schema::matching::{
    collection_folder, match_collection_for_dir, match_entry, named_folders, new_entry_folder,
    takes_entries,
};
use posto_core::{Collection, EntryType, FileEntry, FileGroup, Language, SiteConfig};
use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub struct DisplayGroup {
    pub group: FileGroup,
    /// Collection the group's directory belongs to, when one is defined.
    pub collection: Option<Arc<Collection>>,
    /// The group is the collection's own folder (or document), not a
    /// subfolder. Only these
    /// carry the collection's label and settings button.
    pub exact: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DisplayGroupNode {
    pub display: DisplayGroup,
    pub children: Vec<DisplayGroupNode>,
    /// Zero for sidebar roots, which start open.
    pub depth: usize,
}

fn normalized_path(path: &str) -> String {
    path.replace('\\', "/").trim_end_matches('/').to_string()
}

fn joined_path(parent: &str, child: &str) -> String {
    let (parent, child) = (normalized_path(parent), child.replace('\\', "/"));
    match child.trim_matches('/') {
        "" => parent,
        child => format!("{parent}/{child}"),
    }
}

/// `child` below `parent`: empty when they are the same, `None` when it isn't inside.
fn relative_path(parent: &str, child: &str) -> Option<String> {
    let child = normalized_path(child);
    let rest = child.strip_prefix(&normalized_path(parent))?;
    if rest.is_empty() {
        return Some(String::new());
    }
    rest.strip_prefix('/').map(str::to_string)
}

fn collection_label(collection: &Collection) -> &str {
    collection.label.as_deref().unwrap_or(&collection.name)
}

fn compare_order(a: Option<f64>, b: Option<f64>) -> Ordering {
    a.unwrap_or(f64::INFINITY)
        .total_cmp(&b.unwrap_or(f64::INFINITY))
}

fn compare_labels(a: &str, b: &str) -> Ordering {
    locale_compare_with(
        a,
        b,
        CompareOptions {
            sensitivity: Sensitivity::Base,
            ..CompareOptions::default()
        },
    )
}

impl DisplayGroupNode {
    fn new(mut display: DisplayGroup, depth: usize, label: String) -> Self {
        display.group.label = label;
        Self {
            display,
            children: Vec::new(),
            depth,
        }
    }

    /// A folder the backend didn't list because it holds only other folders.
    fn inferred(
        path: &str,
        label: String,
        collection: Option<Arc<Collection>>,
        exact: bool,
        depth: usize,
    ) -> Self {
        let group = FileGroup {
            label,
            path: path.to_string(),
            ..FileGroup::default()
        };
        Self {
            display: DisplayGroup {
                group,
                collection,
                exact,
            },
            children: Vec::new(),
            depth,
        }
    }
}

/// The site's folders with each entry that is a folder shown as one file in the
/// folder above, by the folder's name, and so the page of a section. `None`
/// when there are none.
pub fn with_folder_entries<'a>(
    groups: &'a [FileGroup],
    config: &SiteConfig,
    root: &str,
) -> Option<Vec<Cow<'a, FileGroup>>> {
    let folder_name = |file: &FileEntry| {
        let (folder, own) = file.path.rsplit_once('/')?;
        if !config.layout.is_folder_page(own) {
            return None;
        }
        let entry = match_entry(config, root, &file.path)?;
        let name = EntryName::of(root, &file.path, Some(entry));
        let is_section = config.layout.is_section_page(own) && entry.kind != EntryType::File;
        if !name.is_folder() && !is_section {
            return None;
        }
        let (parent, name) = folder.rsplit_once('/')?;
        // The first page of all has no folder to go by.
        let base = joined_path(root, &collection_folder(entry)?);
        let (parent, name) = match folder == base {
            true => (folder, if is_section { "Home" } else { return None }),
            false => (parent, name),
        };
        let name = match language_in_name(own, &config.languages) {
            Some(language) => format!("{name} ({language})"),
            None => name.to_string(),
        };
        Some((parent.to_string(), name))
    };
    let mut moved: BTreeMap<String, Vec<FileEntry>> = BTreeMap::new();
    let mut kept = Vec::with_capacity(groups.len());
    for group in groups {
        if group.kind.is_some() || group.data_collection.is_some() {
            kept.push(Cow::Borrowed(group));
            continue;
        }
        let is_moved = |file: &FileEntry| {
            let own = file.path.rsplit('/').next().unwrap_or_default();
            config.layout.is_folder_page(own)
        };
        if !group.files.iter().any(is_moved) {
            kept.push(Cow::Borrowed(group));
            continue;
        }
        let mut files = Vec::with_capacity(group.files.len());
        for file in &group.files {
            match folder_name(file) {
                Some((folder, name)) => moved.entry(folder).or_default().push(FileEntry {
                    name,
                    ..file.clone()
                }),
                None => files.push(file.clone()),
            }
        }
        if !files.is_empty() || group.files.is_empty() {
            kept.push(Cow::Owned(FileGroup {
                files,
                label: group.label.clone(),
                path: group.path.clone(),
                kind: None,
                data_collection: None,
            }));
        }
    }
    if moved.is_empty() {
        return None;
    }
    for group in &mut kept {
        if group.kind.is_none() && group.data_collection.is_none() {
            if let Some(files) = moved.remove(&group.path) {
                let group = group.to_mut();
                group.files.extend(files);
                sort_files(&mut group.files);
            }
        }
    }
    kept.extend(moved.into_iter().map(|(path, mut files)| {
        sort_files(&mut files);
        Cow::Owned(FileGroup {
            label: relative_path(root, &path).unwrap_or_default(),
            path,
            files,
            ..FileGroup::default()
        })
    }));
    // As the backend lists them: folders by name, then what isn't one.
    kept.sort_by(|a, b| {
        let made_up = |group: &FileGroup| group.kind.is_some() || group.data_collection.is_some();
        let folders = (!made_up(a) && !made_up(b)).then(|| a.label.cmp(&b.label));
        made_up(a)
            .cmp(&made_up(b))
            .then(folders.unwrap_or(Ordering::Equal))
    });
    Some(kept)
}

/// By title, else name, as the backend does.
fn sort_files(files: &mut [FileEntry]) {
    files.sort_by_cached_key(|file| file.title.as_ref().unwrap_or(&file.name).to_lowercase());
}

/// Puts each translation right after its original, in whatever order those are.
fn beside_originals(files: Vec<FileEntry>, languages: &[Language]) -> Vec<FileEntry> {
    let original = |file: &FileEntry| {
        let (folder, name) = file.path.rsplit_once('/').unwrap_or(("", &file.path));
        format!("{folder}/{}", without_language(name, languages))
    };
    let mut place: HashMap<String, usize> = HashMap::new();
    let mut entries: Vec<Vec<FileEntry>> = Vec::new();
    for file in files {
        let index = *place.entry(original(&file)).or_insert(entries.len());
        match entries.get_mut(index) {
            Some(entry) => entry.push(file),
            None => entries.push(vec![file]),
        }
    }
    for entry in &mut entries {
        entry.sort_by_key(|file| {
            let name = file.path.rsplit('/').next().unwrap_or(&file.path);
            language_in_name(name, languages).map(str::to_string)
        });
    }
    entries.into_iter().flatten().collect()
}

/// A folder's files by the collection they belong to, in the order found.
fn files_by_collection<'a>(
    group: &FileGroup,
    config: &'a SiteConfig,
    root: &str,
) -> Vec<(Option<&'a Collection>, Vec<FileEntry>)> {
    let mut parts: Vec<(Option<&Collection>, Vec<FileEntry>)> = Vec::new();
    for file in &group.files {
        let owner = match_entry(config, root, &file.path);
        let part = parts.iter_mut().find(|(collection, _)| {
            collection.map(std::ptr::from_ref) == owner.map(std::ptr::from_ref)
        });
        match part {
            Some((_, files)) => files.push(file.clone()),
            None => parts.push((owner, vec![file.clone()])),
        }
    }
    if parts.is_empty() {
        parts.push((
            match_collection_for_dir(config, root, &group.path),
            Vec::new(),
        ));
    }
    parts
}

/// Where each collection comes among the others: by `.posto` order, then by
/// label.
fn collection_places(config: &SiteConfig) -> HashMap<&str, usize> {
    let mut entries: Vec<&Collection> = config.content.iter().collect();
    let compare = |a: &&Collection, b: &&Collection| {
        compare_order(a.order, b.order)
            .then_with(|| compare_labels(collection_label(a), collection_label(b)))
    };
    entries.sort_by(compare);
    let mut place = 0;
    let mut places = HashMap::new();
    for (index, entry) in entries.iter().enumerate() {
        // Those that are equal stay in the order of their folders.
        if index > 0 && compare(&entries[index - 1], entry) != Ordering::Equal {
            place = index;
        }
        places.entry(entry.name.as_str()).or_insert(place);
    }
    places
}

/// Groups in display order with collection settings applied. Loose root files
/// come first, then collections (by `.posto` order, then by label), then
/// folders of files in no collection in the backend's order, then styles. A
/// folder that several collections share has a group for each, and a collection
/// that is one file has a group without a label, as loose files do.
pub fn sidebar_display_groups(
    groups: &[FileGroup],
    config: Option<&SiteConfig>,
    root: &str,
) -> Vec<DisplayGroup> {
    let plain = |group: FileGroup| DisplayGroup {
        group,
        collection: None,
        exact: false,
    };
    let Some(config) = config else {
        return groups.iter().cloned().map(plain).collect();
    };

    let shown = with_folder_entries(groups, config, root);
    let shown = shown.unwrap_or_else(|| groups.iter().map(Cow::Borrowed).collect());
    // Groups of one collection share its entry instead of each copying it.
    let mut shared: HashMap<*const Collection, Arc<Collection>> = HashMap::new();
    let mut displays: Vec<(u8, DisplayGroup)> = Vec::new();
    for group in &shown {
        let group = group.as_ref();
        if group.kind.as_deref() == Some("styles") {
            displays.push((3, plain(group.clone())));
            continue;
        }
        let parts = match &group.data_collection {
            Some(name) => {
                let entry = config.content.iter().find(|entry| entry.name == *name);
                vec![(entry, group.files.clone())]
            }
            None => files_by_collection(group, config, root),
        };
        for (entry, files) in parts {
            let mut group = FileGroup {
                files,
                label: group.label.clone(),
                path: group.path.clone(),
                kind: group.kind.clone(),
                data_collection: group.data_collection.clone(),
            };
            let Some(entry) = entry else {
                displays.push((if group.label.is_empty() { 0 } else { 2 }, plain(group)));
                continue;
            };
            let folder = collection_folder(entry).map(|folder| joined_path(root, &folder));
            let exact = folder.is_none_or(|folder| normalized_path(&group.path) == folder);
            group.files = apply_collection_prefs(&group.files, entry);
            if config.languages.len() > 1 {
                group.files = beside_originals(group.files, &config.languages);
            }
            if entry.kind == EntryType::File {
                group.label = String::new();
                for file in &mut group.files {
                    file.title = Some(collection_label(entry).to_string());
                }
            } else if exact {
                group.label = collection_label(entry).to_string();
            }
            let collection = shared
                .entry(entry)
                .or_insert_with(|| Arc::new(entry.clone()))
                .clone();
            displays.push((
                1,
                DisplayGroup {
                    group,
                    collection: Some(collection),
                    exact,
                },
            ));
        }
    }
    // Those without any entries are where the first one is made.
    for entry in &config.content {
        let is_shown = shared.contains_key(&std::ptr::from_ref(entry));
        let is_folder = entry.kind == EntryType::Collection && entry.data_file.is_none();
        if is_shown || !is_folder || !takes_entries(entry) {
            continue;
        }
        let Some(folder) = new_entry_folder(entry) else {
            continue;
        };
        displays.push((
            1,
            DisplayGroup {
                group: FileGroup {
                    label: collection_label(entry).to_string(),
                    path: joined_path(root, &folder),
                    ..FileGroup::default()
                },
                collection: Some(Arc::new(entry.clone())),
                exact: true,
            },
        ));
    }
    let places = collection_places(config);
    displays.sort_by_key(|(tier, display)| {
        let collection = display.collection.as_ref();
        let place = collection.and_then(|collection| places.get(collection.name.as_str()));
        (*tier, place.copied(), !display.exact)
    });
    displays.into_iter().map(|(_, display)| display).collect()
}

/// The one of a collection's several folders that `path` is in, and what tells
/// it from the others: `en` for `content/en/blog` beside `content/fr/blog`.
fn named_folder(collection: &Collection, root: &str, path: &str) -> Option<(String, String)> {
    let folders = named_folders(collection);
    let found = folders.iter().find(|folder| {
        let folder = joined_path(root, folder);
        relative_path(&folder, path).is_some()
    })?;
    let segments: Vec<Vec<&str>> = folders
        .iter()
        .map(|folder| folder.split('/').rev().collect())
        .collect();
    let own: Vec<&str> = found.split('/').rev().collect();
    let shared = (0..own.len())
        .take_while(|index| {
            let mut others = segments.iter();
            folders.len() > 1 && others.all(|other| other.get(*index) == own.get(*index))
        })
        .count();
    let above = collection_folder(collection)?;
    let below = relative_path(&above, found)?;
    let kept = below.split('/').count().checked_sub(shared)?;
    let label: Vec<_> = below.split('/').take(kept.max(1)).collect();
    Some((joined_path(root, found), label.join("/")))
}

/// Nests the display groups. A collection's folder is a root even when it is
/// nested on disk; other folders hang from their first directory below `root`.
/// Missing folders in between are filled in.
pub fn sidebar_display_tree(
    groups: &[FileGroup],
    config: Option<&SiteConfig>,
    root: &str,
) -> Vec<DisplayGroupNode> {
    let mut roots: Vec<DisplayGroupNode> = Vec::new();
    let mut roots_by_key: HashMap<String, usize> = HashMap::new();

    for display in sidebar_display_groups(groups, config, root) {
        let label = display.group.label.clone();
        // Loose root files and made-up groups (Styles, collections stored in
        // one data file) are complete sections already.
        let complete = label.is_empty() || display.group.kind.is_some();
        let collection = display.collection.clone();
        let group_path = normalized_path(&display.group.path);
        let collection_root = collection
            .as_ref()
            .and_then(|collection| collection_folder(collection))
            .map(|folder| joined_path(root, &folder));
        let relative = match (&collection_root, relative_path(root, &group_path)) {
            (_, None) => None,
            (Some(collection_root), _) => relative_path(collection_root, &group_path),
            (None, relative) => relative,
        };
        let (Some(relative), false) = (relative, complete) else {
            roots.push(DisplayGroupNode::new(display, 0, label));
            continue;
        };

        let first = relative.split('/').find(|segment| !segment.is_empty());
        let (tree_root, root_label) = match (&collection_root, &collection) {
            (Some(path), Some(collection)) => {
                (path.clone(), collection_label(collection).to_string())
            }
            _ => match first {
                Some(segment) => (joined_path(root, segment), segment.to_string()),
                // The site's own folder, labelled: nothing to nest it under.
                None => {
                    roots.push(DisplayGroupNode::new(display, 0, label));
                    continue;
                }
            },
        };
        let is_root = group_path == tree_root;
        let key = match &collection {
            Some(collection) => {
                format!("collection:{}:{tree_root}", collection.name)
            }
            None => format!("folder:{tree_root}"),
        };
        let index = *roots_by_key.entry(key).or_insert_with(|| {
            let exact = collection.is_some();
            let label = root_label.clone();
            roots.push(DisplayGroupNode::inferred(
                &tree_root,
                label,
                collection.clone(),
                exact,
                0,
            ));
            roots.len() - 1
        });
        if is_root {
            // A subfolder may have made this root before its own group came.
            let children = std::mem::take(&mut roots[index].children);
            roots[index] = DisplayGroupNode::new(display, 0, root_label);
            roots[index].children = children;
            continue;
        }

        let named = collection.as_deref().and_then(|collection| {
            let named = named_folder(collection, root, &group_path)?;
            Some((relative_path(&tree_root, &named.0)?, named.1))
        });
        let named = named.filter(|(folder, _)| !folder.is_empty());
        let mut steps: Vec<(String, String)> = Vec::new();
        let mut rest = relative.as_str();
        if let Some((folder, label)) = named {
            rest = rest[folder.len()..].trim_start_matches('/');
            steps.push((folder, label));
        } else if collection.is_none() {
            rest = rest.split_once('/').map_or("", |(_, rest)| rest);
        }
        let segments = rest.split('/').filter(|segment| !segment.is_empty());
        steps.extend(segments.map(|segment| (segment.to_string(), segment.to_string())));
        let mut parent = &mut roots[index];
        let mut path = tree_root;
        for (segment, label) in &steps {
            path = joined_path(&path, segment);
            let existing = parent
                .children
                .iter()
                .position(|child| normalized_path(&child.display.group.path) == path);
            let child = existing.unwrap_or_else(|| {
                let depth = parent.depth + 1;
                let node = DisplayGroupNode::inferred(
                    &path,
                    label.clone(),
                    collection.clone(),
                    false,
                    depth,
                );
                parent.children.push(node);
                parent.children.len() - 1
            });
            parent = &mut parent.children[child];
        }
        if let Some((_, label)) = steps.last() {
            parent.display = display;
            parent.display.group.label.clone_from(label);
        }
    }
    roots
}

/// Collections the order dialog lists, once each, in display order. Taken from
/// the config rather than the visible groups, so empty ones still appear.
pub fn orderable_collections(config: Option<&SiteConfig>) -> Vec<&Collection> {
    let mut seen = HashSet::new();
    let mut entries: Vec<&Collection> = config
        .into_iter()
        .flat_map(|config| &config.content)
        .filter(|entry| seen.insert(&entry.name))
        .collect();
    entries.sort_by(|a, b| {
        compare_order(a.order, b.order)
            .then_with(|| compare_labels(collection_label(a), collection_label(b)))
    });
    entries
}

/// Static files are managed in the media library, not in this list of text
/// files, unless pages are among them. A collection may take no new entries.
pub fn can_create_file_in_group(root: &str, layout: &SiteLayout, display: &DisplayGroup) -> bool {
    let group = &display.group;
    if display
        .collection
        .as_ref()
        .is_some_and(|entry| entry.kind == EntryType::Collection && !takes_entries(entry))
    {
        return false;
    }
    let is_static = |folder: &StaticFolder| {
        !folder.path.is_empty()
            && normalized_path(&group.path) == format!("{}/{}", normalized_path(root), folder.path)
    };
    group.kind.as_deref() != Some("styles") && !layout.static_folders.iter().any(is_static)
}

/// The collection's entry label template when it gives one, else the filename.
/// A collection that is one file goes by its own label, and an entry that only
/// has a place in a list by what its values call it.
pub fn sidebar_file_label(file: &FileEntry, collection: Option<&Collection>) -> String {
    if let Some(collection) = collection.filter(|entry| entry.kind == EntryType::File) {
        return collection_label(collection).to_string();
    }
    collection
        .and_then(|collection| collection.entry_name.as_deref())
        .filter(|template| !template.is_empty())
        .and_then(|template| expand_entry_name(template, file.frontmatter.as_ref()))
        .or_else(|| {
            let entry = file.data_entry.as_ref()?;
            file.title
                .clone()
                .filter(|_| entry.identity.is_positional())
        })
        .unwrap_or_else(|| file.name.clone())
}

/// One visible line of the sidebar.
#[derive(Clone, Debug, PartialEq)]
pub struct TreeRow {
    /// Identifies the row between refreshes.
    pub key: String,
    pub depth: usize,
    pub label: String,
    pub content: TreeRowContent,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TreeRowContent {
    Directory {
        display: Arc<DisplayGroup>,
        open: bool,
    },
    File {
        file: Arc<FileEntry>,
        collection: Option<Arc<Collection>>,
        pinned: bool,
    },
}

/// Which folders are open. Only those the user changed are stored, so a folder
/// that shows up later starts in its default state.
#[derive(Clone, Debug, Default)]
pub struct OpenFolders(HashMap<String, bool>);

impl OpenFolders {
    fn is_open(&self, key: &str, depth: usize) -> bool {
        self.0.get(key).copied().unwrap_or(depth == 0)
    }

    pub fn set(&mut self, key: &str, open: bool) {
        self.0.insert(key.to_string(), open);
    }
}

/// The lines to show, skipping what closed folders hide.
pub fn visible_rows(nodes: &[DisplayGroupNode], open: &OpenFolders) -> Vec<TreeRow> {
    let mut rows = Vec::new();
    for node in nodes {
        if node.display.group.label.is_empty() {
            push_files(&node.display, 0, &mut rows);
        } else {
            push_directory(node, open, &mut rows);
        }
    }
    rows
}

/// Identifies a folder between refreshes. Files outside of the collection keep a
/// folder of their own, and one data file can have the entries of several.
pub fn directory_key(display: &DisplayGroup) -> String {
    let owner = display.collection.as_ref();
    let owner = owner.map(|collection| collection.name.as_str());
    let owner = owner.or(display.group.kind.as_deref());
    format!(
        "directory:{}:{}",
        owner.unwrap_or_default(),
        display.group.path
    )
}

pub fn is_pinned(file: &FileEntry, collection: Option<&Collection>) -> bool {
    let pinned = collection.and_then(|collection| collection.pinned.as_ref());
    pinned.is_some_and(|names| names.contains(&file.name))
}

fn push_directory(node: &DisplayGroupNode, folders: &OpenFolders, rows: &mut Vec<TreeRow>) {
    let group = &node.display.group;
    let key = directory_key(&node.display);
    let open = folders.is_open(&key, node.depth);
    rows.push(TreeRow {
        key,
        depth: node.depth,
        label: group.label.clone(),
        content: TreeRowContent::Directory {
            display: Arc::new(node.display.clone()),
            open,
        },
    });
    if open {
        push_files(&node.display, node.depth + 1, rows);
        for child in &node.children {
            push_directory(child, folders, rows);
        }
    }
}

fn push_files(display: &DisplayGroup, depth: usize, rows: &mut Vec<TreeRow>) {
    let collection = &display.collection;
    rows.extend(display.group.files.iter().map(|file| TreeRow {
        key: format!("file:{}", file.key()),
        depth,
        label: sidebar_file_label(file, collection.as_deref()),
        content: TreeRowContent::File {
            file: Arc::new(file.clone()),
            collection: collection.clone(),
            pinned: is_pinned(file, collection.as_deref()),
        },
    }));
}

/// One line of a menu that shows a folder at a time.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuRow {
    /// The folder's place among its siblings, to ask for its own rows.
    Folder { label: String, index: usize },
    File {
        key: String,
        label: String,
        file: Arc<FileEntry>,
    },
}

/// What's in the folder that `path` leads to, in the sidebar's order. An empty
/// path is the root. `None` if there's no such folder any more.
pub fn menu_rows(nodes: &[DisplayGroupNode], path: &[usize]) -> Option<Vec<MenuRow>> {
    if let Some((index, rest)) = path.split_first() {
        let node = nodes.get(*index)?;
        if !rest.is_empty() {
            return menu_rows(&node.children, rest);
        }
        let mut rows = menu_files(&node.display);
        rows.extend(menu_rows(&node.children, &[])?);
        return Some(rows);
    }
    let mut rows = Vec::new();
    for (index, node) in nodes.iter().enumerate() {
        let label = &node.display.group.label;
        if label.is_empty() {
            rows.extend(menu_files(&node.display));
        } else {
            rows.push(MenuRow::Folder {
                label: label.clone(),
                index,
            });
        }
    }
    Some(rows)
}

fn menu_files(display: &DisplayGroup) -> Vec<MenuRow> {
    let files = display.group.files.iter();
    files
        .map(|file| MenuRow::File {
            key: file.key().to_string(),
            label: sidebar_file_label(file, display.collection.as_deref()),
            file: Arc::new(file.clone()),
        })
        .collect()
}

/// A key that moves through the tree, as Mantine's `Tree` handles them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeKey {
    Up,
    Down,
    /// Opens a closed folder, else goes into an open one.
    Right,
    /// Closes an open folder, else goes to the folder above.
    Left,
    Home,
    End,
}

/// What a [`TreeKey`] does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeStep {
    /// The row with the keyboard.
    Focus(usize),
    /// Opens or closes the folder on this row.
    SetOpen(usize, bool),
    Stay,
}

/// The row the keyboard is on: the one it was on while it is still shown,
/// else the open file's, else the first.
pub fn tree_cursor(rows: &[TreeRow], cursor: Option<&str>, active: Option<&str>) -> Option<usize> {
    let find = |key: &str| rows.iter().position(|row| row.key == key);
    cursor
        .and_then(find)
        .or_else(|| active.and_then(|active| find(&format!("file:{active}"))))
        .or((!rows.is_empty()).then_some(0))
}

/// Where `key` takes the keyboard from the row at `cursor`.
pub fn tree_step(rows: &[TreeRow], cursor: usize, key: TreeKey) -> TreeStep {
    let Some(row) = rows.get(cursor) else {
        return TreeStep::Stay;
    };
    let open = match row.content {
        TreeRowContent::Directory { open, .. } => Some(open),
        TreeRowContent::File { .. } => None,
    };
    // The rows right below a folder's are inside it while they're deeper.
    let has_children = rows
        .get(cursor + 1)
        .is_some_and(|next| next.depth > row.depth);
    let parent = || {
        rows[..cursor]
            .iter()
            .rposition(|above| above.depth < row.depth)
            .map_or(TreeStep::Stay, TreeStep::Focus)
    };
    match key {
        TreeKey::Up => cursor
            .checked_sub(1)
            .map_or(TreeStep::Stay, TreeStep::Focus),
        TreeKey::Down if cursor + 1 < rows.len() => TreeStep::Focus(cursor + 1),
        TreeKey::Down => TreeStep::Stay,
        TreeKey::Home => TreeStep::Focus(0),
        TreeKey::End => TreeStep::Focus(rows.len() - 1),
        TreeKey::Right => match open {
            Some(false) => TreeStep::SetOpen(cursor, true),
            Some(true) if has_children => TreeStep::Focus(cursor + 1),
            _ => TreeStep::Stay,
        },
        TreeKey::Left => match open {
            Some(true) if has_children => TreeStep::SetOpen(cursor, false),
            _ => parent(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn file(path: &str) -> FileEntry {
        FileEntry {
            name: path.rsplit('/').next().unwrap().to_string(),
            path: path.to_string(),
            ..FileEntry::default()
        }
    }

    fn group(label: &str, path: &str, files: &[&str]) -> FileGroup {
        FileGroup {
            label: label.to_string(),
            path: path.to_string(),
            files: files
                .iter()
                .map(|name| file(&format!("{path}/{name}")))
                .collect(),
            ..FileGroup::default()
        }
    }

    fn collection(name: &str, path: &str) -> Collection {
        Collection {
            name: name.to_string(),
            path: path.to_string(),
            ..Collection::default()
        }
    }

    fn labels(nodes: &[DisplayGroupNode]) -> Vec<&str> {
        nodes
            .iter()
            .map(|node| node.display.group.label.as_str())
            .collect()
    }

    fn titled(name: &str, title: &str) -> FileEntry {
        FileEntry {
            title: Some(title.to_string()),
            frontmatter: Some(BTreeMap::from([("title".to_string(), title.to_string())])),
            ..file(&format!("/repo/docs/{name}"))
        }
    }

    #[test]
    fn shows_custom_entry_labels_and_filenames_otherwise() {
        let entry = titled("getting-started.mdx", "Frontmatter title");
        let docs = collection("docs", "docs");
        assert_eq!(
            sidebar_file_label(&entry, Some(&docs)),
            "getting-started.mdx"
        );
        let named = |template: &str| Collection {
            entry_name: Some(template.to_string()),
            ..docs.clone()
        };
        assert_eq!(
            sidebar_file_label(&entry, Some(&named("Guide: {fields.title}"))),
            "Guide: Frontmatter title"
        );
        assert_eq!(
            sidebar_file_label(&entry, Some(&named("{fields.missing}"))),
            "getting-started.mdx"
        );
    }

    #[test]
    fn nests_a_collections_folders_under_one_open_root() {
        let root = "/repo/apps/docs";
        let docs = format!("{root}/src/content/docs");
        let nested = |path: &str, name: &str| {
            group(
                &format!("src/content/docs/{path}"),
                &format!("{docs}/{path}"),
                &[name],
            )
        };
        let groups = [
            group("src/content/docs", &docs, &["index.mdx", "install.mdx"]),
            nested("development", "getting-started.md"),
            nested("deployment/github", "tracking-deployment-status.md"),
            nested("features", "editing-a-site.md"),
            nested("frameworks/astro", "getting-started.md"),
            nested("frameworks/hugo", "getting-started.md"),
        ];
        let entry = Collection {
            label: Some("Docs".to_string()),
            ..collection("docs", "src/content/docs")
        };
        let config = SiteConfig {
            content: vec![entry],
            ..SiteConfig::default()
        };

        let tree = sidebar_display_tree(&groups, Some(&config), root);
        assert_eq!(labels(&tree), ["Docs"]);
        assert!(tree[0].display.exact);
        let children = &tree[0].children;
        assert_eq!(
            labels(children),
            ["development", "deployment", "features", "frameworks"]
        );
        assert!(children[1].display.group.files.is_empty());
        assert_eq!(labels(&children[1].children), ["github"]);
        assert_eq!(children[1].children[0].depth, 2);
        assert_eq!(labels(&children[3].children), ["astro", "hugo"]);

        let mut open = OpenFolders::default();
        let shown = |open: &OpenFolders| -> Vec<String> {
            visible_rows(&tree, open)
                .into_iter()
                .map(|row| row.label)
                .collect()
        };
        let closed = [
            "Docs",
            "index.mdx",
            "install.mdx",
            "development",
            "deployment",
            "features",
            "frameworks",
        ];
        assert_eq!(shown(&open), closed);
        open.set(&format!("directory:docs:{docs}/deployment"), true);
        assert_eq!(shown(&open)[5], "github");
        open.set(&format!("directory:docs:{docs}"), false);
        assert_eq!(shown(&open), ["Docs"]);
    }

    #[test]
    fn infers_parent_folders_and_puts_styles_last() {
        let mut styles = group("Styles", "/site", &["global.css"]);
        styles.kind = Some("styles".to_string());
        let groups = [
            group("public", "/site/public", &["robots.txt"]),
            group("src/pages", "/site/src/pages", &["index.mdx"]),
            group("src/pages/blog", "/site/src/pages/blog", &["index.mdx"]),
            styles,
        ];
        let tree = sidebar_display_tree(&groups, None, "/site");
        assert_eq!(labels(&tree), ["public", "src", "Styles"]);
        assert_eq!(labels(&tree[1].children), ["pages"]);
        assert_eq!(labels(&tree[1].children[0].children), ["blog"]);
        let layout = SiteLayout::default();
        let display = |index: usize| DisplayGroup {
            group: groups[index].clone(),
            collection: None,
            exact: false,
        };
        assert!(!can_create_file_in_group("/site/", &layout, &display(0)));
        assert!(!can_create_file_in_group("/site", &layout, &display(3)));
        assert!(can_create_file_in_group("/site", &layout, &display(1)));
    }

    #[test]
    fn a_root_keeps_its_folders_when_its_own_group_comes_later() {
        let groups = [
            group("src/pages", "/site/src/pages", &["index.mdx"]),
            group("src", "/site/src", &["notes.md"]),
        ];
        let tree = sidebar_display_tree(&groups, None, "/site");
        assert_eq!(labels(&tree), ["src"]);
        assert_eq!(tree[0].display.group.files.len(), 1);
        assert_eq!(labels(&tree[0].children), ["pages"]);
    }

    #[test]
    fn orders_collections_before_other_folders() {
        let groups = [
            group("notes", "/site/notes", &["a.md"]),
            group("beta", "/site/beta", &["a.md"]),
            group("Alpha", "/site/alpha", &["a.md"]),
            group("last", "/site/last", &["a.md"]),
            group("", "/site", &["README.md"]),
        ];
        let ordered = Collection {
            order: Some(0.),
            ..collection("last", "last")
        };
        let content = vec![
            collection("beta", "beta"),
            collection("Alpha", "alpha"),
            ordered,
        ];
        let config = SiteConfig {
            content,
            ..SiteConfig::default()
        };
        let tree = sidebar_display_tree(&groups, Some(&config), "/site");
        assert_eq!(labels(&tree), ["", "last", "Alpha", "beta", "notes"]);
        let names: Vec<_> = orderable_collections(Some(&config))
            .iter()
            .map(|entry| &entry.name)
            .collect();
        assert_eq!(names, ["last", "Alpha", "beta"]);
    }

    #[test]
    fn sorts_entries_and_pins_some_on_top() {
        use posto_core::{CollectionSort, SortDirection};
        let files = [
            titled("a.md", "Entry 10"),
            titled("b.md", "Entry 2"),
            titled("c.md", "Entry 1"),
        ];
        let entry = Collection {
            sort: Some(CollectionSort {
                by: "title".to_string(),
                direction: SortDirection::Asc,
            }),
            pinned: Some(vec!["a.md".to_string()]),
            ..collection("docs", "docs")
        };
        let names: Vec<_> = apply_collection_prefs(&files, &entry)
            .into_iter()
            .map(|file| file.name)
            .collect();
        assert_eq!(names, ["a.md", "c.md", "b.md"]);
    }

    fn tree_rows() -> Vec<TreeRow> {
        let groups = [
            group("", "/site", &["README.md"]),
            group("src/pages", "/site/src/pages", &["index.mdx"]),
            group("src/pages/blog", "/site/src/pages/blog", &["first.mdx"]),
            group("notes", "/site/notes", &["a.md"]),
        ];
        let tree = sidebar_display_tree(&groups, None, "/site");
        let mut open = OpenFolders::default();
        open.set("directory::/site/src/pages", true);
        visible_rows(&tree, &open)
    }

    #[test]
    fn arrow_keys_move_through_the_tree_as_mantine_does() {
        let rows = tree_rows();
        let keys: Vec<_> = rows.iter().map(|row| row.label.as_str()).collect();
        assert_eq!(
            keys,
            [
                "README.md",
                "src",
                "pages",
                "index.mdx",
                "blog",
                "notes",
                "a.md"
            ]
        );
        assert_eq!(tree_step(&rows, 0, TreeKey::Up), TreeStep::Stay);
        assert_eq!(tree_step(&rows, 0, TreeKey::Down), TreeStep::Focus(1));
        assert_eq!(tree_step(&rows, 6, TreeKey::Down), TreeStep::Stay);
        assert_eq!(tree_step(&rows, 3, TreeKey::Home), TreeStep::Focus(0));
        assert_eq!(tree_step(&rows, 3, TreeKey::End), TreeStep::Focus(6));
        // Into an open folder, and open a closed one.
        assert_eq!(tree_step(&rows, 1, TreeKey::Right), TreeStep::Focus(2));
        assert_eq!(
            tree_step(&rows, 4, TreeKey::Right),
            TreeStep::SetOpen(4, true)
        );
        assert_eq!(tree_step(&rows, 3, TreeKey::Right), TreeStep::Stay);
        // Close an open folder; from a file or a closed folder, go up a level.
        assert_eq!(
            tree_step(&rows, 2, TreeKey::Left),
            TreeStep::SetOpen(2, false)
        );
        assert_eq!(tree_step(&rows, 3, TreeKey::Left), TreeStep::Focus(2));
        assert_eq!(tree_step(&rows, 4, TreeKey::Left), TreeStep::Focus(2));
        assert_eq!(tree_step(&rows, 0, TreeKey::Left), TreeStep::Stay);
        assert_eq!(tree_step(&rows, 9, TreeKey::Down), TreeStep::Stay);
    }

    #[test]
    fn the_cursor_stays_on_its_row_or_starts_at_the_open_file() {
        let rows = tree_rows();
        let a = "/site/notes/a.md";
        assert_eq!(
            tree_cursor(&rows, Some("directory::/site/notes"), Some(a)),
            Some(5)
        );
        assert_eq!(tree_cursor(&rows, Some("gone"), Some(a)), Some(6));
        assert_eq!(tree_cursor(&rows, None, None), Some(0));
        assert_eq!(tree_cursor(&[], None, Some(a)), None);
    }

    #[test]
    fn a_menu_shows_one_folder_at_a_time() {
        let groups = [
            group("", "/site", &["about.md"]),
            group("Posts", "/site/posts", &["first.md"]),
            group("2024", "/site/posts/2024", &["old.md"]),
        ];
        let tree = sidebar_display_tree(&groups, Some(&SiteConfig::default()), "/site");
        let labels = |path: &[usize]| -> Vec<String> {
            let rows = menu_rows(&tree, path).unwrap();
            rows.into_iter()
                .map(|row| match row {
                    MenuRow::Folder { label, index } => format!("{label}/{index}"),
                    MenuRow::File { label, .. } => label,
                })
                .collect()
        };
        assert_eq!(labels(&[]), ["about.md", "posts/1"]);
        assert_eq!(labels(&[1]), ["first.md", "2024/0"]);
        assert_eq!(labels(&[1, 0]), ["old.md"]);
        assert_eq!(menu_rows(&tree, &[1, 4]), None);
    }
}
