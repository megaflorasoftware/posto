//! What a collection's files are, on disk: in the sidebar, in forms and for
//! the references that point at them.

use posto_backend::paths::PathExt as _;
use posto_backend::NativeIo;
use posto_core::project::detect::ProjectType;
use posto_core::project::entry_ids::PATH_ENTRY_IDS;
use posto_core::project::registry::project_adapter;
use posto_core::schema::matching::match_entry;
use posto_core::{FileGroup, SiteConfig};
use posto_engine::file_actions::{
    create_new_file, rename_open_filename, CreatedFile, FilenameRename,
};
use posto_engine::file_groups::{load_data_groups, load_physical_groups};
use posto_engine::form::{Control, Form, FormContext};
use posto_engine::new_file::rename_target_for_content;
use posto_engine::reference_entry::create_reference_entry;
use posto_engine::schemas::Schemas;
use posto_engine::sidebar_tree::{sidebar_display_tree, visible_rows, OpenFolders};
use serde_json::{json, Value};
use std::sync::Arc;

struct Site {
    dir: tempfile::TempDir,
    root: String,
    config: SiteConfig,
}

impl Site {
    fn new(config: Value, files: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        for (path, content) in files {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
            std::fs::write(path, content).expect("file");
        }
        Self {
            root: dir.path().to_text(),
            config: serde_json::from_value(config).expect("config"),
            dir,
        }
    }

    fn groups(&self) -> Vec<FileGroup> {
        let mut groups = load_physical_groups(&self.root).expect("listed");
        groups.extend(load_data_groups(&self.root, Some(&self.config)));
        groups
    }

    /// The sidebar with every folder open, indented.
    fn sidebar(&self) -> Vec<String> {
        let tree = sidebar_display_tree(&self.groups(), Some(&self.config), &self.root);
        let mut open = OpenFolders::default();
        loop {
            let rows = visible_rows(&tree, &open);
            let closed: Vec<_> = rows
                .iter()
                .filter(|row| {
                    matches!(
                        row.content,
                        posto_engine::sidebar_tree::TreeRowContent::Directory { open: false, .. }
                    )
                })
                .map(|row| row.key.clone())
                .collect();
            if closed.is_empty() {
                let keys: std::collections::HashSet<_> = rows.iter().map(|row| &row.key).collect();
                assert_eq!(keys.len(), rows.len(), "every row has a key of its own");
                return rows
                    .iter()
                    .map(|row| format!("{}{}", "  ".repeat(row.depth), row.label))
                    .collect();
            }
            for key in closed {
                open.set(&key, true);
            }
        }
    }

    fn form(&self, path: &str) -> Form {
        let path = format!("{}/{path}", self.root);
        let content = std::fs::read_to_string(&path).expect("file");
        let entry = match_entry(&self.config, &self.root, &path).cloned();
        Form::frontmatter(&path, &content, entry)
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.dir.path().join(path)).expect("file")
    }
}

fn context<'a>(site: &'a Site, groups: &'a [FileGroup]) -> FormContext<'a> {
    FormContext {
        config: &site.config,
        root: &site.root,
        groups,
        entry_ids: Some(&PATH_ENTRY_IDS),
        developer_mode: false,
        choices: None,
    }
}

fn shared_base() -> Site {
    Site::new(
        json!({ "content": [
            { "name": "blog", "label": "Blog", "path": "src/content", "include": ["blog/**/*.md"],
              "fields": [{ "name": "title", "type": "string" },
                         { "name": "draft", "type": "boolean", "default": true }] },
            { "name": "docs", "label": "Docs", "path": "src/content", "include": ["docs/**/*.md"],
              "exclude": ["**/_*.md"], "fields": [{ "name": "title", "type": "string" }] }
        ] }),
        &[
            ("src/content/blog/2024/first.md", "---\ntitle: First\n---\n"),
            ("src/content/docs/a.md", "---\ntitle: A\n---\n"),
            ("src/content/docs/_notes.md", "---\ntitle: Notes\n---\n"),
            ("src/content/loose.md", "Loose\n"),
        ],
    )
}

