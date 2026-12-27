//! Which collection a file belongs to. Everything that asks goes through
//! [`claim`], so forms, the sidebar, references, media and publishing agree.

use super::filename::collection_extension;
use crate::frontmatter::{can_have_frontmatter, entry_can_have_fields};
use crate::js::glob_match;
use crate::paths::{below, extension, joined, name_of};
use crate::project::data_files::DATA_EXTENSIONS;
use crate::project::media_library::matches_image_library_path;
use crate::types::{
    Collection, EntryLayout, EntryType, FileEntry, FileGroup, MediaLibrary, SiteConfig,
};
use regex::Regex;
use std::sync::LazyLock;

/// File types that hold an entry in any collection, and that the sidebar lists.
/// Others only do where a collection names their type (`*.yml`, `*.svx`).
pub const CONTENT_EXTENSIONS: [&str; 15] = [
    "md", "mdx", "markdown", "txt", "html", "htm", "njk", "liquid", "webc", "hbs", "mustache",
    "ejs", "pug", "rst", "csv",
];

pub(crate) fn is_content_extension(extension: &str) -> bool {
    CONTENT_EXTENSIONS
        .iter()
        .any(|known| known.eq_ignore_ascii_case(extension))
}

/// Whether a file is of a type that can hold an entry.
pub fn is_content_file(path: &str) -> bool {
    extension(path).is_some_and(is_content_extension)
}

/// Files that are no text, whatever a glob says of them.
pub(crate) fn is_binary(extension: &str) -> bool {
    const BINARY: [&str; 54] = [
        "png", "jpg", "jpeg", "jfif", "gif", "webp", "avif", "heic", "heif", "bmp", "ico", "tif",
        "tiff", "svg", "psd", "ai", "mp4", "m4v", "mov", "webm", "avi", "mkv", "ogv", "mp3", "m4a",
        "aac", "wav", "ogg", "oga", "flac", "opus", "woff", "woff2", "ttf", "otf", "eot", "pdf",
        "zip", "gz", "tgz", "tar", "bz2", "xz", "7z", "rar", "doc", "docx", "xls", "xlsx", "ppt",
        "pptx", "wasm", "glb", "bin",
    ];
    BINARY
        .iter()
        .any(|known| known.eq_ignore_ascii_case(extension))
}

/// Data files that tools have a meaning for, wherever they are. A wide glob
/// doesn't mean them.
fn is_tool_file(name: &str) -> bool {
    const TOOLS: [&str; 27] = [
        "package.json",
        "package-lock.json",
        "npm-shrinkwrap.json",
        "pnpm-lock.yaml",
        "pnpm-workspace.yaml",
        "composer.json",
        "tsconfig.json",
        "jsconfig.json",
        "deno.json",
        "bunfig.toml",
        "biome.json",
        "turbo.json",
        "nx.json",
        "lerna.json",
        "renovate.json",
        "components.json",
        "netlify.toml",
        "vercel.json",
        "wrangler.toml",
        "wrangler.json",
        "firebase.json",
        "fly.toml",
        "render.yaml",
        "Cargo.toml",
        "pyproject.toml",
        "docker-compose.yml",
        "docker-compose.yaml",
    ];
    // Such as tsconfig.node.json and posts.11tydata.json.
    let of_tool = name.starts_with("tsconfig.") || name.ends_with(".11tydata.json");
    of_tool || TOOLS.contains(&name)
}

/// The types that a glob says its files have: that after its last dot, or those
/// in braces there. None when it takes any.
pub(crate) fn glob_types(glob: &str) -> Vec<String> {
    static TYPES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\.(?:([a-z0-9]+)|\{([a-z0-9]+(?:,[a-z0-9]+)*)\})$").unwrap()
    });
    let Some(captures) = TYPES.captures(glob) else {
        return Vec::new();
    };
    let names = captures.get(1).or_else(|| captures.get(2));
    let names = names.map_or("", |names| names.as_str()).split(',');
    names.map(str::to_lowercase).collect()
}

