//! The collections of Eleventy and Jekyll sites, which have no schemas: they
//! come from the sites' folders, data files, configs and entries.

mod project_support;

use chrono::DateTime;
use posto_core::frontmatter::FrontmatterFormat;
use posto_core::project::adapter::DerivedConfig;
use posto_core::project::content_source::{ContentSource, NewEntry};
use posto_core::project::detect::ProjectType;
use posto_core::project::registry::project_adapter;
use posto_core::schema::inherited::for_file;
use posto_core::schema::matching::{
    match_collection_for_dir, match_entry, new_entry_folder, takes_entries,
};
use posto_core::{Collection, Field, SiteConfig};
use project_support::MemoryIo;
use serde_json::{json, Value};

type Files<'a> = &'a [(&'a str, &'a str)];

struct Site {
    io: MemoryIo,
    source: &'static dyn ContentSource,
    derived: DerivedConfig,
}

impl Site {
    fn new(kind: ProjectType, files: Files) -> Self {
        let paths: Vec<_> = files
            .iter()
            .map(|(path, text)| (format!("/site/{path}"), *text))
            .collect();
        let io = MemoryIo::new(paths.iter().map(|(path, text)| (path.as_str(), *text)));
        let source = project_adapter(kind).content().expect("a source");
        let derived = source.load_derived_config("/site", &io).unwrap();
        Self {
            io,
            source,
            derived: derived.expect("collections"),
        }
    }

    fn config(&self) -> &SiteConfig {
        &self.derived.config
    }

    /// `name: folder`, or the file for one that's a file.
    fn collections(&self) -> Vec<String> {
        let content = self.config().content.iter();
        content
            .map(|entry| format!("{}: {}", entry.name, entry.path))
            .collect()
    }

    fn get(&self, name: &str) -> &Collection {
        let mut content = self.config().content.iter();
        content.find(|entry| entry.name == name).expect(name)
    }

    fn owner(&self, path: &str) -> Option<&str> {
        let entry = match_entry(self.config(), "/site", &format!("/site/{path}"))?;
        Some(&entry.name)
    }

    fn folder_owner(&self, path: &str) -> Option<&str> {
        let dir = format!("/site/{path}");
        let entry = match_collection_for_dir(self.config(), "/site", dir.trim_end_matches('/'))?;
        Some(&entry.name)
    }

    /// What a file's fields have from elsewhere.
    fn inherited(&self, path: &str) -> Vec<String> {
        let path = format!("/site/{path}");
        let entry = match_entry(self.config(), "/site", &path).expect("a collection");
        let fields = for_file(entry, "/site", &path).fields.into_iter();
        fields
            .filter_map(|field| {
                let found = field.options.inherited?;
                let value = found.value.map_or("?".into(), |value| value.to_string());
                let joined = if found.joined { "+" } else { "" };
                Some(format!("{}{joined}={value} {}", field.name, found.source))
            })
            .collect()
    }

    fn new_entry(&self, path: &str, values: Value) -> String {
        let entry = NewEntry {
            root: "/site",
            config: self.config(),
            collection: match_entry(self.config(), "/site", &format!("/site/{path}")),
            path,
            values: values.as_object().expect("values"),
            format: FrontmatterFormat::Yaml,
            now: DateTime::parse_from_rfc3339("2026-03-04T05:06:07+00:00").unwrap(),
        };
        let started = self.source.starting_content(&entry, &self.io).unwrap();
        started.expect("content").content
    }
}

fn shown(fields: &[Field]) -> Vec<String> {
    let one = |field: &Field| {
        let list = if field.is_list() { "[]" } else { "" };
        format!("{}:{}{list}", field.name, field.kind)
    };
    fields.iter().map(one).collect()
}

fn field<'a>(collection: &'a Collection, name: &str) -> &'a Field {
    let mut fields = collection.fields.iter();
    fields.find(|field| field.name == name).expect(name)
}

fn suggestions(collection: &Collection, name: &str) -> Vec<String> {
    let field = field(collection, name);
    field.options.suggestions.clone().unwrap_or_default()
}