/// `docs/a.md` used to open with blog's form, whose defaults the first edit
/// wrote into it.
#[test]
fn collections_with_one_base_keep_their_own_files() {
    let site = shared_base();
    let mut form = site.form("src/content/docs/a.md");
    let change = form.set_text(&["title".into()], "B").expect("a change");
    assert_eq!(change.content, "---\ntitle: \"B\"\n---\n");

    assert_eq!(
        site.sidebar(),
        [
            "Blog",
            "  2024",
            "    first.md",
            "Docs",
            "  a.md",
            "src",
            "  content",
            "    loose.md",
            "    docs",
            "      _notes.md",
        ]
    );
}

#[test]
fn a_new_file_joins_the_collection_of_its_folder() {
    let site = shared_base();
    let adapter = project_adapter(ProjectType::Astro);
    let new_file = |dir: &str| {
        let group = FileGroup {
            path: format!("{}/{dir}", site.root),
            ..FileGroup::default()
        };
        match create_new_file(&site.root, &group, &site.config, adapter).expect("created") {
            Some(CreatedFile::File { path, .. }) => path[site.root.len() + 1..].to_string(),
            other => panic!("{other:?}"),
        }
    };
    let docs = new_file("src/content/docs");
    assert!(docs.starts_with("src/content/docs/"), "{docs}");
    assert_eq!(site.read(&docs), "---\ntitle: \"Untitled\"\n---\n");
    // The name is taken by a file the group doesn't list.
    assert_ne!(new_file("src/content/docs"), docs);
}

/// Finding A6: entries offered as references by filename, whatever they say
/// their slug and title are.
#[test]
fn references_offer_the_id_and_title_an_entry_gives_itself() {
    let site = Site::new(
        json!({ "content": [
            { "name": "authors", "path": "src/content", "include": ["authors/*.md"],
              "fields": [{ "name": "title", "type": "string" }] },
            { "name": "posts", "path": "src/content/posts", "fields": [
                { "name": "author", "type": "reference",
                  "options": { "collection": "authors", "idScheme": "framework" } }] }
        ] }),
        &[
            (
                "src/content/authors/ada.md",
                "---\ntitle: Ada\nslug: ada-lovelace\n---\n",
            ),
            ("src/content/authors/bob.md", "---\ntitle: Bob\n---\n"),
            ("src/content/authors/portrait.png", ""),
            ("src/content/authors/old/eve.md", "---\ntitle: Eve\n---\n"),
            ("src/content/posts/a.md", "---\nauthor: ada-lovelace\n---\n"),
        ],
    );
    let groups = site.groups();
    let context = context(&site, &groups);
    let form = site.form("src/content/posts/a.md");
    let Control::Reference { options, .. } = &form.rows(&context)[0].control else {
        panic!("a reference")
    };
    let options: Vec<_> = options
        .iter()
        .map(|option| (option.value.as_str(), option.label.as_str()))
        .collect();
    // IDs start at the collection's base folder.
    assert_eq!(options, [("ada-lovelace", "Ada"), ("authors/bob", "Bob")]);

    // One made from here goes where the collection looks for it.
    let authors = &site.config.content[0];
    let field = &site.config.content[1].fields[0];
    let draft = Form::reference_draft(authors.clone(), &site.root);
    let value = create_reference_entry(
        authors,
        field,
        &draft.draft_values(),
        &context,
        project_adapter(ProjectType::Astro),
    )
    .expect("created")
    .value;
    assert!(value.starts_with("authors/"), "{value}");
    assert!(site
        .read(&format!("src/content/{value}.md"))
        .contains("Untitled"));
}

/// A site's settings, in one file of their own.
#[test]
fn one_file_can_be_a_collection() {
    let site = Site::new(
        json!({ "content": [
            { "name": "home", "label": "Home page", "type": "file", "path": "content/_index.md",
              "fields": [{ "name": "title", "type": "string" }] },
            { "name": "settings", "label": "Settings", "type": "file", "path": "data/site.yaml",
              "dataFile": { "format": "yaml", "path": "data/site.yaml" },
              "fields": [{ "name": "name", "type": "string" }] },
            { "name": "posts", "label": "Posts", "path": "content/posts",
              "fields": [{ "name": "title", "type": "string" }] }
        ] }),
        &[
            ("content/_index.md", "---\ntitle: Hi\n---\n"),
            ("content/posts/a.md", "---\ntitle: A\n---\n"),
            // Looks like a document of many entries, and isn't one.
            (
                "data/site.yaml",
                "# Shown in the header\nname: Site\nnav:\n  home: /\nlinks:\n  - id: a\n",
            ),
        ],
    );
    assert_eq!(site.sidebar(), ["Home page", "Posts", "  a.md", "Settings"]);
    let groups = site.groups();
    let settings = groups.last().expect("settings").files[0].clone();
    let content = site.read("data/site.yaml");
    let mut form = Form::data(
        &settings.path,
        &content,
        site.config.content[1].clone(),
        settings.data_entry.clone().expect("a data entry"),
    );
    assert_eq!(form.notice(), None);
    let change = form.set_text(&["name".into()], "New").expect("a change");
    assert_eq!(change.content, content.replace("Site", "\"New\""));
    assert!(posto_engine::data_entries::remove_data_entry_from(&content, &settings).is_err());
}