/// Whether a glob that takes a file does so for its type. One that would take a
/// file of any other type just as well, as `authors/**` does, doesn't mean the
/// data and code that's there.
fn names_type(glob: &str, inner: &str) -> bool {
    let other = inner.rsplit_once('.').map_or(inner, |(stem, _)| stem);
    !glob_match(glob, &format!("{other}.\u{1}"))
}

/// Every type that a new entry could have, the likeliest first.
fn entry_types(collection: &Collection) -> impl Iterator<Item = String> + '_ {
    let named = collection.include.iter().flatten();
    collection_extension(collection)
        .into_iter()
        .chain(CONTENT_EXTENSIONS.map(str::to_string))
        .chain(DATA_EXTENSIONS.map(str::to_string))
        .chain(named.flat_map(|glob| glob_types(glob)))
}

/// The types of the files that a collection can have, to list those of one.
pub fn listed_types(collection: &Collection) -> Vec<String> {
    let mut types: Vec<String> = entry_types(collection).collect();
    types.sort();
    types.dedup();
    types
}

/// What a folder's own file is called where nothing says otherwise.
pub const INDEX: &str = "index";

/// Whether a file is called `index`, with whatever language and extension.
pub(crate) fn is_named(name: &str, index: &str) -> bool {
    name.strip_prefix(index)
        .is_some_and(|rest| rest.starts_with('.'))
}

impl Collection {
    /// What the file of an entry that is a folder is called, without what
    /// follows the first dot.
    pub fn index(&self) -> &str {
        self.index_name.as_deref().unwrap_or(INDEX)
    }

    /// Whether a file with this name is all of its folder's entry, in any
    /// language: `index.md`, `index.fr.md` or, in SvelteKit, `+page.md`.
    pub fn is_index(&self, name: &str) -> bool {
        is_named(name, self.index())
    }
}

/// The names that the site's collections have for index files, besides the
/// usual one.
pub fn index_names(config: &SiteConfig) -> Vec<String> {
    let names = config.content.iter().map(Collection::index);
    let mut names: Vec<_> = names
        .filter(|name| *name != INDEX)
        .map(str::to_string)
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Whether a bundle collection has an entry at `inner`: a folder's index file,
/// with a language or without (`hello/index.fr.md`), or a page without a
/// folder of its own. Other files in a folder belong to its entry.
fn is_bundle_entry(collection: &Collection, inner: &str) -> bool {
    match inner.rsplit_once('/') {
        Some((_, name)) => collection.is_index(name),
        None => !collection.is_index(inner),
    }
}

const GLOB_CHARACTERS: [char; 5] = ['*', '?', '[', '{', '('];

fn is_literal(segment: &str) -> bool {
    !segment.contains(GLOB_CHARACTERS) && !segment.contains('\\') && !segment.starts_with('!')
}

/// The folder that is all of an entry, for the one whose file is at `path`,
/// both relative to the site. Only in a collection that has such entries, and
/// not for an index file in the collection's own folder, which is its page.
pub fn bundle_folder<'a>(collection: &Collection, path: &'a str) -> Option<&'a str> {
    let bundles = matches!(
        collection.layout,
        Some(EntryLayout::Bundle | EntryLayout::Mixed)
    );
    let (folder, name) = path.rsplit_once('/').filter(|_| bundles)?;
    let inside = below(&collection.path, folder).is_some_and(|inner| !inner.is_empty());
    (inside && collection.is_index(name) && claim(collection, path).is_some()).then_some(folder)
}

/// Whether a glob says where or what its files are, as `blog/**/*.md` and
/// `**/index.md` do. `**/*.md` only says which type they have.
fn is_explicit(glob: &str) -> bool {
    let glob = glob.strip_prefix("./").unwrap_or(glob);
    let (folders, name) = glob.rsplit_once('/').unwrap_or(("**", glob));
    folders.split('/').any(|folder| folder != "**") || !name.starts_with(GLOB_CHARACTERS)
}

