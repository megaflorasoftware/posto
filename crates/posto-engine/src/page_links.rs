//! Links between pages and references to entries, which follow one that's
//! renamed.
//!
//! A page is linked to by the path of its file, by a name that the framework
//! has for it (`ref "posts/first"` in Hugo), or by its address, and an entry
//! is referred to by its ID. What names it exactly is changed along with it. What
//! only might, or leads to an address that nobody can tell beforehand, is
//! reported. An address that a redirect leads away from stays as it is.

use crate::entry_files::moves_with;
use crate::entry_references::{DataEntry, MovedEntry, References};
use crate::media::addresses::Rewritten;
use crate::media::image_library_references::{
    apply_image_library_reference_updates, plan_reference_updates, protected_ranges,
    ImageLibraryReferenceUpdatePlan, MediaChange, MediaRelocation, Mention, Mentions,
};
use crate::redirects::{purpose, Follow, HostFile, Purpose};
use posto_core::frontmatter::{can_have_frontmatter, parse_file, FrontMatter};
use posto_core::project::described::has_described_route;
use posto_core::project::page_names::PageNames;
use posto_core::project::routes::{readable_route, routes_equal, FileRoute, RouteIndex, SiteFiles};
use posto_core::project::Project;
use posto_core::schema::matching::can_have_fields;
use posto_core::{DirFile, Field, FileEntry, FileGroup, PathKind, ProjectIo, SiteConfig};
use serde_json::Map;
use std::collections::BTreeSet;
use std::ops::Range;
use std::sync::Arc;

/// A site with links in it.
#[derive(Clone, Copy)]
pub struct LinkedSite<'a> {
    pub root: &'a str,
    pub config: &'a SiteConfig,
    pub project: &'a Project,
    /// The site's files, from before any change.
    pub groups: &'a [FileGroup],
    pub routes: &'a RouteIndex,
    pub io: &'a dyn ProjectIo,
}

/// The changes that keep the site's links right.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkPlan {
    updates: ImageLibraryReferenceUpdatePlan,
}

impl LinkPlan {
    /// Files, relative to the site, with links that seem to be to the page and
    /// stay as they are.
    pub fn left_behind(&self) -> &[String] {
        &self.updates.left_behind
    }

    /// The files it changes, by where they are afterwards.
    pub fn changed(&self) -> impl Iterator<Item = &str> {
        self.updates.writes.iter().map(|write| write.path.as_str())
    }

    /// Changes the links, once the entries have moved. A file that was changed
    /// since is left alone, and named. Blocks.
    pub fn apply(mut self, root: &str) -> Result<Vec<String>, String> {
        let mut outdated = Vec::new();
        self.updates.writes.retain(|write| {
            let current = std::fs::read(&write.path);
            let same = current.is_ok_and(|current| current == write.previous.as_bytes());
            if !same {
                let path = write.path.strip_prefix(root).unwrap_or(&write.path);
                outdated.push(path.trim_start_matches('/').to_string());
            }
            same
        });
        apply_image_library_reference_updates(&self.updates).map(|()| outdated)
    }
}

/// What to say when links stayed as they were.
pub fn broken_links_text(files: &[String]) -> String {
    const NAMED: usize = 3;
    let mut names = files.iter().take(NAMED).cloned().collect::<Vec<_>>();
    if files.len() > NAMED {
        names.push(format!("{} more", files.len() - NAMED));
    }
    let names = match names.split_last() {
        Some((last, others)) if !others.is_empty() => format!("{} and {last}", others.join(", ")),
        _ => names.join(""),
    };
    format!(
        "Posto couldn't update links to the renamed page in {names}. They may lead nowhere now."
    )
}

/// Reads the site's text for links to entries that are to be renamed, given by
/// their files from before and after. Blocks.
pub fn plan_link_updates(site: &LinkedSite, renames: &[(String, String)]) -> LinkPlan {
    LinkPlan {
        updates: plan(site, renames, None, false),
    }
}