/// A collection can say where its files are and leave their fields open.
#[test]
fn a_collection_without_fields_infers_them() {
    let site = Site::new(
        json!({ "content": [{ "name": "notes", "path": "notes", "fields": [], "fieldSchemas":
            { "slug": { "template": "{fields.title|slug}", "editBehavior": "controlled" } } }] }),
        &[("notes/a.md", "---\ntitle: A\nslug: a\n---\n")],
    );
    let mut form = site.form("notes/a.md");
    let names: Vec<_> = form.fields().into_iter().map(|field| field.name).collect();
    assert_eq!(names, ["title", "slug"]);
    let change = form
        .set_text(&["title".into()], "Hello You")
        .expect("a change");
    assert!(
        change.content.contains("slug: \"hello-you\""),
        "{}",
        change.content
    );
}

/// `.posto/` alone describes a site whose framework says nothing.
#[test]
fn posto_describes_a_site_of_any_framework() {
    for kind in [
        ProjectType::Hugo,
        ProjectType::Eleventy,
        ProjectType::Generic,
    ] {
        let mut site = Site::new(
            json!({}),
            &[
                (
                    ".posto/index.json",
                    r#"{ "collections": { "order": ["posts", "home"] } }"#,
                ),
                (
                    ".posto/collections/posts.json",
                    r#"{ "path": "content/posts", "exclude": ["**/_index.md"], "layout": "bundle",
                         "filename": "{fields.title|slug}.md",
                         "fields": { "title": { "type": "string" },
                                     "author": { "type": "reference", "options": { "collection": "authors" } } } }"#,
                ),
                (
                    ".posto/collections/authors.json",
                    r#"{ "dataFile": "data/authors.yaml" }"#,
                ),
                (
                    ".posto/collections/home.json",
                    r#"{ "file": "content/_index.md" }"#,
                ),
                ("content/_index.md", "---\ntitle: Hi\n---\n"),
                ("content/posts/_index.md", "---\ntitle: Posts\n---\n"),
                (
                    "content/posts/trip/index.md",
                    "---\ntitle: Trip\nauthor: ada\n---\n",
                ),
                ("content/posts/trip/notes.md", "Notes\n"),
                ("data/authors.yaml", "- id: ada\n  name: Ada\n- id: bob\n"),
            ],
        );
        let schemas = Schemas::load(&site.root, project_adapter(kind), &NativeIo, None);
        assert_eq!(schemas.config.diagnostics, None);
        site.config = (*schemas.config).clone();
        // Hugo has a collection for the pages of sections, and one for pages in
        // none, which is where the first of those can be made.
        let sections = match kind {
            ProjectType::Hugo => vec!["Pages", "Section pages", "  posts", "content", "  posts"],
            // To Eleventy, `_index.md` is a page like any other.
            ProjectType::Eleventy => vec!["Content", "  posts", "    _index.md"],
            _ => vec!["content", "  posts", "    _index.md"],
        };
        assert_eq!(
            site.sidebar(),
            [
                vec!["Posts", "  trip", "Home", "Authors", "  ada", "  bob"],
                sections,
                vec!["    trip", "      notes.md"],
            ]
            .concat()
        );

        // An entry of a document goes by its ID; the path is the document's.
        let groups = site.groups();
        let mut context = context(&site, &groups);
        context.entry_ids = project_adapter(kind).capabilities().entry_ids;
        let form = site.form("content/posts/trip/index.md");
        let Control::Reference { options, .. } = &form.rows(&context)[1].control else {
            panic!("a reference")
        };
        let options: Vec<_> = options
            .iter()
            .map(|option| (option.value.as_str(), option.label.as_str()))
            .collect();
        assert_eq!(options, [("ada", "Ada"), ("bob", "bob")]);

        // The folder names a bundle, so its index file keeps its name.
        let path = format!("{}/content/posts/trip/index.md", site.root);
        let content = site.read("content/posts/trip/index.md");
        assert_eq!(
            rename_target_for_content(&site.root, &path, &content, &site.config),
            None
        );
    }
}

