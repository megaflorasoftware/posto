//! The complete examples of the documentation, as sites on disk: what they show
//! has to work just as it's written there.

use posto_backend::fs::site_files;
use posto_backend::paths::PathExt as _;
use posto_backend::NativeIo;
use posto_core::project::detect::{detect_project, ProjectInfo};
use posto_core::project::routes::{RouteIndex, SiteFiles};
use posto_core::project::Project;
use posto_core::FileGroup;
use posto_engine::entry_files::translations;
use posto_engine::file_groups::{load_data_groups, load_physical_groups};
use posto_engine::notices::site_notices;
use posto_engine::page_links::{plan_link_updates, LinkedSite};
use posto_engine::schemas::Schemas;

/// The files that a section of the page has, by the title of each.
fn documented(section: &str) -> Vec<(String, String)> {
    let page = "../../apps/docs/src/content/docs/frameworks/describing-a-site.md";
    let page = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(page);
    let text = std::fs::read_to_string(page).expect("the page");
    let mut sections = text.split("\n## ");
    let section = sections
        .find(|text| text.starts_with(section))
        .expect("the section");
    let blocks = section.split("```json title=\"").skip(1);
    let files = blocks.map(|block| {
        let (title, rest) = block.split_once("\"\n").expect("a title");
        let (text, _) = rest.split_once("```").expect("an end");
        (title.to_string(), text.to_string())
    });
    files.collect()
}

struct Site {
    _dir: tempfile::TempDir,
    root: String,
    info: ProjectInfo,
    project: Project,
    schemas: Schemas,
    groups: Vec<FileGroup>,
}

impl Site {
    fn new(section: &str, files: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        let write = |path: &str, text: &str| {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
            std::fs::write(path, text).expect("file");
        };
        for (path, text) in documented(section) {
            write(&path, &text);
        }
        for (path, text) in files {
            write(path, text);
        }
        let root = dir.path().canonicalize().expect("root").to_text();
        let info = detect_project(&root, &NativeIo).expect("project");
        let project = Project::from(&info);
        let schemas = Schemas::load(&root, &project, &NativeIo, None);
        let mut groups = load_physical_groups(&root, &schemas.config).expect("listed");
        groups.extend(load_data_groups(&root, Some(&schemas.config)));
        Self {
            _dir: dir,
            root,
            info,
            project,
            schemas,
            groups,
        }
    }

    fn files(&self) -> SiteFiles<'_> {
        SiteFiles {
            root: &self.root,
            config: &self.schemas.config,
            groups: &self.groups,
            io: &NativeIo,
        }
    }

    /// Each entry's page, both ways.
    fn pages(&self) -> Vec<(String, String)> {
        let routes = self.project.file_routes(&self.files());
        let index = RouteIndex::new(routes.clone(), &[]);
        let pages = routes.into_iter().map(|page| {
            assert_eq!(index.file_at(&page.route), Some(page.file.as_str()));
            assert!(!page.certain && !page.shared);
            let file = page.file.replace(&format!("{}/", self.root), "");
            (file, page.route)
        });
        let mut pages: Vec<_> = pages.collect();
        pages.sort();
        pages
    }

    fn collections(&self) -> Vec<(&str, usize)> {
        let config = &self.schemas.config;
        let count = |name: &str| {
            let entries = self.groups.iter().flat_map(|group| &group.files);
            let entries = entries.filter(|file| match &file.data_entry {
                Some(entry) => entry.collection == name,
                None => {
                    let of = posto_core::schema::matching::match_entry;
                    of(config, &self.root, &file.path).is_some_and(|known| known.name == name)
                }
            });
            entries.count()
        };
        let mut found: Vec<_> = config
            .content
            .iter()
            .map(|known| (known.name.as_str(), count(&known.name)))
            .collect();
        found.sort();
        found
    }

    fn notices(&self) -> Vec<String> {
        let routes = self.project.file_routes(&self.files());
        let notices = site_notices(&self.info, &self.schemas, &routes);
        let notices = notices.into_iter();
        notices.map(|notice| notice.diagnostic.message).collect()
    }

    fn address(&self, path: &str) -> Option<String> {
        let layout = &self.schemas.config.layout;
        layout.url_of(&self.root, &format!("{}/{path}", self.root))
    }

    /// The text of a file whose links followed a renamed entry.
    fn after_rename(&self, from: &str, to: &str, file: &str) -> (Option<String>, Vec<String>) {
        let routes = self.project.file_routes(&self.files());
        let site = LinkedSite {
            root: &self.root,
            config: &self.schemas.config,
            project: &self.project,
            groups: &self.groups,
            routes: &RouteIndex::new(routes, &[]),
            io: &NativeIo,
        };
        let full = |path: &str| format!("{}/{path}", self.root);
        let renames = [(full(from), full(to))];
        let plan = plan_link_updates(&site, &renames);
        let left = plan.left_behind().to_vec();
        posto_engine::entry_files::rename_entries(&renames)
            .0
            .expect("renamed");
        plan.apply(&self.root).expect("applied");
        (std::fs::read_to_string(full(file)).ok(), left)
    }
}