/// The files, relative to the site, that link or refer to an entry, and would
/// do so in vain without it. Blocks.
pub fn linked_from(site: &LinkedSite, file: &FileEntry) -> Vec<String> {
    let deleted = file.data_entry.as_ref().map(|entry| DataEntry {
        collection: entry.collection.clone(),
        id: entry.id.clone(),
    });
    // Whatever would change if it had another name.
    let other_name = |path: &str| match path.rsplit_once('.') {
        Some((path, extension)) if !extension.contains('/') => {
            format!("{path}-deleted.{extension}")
        }
        _ => format!("{path}-deleted"),
    };
    let own = file.folder.as_ref().unwrap_or(&file.path);
    let renames = match (&deleted, &file.folder) {
        (Some(_), _) => Vec::new(),
        (None, None) => vec![(file.path.clone(), other_name(&file.path))],
        (None, Some(folder)) => {
            let inside = file.path.strip_prefix(folder.as_str()).unwrap_or_default();
            vec![(file.path.clone(), format!("{folder}-deleted{inside}"))]
        }
    };
    let is_data = deleted.is_some();
    let found = plan(site, &renames, deleted, true);
    let relative = |path: &str| {
        let path = path.strip_prefix(site.root).unwrap_or(path);
        path.trim_start_matches('/').to_string()
    };
    // Its own links go with it.
    let goes = |path: &str| {
        let rest = path.strip_prefix(relative(own).as_str());
        let is_moved = renames.iter().any(|(_, to)| path == relative(to));
        !is_data && (is_moved || rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/')))
    };
    let folder = file
        .folder
        .as_ref()
        .map(|folder| relative(folder) + "-deleted/");
    let changed = found.writes.iter().map(|write| relative(&write.path));
    let files: BTreeSet<_> = changed.chain(found.left_behind.iter().cloned()).collect();
    let in_folder = |path: &str| {
        folder
            .as_ref()
            .is_some_and(|folder| path.starts_with(folder))
    };
    let others = files.into_iter();
    others
        .filter(|path| !goes(path) && !in_folder(path))
        .collect()
}

fn plan(
    site: &LinkedSite,
    renames: &[(String, String)],
    deleted: Option<DataEntry>,
    gone: bool,
) -> ImageLibraryReferenceUpdatePlan {
    let files = moved_files(renames);
    let folders = renames.iter().map(|(from, to)| {
        let (from, to) = moves_with(from, to);
        MediaRelocation {
            from: from.to_string(),
            to: to.to_string(),
        }
    });
    let has_fields = |path: &str| can_have_fields(site.config, site.root, path);
    let entries = files.iter().filter(|file| has_fields(&file.from));
    let entries = entries.map(|file| MovedEntry {
        from: file.from.clone(),
        to: file.to.clone(),
        values: match site.io.front_matter(&file.from) {
            Some(found) => found.values.clone(),
            None => Map::new(),
        },
    });
    let links = Links {
        root: site.root,
        base: &site.config.layout.base,
        routes: site.routes,
        named: (site.project.page_names(site.root, site.io).into_iter())
            .map(|names| named_pages(site, &files, names))
            .collect(),
        moved: moved_pages(site, &files, gone),
        references: References::new(site, entries.collect(), deleted, gone),
    };
    plan_reference_updates(&MediaChange {
        root: site.root,
        config: site.config,
        groups: site.groups,
        moved: files,
        folders: folders.collect(),
        library: None,
        mentions: Some(&links),
    })
}

/// Every file that moves, with those in the folder that is all of an entry.
fn moved_files(renames: &[(String, String)]) -> Vec<MediaRelocation> {
    let files = renames.iter().flat_map(|(from, to)| {
        let (old, new) = moves_with(from, to);
        let inside = match old == from {
            true => vec![String::new()],
            false => posto_backend::fs::everything_in(old)
                .into_iter()
                .map(|path| format!("/{path}"))
                .collect(),
        };
        inside.into_iter().map(move |path| MediaRelocation {
            from: format!("{old}{path}"),
            to: format!("{new}{path}"),
        })
    });
    files.collect()
}

/// The names of the pages that move, by the framework's own way to link.
struct NamedPages {
    names: PageNames,
    /// The names of each, from before and after.
    pages: Vec<(Vec<String>, Vec<String>)>,
    /// Those of the pages that stay.
    others: Vec<Vec<String>>,
}

fn named_pages(rename: &LinkedSite, files: &[MediaRelocation], names: PageNames) -> NamedPages {
    let inside = |path: &str| {
        let path = path.strip_prefix(rename.root)?.trim_start_matches('/');
        let mut folders = names.folders.iter();
        let inner = folders.find_map(|folder| match folder.as_str() {
            "" => Some(path),
            folder => path.strip_prefix(folder)?.strip_prefix('/'),
        });
        inner.map(|path| (names.of)(path))
    };
    let is_page = |path: &str| can_have_frontmatter(path);
    let pages = files.iter().filter(|file| is_page(&file.from));
    let pages = pages.filter_map(|file| Some((inside(&file.from)?, inside(&file.to)?)));
    let pages: Vec<_> = pages.collect();
    let stays = |file: &&FileEntry| !files.iter().any(|moved| moved.from == file.path);
    let others = rename.groups.iter().filter(|group| group.kind.is_none());
    let others = others.flat_map(|group| &group.files).filter(stays);
    let others = others.filter_map(|file| inside(&file.path)).collect();
    NamedPages {
        pages,
        others,
        names,
    }
}

/// What a link's name is about.
enum Named {
    Moved(String),
    Unsure,
    Other,
}

impl NamedPages {
    /// Whether a name can be for a page, also as the end of its path.
    fn can_name(names: &[String], name: &str) -> bool {
        let is_end = || {
            let whole = names.first().map(String::as_str).unwrap_or_default();
            !name.starts_with('/') && whole.ends_with(&format!("/{name}"))
        };
        names.iter().any(|known| known == name) || is_end()
    }

    fn find(&self, name: &str) -> Named {
        let taken = |name: &str| self.others.iter().any(|names| Self::can_name(names, name));
        for (old, new) in &self.pages {
            let Some(at) = old.iter().position(|known| known == name) else {
                continue;
            };
            if at > 0 && taken(name) {
                return Named::Unsure;
            }
            return Named::Moved(match new.get(at) {
                Some(next) if !taken(next) => next.clone(),
                _ => new[0].clone(),
            });
        }
        // `../posts/First` is as good, but not exact.
        let last = |name: &str| {
            let name = name.trim_end_matches('/').to_lowercase().replace(' ', "-");
            name.rsplit('/').next().map(str::to_string)
        };
        let seems = |(old, _): &(Vec<String>, Vec<String>)| {
            old.iter().any(|known| last(known) == last(name))
        };
        let stays = || {
            let mut others = self.others.iter().flatten();
            others.any(|known| known == name)
        };
        match self.pages.iter().any(seems) && !stays() {
            true => Named::Unsure,
            false => Named::Other,
        }
    }
}

/// A page that gets another address, without the slash or the type at the end.
struct MovedPage {
    from: String,
    /// `None` when only running the site would tell.
    to: Option<String>,
}

fn without_end(route: &str) -> &str {
    let route = route.strip_suffix(".html").unwrap_or(route);
    route
        .strip_suffix("/index")
        .unwrap_or(route)
        .trim_end_matches('/')
}

fn file_name(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_string()
}

/// A site in which files have moved already.
struct Renamed<'a> {
    io: &'a dyn ProjectIo,
    files: &'a [MediaRelocation],
}

