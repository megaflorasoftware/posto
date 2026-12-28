//! Which of the site's pages an image is on.
//!
//! A document says so in its text. Pages that list images, or have them through
//! a component, only show it once they're rendered.

use posto_core::frontmatter::{can_have_frontmatter, parse_file};
use posto_core::media::paths::composed;
use posto_core::project::layout::SiteLayout;
use posto_core::project::routes::{FileRoute, RouteIndex};
use posto_core::FileGroup;
use serde_json::Value;
use std::path::{Component, Path, PathBuf};

use super::site_text::list_site;
use posto_backend::paths::PathExt as _;

/// An image, by everything that can refer to it.
#[derive(Clone, Debug, Default)]
pub struct MentionedImage {
    /// The site's folder.
    pub root: String,
    /// Its file, if it's one of the site's.
    pub path: Option<String>,
    /// Where the site serves its files from.
    pub layout: SiteLayout,
    /// Its entry in an image library.
    pub entry_id: Option<String>,
    /// Where it was published.
    pub url: Option<String>,
}

impl MentionedImage {
    /// Whether the document at `document` refers to it, in its fields, its text
    /// or a component's props.
    pub fn in_document(&self, document: &str, text: &str) -> bool {
        let text = &decoded(text);
        let text = &composed(text);
        if self.url.as_ref().is_some_and(|url| text.contains(url)) {
            return true;
        }
        let id = self.entry_id.as_deref().filter(|id| !id.is_empty());
        if id.is_some_and(|id| has_value(document, text, &composed(id))) {
            return true;
        }
        let Some(path) = &self.path else { return false };
        let name = &composed(path.rsplit('/').next().unwrap_or(path));
        text.match_indices(name.as_ref()).any(|(start, _)| {
            let ends = text[start + name.len()..]
                .chars()
                .next()
                .is_none_or(|next| next.is_whitespace() || "\"'`)>?#,]".contains(next));
            let before = &text[..start];
            ends && starts(before).any(|from| {
                let reference = format!("{}{name}", &before[from..]);
                self.is_at(document, &reference)
            })
        })
    }

    /// Whether `reference`, in that document, leads to its file.
    fn is_at(&self, document: &str, reference: &str) -> bool {
        let Some(path) = &self.path else { return false };
        let same = |file: &str| composed(file) == composed(path);
        let folder = Path::new(document).parent().unwrap_or(Path::new(""));
        if same(&normalized(&folder.join(reference)).to_text()) {
            return true;
        }
        if reference.starts_with('.') {
            return false;
        }
        // From the top of the site, or through an alias of a folder.
        let absolute = reference.trim_start_matches('/');
        let mut files = self
            .layout
            .files_at(&self.root, &format!("/{absolute}"))
            .into_iter();
        if files.any(|file| same(&file)) {
            return true;
        }
        let aliased = match absolute.split_once('/') {
            Some((alias, rest)) if alias.starts_with(['@', '~', '#']) => rest,
            _ => absolute,
        };
        aliased.contains('/') && composed(path).ends_with(&*composed(&format!("/{aliased}")))
    }

    /// Whether a page, as [`decoded`], shows it.
    pub fn in_page(&self, page: &str) -> bool {
        // One the site doesn't serve as it is keeps its path while it's edited,
        // or its name.
        let below_root = |path: &String| match self.layout.url_of(&self.root, path) {
            Some(url) => Some(decoded(&url)),
            None => Some(path.strip_prefix(&self.root)?.to_string()),
        };
        let file = self.path.as_ref().and_then(below_root);
        if file.is_some_and(|file| page.contains(&file)) {
            return true;
        }
        let Some(url) = &self.url else { return false };
        // Its smaller versions are named after it.
        let name = url.rfind('/').map_or(0, |slash| slash + 1);
        let stem = url[name..]
            .rfind('.')
            .map_or(url.as_str(), |dot| &url[..name + dot]);
        page.match_indices(stem)
            .any(|(start, _)| page[start + stem.len()..].starts_with(['-', '.', '_']))
    }
}

