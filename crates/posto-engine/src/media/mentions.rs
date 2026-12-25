//! Which of the site's pages an image is on.
//!
//! A document says so in its text. Pages that list images, or have them through
//! a component, only show it once they're rendered.

use posto_core::frontmatter::{can_have_frontmatter, parse_file};
use posto_core::project::adapter::{FileRoute, ProjectAdapter};
use posto_core::project::layout::SiteLayout;
use posto_core::FileGroup;
use serde_json::Value;
use std::path::{Component, Path, PathBuf};

use super::site_text::list_site;

const PAGE_EXTENSIONS: [&str; 5] = ["astro", "md", "mdx", "markdown", "html"];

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
        if self.url.as_ref().is_some_and(|url| text.contains(url)) {
            return true;
        }
        let id = self.entry_id.as_deref().filter(|id| !id.is_empty());
        if id.is_some_and(|id| has_value(document, text, id)) {
            return true;
        }
        let Some(path) = &self.path else { return false };
        let name = path.rsplit('/').next().unwrap_or(path);
        text.match_indices(name).any(|(start, _)| {
            let ends = text[start + name.len()..]
                .chars()
                .next()
                .is_none_or(|next| next.is_whitespace() || "\"'`)>?#,]".contains(next));
            let before = &text[..start];
            let from = before
                .char_indices()
                .rfind(|(_, c)| c.is_whitespace() || "\"'`(<,[".contains(*c))
                .map_or(0, |(index, c)| index + c.len_utf8());
            ends && self.is_at(document, &format!("{}{name}", &before[from..]))
        })
    }

    /// Whether `reference`, in that document, leads to its file.
    fn is_at(&self, document: &str, reference: &str) -> bool {
        let Some(path) = &self.path else { return false };
        let folder = Path::new(document).parent().unwrap_or(Path::new(""));
        if normalized(&folder.join(reference)) == Path::new(path) {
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
        if files.any(|file| file == *path) {
            return true;
        }
        let aliased = match absolute.split_once('/') {
            Some((alias, rest)) if alias.starts_with(['@', '~', '#']) => rest,
            _ => absolute,
        };
        aliased.contains('/') && path.ends_with(&format!("/{aliased}"))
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

fn normalized(path: &Path) -> PathBuf {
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

/// The pages of the documents that mention an image. One that isn't certain has
/// to be served to be real.
pub fn document_routes(
    image: &MentionedImage,
    groups: &[FileGroup],
    adapter: &dyn ProjectAdapter,
) -> Vec<FileRoute> {
    let route = |path: String| {
        let text = posto_backend::fs::read_text_file(path.clone()).ok()?;
        let mentioned = image.in_document(&path, &text);
        mentioned.then(|| adapter.route_for_file(&image.root, &path, &text))?
    };
    let site = list_site(&image.root, groups);
    let paths = site.text.into_iter().map(|text| text.path);
    paths.filter_map(route).collect()
}

/// The routes of pages that have a file of their own.
pub fn static_routes(root: &str, adapter: &dyn ProjectAdapter) -> Vec<String> {
    let mut routes = Vec::new();
    let mut folders = vec![PathBuf::from(root).join("src/pages")];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                folders.push(path);
                continue;
            }
            let extension = path.extension().and_then(|extension| extension.to_str());
            if !extension.is_some_and(|extension| PAGE_EXTENSIONS.contains(&extension)) {
                continue;
            }
            let path = path.to_string_lossy().replace('\\', "/");
            let route = adapter.route_for_file(root, &path, "");
            routes.extend(route.filter(|route| route.certain).map(|route| route.route));
        }
    }
    routes.retain(|route| route != "/404" && route != "/500");
    routes.sort();
    routes
}

#[cfg(test)]
mod tests {
    use super::*;
    use posto_core::project::detect::ProjectType;
    use posto_core::project::registry::project_adapter;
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
        // Another folder's, and another file's.
        assert!(!has("![Sea](../../media/south/fjord.png)"));
        assert!(!has("![Sea](./fjord.png)"));
        assert!(!has("see fjord.png"));
        assert!(!has("![Sea](../../media/north/fjord.png.txt)"));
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
    fn finds_the_pages_of_a_site() {
        let site = tempfile::tempdir().unwrap();
        let root = site.path().to_string_lossy().replace('\\', "/");
        let write = |name: &str, text: &str| {
            let path = site.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        for page in ["index.astro", "404.astro", "photos.astro", "feed.xml.js"] {
            write(&format!("src/pages/{page}"), "");
        }
        write("src/pages/blog/index.astro", "");
        write("src/pages/blog/[id].astro", "");
        write(
            "src/content/works/a.md",
            "---\nimages:\n  - north/fjord\n---\n",
        );
        write("src/content/works/b.md", "---\nimages: []\n---\n");
        let adapter = project_adapter(ProjectType::Astro);
        assert_eq!(static_routes(&root, adapter), ["/", "/blog", "/photos"]);

        let file = |name: &str| FileEntry {
            path: format!("{root}/src/content/works/{name}"),
            ..FileEntry::default()
        };
        let groups = [FileGroup {
            files: vec![file("a.md"), file("b.md"), file("gone.md")],
            ..FileGroup::default()
        }];
        let image = MentionedImage { root, ..image() };
        let routes = document_routes(&image, &groups, adapter);
        let routes: Vec<_> = routes.iter().map(|route| route.route.as_str()).collect();
        assert_eq!(routes, ["/works/a"]);
    }
}