impl Renamed<'_> {
    fn old<'p>(&'p self, path: &'p str) -> &'p str {
        let mut files = self.files.iter();
        let moved = files.find(|file| file.to == path);
        moved.map_or(path, |file| &file.from)
    }
}

impl ProjectIo for Renamed<'_> {
    fn path_exists(&self, path: &str, kind: Option<PathKind>) -> Result<bool, String> {
        self.io.path_exists(self.old(path), kind)
    }
    fn read_text_file_optional(&self, path: &str) -> Result<Option<String>, String> {
        self.io.read_text_file_optional(self.old(path))
    }
    fn front_matter(&self, path: &str) -> Option<Arc<FrontMatter>> {
        self.io.front_matter(self.old(path))
    }
    fn list_dir_files_optional(
        &self,
        dir: &str,
        extensions: &[&str],
    ) -> Result<Option<Vec<DirFile>>, String> {
        let mut listed = self.io.list_dir_files_optional(dir, extensions)?;
        for file in listed.iter_mut().flatten() {
            let mut moved = self.files.iter();
            if let Some(moved) = moved.find(|moved| moved.from == file.path) {
                file.path.clone_from(&moved.to);
                file.name = file_name(&moved.to);
            }
        }
        Ok(listed)
    }
}

fn moved_pages(rename: &LinkedSite, files: &[MediaRelocation], gone: bool) -> Vec<MovedPage> {
    let listed = rename.groups.iter().filter(|group| group.kind.is_none());
    let listed = listed.flat_map(|group| &group.files);
    let old: Vec<(&FileEntry, &str)> = listed
        .filter_map(|entry| {
            let moved = files.iter().find(|file| file.from == entry.path)?;
            Some((entry, moved.to.as_str()))
        })
        .collect();
    let new = old.iter().map(|(entry, to)| FileEntry {
        path: to.to_string(),
        name: file_name(to),
        ..(*entry).clone()
    });
    let routes = |files: Vec<FileEntry>, io: &dyn ProjectIo| -> Vec<FileRoute> {
        let groups = [FileGroup {
            files,
            ..FileGroup::default()
        }];
        rename.project.file_routes(&SiteFiles {
            root: rename.root,
            config: rename.config,
            groups: &groups,
            io,
        })
    };
    let after = routes(
        new.collect(),
        &Renamed {
            io: rename.io,
            files,
        },
    );
    let before = routes(
        old.iter().map(|(entry, _)| (*entry).clone()).collect(),
        rename.io,
    );
    let first = |routes: &[FileRoute], file: &str| {
        let mut routes = routes.iter();
        routes.find(|page| page.file == file).cloned()
    };
    // Another file's page, which stays.
    let is_taken = |route: &str| {
        let mut others = rename.routes.files_at(route);
        others.any(|key| !files.iter().any(|file| file.from == key))
    };
    let is_described = |path: &str| has_described_route(rename.config, rename.root, path);
    let pages = old.iter().filter_map(|(entry, to)| {
        let actual = rename.routes.routes_of(&entry.path).into_iter().next()?;
        let from = without_end(&actual.route).to_string();
        // The first page of the site is linked to from everywhere.
        if from.is_empty() {
            return None;
        }
        if gone {
            let to = Some(format!("{from}-deleted"));
            return Some(MovedPage { from, to });
        }
        if is_described(&entry.path) {
            // Whoever wrote the site says where it goes.
            let next = first(&after, to).filter(|_| is_described(to) && !actual.shared);
            let next = next.filter(|page| !is_taken(&page.route));
            let next = next.map(|page| without_end(&page.route).to_string());
            return (next.as_ref() != Some(&from)).then_some(MovedPage { from, to: next });
        }
        // The framework's rules only tell where it goes if they told where it
        // was.
        let known = first(&before, &entry.path)
            .filter(|page| actual.certain && routes_equal(&page.route, &actual.route));
        let next = known.and_then(|_| first(&after, to));
        let next = next.map(|page| without_end(&page.route).to_string());
        (next.as_ref() != Some(&from)).then_some(MovedPage { from, to: next })
    });
    pages.collect()
}