/// Where the address that a text ends in can start: the nearest place first. Folders can
/// have spaces, commas and brackets in their names, so if it isn't whole yet, it goes on
/// up to what it's in: quotes, brackets, or the value of a field.
fn starts(text: &str) -> impl Iterator<Item = usize> + '_ {
    const LONGEST: usize = 1000;
    let mut is_done = false;
    let mut is_first = true;
    let places = text.char_indices().rev().take(LONGEST);
    let places = places.take_while(|(_, c)| *c != '\n');
    let places = places.filter(|(_, c)| c.is_whitespace() || "\"'`(<,[".contains(*c));
    let places = places.map_while(move |(at, c)| {
        if is_done {
            return None;
        }
        let from = at + c.len_utf8();
        let is_whole = text[from..].starts_with(['.', '/', '@', '~', '#']);
        let is_value = c == ' ' && text[..at].ends_with([':', '-']);
        let is_next = c == ' ' && text[..at].ends_with(',');
        let opens = "\"'`(<[".contains(c) || is_value || is_next;
        is_done = is_whole || "\"`<".contains(c) || is_value;
        let counts = std::mem::take(&mut is_first) || opens || is_whole;
        Some(counts.then_some(from))
    });
    let found: Vec<usize> = places.flatten().collect();
    // Nothing before it on its line.
    let alone = found
        .is_empty()
        .then(|| text.rfind('\n').map_or(0, |at| at + 1));
    found.into_iter().chain(alone)
}

/// Whether `id` is a value in the document: in quotes, or a whole value of its
/// fields. As a mere word it could be about anything.
pub(super) fn has_value(document: &str, text: &str, id: &str) -> bool {
    let quoted = text.match_indices(id).any(|(start, _)| {
        let before = text[..start].chars().next_back();
        before.is_some_and(|c| "\"'`".contains(c))
            && text[start + id.len()..].chars().next() == before
    });
    if quoted {
        return true;
    }
    if can_have_frontmatter(document) {
        return holds(&parse_file(text).doc.to_value(), id);
    }
    text.lines().any(|line| {
        let line = line.trim();
        let item = line.strip_prefix("- ").unwrap_or(line);
        let value = item.split_once(": ").map_or(item, |(_, value)| value);
        value.trim() == id
    })
}

/// Whether `text` is one of the strings in `value`.
fn holds(value: &Value, text: &str) -> bool {
    match value {
        Value::String(string) => string == text,
        Value::Array(items) => items.iter().any(|item| holds(item, text)),
        Value::Object(map) => map.values().any(|item| holds(item, text)),
        _ => false,
    }
}

pub(crate) fn normalized(path: &Path) -> PathBuf {
    let mut whole = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => drop(whole.pop()),
            Component::CurDir => {}
            part => whole.push(part),
        }
    }
    whole
}

/// Text with the escapes in its addresses undone. Those of a resized image have
/// the address of the original in them, which escapes it twice.
pub fn decoded(text: &str) -> String {
    let unescape = |text: &str| {
        let bytes = text.as_bytes();
        let mut plain = Vec::with_capacity(bytes.len());
        let mut index = 0;
        while index < bytes.len() {
            let hex = (bytes[index] == b'%')
                .then(|| bytes.get(index + 1..index + 3))
                .flatten()
                .filter(|hex| hex.iter().all(u8::is_ascii_hexdigit))
                .and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
            plain.push(hex.unwrap_or(bytes[index]));
            index += if hex.is_some() { 3 } else { 1 };
        }
        String::from_utf8_lossy(&plain).into_owned()
    };
    unescape(&unescape(text))
}

/// Whether the file at this path mentions an image. Reads it.
fn mentions(image: &MentionedImage, path: &str) -> bool {
    let text = posto_backend::fs::read_text_file(path.to_string());
    text.is_ok_and(|text| image.in_document(path, &text))
}

/// The site's documents that mention an image, each once.
pub fn documents_with(image: &MentionedImage, groups: &[FileGroup]) -> Vec<String> {
    let files = groups.iter().flat_map(|group| &group.files);
    let mut paths: Vec<_> = files.map(|file| file.path.clone()).collect();
    // One data file has many entries.
    let mut seen = std::collections::HashSet::new();
    paths.retain(|path| seen.insert(path.clone()));
    paths.retain(|path| mentions(image, path));
    paths
}