fn pairs(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    let pairs = pairs.iter();
    pairs.map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

const PAGE: &str = "---\ntitle: T\n---\n";

#[test]
fn a_framework_that_nobody_knows() {
    let home =
        format!("{PAGE}[Welcome](/handbook/blog/welcome/), [in French](/fr/blog/welcome/)\n");
    let site = Site::new(
        "A framework that Posto doesn't know",
        &[
            ("Makefile", ""),
            ("assets/logo.png", ""),
            ("public/robots.txt", ""),
            ("content/en/home.md", &home),
            ("content/en/posts/01-welcome.md", PAGE),
            ("content/en/posts/02-first-week.md", PAGE),
            ("content/fr/posts/01-welcome.md", PAGE),
            (
                "data/team.yaml",
                "- id: ada\n  name: Ada\n- id: bob\n  name: Bob\n",
            ),
            ("data/offices.yaml", "- id: hq\n  city: Utrecht\n"),
            ("www/blog/welcome/index.html", "<p>Built</p>"),
        ],
    );
    assert_eq!(site.notices(), Vec::<String>::new());
    assert_eq!(
        site.collections(),
        [("home", 1), ("offices", 1), ("posts", 3), ("team", 2)]
    );
    assert_eq!(
        site.pages(),
        pairs(&[
            ("content/en/home.md", "/"),
            ("content/en/posts/01-welcome.md", "/blog/welcome/"),
            ("content/en/posts/02-first-week.md", "/blog/first-week/"),
            ("content/fr/posts/01-welcome.md", "/fr/blog/welcome/"),
            ("data/team.yaml#team:0", "/team/ada/"),
            ("data/team.yaml#team:1", "/team/bob/"),
        ])
    );

    assert_eq!(
        site.address("assets/logo.png").as_deref(),
        Some("/handbook/assets/logo.png")
    );
    assert_eq!(
        site.address("public/robots.txt").as_deref(),
        Some("/handbook/robots.txt")
    );
    let server = posto_core::project::dev_server::dev_server(&site.root, &site.project, &NativeIo);
    let server = server.expect("a server");
    assert_eq!(
        server.command(4000, 4001).as_deref(),
        Some("make serve PORT=4000")
    );
    assert_eq!(server.base_path, "/handbook");
    let address = site.project.site_address(&site.root, &NativeIo);
    assert_eq!(address.as_deref(), Some("https://example.com"));

    // What's built is in no list.
    let is_built = |path: &str| path.contains("/www/");
    let mut listed = site.groups.iter().flat_map(|group| &group.files);
    assert!(!listed.any(|file| is_built(&file.path)));
    assert!(!site_files(&site.root)
        .iter()
        .any(|file| is_built(&file.path)));

    let welcome = format!("{}/content/en/posts/01-welcome.md", site.root);
    let french = translations(&site.root, &site.schemas.config, &welcome, &site.groups);
    let french: Vec<_> = french.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(
        french,
        [format!("{}/content/fr/posts/01-welcome.md", site.root)]
    );

    let (text, left) = site.after_rename(
        "content/en/posts/01-welcome.md",
        "content/en/posts/01-hello-there.md",
        "content/en/home.md",
    );
    let expected = "[Welcome](/handbook/blog/hello-there/), [in French](/fr/blog/welcome/)\n";
    assert_eq!(text, Some(format!("{PAGE}{expected}")));
    assert_eq!(left, Vec::<String>::new());
}

#[test]
fn sveltekit_with_a_page_in_each_folder() {
    let package =
        r#"{"scripts":{"dev":"vite dev"},"devDependencies":{"@sveltejs/kit":"2","vite":"7"}}"#;
    let links = "<a href=\"/blog/first-trip\">First</a> <a href=\"/blog/first-trips\">All</a>\n";
    let site = Site::new(
        "SvelteKit with a page in each folder",
        &[
            ("package.json", package),
            ("src/routes/blog/+page.svelte", links),
            ("src/routes/blog/first-trip/+page.md", PAGE),
            ("src/routes/blog/first-trip/harbor.jpg", ""),
            ("src/routes/blog/second-trip/+page.md", PAGE),
            ("static/a.png", ""),
            ("build/index.html", "<p>Built</p>"),
        ],
    );
    assert_eq!(site.info.kind.as_str(), "sveltekit");
    assert_eq!(site.notices(), Vec::<String>::new());
    assert_eq!(site.collections(), [("blog", 2)]);
    assert_eq!(
        site.pages(),
        pairs(&[
            ("src/routes/blog/first-trip/+page.md", "/blog/first-trip"),
            ("src/routes/blog/second-trip/+page.md", "/blog/second-trip"),
        ])
    );
    assert_eq!(site.address("static/a.png").as_deref(), Some("/a.png"));
    assert!(!site_files(&site.root)
        .iter()
        .any(|file| file.path.contains("/build/")));

    let (text, left) = site.after_rename(
        "src/routes/blog/first-trip/+page.md",
        "src/routes/blog/maiden-trip/+page.md",
        "src/routes/blog/+page.svelte",
    );
    assert_eq!(text, Some(links.replace("first-trip\"", "maiden-trip\"")));
    assert_eq!(left, Vec::<String>::new());
}

#[test]
fn nextjs_with_mdx_files() {
    let package = r#"{"scripts":{"dev":"next dev"},"dependencies":{"next":"16"}}"#;
    let notes = format!("{PAGE}See [the first](/blog/hello-world#top).\n");
    let site = Site::new(
        "Next.js with MDX files",
        &[
            ("package.json", package),
            ("app/blog/[slug]/page.tsx", "export default () => null;\n"),
            ("content/posts/hello-world.mdx", PAGE),
            ("content/posts/release-notes.mdx", &notes),
            ("content/posts/drafts/later.mdx", PAGE),
            ("public/a.png", ""),
            ("out/index.html", "<p>Built</p>"),
        ],
    );
    assert_eq!(site.info.kind.as_str(), "next");
    assert_eq!(site.notices(), Vec::<String>::new());
    assert_eq!(site.collections(), [("posts", 2)]);
    assert_eq!(
        site.pages(),
        pairs(&[
            ("content/posts/hello-world.mdx", "/blog/hello-world"),
            ("content/posts/release-notes.mdx", "/blog/release-notes"),
        ])
    );
    assert_eq!(site.address("public/a.png").as_deref(), Some("/a.png"));
    assert!(!site_files(&site.root)
        .iter()
        .any(|file| file.path.contains("/out/")));

    let (text, left) = site.after_rename(
        "content/posts/hello-world.mdx",
        "content/posts/hello.mdx",
        "content/posts/release-notes.mdx",
    );
    assert_eq!(text, Some(notes.replace("hello-world", "hello")));
    assert_eq!(left, Vec::<String>::new());
}

/// A phone gets the same pages and the same notices, and what's in a folder that
/// a build writes is unknown to both.
#[test]
fn phones_have_the_same_pages() {
    use posto_engine::mobile;
    let site = Site::new(
        "Next.js with MDX files",
        &[
            (
                "package.json",
                r#"{"scripts":{"dev":"next dev"},"dependencies":{"next":"16"}}"#,
            ),
            ("content/posts/a.mdx", PAGE),
            ("content/posts/b.mdx", PAGE),
        ],
    );
    let route = |to: &str| {
        let path = format!("{}/.posto/collections/posts.json", site.root);
        let text = std::fs::read_to_string(&path).expect("settings");
        let mut doc: serde_json::Value = serde_json::from_str(&text).expect("JSON");
        doc["route"] = to.into();
        std::fs::write(path, doc.to_string()).expect("written");
        mobile::load_project(site.root.clone()).expect("loaded")
    };
    let page = |loaded: &mobile::LoadedProject| {
        let project = Project::from(&loaded.project);
        // As it comes back from JavaScript.
        let config = serde_json::to_value(&loaded.config).expect("JSON");
        let config = serde_json::from_value(config).expect("config");
        let file = format!("{}/content/posts/a.mdx", site.root);
        let page = mobile::page_of_file(site.root.clone(), project, config, file);
        page.expect("listed").map(|page| page.route)
    };
    let loaded = route("/blog/{name}");
    assert_eq!(loaded.notices, []);
    assert_eq!(page(&loaded).as_deref(), Some("/blog/a"));
    let loaded = route("/blog/{fields.title}");
    assert_eq!(page(&loaded).as_deref(), Some("/blog/T"));
    assert_eq!(loaded.notices.len(), 1);
    assert_eq!(loaded.notices[0].diagnostic.code, "shared-route");
    assert!(!loaded.notices[0].technical);
}