struct Links<'a> {
    root: &'a str,
    base: &'a str,
    routes: &'a RouteIndex,
    /// For each way that the site's sources name pages.
    named: Vec<NamedPages>,
    moved: Vec<MovedPage>,
    references: References<'a>,
}

impl Mentions for Links<'_> {
    fn concerns(&self, text: &str) -> bool {
        self.references.concerns(text)
    }

    fn reference(&self, field: &Field, value: &str) -> Option<Mention> {
        self.references.renamed(field, value)
    }

    fn rewrite(&self, path: &str, text: &str) -> Rewritten {
        if let Some(file) = HostFile::of(path) {
            return file.rewrite(text, |address| self.follow(address));
        }
        // The parts of a Markdown file that show code as it is.
        let examples = match path.rsplit_once('.') {
            Some((_, "md" | "mdx" | "markdown")) => protected_ranges(text),
            _ => Vec::new(),
        };
        let mut found: Vec<(Range<usize>, Option<String>)> = Vec::new();
        self.find_names(text, &mut found);
        self.find_addresses(path, text, &examples, &mut found);
        self.references.find(path, text, &examples, &mut found);
        found.sort_by_key(|(range, _)| range.start);
        let mut rewritten = Rewritten::default();
        let mut done = 0;
        for (range, next) in found {
            if range.start < done {
                continue;
            }
            match next {
                Some(next) if next != text[range.clone()] => {
                    rewritten.text.push_str(&text[done..range.start]);
                    rewritten.text.push_str(&next);
                    rewritten.count += 1;
                    done = range.end;
                }
                Some(_) => {}
                None => rewritten.unsure = true,
            }
        }
        rewritten.text.push_str(&text[done..]);
        rewritten
    }
}