/// The pages of the documents that mention an image. One that isn't certain has
/// to be served to be real.
pub fn document_routes(
    image: &MentionedImage,
    groups: &[FileGroup],
    routes: &RouteIndex,
) -> Vec<FileRoute> {
    let pages = |path: String| {
        let pages = routes.routes_of(&path);
        match !pages.is_empty() && mentions(image, &path) {
            true => pages,
            false => Vec::new(),
        }
    };
    let site = list_site(&image.root, groups);
    let paths = site.text.into_iter().map(|text| text.path);
    paths.flat_map(pages).collect()
}

/// Pages that are worth rendering to look for an image in them.
pub fn pages_to_search(routes: &RouteIndex) -> Vec<String> {
    // Listings are near the top of a site. Every page of a large one would
    // take minutes, and as much memory as they are long.
    const MOST: usize = 300;
    let mut routes = routes.certain_routes();
    routes.truncate(MOST);
    routes
}

#[cfg(test)]
mod tests {
    use super::*;
    use posto_core::FileEntry;

    fn image() -> MentionedImage {
        MentionedImage {
            root: "/site".into(),
            path: Some("/site/src/media/north/fjord.png".into()),
            entry_id: Some("north/fjord".into()),
            ..MentionedImage::default()
        }
    }

    #[test]
    fn finds_paths_in_documents() {
        let has = |text| image().in_document("/site/src/content/posts/a.md", text);
        assert!(has("![Sea](../../media/north/fjord.png)"));
        assert!(has("![Sea](../../media/north/fjord.png \"Title\")"));
        assert!(has("import sea from '@/media/north/fjord.png';"));
        assert!(has("cover: /src/media/north/fjord.png"));
        let accents = MentionedImage {
            path: Some("/site/src/cafe\u{301}.png".into()),
            ..image()
        };
        assert!(accents.in_document("/site/src/a.md", "![](./caf\u{e9}.png)"));
        // Another folder's, and another file's.
        assert!(!has("![Sea](../../media/south/fjord.png)"));
        assert!(!has("![Sea](./fjord.png)"));
        assert!(!has("see fjord.png"));
        assert!(!has("![Sea](../../media/north/fjord.png.txt)"));
    }

    #[test]
    fn folders_can_have_any_name() {
        let in_folder = |folder: &str, text: &str| {
            let image = MentionedImage {
                root: "/site".into(),
                path: Some(format!("/site/public/{folder}/cat.png")),
                ..MentionedImage::default()
            };
            image.in_document("/site/src/posts/trip/index.md", text)
        };
        assert!(in_folder("a b", "![](/a%20b/cat.png)"));
        assert!(in_folder("a b", "![](</a b/cat.png>)"));
        assert!(in_folder("a b", "cover: /a b/cat.png"));
        assert!(in_folder("a,b", "![](/a,b/cat.png)"));
        assert!(in_folder("a b", "gallery: [a b/cat.png, c.png]"));
        assert!(in_folder("a b", "gallery: [c.png, a b/cat.png]"));
        assert!(in_folder("a (b)", "<img src=\"/a (b)/cat.png\">"));
        // What's before an address isn't a folder that ".." leaves.
        let beside = MentionedImage {
            path: Some("/site/src/posts/trip/images/cat.png".into()),
            root: "/site".into(),
            ..MentionedImage::default()
        };
        let document = "/site/src/posts/trip/index.md";
        for text in [
            "![a](../../images/cat.png)",
            "<img src=\"../../images/cat.png\">",
            "cover: ../../images/cat.png",
        ] {
            assert!(!beside.in_document(document, text), "{text}");
        }
        assert!(!in_folder("photos", "# See old/photos/cat.png"));
    }

