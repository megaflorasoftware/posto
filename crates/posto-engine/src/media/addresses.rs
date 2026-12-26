//! What the text of a site calls its files, and what to call them once they
//! have moved.
//!
//! An address counts only when it leads to a moved file as a whole, by one of
//! the ways a site has to write one: from the top of the site, from the
//! document, from the project's folder, or through an alias of a folder. It's
//! written back the same way. One that only might mean a moved file is
//! reported instead.

use super::image_library_references::{default_library_media, protected_ranges};
use crate::publish::cdn_plan::encode_uri;
use posto_core::js::decode_uri_component;
use posto_core::media::paths::{
    composed, decomposed, expand_media_entry, relative_media_path, resolve_relative_media_path,
};
use posto_core::project::layout::encode_path;
use posto_core::{MediaEntry, SiteConfig};
use regex::Regex;
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::sync::LazyLock;

/// Values and attributes with these names are words, even if those happen to
/// be a file's.
const PROSE: [&str; 9] = [
    "alt",
    "aria-label",
    "caption",
    "description",
    "label",
    "name",
    "summary",
    "text",
    "title",
];

pub(super) fn is_prose(name: &str) -> bool {
    PROSE.iter().any(|known| known.eq_ignore_ascii_case(name))
}

/// What an address turned out to be.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Found {
    /// A file that moves, and its new address, not escaped.
    Moved(String),
    /// Another file.
    Other,
    /// Nothing that's known.
    Unknown,
    /// A file that moves, or another one.
    Unsure,
}

/// How a site's text is read.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Syntax {
    /// Prose, with addresses in links, tags and template code.
    Markdown,
    /// Templates, scripts and stylesheets, where any text may be one.
    Code,
}

/// A document's text with other addresses in it.
#[derive(Debug, Default)]
pub struct Rewritten {
    pub text: String,
    pub count: usize,
    /// Something in it may be a moved file, and was left as it is.
    pub unsure: bool,
}

/// Where addresses from the top lead: what follows `url` is in `folder`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Mount {
    folder: String,
    url: String,
    /// Its files are taken by the build, not served.
    source: bool,
}

/// The files that move, and all there is to know to recognize them.
pub(super) struct Moves<'a> {
    root: &'a str,
    config: &'a SiteConfig,
    /// Old paths, [`composed`], and their new ones as they're on disk.
    moved: HashMap<String, String>,
    /// Folders and documents that move, by which a document's own path changes.
    carried: Vec<(String, String)>,
    /// The other files that have the name of one that moves, [`composed`].
    others: HashSet<String>,
    /// Every way to write the names of the files that move.
    names: BTreeSet<String>,
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Every way to write a [`composed`] path.
fn spellings(path: &str) -> impl Iterator<Item = String> {
    let paths = [path.to_string(), decomposed(path)].into_iter();
    paths.flat_map(|path| {
        [
            encode_path(&path),
            // Leaves alone what's allowed in an address but not in Markdown.
            encode_uri(&path),
            path.replace('&', "&amp;"),
            path,
        ]
    })
}

/// What's in a folder, by its path there, with any slash before it. The two may
/// have their accents written differently.
fn below<'p>(path: &'p str, folder: &str) -> Option<&'p str> {
    if let Some(rest) = path.strip_prefix(folder) {
        return Some(rest);
    }
    let folder = composed(folder);
    let mut ends = path.char_indices().map(|(at, _)| at).skip(1);
    let end = ends.find(|end| path[*end..].starts_with('/') && composed(&path[..*end]) == folder);
    end.map(|end| &path[end..])
}

/// Whether `c` can be in the middle of an address that isn't in quotes.
fn in_address(c: char) -> bool {
    c.is_alphanumeric() || "_-./%~@#+$".contains(c)
}

/// The end of an address is not followed by more of it: `/a.png` isn't in
/// `/a.png.bak`.
fn ends_address(rest: &str) -> bool {
    let mut chars = rest.chars();
    match chars.next() {
        None => true,
        Some('.') => !chars.next().is_some_and(|c| c.is_alphanumeric()),
        Some(c) => !(c.is_alphanumeric() || "_-/%~@+".contains(c)),
    }
}