/// Nothing here comes from a schema, so nothing may act like a rule.
fn assert_no_rules(config: &SiteConfig) {
    fn check(fields: &[Field]) {
        for field in fields {
            assert_eq!(field.required, None, "{}", field.name);
            assert_eq!(field.default, None, "{}", field.name);
            assert_eq!(field.pattern, None, "{}", field.name);
            assert_ne!(field.kind, "select", "{}", field.name);
            check(field.fields.as_deref().unwrap_or_default());
        }
    }
    config.content.iter().for_each(|entry| check(&entry.fields));
}

const JEKYLL: Files = &[
    (
        "_config.yml",
        "title: Mine\ncollections:\n  recipes:\n    output: true\n  empty: {}\n\
         defaults:\n  - scope: {path: ''}\n    values: {layout: default}\n  \
         - scope: {path: '', type: posts}\n    values: {layout: post, comments: true, note: hi}\n  \
         - scope: {path: _posts/old}\n    values: {comments: false}\n\
         include: [_pages]\nexclude: [tools, secret.md]\n",
    ),
    ("Gemfile", "gem 'jekyll'"),
    ("_layouts/post.html", ""),
    ("_layouts/default.html", ""),
    (
        "_posts/2024-01-05-one.markdown",
        "---\ntitle: One\ntags: [a, b]\n---\n",
    ),
    (
        "_posts/2024-01-06-two.markdown",
        "---\ntitle: Two\ntags: [a]\ncategories: News\n---\n",
    ),
    (
        "_posts/old/2020-01-06-old.markdown",
        "---\ntitle: Old\n---\n",
    ),
    ("_drafts/idea.md", "---\ntitle: Idea\n---\n"),
    ("_recipes/soup.md", "---\ntitle: Soup\nserves: 4\n---\n"),
    (
        "_pages/contact.md",
        "---\ntitle: Contact\npermalink: /contact/\n---\n",
    ),
    ("index.html", "---\nlayout: default\n---\n"),
    ("about.md", "---\ntitle: About\n---\n"),
    ("docs/setup.md", "---\ntitle: Setup\n---\n"),
    ("docs/_notes/x.md", "---\ntitle: X\n---\n"),
    ("static/raw.html", "<p>Copied"),
    ("README.md", "# For developers"),
    ("tools/a.md", "---\ntitle: Tool\n---\n"),
    ("secret.md", "---\ntitle: Secret\n---\n"),
    (
        "_data/authors.yml",
        "ada:\n  name: Ada\nbob:\n  name: Bob\n",
    ),
    ("_data/nav.yml", "- title: Home\n  url: /\n"),
];

#[test]
fn jekyll_collections_are_its_folders() {
    let site = Site::new(ProjectType::Jekyll, JEKYLL);
    assert_eq!(
        site.collections(),
        [
            "posts: _posts",
            "drafts: _drafts",
            "recipes: _recipes",
            "empty: _empty",
            "pages: ",
            "authors: _data/authors.yml",
            "nav: _data/nav.yml",
            "settings: _config.yml",
        ]
    );
    for (path, expected) in [
        ("_posts/2024-01-05-one.markdown", Some("posts")),
        ("_posts/old/2020-01-06-old.markdown", Some("posts")),
        ("_drafts/idea.md", Some("drafts")),
        ("_recipes/soup.md", Some("recipes")),
        ("_pages/contact.md", Some("pages")),
        ("index.html", Some("pages")),
        ("docs/setup.md", Some("pages")),
        ("docs/_notes/x.md", None),
        ("_layouts/post.html", None),
        ("static/raw.html", None),
        ("README.md", None),
        ("tools/a.md", None),
        ("secret.md", None),
        ("_config.yml", Some("settings")),
    ] {
        assert_eq!(site.owner(path), expected, "{path}");
    }
    assert_eq!(site.folder_owner(""), Some("pages"));
    assert_eq!(site.folder_owner("_posts"), Some("posts"));
    assert_no_rules(site.config());
    assert_eq!(site.derived.diagnostics, []);
}