/// How specific a collection's claim to a file is. The greatest wins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Claim {
    /// The collection is this one file.
    file: bool,
    explicit: bool,
    base: usize,
    globbed: bool,
}

/// The collection's claim to `path`, relative to the site. `None` when the file
/// doesn't belong to it.
fn claim(collection: &Collection, path: &str) -> Option<Claim> {
    if collection.unresolved == Some(true) {
        return None;
    }
    if let Some(file) = single_file(collection) {
        return (path == file).then_some(Claim {
            file: true,
            explicit: true,
            base: file.len(),
            globbed: false,
        });
    }
    let inner = below(&collection.path, path)?;
    let extension = extension(inner)?;
    let own_type = collection.extension.as_ref();
    let is_own_type = own_type.is_some_and(|own| own.eq_ignore_ascii_case(extension));
    let is_usual = is_content_extension(extension);
    if !is_usual {
        let is_hidden = inner.split('/').any(|segment| segment.starts_with('.'));
        if is_hidden || is_binary(extension) || (collection.include.is_none() && !is_own_type) {
            return None;
        }
    }
    let matches = |glob: &&String| matches_glob(glob, inner);
    let takes = |glob: &&String| {
        let name = glob.rsplit('/').next().unwrap_or(glob);
        let is_meant = || {
            (is_own_type || names_type(glob, inner))
                && (!is_tool_file(name_of(inner)) || is_literal(name))
        };
        matches(glob) && (is_usual || is_meant())
    };
    let fits = own_type.is_none_or(|_| is_own_type)
        && (collection.subfolders != Some(false) || !inner.contains('/'))
        && (collection.layout != Some(EntryLayout::Bundle) || is_bundle_entry(collection, inner));
    if !fits {
        return None;
    }
    let explicit = match &collection.include {
        Some(include) => include
            .iter()
            .filter(takes)
            .map(|glob| is_explicit(glob))
            .max()?,
        None => false,
    };
    if collection
        .exclude
        .iter()
        .flatten()
        .any(|glob| matches(&glob))
    {
        return None;
    }
    Some(Claim {
        file: false,
        explicit,
        base: collection.path.trim_end_matches('/').len(),
        globbed: collection.include.is_some(),
    })
}

/// The one file that holds all of a collection.
fn single_file(collection: &Collection) -> Option<&str> {
    match &collection.data_file {
        Some(data_file) => Some(&data_file.path),
        None => (collection.kind == EntryType::File).then_some(&collection.path),
    }
}

/// `path` relative to the site at `root`; empty for the site itself.
fn relative<'a>(root: &str, path: &'a str) -> Option<&'a str> {
    let rest = path.strip_prefix(root.trim_end_matches('/'))?;
    match rest {
        "" => Some(""),
        rest => rest.strip_prefix('/'),
    }
}

/// The greatest claim, or the first of equal ones.
fn strongest<'a>(
    claims: impl Iterator<Item = (&'a Collection, Option<Claim>)>,
) -> Option<&'a Collection> {
    let mut best: Option<(&Collection, Claim)> = None;
    for (collection, claim) in claims {
        let Some(claim) = claim else { continue };
        if best.is_none_or(|(_, current)| claim > current) {
            best = Some((collection, claim));
        }
    }
    best.map(|(collection, _)| collection)
}

/// The collection the file at an absolute path belongs to. When several could
/// hold it, the more specific one does: a single file, then globs that name a
/// place, then the longer base folder, then any globs over none. The metadata of
/// an image library is edited with its images, and in no collection.
pub fn match_entry<'a>(
    config: &'a SiteConfig,
    root: &str,
    file_path: &str,
) -> Option<&'a Collection> {
    let path = relative(root, file_path)?;
    if image_library_of(config, path).is_some() {
        return None;
    }
    strongest(
        config
            .content
            .iter()
            .map(|collection| (collection, claim(collection, path))),
    )
}