/// Finding F11: a framework's data and config files, which the sidebar leaves
/// out, open where `.posto/` names them.
#[test]
fn data_and_config_files_open_where_posto_names_them() {
    let cases = [
        (
            "_config.yml",
            "# Site\ntitle: Old\nplugins:\n  - feed\n",
            "# Site\ntitle: \"New\"\nplugins:\n  - feed\n",
        ),
        (
            "data/site.toml",
            "# Site\ntitle = 'Old'\n[params]\na = 1\n",
            "# Site\ntitle = \"New\"\n[params]\na = 1\n",
        ),
        (
            "_data/site.json",
            "{ \"title\": \"Old\", \"nav\": [{ \"id\": \"a\" }] }",
            "{ \"title\": \"New\", \"nav\": [{ \"id\": \"a\" }] }",
        ),
    ];
    for (path, before, after) in cases {
        let settings = format!("{{ \"file\": \"{path}\" }}");
        let mut site = Site::new(
            json!({}),
            &[(path, before), (".posto/collections/site.json", &settings)],
        );
        let adapter = project_adapter(ProjectType::Generic);
        let schemas = Schemas::load(&site.root, adapter, &NativeIo, None);
        assert_eq!(schemas.config.diagnostics, None);
        site.config = (*schemas.config).clone();
        assert_eq!(site.sidebar(), ["Site"]);
        let file = site.groups().remove(0).files.remove(0);
        let entry = file.data_entry.expect("a data entry");
        let mut form = Form::data(&file.path, before, site.config.content[0].clone(), entry);
        let change = form.set_text(&["title".into()], "New").expect("a change");
        assert_eq!(change.content, after, "{path}");
    }
}