impl Links<'_> {
    /// Where a page is that had this address, with what's after it.
    fn follow(&self, address: &str) -> Option<Follow> {
        let inside = address.strip_prefix(self.base).unwrap_or(address);
        let base = &address[..address.len() - inside.len()];
        self.moved.iter().find_map(|page| {
            let readable = readable_route(&page.from);
            let rest = inside
                .strip_prefix(page.from.as_str())
                .or_else(|| inside.strip_prefix(&*readable))?;
            ends_page(rest).then(|| match &page.to {
                Some(to) => Follow::Moved(format!("{base}{to}{rest}")),
                None => Follow::Unsure,
            })
        })
    }

    fn find_names(&self, text: &str, found: &mut Vec<(Range<usize>, Option<String>)>) {
        let links = self.named.iter().flat_map(|named| {
            let links = named.names.links.captures_iter(text);
            links.map(move |link| (named, link))
        });
        for (named, link) in links {
            let Some(page) = link.name("page") else {
                continue;
            };
            let name = page.as_str().split('#').next().unwrap_or_default();
            let range = page.start()..page.start() + name.len();
            match named.find(name) {
                Named::Moved(next) => found.push((range, Some(next))),
                Named::Unsure => found.push((range, None)),
                Named::Other => {}
            }
        }
    }

    fn find_addresses(
        &self,
        path: &str,
        text: &str,
        examples: &[Range<usize>],
        found: &mut Vec<(Range<usize>, Option<String>)>,
    ) {
        if self.moved.is_empty() {
            return;
        }
        let is_document = can_have_frontmatter(path);
        // Addresses are whole values in data, and in the fields of a document.
        let fields = match is_document {
            true => text.len() - parse_file(text).body.len(),
            false => text.len(),
        };
        for page in &self.moved {
            let readable = readable_route(&page.from);
            let mut spellings = vec![page.from.as_str()];
            if readable != page.from {
                spellings.push(&readable);
            }
            for spelling in spellings {
                for (start, _) in text.match_indices(spelling) {
                    let end = start + spelling.len();
                    let is_example = examples.iter().any(|range| range.contains(&start));
                    if is_example || !ends_page(&text[end..]) {
                        continue;
                    }
                    let before = &text[..start];
                    let before = match self.base {
                        "" => before,
                        base => before.strip_suffix(base).unwrap_or(before),
                    };
                    if !starts_address(before, start < fields) {
                        continue;
                    }
                    match purpose(before, &text[end..]) {
                        Purpose::Link => found.push((start..end, page.to.clone())),
                        Purpose::Former => {}
                        Purpose::Unclear => found.push((start..end, None)),
                    }
                }
            }
        }
        self.find_relative(path, text, examples, found);
    }

    /// `../first/`, from the address of the document's own page.
    fn find_relative(
        &self,
        path: &str,
        text: &str,
        examples: &[Range<usize>],
        found: &mut Vec<(Range<usize>, Option<String>)>,
    ) {
        static LINK: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            regex::Regex::new(r#"(?:\]\(\s*<?|href=["'])([^\s"'()<>#?:/][^\s"'()<>#?:]*)"#)
                .expect("relative links")
        });
        if !path.starts_with(self.root) {
            return;
        }
        let Some(own) = self.routes.routes_of(path).into_iter().next() else {
            return;
        };
        let folder = own.route.rsplit_once('/').map_or("", |(folder, _)| folder);
        for link in LINK.captures_iter(text) {
            let Some(target) = link.get(1) else { continue };
            if examples.iter().any(|range| range.contains(&target.start())) {
                continue;
            }
            let mut parts: Vec<&str> = folder.split('/').collect();
            for part in target.as_str().split('/') {
                match part {
                    "" | "." => {}
                    ".." => drop(parts.pop()),
                    part => parts.push(part),
                }
            }
            let address = parts.join("/");
            let is_moved = |page: &MovedPage| page.from == without_end(&address);
            if self.moved.iter().any(is_moved) {
                found.push((target.range(), None));
            }
        }
    }
}

/// Whether an address is whole where this follows it: `/first/#more`, and not
/// `/first/second/`.
fn ends_page(rest: &str) -> bool {
    let rest = rest.strip_prefix("/index.html").unwrap_or(rest);
    let rest = rest.strip_prefix(".html").unwrap_or(rest);
    let rest = rest.strip_prefix('/').unwrap_or(rest);
    let next = rest.chars().next();
    next.is_none_or(|next| next.is_whitespace() || "\"'`)>#?,]}".contains(next))
}

/// Whether an address starts after this text, and not a part of one.
/// `is_field` is for a place where an address can be a value by itself.
fn starts_address(before: &str, is_field: bool) -> bool {
    match before.chars().next_back() {
        None => is_field,
        // Template code for the site's own address.
        Some('}') => true,
        Some(last) if "\"'`(<=".contains(last) => true,
        Some(last) if is_field && last.is_whitespace() => {
            let line = before.trim_end_matches([' ', '\t']);
            line.ends_with([':', '-', '='])
        }
        _ => false,
    }
}