/// The library that has the image which the file at `path`, relative to the
/// site, is the metadata of.
pub fn image_library_of<'a>(config: &'a SiteConfig, path: &str) -> Option<&'a MediaLibrary> {
    let mut libraries = config.media_libraries.iter().flatten();
    libraries.find(|library| {
        let inner = below(&library.base, path).filter(|_| !is_content_file(path));
        inner.is_some_and(|inner| matches_image_library_path(library, inner))
    })
}

/// Whether the site has collections with files of other types than those that
/// any collection can have.
pub fn has_other_types(config: &SiteConfig) -> bool {
    config.content.iter().any(|collection| {
        let named = collection.include.iter().flatten();
        let mut types = named.flat_map(|glob| glob_types(glob));
        // Of a glob that says it otherwise, the type isn't known.
        let is_vague = |glob: &String| glob_types(glob).is_empty() && names_type(glob, "a.a");
        let mut own_type = collection.extension.iter();
        single_file(collection).is_none()
            && (own_type.any(|own| !is_content_extension(own))
                || types.any(|named| !is_content_extension(&named))
                || collection.include.iter().flatten().any(is_vague))
    })
}

/// Whether a file can have the fields of an entry: text of a type that has
/// frontmatter, and one of any type that a collection has.
pub fn can_have_fields(config: &SiteConfig, root: &str, file_path: &str) -> bool {
    can_have_frontmatter(file_path)
        || (entry_can_have_fields(file_path) && match_entry(config, root, file_path).is_some())
}

/// Whether a file is one of the collection's, even if [`match_entry`] gives it
/// to a more specific one.
pub fn belongs(collection: &Collection, root: &str, file_path: &str) -> bool {
    relative(root, file_path).is_some_and(|path| claim(collection, path).is_some())
}

/// A file that two collections in one folder have an equal claim to: one of
/// `files`, or without those a new one in the folder.
pub(crate) fn contested(
    first: &Collection,
    second: &Collection,
    files: Option<&[String]>,
) -> Option<String> {
    let both = |path: &String| {
        let claimed = claim(first, path);
        claimed.is_some() && claimed == claim(second, path)
    };
    match files {
        Some(files) => files.iter().find(|path| both(path)).cloned(),
        None => {
            let folders = [first, second].map(new_entry_folder);
            let types = || entry_types(first).chain(entry_types(second));
            let mut new = folders
                .iter()
                .flatten()
                .flat_map(|folder| types().map(move |extension| new_entry(folder, &extension)));
            new.find(both)
        }
    }
}

/// The collection's files among the site's, once each. A reference can name
/// any of them.
pub fn collection_files<'a>(
    collection: &'a Collection,
    root: &'a str,
    groups: &'a [FileGroup],
) -> impl Iterator<Item = &'a FileEntry> {
    let in_document = collection.data_file.is_some();
    groups
        .iter()
        .filter(move |group| match in_document {
            true => group.data_collection.as_ref() == Some(&collection.name),
            false => group.data_collection.is_none(),
        })
        .flat_map(|group| &group.files)
        .filter(move |file| in_document || belongs(collection, root, &file.path))
}

/// A file's path relative to the collection's base folder, which is what entry
/// IDs are made from. Those are the framework's, which doesn't know what
/// `.posto` says index files are called: to Astro, `trip/+page.md` is
/// `trip/page`.
pub fn path_in_collection<'a>(
    collection: &Collection,
    root: &str,
    file_path: &'a str,
) -> Option<&'a str> {
    below(&collection.path, relative(root, file_path)?)
}

/// The type a new entry in `folder` (relative to the site) gets, if the
/// collection takes new entries there.
pub fn new_entry_extension(collection: &Collection, folder: &str) -> Option<String> {
    single_file(collection).is_none().then_some(())?;
    entry_types(collection).find(|extension| takes_type(collection, folder, extension))
}