/// `frontmatter` in `.posto/index.json` decides for new files.
#[test]
fn new_files_have_the_frontmatter_the_site_is_set_to() {
    let mut site = Site::new(
        json!({}),
        &[
            (".posto/index.json", r#"{ "frontmatter": "toml" }"#),
            ("content/a.md", "---\ntitle: A\n---\n"),
        ],
    );
    let adapter = project_adapter(ProjectType::Hugo);
    let schemas = Schemas::load(&site.root, adapter, &NativeIo, None);
    site.config = (*schemas.config).clone();
    let group = FileGroup {
        path: format!("{}/content", site.root),
        ..FileGroup::default()
    };
    create_new_file(&site.root, &group, &site.config, adapter).expect("created");
    let content = site.read("content/untitled.md");
    // What Hugo starts new pages with, but not as it writes it.
    let start = "+++\ntitle = \"Untitled\"\ndate = 20";
    assert!(
        content.starts_with(start) && content.ends_with("draft = true\n+++\n"),
        "{content}"
    );
}

/// A Hugo site without any `.posto/`.
fn hugo_site(files: &[(&str, &str)]) -> (Site, Arc<Schemas>) {
    let mut site = Site::new(json!({}), files);
    let adapter = project_adapter(ProjectType::Hugo);
    let schemas = Arc::new(Schemas::load(&site.root, adapter, &NativeIo, None));
    assert_eq!(schemas.error, None);
    site.config = (*schemas.config).clone();
    (site, schemas)
}

const PAGE: &str = "---\ntitle: A\ntags: [go]\n---\nText\n";

#[test]
fn entries_that_are_folders_are_one_row_with_their_translations_beside_them() {
    let (site, _) = hugo_site(&[
        ("hugo.toml", "[languages.en]\n[languages.fr]\n"),
        ("content/_index.md", PAGE),
        ("content/posts/_index.md", PAGE),
        ("content/posts/zoo.md", PAGE),
        ("content/posts/zoo.fr.md", "---\ntitle: Le zoo\n---\n"),
        ("content/posts/trip/index.md", "---\ntitle: Trip\n---\n"),
        (
            "content/posts/trip/index.fr.md",
            "---\ntitle: Voyage\n---\n",
        ),
        ("content/posts/trip/notes.md", "Notes"),
        ("content/posts/trip/cover.jpg", ""),
        ("content/posts/2024/old/index.md", PAGE),
    ]);
    assert_eq!(
        site.sidebar(),
        [
            "Pages",
            "Posts",
            "  zoo.md",
            "  zoo.fr.md",
            "  trip",
            "  trip (fr)",
            "  2024",
            "    old",
            "  trip",
            "    notes.md",
            "Section pages",
            "  Home",
            "  posts",
        ]
    );
}

#[test]
fn a_language_with_a_folder_is_one_step_in_the_sidebar() {
    let (site, _) = hugo_site(&[
        (
            "hugo.toml",
            "[languages.en]\ncontentDir = 'content/en'\n[languages.fr]\ncontentDir = 'content/fr'\n",
        ),
        ("content/en/docs/a.md", PAGE),
        ("content/en/docs/more/b.md", PAGE),
        ("content/fr/docs/a.md", PAGE),
    ]);
    assert_eq!(
        site.sidebar(),
        [
            "Docs",
            "  en",
            "    a.md",
            "    more",
            "      b.md",
            "  fr",
            "    a.md",
            "Pages",
            "  en"
        ]
    );
}

#[test]
fn a_first_page_can_be_made_in_an_empty_site() {
    let (site, schemas) = hugo_site(&[("hugo.toml", "")]);
    assert_eq!(site.sidebar(), ["Pages"]);
    let groups = site.groups();
    let tree = sidebar_display_tree(&groups, Some(&site.config), &site.root);
    let adapter = project_adapter(ProjectType::Hugo);
    let made = create_new_file(&site.root, &tree[0].display.group, &site.config, adapter);
    let Ok(Some(CreatedFile::File { path, .. })) = made else {
        panic!("{made:?}");
    };
    assert_eq!(path, format!("{}/content/untitled.md", site.root));
    assert!(site.read("content/untitled.md").contains("draft: true"));

    // It's known by now, and what it says next changes nothing.
    let known = schemas.reload(&site.root, adapter, &NativeIo);
    let content = site
        .read("content/untitled.md")
        .replace("Untitled", "Hello");
    std::fs::write(&path, content).unwrap();
    let again = known.reload(&site.root, adapter, &NativeIo);
    assert!(Arc::ptr_eq(&known, &again));
}

#[test]
fn a_form_offers_the_terms_of_the_site() {
    let (site, _) = hugo_site(&[
        ("hugo.toml", ""),
        ("content/posts/a.md", PAGE),
        (
            "content/posts/b.md",
            "---\ntitle: B\ntags: [go, css]\n---\n",
        ),
        (
            "content/posts/c.md",
            "---\ntitle: C\ntags: [css, \"\"]\nmood: odd\n---\n",
        ),
    ]);
    let groups = site.groups();
    let mut form = site.form("content/posts/c.md");
    let suggested = |form: &Form| {
        let rows = form.rows(&context(&site, &groups));
        let tags = rows.iter().find(|row| row.key == "tags").expect("tags");
        let Control::List(list) = &tags.control else {
            panic!("{tags:?}");
        };
        match &list.items[1].row.as_ref().expect("an item").control {
            Control::Text { suggestions, .. } => suggestions.clone(),
            other => panic!("{other:?}"),
        }
    };
    // Not the one the page has already.
    assert_eq!(suggested(&form), ["go"]);
    let change = form
        .set_text(&["tags".into(), 1.into()], "new")
        .expect("a change");
    assert!(form.is_valid(), "{:?}", form.errors());
    assert!(
        change.content.contains("tags: [css, \"new\"]"),
        "{}",
        change.content
    );
    // What only this page has can be edited too.
    assert!(form.set_text(&["mood".into()], "fine").is_some());
}

/// Finding F12: a reference stored a file's path, which Hugo can't use.
#[test]
fn a_reference_in_a_hugo_site_is_an_entrys_name() {
    let (site, _) = hugo_site(&[
        ("hugo.toml", "[taxonomies]\nauthor = 'authors'\n"),
        ("content/authors/ada/_index.md", "---\ntitle: Ada\n---\n"),
        ("content/posts/a.md", PAGE),
        (
            ".posto/collections/posts.json",
            r#"{ "fields": { "lead": { "type": "reference", "options": { "collection": "authors" } } } }"#,
        ),
    ]);
    let groups = site.groups();
    let adapter = project_adapter(ProjectType::Hugo);
    let rows = site.form("content/posts/a.md").rows(&FormContext {
        entry_ids: adapter.capabilities().entry_ids,
        ..context(&site, &groups)
    });
    let lead = rows.iter().find(|row| row.key == "lead").expect("lead");
    let Control::Reference { options, .. } = &lead.control else {
        panic!("{lead:?}");
    };
    let options: Vec<_> = options
        .iter()
        .map(|option| (option.value.as_str(), option.label.as_str()))
        .collect();
    assert_eq!(options, [("ada", "Ada")]);
}

/// A site with `.posto/` files, as it's opened.
fn described(kind: ProjectType, files: &[(&str, &str)]) -> Site {
    let mut site = Site::new(json!({}), files);
    let schemas = Schemas::load(&site.root, project_adapter(kind), &NativeIo, None);
    assert_eq!(schemas.config.diagnostics, None);
    site.config = (*schemas.config).clone();
    site
}

/// Jekyll leaves posts without a date in their name out of the site.
#[test]
fn jekyll_posts_have_a_date_whatever_their_collection_is_called() {
    for (name, place) in [("posts", "_posts"), ("articles", "travel/_posts")] {
        let file = format!(".posto/collections/{name}.json");
        let settings = format!(r#"{{ "path": "{place}" }}"#);
        let there = format!("{place}/2024-01-04-first.md");
        let site = described(
            ProjectType::Jekyll,
            &[
                ("_config.yml", "title: Mine\n"),
                (&file, &settings),
                ("_posts/2024-01-05-one.md", "---\ntitle: One\n---\n"),
                (&there, "---\ntitle: First\n---\n"),
                ("_layouts/post.html", ""),
            ],
        );
        let entry = |known: &&posto_core::Collection| known.name == name;
        let entry = site.config.content.iter().find(entry).expect(name);
        assert_eq!(
            entry.filename_fallback.as_deref(),
            Some("{year}-{month}-{day}-{primary}.md")
        );
        let path = format!("{}/{place}/2024-01-05-one.md", site.root);
        let adapter = project_adapter(ProjectType::Jekyll);
        let renamed = rename_open_filename(
            &site.root,
            Some(&path),
            "two.md",
            &site.config,
            &[],
            adapter,
        );
        let FilenameRename::Rename { to, .. } = renamed else {
            panic!("{renamed:?}");
        };
        assert!(to.ends_with("/2024-01-05-two.md"), "{to}");
    }
}

#[test]
fn settling_where_a_collection_is_settles_references_to_it() {
    let config = "import { defineCollection, reference, z } from 'astro:content';\n\
        import { glob } from 'astro/loaders';\n\
        const people = defineCollection({ loader: glob({ pattern: '*.md', base: process.env.DIR }), schema: z.object({}) });\n\
        const posts = defineCollection({ loader: glob({ pattern: '*.md', base: './posts' }),\n\
          schema: z.object({ author: reference('people') }) });\n\
        export const collections = { people, posts };";
    let reference = r#"{ "type": "object", "properties": { "author": { "anyOf": [
        { "type": "string" },
        { "type": "object", "properties": { "id": { "type": "string" }, "collection": { "type": "string" } }, "required": ["id", "collection"] },
        { "type": "object", "properties": { "slug": { "type": "string" }, "collection": { "type": "string" } }, "required": ["slug", "collection"] }
    ] } } }"#;
    let files = [
        ("astro.config.mjs", "export default {};"),
        ("src/content.config.ts", config),
        (
            ".astro/collections/people.schema.json",
            r#"{ "type": "object", "properties": {} }"#,
        ),
        (".astro/collections/posts.schema.json", reference),
        ("people/ada.md", "---\n---\n"),
    ];
    let author = |files: &[(&str, &str)]| {
        let site = Site::new(json!({}), files);
        let adapter = project_adapter(ProjectType::Astro);
        let schemas = Schemas::load(&site.root, adapter, &NativeIo, None);
        let mut content = schemas.config.content.iter();
        let posts = content.find(|entry| entry.name == "posts").expect("posts");
        (
            posts.fields[0].kind.clone(),
            posts.fields[0].options.collection.clone(),
        )
    };
    assert_eq!(author(&files), ("string".into(), None));
    let place = (".posto/collections/people.json", r#"{ "path": "people" }"#);
    let files = [&files[..], &[place]].concat();
    assert_eq!(author(&files), ("reference".into(), Some("people".into())));
}