#[test]
fn jekyll_fields_come_from_entries_and_defaults() {
    let site = Site::new(ProjectType::Jekyll, JEKYLL);
    let posts = site.get("posts");
    assert_eq!(
        shown(&posts.fields),
        [
            "title:string",
            "date:date",
            "categories:string[]",
            "tags:string[]",
            "layout:string",
            "comments:boolean",
        ]
    );
    assert_eq!(suggestions(posts, "tags"), ["a", "b"]);
    assert_eq!(suggestions(posts, "layout"), ["default", "post"]);
    assert_eq!(shown(&site.get("recipes").fields)[1], "serves:number");
    // The most specific wins, by its path and then by its type.
    assert_eq!(
        site.inherited("_posts/2024-01-05-one.markdown"),
        [r#"layout="post" _config.yml"#, "comments=true _config.yml"]
    );
    assert_eq!(
        site.inherited("_posts/old/2020-01-06-old.markdown"),
        [r#"layout="post" _config.yml"#, "comments=false _config.yml"]
    );
    // Drafts are posts to Jekyll.
    assert!(site
        .inherited("_drafts/idea.md")
        .contains(&r#"layout="post" _config.yml"#.into()));
    assert_eq!(
        site.inherited("about.md"),
        [r#"layout="default" _config.yml"#]
    );
}

/// Compared with what Jekyll 4.4 makes of the same files.
#[test]
fn jekyll_scopes_are_what_a_path_starts_with() {
    let page = "---\ntitle: A\n---\n";
    let files: Files = &[
        (
            "_config.yml",
            "markdown_ext: 'md, txt'\ndefaults:\n  \
             - scope: {path: pro}\n    values: {permalink: '/work/:basename/'}\n  \
             - scope: {path: docs/}\n    values: {layout: docs}\n  \
             - scope: {path: _posts/old, type: posts}\n    values: {layout: old}\n",
        ),
        ("Gemfile", ""),
        ("projects.md", page),
        ("docs/x.md", page),
        ("docsy.md", page),
        ("plain.txt", page),
        ("_posts/older/2024-01-02-a.md", page),
    ];
    let site = Site::new(ProjectType::Jekyll, files);
    assert_eq!(
        site.inherited("projects.md"),
        [r#"permalink="/work/:basename/" _config.yml"#]
    );
    let docs = [r#"layout="docs" _config.yml"#];
    assert_eq!(site.inherited("docs/x.md"), docs);
    assert_eq!(site.inherited("docsy.md"), Vec::<String>::new());
    let old = [r#"layout="old" _config.yml"#];
    assert_eq!(site.inherited("_posts/older/2024-01-02-a.md"), old);
    assert_eq!(site.owner("plain.txt"), Some("pages"));
}

#[test]
fn new_jekyll_posts_are_named_by_date() {
    let site = Site::new(ProjectType::Jekyll, JEKYLL);
    let name = |collection: &str| site.get(collection).filename_fallback.clone().unwrap();
    assert_eq!(name("posts"), "{year}-{month}-{day}-{primary}.markdown");
    assert_eq!(name("drafts"), "{primary}.md");
    assert_eq!(name("recipes"), "{primary}.md");
    let renamed = |collection: &str, from: &str, to: &str| {
        site.source.entry_name(&format!("{collection}/{from}"), to)
    };
    assert_eq!(
        renamed("travel/_posts", "2024-01-05-one.md", "new.md"),
        "2024-01-05-new.md"
    );
    let moved = renamed("travel/_posts", "2024-01-05-one.md", "2024-02-01-new.md");
    assert_eq!(moved, "2024-02-01-new.md");
    assert_eq!(renamed("_recipes", "2024-01-05-one.md", "new.md"), "new.md");
    // The layout is a default already.
    assert_eq!(
        site.new_entry("_posts/2026-03-04-new.markdown", json!({ "title": "New" })),
        "---\ntitle: \"New\"\n---\n"
    );
}

#[test]
fn new_entries_have_the_layout_of_the_others() {
    let plain: Files = &[
        ("_config.yml", "title: Mine\n"),
        ("Gemfile", ""),
        ("_layouts/post.html", ""),
        (
            "_posts/2024-01-05-one.md",
            "---\nlayout: article\ntitle: One\ndescription: First\n---\n",
        ),
        ("_drafts/idea.md", "---\ntitle: Idea\n---\n"),
    ];
    let site = Site::new(ProjectType::Jekyll, plain);
    let values = json!({ "title": "New" });
    assert_eq!(
        site.new_entry("_posts/2026-03-04-new.md", values.clone()),
        "---\ntitle: \"New\"\nlayout: \"article\"\ndescription: \"\"\n---\n"
    );
    // Those of a home page aren't for others, and defaults needn't be repeated.
    let config = "defaults:\n  - scope: {path: ''}\n    values: {layout: page}\n";
    let files: Files = &[
        ("_config.yml", config),
        ("Gemfile", ""),
        ("index.html", "---\nlayout: home\n---\n"),
        ("about.md", "---\nlayout: page\n---\n"),
    ];
    let pages = Site::new(ProjectType::Jekyll, files);
    let started = pages.new_entry("new.md", values.clone());
    assert_eq!(started, "---\ntitle: \"New\"\n---\n");
    // Without others to go by.
    let started = site.new_entry("_drafts/new.md", values);
    assert_eq!(started, "---\ntitle: \"New\"\nlayout: \"post\"\n---\n");
}

#[test]
fn posts_can_be_in_folders_for_their_category() {
    let files: Files = &[
        ("_config.yml", "collections_dir: content\n"),
        ("Gemfile", ""),
        ("content/_posts/2024-01-05-one.md", "---\ntitle: One\n---\n"),
        (
            "content/travel/_posts/2024-01-06-two.md",
            "---\ntitle: Two\n---\n",
        ),
        (
            "content/travel/_posts/undated.md",
            "---\ntitle: Lost\n---\n",
        ),
        (
            "_posts/2024-01-05-outside.md",
            "---\ntitle: Not read\n---\n",
        ),
    ];
    let site = Site::new(ProjectType::Jekyll, files);
    let posts = site.get("posts");
    assert_eq!(posts.path, "content");
    assert_eq!(new_entry_folder(posts).as_deref(), Some("content/_posts"));
    assert_eq!(
        site.owner("content/travel/_posts/2024-01-06-two.md"),
        Some("posts")
    );
    assert_eq!(site.owner("_posts/2024-01-05-outside.md"), None);
    assert_eq!(
        site.inherited("content/travel/_posts/2024-01-06-two.md"),
        [r#"categories+=["travel"] content/travel/_posts"#]
    );
    assert_eq!(site.inherited("content/_posts/2024-01-05-one.md"), [""; 0]);
    let [diagnostic] = site.derived.diagnostics.as_slice() else {
        panic!("{:?}", site.derived.diagnostics);
    };
    assert_eq!(diagnostic.code, "undated-post");
    assert!(diagnostic
        .message
        .starts_with("content/travel/_posts/undated.md has no date"));
}

/// GitHub builds a site without a Gemfile, and makes pages of any Markdown.
#[test]
fn github_makes_pages_of_files_without_front_matter() {
    let files: Files = &[
        ("_config.yml", "theme: jekyll-theme-minimal\n"),
        ("README.md", "# Home"),
        ("guide.md", "# Guide"),
        ("LICENSE.md", "MIT"),
        ("raw.html", "<p>"),
    ];
    let site = Site::new(ProjectType::Jekyll, files);
    assert_eq!(site.owner("guide.md"), Some("pages"));
    let with_gems = [files, &[("Gemfile", "gem 'jekyll'\n")]].concat();
    let site = Site::new(ProjectType::Jekyll, &with_gems);
    assert_eq!(
        site.collections(),
        ["posts: _posts", "settings: _config.yml"]
    );
    // The first post is named like any other.
    let first = site.get("posts");
    assert_eq!(
        first.filename_fallback.as_deref(),
        Some("{year}-{month}-{day}-{primary}.md")
    );
    assert_eq!(new_entry_folder(first).as_deref(), Some("_posts"));
}

#[test]
fn authors_are_references_only_where_that_is_sure() {
    let with = |config: &str, post: &str| {
        let files: Files = &[
            ("_config.yml", config),
            ("Gemfile", ""),
            ("_posts/2024-01-05-one.md", post),
            (
                "_data/authors.yml",
                "ada:\n  name: Ada\nbob:\n  name: Bob\n",
            ),
        ];
        let site = Site::new(ProjectType::Jekyll, files);
        let mut fields = site.get("posts").fields.iter();
        let author = fields.find(|field| field.name == "author");
        author.map(|field| (field.kind.clone(), field.options.collection.clone()))
    };
    let reference = Some(("reference".to_string(), Some("authors".to_string())));
    assert_eq!(with("title: a\n", "---\nauthor: ada\n---\n"), reference);
    // A name isn't a key.
    let text = Some(("string".to_string(), None));
    assert_eq!(with("title: a\n", "---\nauthor: Ada\n---\n"), text);
    assert_eq!(with("title: a\n", "---\ntitle: One\n---\n"), None);
    let theme = "remote_theme: mmistakes/minimal-mistakes\n";
    assert_eq!(with(theme, "---\ntitle: One\n---\n"), reference);
}

const ELEVENTY: Files = &[
    (
        "eleventy.config.js",
        "import nav from '@11ty/eleventy-navigation';\n\
         const recent = (api) => api.getFilteredByGlob('./src/content/recent/*.md').reverse();\n\
         export default function (config) {\n\
           config.addPlugin(nav);\n\
           config.addLayoutAlias('post', 'layouts/post.njk');\n\
           config.addGlobalData('layout', 'base.njk');\n\
           config.addGlobalData('build', 'x');\n\
           config.addCollection('latest', recent);\n\
           config.addCollection('talks', (api) => api.getFilteredByTag('talk'));\n\
           config.ignores.add('src/ignored/**');\n\
           return { dir: { input: 'src', includes: '../theme', data: 'data' } };\n\
         }",
    ),
    ("theme/layouts/base.njk", ""),
    ("theme/layouts/post.njk", ""),
    ("theme/nav.njk", ""),
    ("src/src.json", r#"{ "draft": false }"#),
    ("src/index.njk", "---\neleventyNavigation:\n  key: Home\n---\n"),
    ("src/feed.njk", "---\nlayout: false\npermalink: /feed.xml\neleventyExcludeFromCollections: true\n---\n"),
    ("src/talk-one.md", "---\ntitle: One\ntags: [talk]\n---\n"),
    ("src/talk-two.md", "---\ntitle: Two\ntags: talk\n---\n"),
    (
        "src/content/blog/blog.11tydata.js",
        "const tags = ['post'];\nexport default { layout: 'post', tags, permalink: (data) => data.x,\n  \
         eleventyComputed: { x: 1 }, feedTitle: 'Blog' };",
    ),
    ("src/content/blog/blog.json", r#"{ "layout": "old", "draft": true }"#),
    ("src/content/blog/first.md", "---\ntitle: First\ntags: [css]\nauthor: ada\n---\n"),
    ("src/content/blog/2024/2024.json", r#"{ "tags": ["year"] }"#),
    ("src/content/blog/2024/second.md", "---\ntitle: Second\n---\n"),
    ("src/content/blog/2024/second.11tydata.json", r#"{ "layout": "own" }"#),
    ("src/content/recent/note.md", "---\ntitle: Note\n---\n"),
    ("src/trips/rome/index.md", "---\ntitle: Rome\ntags: [trip, far]\ndate: 2024-01-01\n---\n"),
    ("src/trips/oslo/index.md", "---\ntitle: Oslo\ntags: [trip]\ndate: 2024-01-02\n---\n"),
    ("src/ignored/a.md", "---\ntitle: No\n---\n"),
    ("src/_drafts/a.md", "---\ntitle: Idea\n---\n"),
    ("src/data/authors.json", r#"{ "ada": { "name": "Ada" }, "bob": { "name": "Bob" } }"#),
    ("README.md", "# Outside"),
];

#[test]
fn eleventy_collections_are_folders_named_by_what_they_are_called_in_the_config() {
    let site = Site::new(ProjectType::Eleventy, ELEVENTY);
    assert_eq!(
        site.collections(),
        [
            "_drafts: src/_drafts",
            "post: src/content/blog",
            "latest: src/content/recent",
            "trips: src/trips",
            "talks: src",
            "pages: src",
            "authors: src/data/authors.json",
        ]
    );
    for (path, expected) in [
        ("src/content/blog/2024/second.md", Some("post")),
        ("src/content/recent/note.md", Some("latest")),
        ("src/talk-two.md", Some("talks")),
        ("src/index.njk", Some("pages")),
        ("theme/nav.njk", None),
        ("src/ignored/a.md", None),
        ("README.md", None),
    ] {
        assert_eq!(site.owner(path), expected, "{path}");
    }
    assert_eq!(site.folder_owner("src/content/blog"), Some("post"));
    assert!(!takes_entries(site.get("talks")));
    assert_no_rules(site.config());
}

/// Compared with what Eleventy 3.1 makes of the same files.
#[test]
fn eleventy_only_leaves_out_what_the_site_ignores() {
    let left_out = |config: &str, git: &str, own: &str| {
        let config = format!("export default (c) => {{ {config} }};");
        let page = "---\ntitle: A\n---\n";
        let mut files = vec![
            ("eleventy.config.js", config.as_str()),
            (".gitignore", git),
            (".eleventyignore", own),
        ];
        let pages = [
            "_wip/a.md",
            "drafts/a.md",
            "journal/a.md",
            "posts/a.md",
            "posts/drafts/a.md",
            "posts/tmp/a.md",
            "tmp/a.md",
        ];
        files.extend(pages.map(|path| (path, page)));
        let site = Site::new(ProjectType::Eleventy, &files);
        let left_out = pages.into_iter().filter(|path| site.owner(path).is_none());
        left_out.collect::<Vec<_>>().join(" ")
    };
    assert_eq!(left_out("", "", ""), "");
    let set = "const seen = new Set(); seen.add('journal'); seen.add('drafts/**');";
    assert_eq!(left_out(set, "", ""), "");
    assert_eq!(left_out("", "tmp\ndrafts/\n", ""), "drafts/a.md tmp/a.md");
    let own = left_out("c.setUseGitIgnore(false);", "tmp\n", "journal\n");
    assert_eq!(own, "journal/a.md");
    let added = "c.ignores.add('journal/**'); c.ignores.add('tmp'); c.ignores.delete('_wip');";
    assert_eq!(left_out(added, "", ""), "journal/a.md tmp/a.md");
    assert_eq!(
        left_out("c.ignores.add('**/tmp/**');", "**/drafts\nposts/a*\n", ""),
        "drafts/a.md posts/a.md posts/drafts/a.md posts/tmp/a.md tmp/a.md"
    );
}

#[test]
fn eleventy_entries_inherit_from_data_files() {
    let site = Site::new(ProjectType::Eleventy, ELEVENTY);
    let blog = "src/content/blog/blog.11tydata.js";
    let expected = |layout: &str, tags: &str| {
        [
            tags.to_string(),
            layout.to_string(),
            "draft=true src/content/blog/blog.json".to_string(),
            format!("permalink=? {blog}"),
        ]
    };
    let mut first = site.inherited("src/content/blog/first.md");
    let mut wanted = expected(
        &format!(r#"layout="post" {blog}"#),
        &format!(r#"tags+=["post"] {blog}"#),
    );
    first.sort();
    wanted.sort();
    assert_eq!(first, wanted);
    let mut second = site.inherited("src/content/blog/2024/second.md");
    let mut wanted = expected(
        r#"layout="own" src/content/blog/2024/second.11tydata.json"#,
        r#"tags+=["post","year"] src/content/blog/2024/2024.json"#,
    );
    second.sort();
    wanted.sort();
    assert_eq!(second, wanted);
    let home = site.inherited("src/index.njk");
    assert!(home.contains(&r#"layout="base.njk" eleventy.config.js"#.to_string()));
    let post = site.get("post");
    assert_eq!(field(post, "author").kind, "reference");
    // What the folder has for its own page isn't a field of its entries.
    assert!(!shown(&post.fields)
        .iter()
        .any(|field| field.starts_with("feedTitle")));
    assert_eq!(
        suggestions(post, "layout")[..3],
        ["post", "layouts/base.njk", "layouts/post.njk"]
    );
    assert!(!suggestions(post, "tags").contains(&"post".to_string()));
    assert_eq!(field(post, "permalink").kind, "string");
    assert_eq!(field(site.get("pages"), "layout").kind, "string");
    let navigation = field(site.get("pages"), "eleventyNavigation");
    let parts = shown(navigation.fields.as_deref().unwrap());
    assert_eq!(parts, ["key:string", "parent:string", "order:number"]);
}

#[test]
fn an_eleventy_config_that_cant_be_read_is_said() {
    let told = |files: Files| {
        let page = ("a.md", "---\ntitle: A\n---\n");
        let site = Site::new(ProjectType::Eleventy, &[files, &[page]].concat());
        let told = site.derived.diagnostics.iter();
        told.map(|told| told.message.clone()).collect::<Vec<_>>()
    };
    let one = |files: Files, expected: &str| {
        let told = told(files);
        assert!(told.len() == 1 && told[0].contains(expected), "{told:?}");
    };
    let quiet: [Files; 3] = [
        &[("package.json", "{}")],
        &[(
            "eleventy.config.js",
            "export default (c) => { c.addPlugin(x); }",
        )],
        &[
            (
                "eleventy.config.ts",
                "export default () => ({ dir: { input: '.' } })",
            ),
            (
                "package.json",
                r#"{"scripts":{"build":"eleventy --config=eleventy.config.ts"}}"#,
            ),
        ],
    ];
    for files in quiet {
        assert_eq!(told(files), [""; 0], "{files:?}");
    }
    one(
        &[("eleventy.config.ts", "export default () => {}")],
        "--config=eleventy.config.ts",
    );
    one(
        &[(
            "package.json",
            r#"{"scripts":{"dev":"eleventy --config=conf/gone.js"}}"#,
        )],
        "conf/gone.js, which Posto can't find",
    );
    one(
        &[("eleventy.config.js", "export default (c) => { c.")],
        "eleventy.config.js has a syntax error",
    );
    one(
        &[(
            "eleventy.config.js",
            "import { site } from 'kit';\nexport default site({ dir: { input: 'a' } });",
        )],
        "can't tell what eleventy.config.js sets",
    );
    one(
        &[("eleventy.config.js", "export default (c) => { c.setOutputDirectory(process.env.OUT); return { dir: { input: process.env.IN, includes: 'x' } }; };")],
        "input and output folders",
    );
}

#[test]
fn new_eleventy_entries_belong_with_the_others() {
    let site = Site::new(ProjectType::Eleventy, ELEVENTY);
    let trips = site.get("trips");
    assert_eq!(
        trips.filename_fallback.as_deref(),
        Some("{primary}/index.md")
    );
    // Only the tag they share, and a date because they have one.
    assert_eq!(
        site.new_entry("src/trips/new/index.md", json!({ "title": "New" })),
        "---\ntitle: \"New\"\ntags:\n  - \"trip\"\ndate: 2026-03-04\n---\n"
    );
    let post = site.new_entry("src/content/blog/new.md", json!({ "title": "New" }));
    assert!(!post.contains("layout") && !post.contains("post"), "{post}");
}

#[test]
fn an_eleventy_site_can_be_all_of_its_folder() {
    let files: Files = &[
        (
            ".eleventy.js",
            "module.exports = function (config) { config.setDataDeepMerge(false); };",
        ),
        ("index.md", "# Home"),
        ("posts/posts.json", r#"{ "tags": "posts" }"#),
        ("posts/a.md", "---\ntitle: A\ndate: 2024-01-01\n---\n"),
        ("_includes/base.njk", ""),
        ("_site/index.html", ""),
        ("README.md", "# Read"),
    ];
    let site = Site::new(ProjectType::Eleventy, files);
    assert_eq!(site.collections(), ["posts: posts", "pages: "]);
    assert_eq!(
        site.inherited("posts/a.md"),
        [r#"tags="posts" posts/posts.json"#]
    );
    assert_eq!(site.owner("index.md"), Some("pages"));
}

/// Of a site with more entries than are read for their fields, those that
/// alternate all count, and so do the newest.
#[test]
fn fields_of_large_collections_are_what_new_entries_have() {
    const COUNT: usize = 900;
    let entries: Vec<(String, String)> = (0..COUNT)
        .map(|at| {
            let more = match at % 3 {
                1 => "subtitle: S\n",
                2 => "teaser: T\n",
                _ => "",
            };
            let new = if at >= COUNT - 60 {
                "cover: a.jpg\n"
            } else {
                ""
            };
            let day = format!(
                "{}-{:02}-{:02}",
                2000 + at / 336,
                at / 28 % 12 + 1,
                at % 28 + 1
            );
            // The names say nothing of when it was.
            let path = format!("entry-{:03}.md", at * 7 % COUNT);
            (
                path,
                format!("---\ntitle: A\ndate: {day}\n{more}{new}---\n"),
            )
        })
        .collect();
    let sites = [
        (
            ProjectType::Jekyll,
            "_config.yml",
            "collections: [notes]\n",
            "_notes",
        ),
        (ProjectType::Eleventy, "eleventy.config.js", "", "notes"),
        (ProjectType::Hugo, "hugo.toml", "", "content/notes"),
    ];
    for (kind, file, config, folder) in sites {
        let entries = entries.iter();
        let entries: Vec<_> = entries
            .map(|(path, text)| (format!("{folder}/{path}"), text))
            .collect();
        let mut files = vec![(file, config)];
        files.extend(entries.iter().map(|(path, text)| (&**path, text.as_str())));
        let site = Site::new(kind, &files);
        let fields = shown(&site.get("notes").fields).join(" ");
        for name in ["subtitle:", "teaser:", "cover:"] {
            assert!(fields.contains(name), "{kind:?}: {fields}");
        }
    }
}

/// Jekyll takes text for these two as a list of words, whoever says that the
/// collection has them.
#[test]
fn jekyll_tags_can_be_words() {
    let site = Site::new(
        ProjectType::Jekyll,
        &[
            ("_config.yml", "title: A\n"),
            (
                "_posts/2024-01-01-a.md",
                "---\ntags: a b\nauthors: c d\n---\n",
            ),
        ],
    );
    let mut config = site.config().clone();
    let own = json!({ "name": "notes", "type": "collection", "path": "notes", "fields": [
        { "name": "tags", "type": "string", "list": true },
        { "name": "categories", "type": "string" }
    ] });
    config.content.push(serde_json::from_value(own).unwrap());
    site.source.settle("/site", &mut config, &site.io);
    let words = |collection: &str| -> Vec<&str> {
        let mut content = config.content.iter();
        let found = content.find(|entry| entry.name == collection).unwrap();
        let words = |field: &&Field| field.options.words == Some(true);
        let fields = found.fields.iter().filter(words);
        fields.map(|field| field.name.as_str()).collect()
    };
    assert_eq!(words("posts"), ["categories", "tags"]);
    assert_eq!(words("notes"), ["tags"]);
}

#[test]
fn an_eleventy_folders_own_data_is_no_entry() {
    let site = Site::new(
        ProjectType::Eleventy,
        &[("posts/a.md", "---\ntitle: A\n---\n")],
    );
    let mut config = site.config().clone();
    let own = json!({ "name": "people", "type": "collection", "path": "people",
                      "include": ["**/*.json"], "fields": [] });
    config.content.push(serde_json::from_value(own).unwrap());
    site.source.settle("/site", &mut config, &site.io);
    let owner = |path: &str| {
        let entry = match_entry(&config, "/site", &format!("/site/{path}"));
        entry.map(|entry| entry.name.as_str())
    };
    assert_eq!(owner("people/ada.json"), Some("people"));
    assert_eq!(owner("people/people.json"), None);
    assert_eq!(owner("people/ada.11tydata.json"), None);
}