/// Whether the collection takes files of a type in `folder`.
pub fn takes_type(collection: &Collection, folder: &str, extension: &str) -> bool {
    claim_to_new(collection, folder, extension).is_some()
}

/// The collection's claim to a new entry in `folder`. One whose globs only take
/// the files of folders (`**/+page.md`) has it in a folder of its own.
fn claim_to_new(collection: &Collection, folder: &str, extension: &str) -> Option<Claim> {
    let file = claim(collection, &new_entry(folder, extension));
    file.or_else(|| {
        let folder = folder.trim_end_matches('/');
        // Elsewhere, the folder may be an entry itself.
        let is_own = folder == collection.path.trim_end_matches('/')
            || named_folders(collection).iter().any(|own| own == folder);
        if collection.layout != Some(EntryLayout::Bundle) || !is_own {
            return None;
        }
        let inner = format!("untitled/{}.{extension}", collection.index());
        claim(collection, &joined(folder, &inner))
    })
}

fn new_entry(folder: &str, extension: &str) -> String {
    joined(folder, &format!("untitled.{extension}"))
}

/// The collection a new file in `dir_path`, an absolute folder, would join.
pub fn match_collection_for_dir<'a>(
    config: &'a SiteConfig,
    root: &str,
    dir_path: &str,
) -> Option<&'a Collection> {
    let folder = relative(root, dir_path)?;
    strongest(config.content.iter().map(|collection| {
        let extension = new_entry_extension(collection, folder);
        let claim = extension.and_then(|ext| claim_to_new(collection, folder, &ext));
        (collection, claim)
    }))
}

/// Tells most files apart by the folders a glob starts with, as running it on
/// every file of a large site takes long.
fn matches_glob(glob: &str, inner: &str) -> bool {
    let mut segments = inner.split('/');
    literal_segments(glob).all(|folder| segments.next() == Some(folder)) && glob_match(glob, inner)
}

/// The folders a glob's files are all in: `blog/2024` for `blog/2024/**/*.md`.
fn literal_folders(glob: &str) -> Vec<&str> {
    literal_segments(glob).collect()
}

fn literal_segments(glob: &str) -> impl Iterator<Item = &str> {
    let glob = glob.strip_prefix("./").unwrap_or(glob);
    let folders = glob.rsplit_once('/').map_or("", |(folders, _)| folders);
    folders
        .split('/')
        .take_while(|segment| !segment.is_empty() && is_literal(segment))
}

/// The innermost folder that all of the collection's entries are in, relative
/// to the site: `src/content/blog` for `blog/**/*.md` in `src/content`. `None`
/// when it has no folder.
pub fn collection_folder(collection: &Collection) -> Option<String> {
    if collection.unresolved == Some(true) || single_file(collection).is_some() {
        return None;
    }
    let mut globs = collection
        .include
        .iter()
        .flatten()
        .map(|glob| literal_folders(glob));
    let mut common = globs.next().unwrap_or_default();
    for folders in globs {
        let shared = common.iter().zip(&folders).take_while(|(a, b)| a == b);
        common.truncate(shared.count());
    }
    Some(joined(&collection.path, &common.join("/")))
}

/// The folders that a collection's globs name, relative to the site:
/// `content/en/blog` and `content/fr/blog` for one in two languages.
pub fn named_folders(collection: &Collection) -> Vec<String> {
    let include = collection.include.iter().flatten();
    let mut folders: Vec<_> = include
        .map(|glob| joined(&collection.path, &literal_folders(glob).join("/")))
        .collect();
    folders.sort();
    folders.dedup();
    folders
}