/// The template code that ends `text`: `{{ base }}`, `${base}` or `{base}`.
fn template_before(text: &str) -> Option<&str> {
    text.ends_with('}')
        .then(|| text.rfind('{').map(|start| &text[start..]))?
}

/// Whether template code stands for the address of the site's top.
fn is_base(code: &str) -> bool {
    static BASE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(?:base|base_?url|base_?path|path_?prefix|site\.url|site_url)\b")
            .expect("base pattern")
    });
    BASE.is_match(code)
}

/// Whether the string that starts here is a file's name to the framework, and
/// not an address: `import a from "`, `resources.Get "`.
fn names_file(text: &str) -> bool {
    static READS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"\b(?:from|import|require|readFile|imageConfig|Get\w*|glob)\s*\(?\s*["'`]\z"#)
            .expect("file name pattern")
    });
    // Only the end matters, and looking for it is slow in a long text.
    let near = text.char_indices().rev().take(40);
    let start = near.last().map_or(0, |(at, _)| at);
    READS.is_match(&text[start..])
}

/// The start of the tag or template code that `text` ends inside of.
fn open_tag(text: &str) -> Option<usize> {
    const NEAR: usize = 4000;
    let mut from = text.len().saturating_sub(NEAR);
    while !text.is_char_boundary(from) {
        from += 1;
    }
    let near = &text[from..];
    let tag = near
        .match_indices('<')
        .filter(|(at, _)| {
            let next = near[at + 1..].chars().next();
            next.is_some_and(|c| c.is_ascii_alphabetic() || c == '!')
        })
        .map(|(at, _)| (at, ">"))
        .next_back();
    let code = [("{{", "}}"), ("{%", "%}")]
        .into_iter()
        .filter_map(|(open, close)| Some((near.rfind(open)?, close)));
    tag.into_iter()
        .chain(code)
        .filter(|(at, close)| !near[*at..].contains(close))
        .map(|(at, _)| from + at)
        .min()
}