    #[test]
    fn finds_public_files_by_their_address() {
        let image = MentionedImage {
            root: "/site".into(),
            path: Some("/site/public/new photo.png".into()),
            ..MentionedImage::default()
        };
        let has = |text| image.in_document("/site/src/posts/a.md", text);
        assert!(has("![](/new%20photo.png)"));
        assert!(has("<img src=\"/new photo.png\">"));
        assert!(!has("![](/old/new%20photo.png)"));
        assert!(image.in_page(&decoded("<img src=\"/new%20photo.png\">")));
    }

    #[test]
    fn finds_entries_only_as_values() {
        let image = MentionedImage {
            entry_id: Some("bridge".into()),
            ..image()
        };
        let has = |text| image.in_document("/site/src/content/posts/a.mdx", text);
        assert!(has("---\nimages:\n  - bridge\n---\n"));
        assert!(has("---\ncover: bridge\n---\n"));
        assert!(has("<MediaImage id=\"bridge\" />"));
        assert!(!has("---\ntitle: The bridge\n---\n\nbridge\n"));
        assert!(has("+++\ncover = 'bridge' # c\n+++\n"));
        assert!(has("---\ncover: bridge # c\n---\n"));
        assert!(!has("+++\ntitle = 'The bridge'\n+++\nbridge\n"));
        assert!(!has("<MediaImage id=\"bridges\" />"));
    }

    #[test]
    fn finds_images_on_rendered_pages() {
        let local = "<img src=\"/_image?href=%2F%40fs%2Fsite%2Fsrc%2Fmedia%2Fnorth%2Ffjord.png%3ForigWidth%3D3&w=2\">";
        assert!(image().in_page(&decoded(local)));
        assert!(!image().in_page("<img src=\"/src/media/south/fjord.png\">"));
        let published = MentionedImage {
            root: "/site".into(),
            url: Some("https://x.dev/media/a-67b.jpg".into()),
            ..MentionedImage::default()
        };
        assert!(published.in_page("<img src=\"https://x.dev/media/a-67b.jpg\">"));
        assert!(published.in_page("srcset=\"https://x.dev/media/a-67b-480w.webp 480w\""));
        assert!(!published.in_page("<img src=\"https://x.dev/media/a-67bc.jpg\">"));
    }

    #[test]
    fn finds_the_pages_of_documents() {
        let site = tempfile::tempdir().unwrap();
        let root = site.path().to_string_lossy().replace('\\', "/");
        for (name, text) in [
            ("a.md", "---\nimages:\n  - north/fjord\n---\n"),
            ("b.md", "---\nimages: []\n---\n"),
        ] {
            std::fs::write(site.path().join(name), text).unwrap();
        }
        let files = ["a.md", "b.md", "gone.md"].map(|name| format!("{root}/{name}"));
        let pages = files
            .iter()
            .enumerate()
            .map(|(index, file)| FileRoute::new(file, &format!("/works/{index}"), false));
        let index = RouteIndex::new(pages.collect(), &[]);
        let groups = [FileGroup {
            files: files
                .iter()
                .map(|path| FileEntry {
                    path: path.clone(),
                    ..FileEntry::default()
                })
                .collect(),
            ..FileGroup::default()
        }];
        let image = MentionedImage { root, ..image() };
        let routes = document_routes(&image, &groups, &index);
        let routes: Vec<_> = routes.iter().map(|route| route.route.as_str()).collect();
        assert_eq!(routes, ["/works/0"]);
    }

    #[test]
    fn finds_the_documents_with_an_image() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_text();
        let write = |name: &str, text: &str| {
            std::fs::write(dir.path().join(name), text).unwrap();
            FileEntry {
                path: format!("{root}/{name}"),
                ..FileEntry::default()
            }
        };
        let files = vec![
            write("a.md", "![A cat](https://cdn.example.com/cat.png)"),
            write("b.md", "No cat"),
        ];
        let group = FileGroup {
            files: [files.clone(), files].concat(),
            ..FileGroup::default()
        };
        let image = MentionedImage {
            root: root.clone(),
            url: Some("https://cdn.example.com/cat.png".into()),
            ..MentionedImage::default()
        };
        assert_eq!(documents_with(&image, &[group]), [format!("{root}/a.md")]);
    }
}