/// Where a new entry goes when nothing else says, relative to the site: the
/// first folder that takes one.
pub fn new_entry_folder(collection: &Collection) -> Option<String> {
    let folder = collection_folder(collection)?;
    let include = collection.include.iter().flatten();
    let folders = include.map(|glob| joined(&collection.path, &literal_folders(glob).join("/")));
    let mut candidates = std::iter::once(folder.clone()).chain(folders);
    let found =
        candidates.find(|candidate| new_entry_extension(collection, candidate.as_str()).is_some());
    Some(found.unwrap_or(folder))
}

/// Whether the collection has entries Posto can list and add to. One whose
/// folder isn't known has none.
pub fn takes_entries(collection: &Collection) -> bool {
    collection.data_file.is_some()
        || new_entry_folder(collection)
            .is_some_and(|folder| new_entry_extension(collection, &folder).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{DataFile, DataFormat};

    fn folder(name: &str, path: &str) -> Collection {
        Collection {
            name: name.into(),
            path: path.into(),
            ..Collection::default()
        }
    }

    fn globs(patterns: &[&str]) -> Option<Vec<String>> {
        Some(patterns.iter().map(|glob| glob.to_string()).collect())
    }

    fn including(name: &str, path: &str, include: &[&str]) -> Collection {
        Collection {
            include: globs(include),
            ..folder(name, path)
        }
    }

    fn config(content: Vec<Collection>) -> SiteConfig {
        SiteConfig {
            content,
            ..SiteConfig::default()
        }
    }

    fn owner<'a>(config: &'a SiteConfig, path: &str) -> Option<&'a str> {
        match_entry(config, "/site", &format!("/site/{path}")).map(|entry| entry.name.as_str())
    }

    fn folder_owner<'a>(config: &'a SiteConfig, path: &str) -> Option<&'a str> {
        let dir = format!("/site/{path}");
        match_collection_for_dir(config, "/site", dir.trim_end_matches('/'))
            .map(|entry| entry.name.as_str())
    }

    #[test]
    fn an_index_file_stands_for_its_folder_where_entries_can_be_folders() {
        let of = |layout| Collection {
            layout,
            ..folder("posts", "content/posts")
        };
        let mixed = of(Some(EntryLayout::Mixed));
        for (path, expected) in [
            ("content/posts/trip/index.md", Some("content/posts/trip")),
            (
                "content/posts/2024/trip/index.fr.md",
                Some("content/posts/2024/trip"),
            ),
            ("content/posts/2024/first.md", None),
            ("content/posts/trip/_index.md", None),
            ("content/posts/index.md", None),
            ("content/pages/trip/index.md", None),
        ] {
            assert_eq!(bundle_folder(&mixed, path), expected, "{path}");
        }
        let path = "content/posts/trip/index.md";
        assert_eq!(bundle_folder(&of(None), path), None);
        assert!(bundle_folder(&of(Some(EntryLayout::Bundle)), path).is_some());
    }

    #[test]
    fn collections_that_share_a_base_are_told_apart_by_their_globs() {
        let config = config(vec![
            including("blog", "src/content", &["blog/**/*.md"]),
            including("docs", "src/content", &["docs/**/*.md"]),
        ]);
        assert_eq!(owner(&config, "src/content/docs/a.md"), Some("docs"));
        assert_eq!(owner(&config, "src/content/blog/2024/a.md"), Some("blog"));
        assert_eq!(owner(&config, "src/content/a.md"), None);
        assert_eq!(folder_owner(&config, "src/content/docs"), Some("docs"));
        assert_eq!(folder_owner(&config, "src/content"), None);
        let folders: Vec<_> = config.content.iter().map(collection_folder).collect();
        assert_eq!(folders[1].as_deref(), Some("src/content/docs"));
    }

    #[test]
    fn a_whole_folder_holds_content_files_only() {
        let config = config(vec![
            folder("posts", "posts"),
            Collection {
                subfolders: Some(false),
                ..folder("flat", "flat")
            },
            Collection {
                extension: Some("mdx".into()),
                ..folder("pages", "pages")
            },
        ]);
        assert_eq!(owner(&config, "posts/a.md"), Some("posts"));
        assert_eq!(owner(&config, "posts/2024/A.MDX"), Some("posts"));
        assert_eq!(owner(&config, "posts/cover.jpg"), None);
        assert_eq!(owner(&config, "posts-old/a.md"), None);
        assert_eq!(owner(&config, "flat/a.md"), Some("flat"));
        assert_eq!(owner(&config, "flat/nested/a.md"), None);
        assert_eq!(folder_owner(&config, "flat/nested"), None);
        assert_eq!(owner(&config, "pages/a.mdx"), Some("pages"));
        assert_eq!(owner(&config, "pages/a.md"), None);
        assert_eq!(match_entry(&config, "/site", "/other/posts/a.md"), None);
        assert_eq!(match_entry(&config, "/site", "/site-2/posts/a.md"), None);
    }

    #[test]
    fn excluded_files_belong_to_no_one() {
        let config = config(vec![Collection {
            exclude: globs(&["**/_index.md", "drafts/**"]),
            ..including("posts", "content/posts", &["**/*.md"])
        }]);
        assert_eq!(owner(&config, "content/posts/a.md"), Some("posts"));
        assert_eq!(owner(&config, "content/posts/_index.md"), None);
        assert_eq!(owner(&config, "content/posts/drafts/a.md"), None);
        assert_eq!(folder_owner(&config, "content/posts/drafts"), None);
    }

    #[test]
    fn an_unresolved_collection_holds_nothing() {
        let config = config(vec![Collection {
            unresolved: Some(true),
            ..folder("lost", "")
        }]);
        assert_eq!(owner(&config, "a.md"), None);
        assert_eq!(folder_owner(&config, ""), None);
        assert_eq!(collection_folder(&config.content[0]), None);
        assert_eq!(new_entry_folder(&config.content[0]), None);
    }

    #[test]
    fn a_collection_can_be_the_site_itself() {
        let config = config(vec![including("notes", "", &["*.md"])]);
        assert_eq!(owner(&config, "a.md"), Some("notes"));
        assert_eq!(owner(&config, "posts/a.md"), None);
        assert_eq!(folder_owner(&config, ""), Some("notes"));
        assert_eq!(
            path_in_collection(&config.content[0], "/site", "/site/a.md"),
            Some("a.md")
        );
    }

    #[test]
    fn the_more_specific_collection_wins_in_any_order() {
        let file = Collection {
            kind: EntryType::File,
            ..folder("home", "content/posts/index.md")
        };
        let data = Collection {
            data_file: Some(DataFile {
                format: DataFormat::Json,
                path: "content/posts/authors.json".into(),
                positional: None,
            }),
            ..folder("authors", "content/posts/authors.json")
        };
        let mut content = vec![
            folder("everything", "content"),
            // Only says which type its files have, so it's no closer.
            including("markdown", "content", &["**/*.md"]),
            including("sections", "content", &["**/_index.md"]),
            folder("posts", "content/posts"),
            file,
            data,
        ];
        for _ in 0..2 {
            let config = config(content.clone());
            assert_eq!(owner(&config, "content/a.html"), Some("everything"));
            assert_eq!(owner(&config, "content/a.md"), Some("markdown"));
            assert_eq!(owner(&config, "content/posts/a.md"), Some("posts"));
            assert_eq!(owner(&config, "content/posts/_index.md"), Some("sections"));
            assert_eq!(owner(&config, "content/posts/index.md"), Some("home"));
            assert_eq!(
                owner(&config, "content/posts/authors.json"),
                Some("authors")
            );
            content.reverse();
        }
        // A reference can still name an entry another collection's form edits.
        let markdown = &content[1];
        assert!(belongs(markdown, "/site", "/site/content/posts/a.md"));
    }

    #[test]
    fn a_bundle_is_its_index_file() {
        let config = config(vec![Collection {
            layout: Some(EntryLayout::Bundle),
            ..folder("posts", "content/posts")
        }]);
        assert_eq!(
            owner(&config, "content/posts/hello/index.md"),
            Some("posts")
        );
        assert_eq!(
            owner(&config, "content/posts/2024/hello/index.fr.md"),
            Some("posts")
        );
        assert_eq!(owner(&config, "content/posts/single.md"), Some("posts"));
        assert_eq!(owner(&config, "content/posts/hello/notes.md"), None);
        assert_eq!(owner(&config, "content/posts/index.md"), None);
    }

    #[test]
    fn a_collection_can_call_its_index_files_something_else() {
        let routes = |layout| Collection {
            layout: Some(layout),
            index_name: Some("+page".into()),
            ..folder("blog", "src/routes/blog")
        };
        let bundles = routes(EntryLayout::Bundle);
        let config = config(vec![bundles.clone()]);
        for (path, own) in [
            (
                "src/routes/blog/trip/+page.md",
                Some("src/routes/blog/trip"),
            ),
            (
                "src/routes/blog/2024/trip/+page.fr.md",
                Some("src/routes/blog/2024/trip"),
            ),
            ("src/routes/blog/single.md", None),
        ] {
            assert_eq!(owner(&config, path), Some("blog"), "{path}");
            assert_eq!(bundle_folder(&bundles, path), own, "{path}");
        }
        for path in [
            "src/routes/blog/+page.md",
            "src/routes/blog/trip/index.md",
            "src/routes/blog/trip/+pages.md",
            "src/routes/blog/trip/+layout.md",
        ] {
            assert_eq!(owner(&config, path), None, "{path}");
        }
        // Beside single files, any other name is one of those.
        let mixed = routes(EntryLayout::Mixed);
        let path = "src/routes/blog/trip/index.md";
        assert_eq!(bundle_folder(&mixed, path), None);
        assert!(belongs(&mixed, "/site", &format!("/site/{path}")));

        assert_eq!(index_names(&config), ["+page"]);
    }

    /// Where every entry is a folder, globs can say so.
    #[test]
    fn a_collection_of_index_files_takes_new_entries() {
        for index_name in [None, Some("+page".to_string())] {
            let glob = format!("**/{}.md", index_name.as_deref().unwrap_or(INDEX));
            let mut posts = Collection {
                layout: Some(EntryLayout::Bundle),
                index_name,
                ..including("posts", "posts", &[&glob])
            };
            assert_eq!(new_entry_extension(&posts, "posts").as_deref(), Some("md"));
            assert!(takes_entries(&posts));
            // That can be an entry's own folder.
            assert_eq!(new_entry_extension(&posts, "posts/trip"), None);
            assert_eq!(
                folder_owner(&config(vec![posts.clone()]), "posts"),
                Some("posts")
            );
            posts.layout = None;
            assert!(!takes_entries(&posts));
        }
    }

    #[test]
    fn new_entries_go_where_the_collection_takes_them() {
        let extension = |collection: &Collection, folder: &str| {
            new_entry_extension(collection, folder).unwrap_or_default()
        };
        let mdx = including("a", "docs", &["**/*.mdx"]);
        assert_eq!(extension(&mdx, "docs/guides"), "mdx");
        assert_eq!(new_entry_folder(&mdx).as_deref(), Some("docs"));

        let two = including("b", "content", &["blog/en/*.md", "blog/fr/*.md"]);
        assert_eq!(collection_folder(&two).as_deref(), Some("content/blog"));
        assert_eq!(new_entry_folder(&two).as_deref(), Some("content/blog/en"));

        // A template names the type, unless such a file wouldn't belong.
        let named = |filename: &str| Collection {
            filename: Some(filename.into()),
            ..including("c", "docs", &["**/*.{md,mdx}"])
        };
        assert_eq!(extension(&named("{slug}.mdx"), "docs"), "mdx");
        assert_eq!(extension(&named("{slug}.txt"), "docs"), "md");
    }
}