/// What the text after this is given to: `src` for `<img src="`.
fn named_before(text: &str) -> Option<&str> {
    let text = text.strip_suffix(['"', '\'', '`', '{']).unwrap_or(text);
    let text = text
        .trim_end()
        .strip_suffix(['"', '\'', '`', '{'])
        .unwrap_or(text);
    let text = text.trim_end().strip_suffix(['=', ':'])?.trim_end();
    let text = text.strip_suffix(['"', '\'']).unwrap_or(text);
    let start = text
        .rfind(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_'))
        .map_or(0, |at| {
            at + text[at..].chars().next().map_or(1, char::len_utf8)
        });
    Some(&text[start..])
}

impl<'a> Moves<'a> {
    /// `files` is every file of the site.
    pub fn new<'f>(
        root: &'a str,
        config: &'a SiteConfig,
        moved: impl IntoIterator<Item = (String, String)>,
        carried: Vec<(String, String)>,
        files: impl IntoIterator<Item = &'f str>,
    ) -> Self {
        let moved = moved.into_iter().filter(|(from, to)| from != to);
        let moved: HashMap<_, _> = moved
            .map(|(from, to)| (composed(&from).into_owned(), to))
            .collect();
        let plain: HashSet<&str> = moved.keys().map(|path| file_name(path)).collect();
        let others = files
            .into_iter()
            .map(composed)
            .filter(|file| plain.contains(file_name(file)) && !moved.contains_key(file.as_ref()))
            .map(Cow::into_owned)
            .collect();
        let names = plain.iter().flat_map(|name| spellings(name)).collect();
        Self {
            root,
            config,
            carried,
            others,
            names,
            moved,
        }
    }

    /// Whether the text has the name of a file that moves, anywhere.
    pub fn named_in(&self, text: &str) -> bool {
        self.names.iter().any(|name| text.contains(name.as_str()))
    }

    /// Where the document will be.
    pub fn document_after(&self, document: &str) -> String {
        self.carried
            .iter()
            .find_map(|(from, to)| {
                let rest = document.strip_prefix(from.as_str())?;
                (rest.is_empty() || rest.starts_with('/')).then(|| format!("{to}{rest}"))
            })
            .unwrap_or_else(|| document.to_string())
    }

    fn mounts(&self, first: Option<&MediaEntry>, values: &Map<String, Value>) -> Vec<Mount> {
        let root = self.root;
        let mount = |folder: &str, url: &str, source| Mount {
            folder: match folder.trim_matches('/') {
                "" => root.to_string(),
                folder => format!("{root}/{}", folder.trim_start_matches("./")),
            },
            url: match url.trim_matches('/') {
                "" => String::new(),
                url => format!("/{url}"),
            },
            source,
        };
        let libraries: Vec<_> = self
            .config
            .media_libraries
            .iter()
            .flatten()
            .map(default_library_media)
            .collect();
        let mut mounts: Vec<Mount> = first
            .into_iter()
            .chain(&self.config.media)
            .chain(&libraries)
            .filter(|media| media.relative != Some(true))
            .filter_map(|media| expand_media_entry(media, values))
            .map(|media| mount(&media.input, &media.output, false))
            .collect();
        let layout = &self.config.layout;
        // The most particular address first, and of the same the last.
        let mut folders: Vec<_> = layout.static_folders.iter().rev().collect();
        folders.sort_by_key(|folder| std::cmp::Reverse(folder.url.len()));
        for base in [layout.base.as_str(), ""] {
            for folder in &folders {
                let url = format!("{base}{}", folder.url);
                mounts.push(mount(&folder.path, &url, false));
            }
        }
        for folder in &layout.source_folders {
            if let Some(url) = &folder.url {
                mounts.push(mount(&folder.path, url, true));
            }
        }
        mounts.push(mount("", "", false));
        let is_source = |mount: &Mount| {
            let mut sources = layout.source_folders.iter();
            sources.any(|folder| mount.folder == format!("{root}/{}", folder.path))
        };
        let mut known: Vec<Mount> = Vec::new();
        for mut mount in mounts {
            mount.source |= is_source(&mount);
            if !known.contains(&mount) {
                known.push(mount);
            }
        }
        known
    }

    /// The files that could be at an address from the top, not escaped.
    pub fn files_at(
        &self,
        address: &str,
        values: &Map<String, Value>,
    ) -> impl Iterator<Item = String> {
        let top = format!("/{}", address.trim_start_matches('/'));
        self.mounts(None, values)
            .into_iter()
            .filter_map(move |mount| {
                let rest = top.strip_prefix(&mount.url)?;
                rest.starts_with('/')
                    .then(|| format!("{}{rest}", mount.folder))
            })
    }

    /// The address of a file that a build puts at the top, as others in the
    /// same place refer to it: `../images/a.png` in a stylesheet that's served
    /// from `/css/`.
    fn served_beside(&self, document: &str, address: &str) -> Option<Found> {
        let same = |a: &str, b: &str| composed(a) == composed(b);
        let layout = &self.config.layout;
        let served = layout.static_folders.iter().map(|f| (&f.path, &f.url));
        let sources = layout.source_folders.iter();
        let built = sources.filter_map(|f| Some((&f.path, f.url.as_ref()?)));
        let folders: Vec<_> = served.chain(built).collect();
        let url_of = |file: &str| {
            let path = below(file, self.root)?.strip_prefix('/')?;
            folders.iter().find_map(|(folder, url)| {
                let inner = below(path, folder)?;
                (!folder.is_empty() && inner.starts_with('/')).then(|| format!("{url}{inner}"))
            })
        };
        let target = resolve_relative_media_path(&url_of(document)?, address)?;
        let mut moved = self.moved.iter();
        let (_, to) =
            moved.find(|(from, _)| url_of(from).is_some_and(|url| same(&url, &target)))?;
        let next = relative_media_path(&url_of(&self.document_after(document))?, &url_of(to)?);
        Some(Found::Moved(next))
    }

    /// What an address in a document leads to. `first` is the folder that the
    /// value's own field is about.
    pub fn find(
        &self,
        document: &str,
        address: &str,
        first: Option<&MediaEntry>,
        values: &Map<String, Value>,
    ) -> Found {
        let address = &address.replace("&amp;", "&");
        let plain = decode_uri_component(address).unwrap_or_else(|| address.clone());
        match self.find_plain(document, address, &plain, first, values) {
            // Git composes what macOS keeps decomposed, so an address that's
            // written as git has it stays that way.
            Found::Moved(next) if !plain.is_ascii() && composed(&plain) == plain => {
                Found::Moved(composed(&next).into_owned())
            }
            found => found,
        }
    }

    fn find_plain(
        &self,
        document: &str,
        address: &str,
        plain: &str,
        first: Option<&MediaEntry>,
        values: &Map<String, Value>,
    ) -> Found {
        if plain.starts_with(['@', '~', '#', '$']) {
            return self.find_aliased(plain);
        }
        let mounts = self.mounts(first, values);
        let rooted = plain.starts_with('/');
        let dotted = plain.starts_with("./");
        if !rooted {
            if let Some(file) = resolve_relative_media_path(document, address) {
                let file = composed(&file);
                if let Some(to) = self.moved.get(file.as_ref()) {
                    let next = relative_media_path(&self.document_after(document), to);
                    let dot = dotted && !next.starts_with("../");
                    return Found::Moved(format!("{}{next}", if dot { "./" } else { "" }));
                }
                if self.others.contains(file.as_ref()) {
                    return Found::Other;
                }
            }
            if let Some(found) = self.served_beside(document, plain) {
                return found;
            }
            if plain.starts_with("../") {
                return Found::Unknown;
            }
        }
        let inner = plain.strip_prefix("./").unwrap_or(plain);
        let top = format!("/{}", inner.trim_start_matches('/'));
        let mut found: Option<(Found, bool)> = None;
        for mount in &mounts {
            // From here, `./` can only start at the project's folder.
            if dotted && mount.folder != self.root {
                continue;
            }
            let Some(rest) = below(&top, &mount.url).filter(|r| r.starts_with('/')) else {
                continue;
            };
            let file = format!("{}{rest}", mount.folder);
            let file = composed(&file);
            let result = match self.moved.get(file.as_ref()) {
                Some(to) => self.respelled(mount, to),
                None if self.others.contains(file.as_ref()) => Found::Other,
                None => continue,
            };
            match &found {
                None => found = Some((result, mount.source)),
                // The same address for a served file and one the build takes.
                Some((known, source)) if *source != mount.source => {
                    if *known != Found::Other || result != Found::Other {
                        return Found::Unsure;
                    }
                }
                Some(_) => {}
            }
        }
        match found {
            Some((Found::Moved(next), _)) => Found::Moved(match (rooted, dotted) {
                (true, _) => next,
                (false, true) => format!(".{next}"),
                (false, false) => next.trim_start_matches('/').to_string(),
            }),
            Some((found, _)) => found,
            None => Found::Unknown,
        }
    }

    fn respelled(&self, mount: &Mount, to: &str) -> Found {
        match below(to, &mount.folder).filter(|rest| rest.starts_with('/')) {
            Some(rest) => Found::Moved(format!("{}{rest}", mount.url)),
            // Into another folder than the one this address is about.
            None => Found::Unknown,
        }
    }

    /// `@/media/a.png`, where `@` can be any folder.
    fn find_aliased(&self, address: &str) -> Found {
        let Some((alias, rest)) = address.split_once('/') else {
            return Found::Unknown;
        };
        // A bare name could be in any folder.
        if !rest.contains('/') {
            return Found::Unknown;
        }
        let end = composed(&format!("/{rest}")).into_owned();
        if self.others.iter().any(|file| file.ends_with(&end)) {
            return Found::Unknown;
        }
        let next = self.moved.iter().find_map(|(from, to)| {
            let folder = from.strip_suffix(&end)?;
            let inside = below(to, folder)?.strip_prefix('/')?;
            Some(format!("{alias}/{inside}"))
        });
        next.map_or(Found::Unknown, Found::Moved)
    }

    /// Whether an address that leads nowhere is the end of a moved file's path,
    /// as when a template puts the rest before it.
    pub fn may_be(&self, address: &str) -> bool {
        let plain = decode_uri_component(address).unwrap_or_else(|| address.to_string());
        let mut end = plain.as_str();
        while let Some(rest) = ["/", "./", "../"]
            .iter()
            .find_map(|up| end.strip_prefix(up))
        {
            end = rest;
        }
        let end = composed(&format!("/{end}")).into_owned();
        end.len() > 1
            && self.moved.keys().any(|from| from.ends_with(&end))
            && !self.others.iter().any(|file| file.ends_with(&end))
    }

    /// The addresses of moved files that a plain search can't tell the start
    /// of, because of a space or the like in them.
    fn odd_spellings(&self, document: &str, mounts: &[Mount]) -> Vec<String> {
        let mut odd = BTreeSet::new();
        for from in self.moved.keys() {
            let mut addresses = vec![relative_media_path(&composed(document), from)];
            for mount in mounts {
                if let Some(rest) = below(from, &mount.folder) {
                    addresses.push(format!("{}{rest}", mount.url));
                }
            }
            for address in addresses {
                let all = spellings(&address);
                let all = all.filter(|text| !text.chars().all(in_address));
                for text in all {
                    odd.extend(text.strip_prefix('/').map(str::to_string));
                    if !text.starts_with(['.', '/']) {
                        odd.insert(format!("./{text}"));
                    }
                    odd.insert(text);
                }
            }
        }
        let mut odd: Vec<_> = odd.into_iter().collect();
        odd.sort_by_key(|text| std::cmp::Reverse(text.len()));
        odd
    }

    /// Where an address that ends at `end` starts.
    fn address_start(&self, text: &str, name: Range<usize>, odd: &[String]) -> usize {
        let before = |start: usize| text[..start].chars().next_back();
        let whole = odd.iter().find_map(|spelling| {
            let start = text[..name.end].strip_suffix(spelling.as_str())?.len();
            (!before(start).is_some_and(in_address)).then_some(start)
        });
        whole.unwrap_or_else(|| {
            let mut start = name.start;
            while let Some(c) = before(start) {
                // `https://`, but not `cover:/a.png`.
                let scheme = c == ':' && text[start..].starts_with("//");
                if !in_address(c) && !scheme {
                    break;
                }
                start -= c.len_utf8();
            }
            start
        })
    }

    /// Changes every address of a moved file in a document's text.
    pub fn rewrite(
        &self,
        document: &str,
        text: &str,
        syntax: Syntax,
        values: &Map<String, Value>,
    ) -> Rewritten {
        let mut rewritten = Rewritten::default();
        let mut named: Vec<Range<usize>> = self
            .names
            .iter()
            .flat_map(|name| text.match_indices(name.as_str()))
            .map(|(start, name)| start..start + name.len())
            .filter(|name| ends_address(&text[name.end..]))
            .collect();
        named.sort_by_key(|name| (name.start, std::cmp::Reverse(name.end)));
        if named.is_empty() {
            rewritten.text = text.to_string();
            return rewritten;
        }
        let examples = match syntax {
            Syntax::Markdown => protected_ranges(text),
            Syntax::Code => Vec::new(),
        };
        let odd = self.odd_spellings(document, &self.mounts(None, values));
        let mut done = 0;
        for name in named {
            if name.start < done || examples.iter().any(|range| range.contains(&name.start)) {
                continue;
            }
            let start = self.address_start(text, name.clone(), &odd).max(done);
            let address = &text[start..name.end];
            match self.found_in_text(document, text, start..name.end, syntax, values) {
                Some(Found::Moved(next)) if next != address => {
                    rewritten.text.push_str(&text[done..start]);
                    rewritten.text.push_str(&next);
                    rewritten.count += 1;
                    done = name.end;
                }
                Some(Found::Unsure) => rewritten.unsure = true,
                _ => {}
            }
        }
        rewritten.text.push_str(&text[done..]);
        rewritten
    }

    /// What the address at `at` is, and how it's written after the move.
    /// `None` when it's no reference to a file at all.
    fn found_in_text(
        &self,
        document: &str,
        text: &str,
        at: Range<usize>,
        syntax: Syntax,
        values: &Map<String, Value>,
    ) -> Option<Found> {
        let (before, address) = (&text[..at.start], &text[at.clone()]);
        let quote = before.chars().next_back();
        let quoted = quote.is_some_and(|c| "\"'`".contains(c));
        let marked = quoted || quote.is_some_and(|c| "(=<".contains(c));
        let code = template_before(before);
        let is_path = address.starts_with(['/', '.', '@', '~', '#', '$']);
        let in_tag = || open_tag(before).is_some();
        if syntax == Syntax::Markdown {
            static DEFINITION: LazyLock<Regex> = LazyLock::new(|| {
                Regex::new(r"(?m)^ {0,3}\[[^\]\n]+\]:[ \t]*\z").expect("definition pattern")
            });
            let linked = before.trim_end_matches([' ', '\t']).ends_with("](");
            let refers = linked
                || (marked && is_path)
                || code.is_some()
                || in_tag()
                || before.ends_with("](<")
                || DEFINITION.is_match(before);
            if !refers {
                return None;
            }
        }
        if !is_path && named_before(before).is_some_and(is_prose) {
            return None;
        }
        // On another site, or on this one as it's published.
        if let Some((_, rest)) = address.split_once("//") {
            let path = rest.find('/').map(|slash| &rest[slash..])?;
            let same = self.find(document, path, None, values);
            return matches!(same, Found::Moved(_)).then_some(Found::Unsure);
        }
        let mut found = match code {
            Some(code) if is_base(code) => {
                let whole = format!("/{}", address.trim_start_matches('/'));
                match self.find(document, &whole, None, values) {
                    Found::Moved(next) if !address.starts_with('/') => {
                        Found::Moved(next.trim_start_matches('/').to_string())
                    }
                    found => found,
                }
            }
            Some(_) => Found::Unknown,
            None if quoted && self.is_joined(before) => Found::Unknown,
            None => self.find(document, address, None, values),
        };
        // A bare name in running text may well be about something else.
        let bare = !address.contains('/');
        if bare && !marked && code.is_none() && matches!(found, Found::Moved(_)) {
            found = Found::Unknown;
        }
        match found {
            Found::Moved(next) if quoted && names_file(before) => {
                // It would end the string, and can't be escaped as an address.
                let ends = next.contains(|c: char| "\"'`\\$".contains(c));
                Some(if ends {
                    Found::Unsure
                } else {
                    Found::Moved(next)
                })
            }
            Found::Moved(next) => {
                let escaped = decode_uri_component(address).is_some_and(|plain| plain != address);
                let breaks = |c: char| match quoted {
                    true => "\"'`\\<>&${}%".contains(c),
                    false => c.is_whitespace() || "\"'`\\<>&${}%()".contains(c),
                };
                Some(Found::Moved(match escaped || next.contains(breaks) {
                    true => encode_path(&next),
                    false => next,
                }))
            }
            Found::Unsure => Some(Found::Unsure),
            Found::Unknown if self.may_be(address) => Some(Found::Unsure),
            _ => Some(Found::Other),
        }
    }

    /// Whether a string is put after something else: `folder + "/a.png"`.
    fn is_joined(&self, before: &str) -> bool {
        let before = before[..before.len() - 1].trim_end();
        let Some(rest) = before.strip_suffix(['+', '~']) else {
            return false;
        };
        let line = rest.rsplit('\n').next().unwrap_or(rest).trim_end();
        let operand = line.rsplit([' ', '(', '=', '{', ',']).next();
        !operand.is_some_and(is_base)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use posto_core::project::layout::{SiteLayout, SourceFolder, StaticFolder};

    /// Moves `from` to `to` on a site with those `others`, in a document.
    fn rewritten(
        config: &SiteConfig,
        moved: (&str, &str),
        others: &[&str],
        document: &str,
        syntax: Syntax,
        text: &str,
    ) -> (String, bool) {
        let site = |path: &str| format!("/site/{path}");
        let others: Vec<_> = others.iter().map(|path| site(path)).collect();
        let moves = Moves::new(
            "/site",
            config,
            [(site(moved.0), site(moved.1))],
            Vec::new(),
            others.iter().map(String::as_str),
        );
        let result = moves.rewrite(&site(document), text, syntax, &Map::new());
        (result.text, result.unsure)
    }

    fn hugo() -> SiteConfig {
        SiteConfig {
            layout: SiteLayout {
                static_folders: vec![StaticFolder::at_top("static")],
                source_folders: vec![SourceFolder {
                    path: "assets".into(),
                    url: Some(String::new()),
                }],
                base: "/docs".into(),
                page_files: true,
                ..SiteLayout::default()
            },
            ..SiteConfig::default()
        }
    }

    const MOVED: (&str, &str) = ("static/images/a.png", "static/images/b.png");

    fn in_template(text: &str) -> (String, bool) {
        rewritten(&hugo(), MOVED, &[], "layouts/x.html", Syntax::Code, text)
    }

    #[test]
    fn follows_every_way_to_write_an_address() {
        for (before, after) in [
            ("<img src=\"/images/a.png\">", "<img src=\"/images/b.png\">"),
            ("<img src=/images/a.png>", "<img src=/images/b.png>"),
            (
                "src='/docs/images/a.png?v=2'",
                "src='/docs/images/b.png?v=2'",
            ),
            (
                "{{ \"images/a.png\" | relURL }}",
                "{{ \"images/b.png\" | relURL }}",
            ),
            (
                "{{ .Site.BaseURL }}images/a.png",
                "{{ .Site.BaseURL }}images/b.png",
            ),
            (
                "{{ site.baseurl }}/images/a.png",
                "{{ site.baseurl }}/images/b.png",
            ),
            (
                "`${import.meta.env.BASE_URL}/images/a.png`",
                "`${import.meta.env.BASE_URL}/images/b.png`",
            ),
            ("url(/images/a.png)", "url(/images/b.png)"),
            (
                "srcset=\"/images/a.png 1x, /images/a.png 2x\"",
                "srcset=\"/images/b.png 1x, /images/b.png 2x\"",
            ),
            (
                "readFile \"static/images/a.png\"",
                "readFile \"static/images/b.png\"",
            ),
            (
                "readFile \"./static/images/a.png\"",
                "readFile \"./static/images/b.png\"",
            ),
        ] {
            assert_eq!(in_template(before), (after.to_string(), false), "{before}");
        }
    }

    #[test]
    fn leaves_addresses_that_only_look_alike() {
        for text in [
            "\"/images/a.png.bak\"",
            "\"/images/a.png/x\"",
            "\"/images/aa.png\"",
            "\"/images/a.pngx\"",
            "\"/other/images/a.png\"",
            "\"/a.png-old\"",
            "alt=\"images/a.png\"",
            "\"https://cdn.dev/other/a.png\"",
        ] {
            assert_eq!(in_template(text), (text.to_string(), false), "{text}");
        }
    }

    #[test]
    fn reports_what_may_be_the_file() {
        for text in [
            "<img src=\"{{ .Params.folder }}/images/a.png\">",
            "image: a.png",
            "folder + \"/images/a.png\"",
            "\"https://me.dev/images/a.png\"",
            "\"../images/a.png\"",
        ] {
            assert_eq!(in_template(text), (text.to_string(), true), "{text}");
        }
        // The same address, for `static` and for `assets`.
        let both = |text: &str| {
            let others = ["assets/images/a.png"];
            rewritten(
                &hugo(),
                MOVED,
                &others,
                "layouts/x.html",
                Syntax::Code,
                text,
            )
        };
        let get = "{{ resources.Get \"images/a.png\" }}";
        assert_eq!(both(get), (get.to_string(), true));
    }

    #[test]
    fn stylesheets_refer_from_where_they_are_served() {
        let in_css = |document: &str, text: &str| {
            rewritten(&hugo(), MOVED, &[], document, Syntax::Code, text).0
        };
        let moved = "url(../images/b.png)";
        assert_eq!(in_css("static/css/x.css", "url(../images/a.png)"), moved);
        assert_eq!(in_css("assets/css/x.css", "url(../images/a.png)"), moved);
    }

    #[test]
    fn names_with_spaces_and_accents() {
        let moved = ("static/new trip/é &.png", "static/b (1).png");
        let config = hugo();
        let rewrite =
            |syntax, text: &str| rewritten(&config, moved, &[], "content/a.md", syntax, text).0;
        for (before, after) in [
            (
                "<img src=\"/new trip/é &.png\">",
                "<img src=\"/b (1).png\">",
            ),
            ("![](/new%20trip/%C3%A9%20%26.png)", "![](/b%20%281%29.png)"),
            ("![](/new%20trip/%C3%A9%20&.png)", "![](/b%20%281%29.png)"),
            (
                "<img src=\"/new trip/é &amp;.png\">",
                "<img src=\"/b (1).png\">",
            ),
            ("![](</new trip/é &.png>)", "![](</b%20%281%29.png>)"),
        ] {
            assert_eq!(rewrite(Syntax::Markdown, before), after);
        }
        let plain = rewritten(
            &config,
            ("static/a.png", "static/b c.png"),
            &[],
            "content/a.md",
            Syntax::Markdown,
            "![](/a.png)",
        );
        assert_eq!(plain.0, "![](/b%20c.png)");
    }

    #[test]
    fn names_of_files_are_never_escaped() {
        let moved = ("src/assets/a.png", "src/assets/b & ü.png");
        let config = SiteConfig::default();
        let rewrite = |moved, text: &str| {
            let document = "src/pages/x.astro";
            rewritten(&config, moved, &[], document, Syntax::Code, text)
        };
        assert_eq!(
            rewrite(moved, "import a from '../assets/a.png';").0,
            "import a from '../assets/b & ü.png';"
        );
        assert_eq!(
            rewrite(moved, "<img src='../assets/a.png'>").0,
            "<img src='../assets/b%20%26%20%C3%BC.png'>"
        );
        let quoted = ("src/assets/a.png", "src/assets/it's.png");
        let import = "import a from '../assets/a.png';";
        assert_eq!(rewrite(quoted, import), (import.to_string(), true));
    }

    #[test]
    fn prose_and_examples_stay_as_they_are() {
        let text = "See /images/a.png and `/images/a.png`.\n\n```\n<img src=\"/images/a.png\">\n```\n\n[x]: /images/a.png\n{{< figure images/a.png >}}\n{{< figure\n  src=\"images/a.png\"\n  title=\"images/a.png\" >}}\n";
        let (text, unsure) = rewritten(&hugo(), MOVED, &[], "content/a.md", Syntax::Markdown, text);
        assert_eq!(
            text,
            "See /images/a.png and `/images/a.png`.\n\n```\n<img src=\"/images/a.png\">\n```\n\n[x]: /images/b.png\n{{< figure images/b.png >}}\n{{< figure\n  src=\"images/b.png\"\n  title=\"images/a.png\" >}}\n"
        );
        assert!(!unsure);
    }

    #[test]
    fn a_file_beside_the_document_comes_first() {
        let config = hugo();
        let moved = ("static/a.png", "static/b.png");
        let others = ["content/post/a.png"];
        let document = "content/post/index.md";
        let (text, unsure) = rewritten(
            &config,
            moved,
            &others,
            document,
            Syntax::Markdown,
            "![](a.png) ![](/a.png)",
        );
        assert_eq!((text.as_str(), unsure), ("![](a.png) ![](/b.png)", false));
    }
}
