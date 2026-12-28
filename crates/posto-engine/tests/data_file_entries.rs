//! Entries that are a data file each: `authors/jane.yml` is one just as
//! `authors/jane.md` is, whose fields are the whole file.

use posto_backend::paths::PathExt as _;
use posto_backend::NativeIo;
use posto_core::project::detect::detect_project;
use posto_core::project::routes::SiteFiles;
use posto_core::project::Project;
use posto_core::schema::matching::match_entry;
use posto_core::{Field, FileEntry, FileGroup, PathSegment, SiteConfig};
use posto_engine::current_file::save_over;
use posto_engine::editor_tabs::{default_editor_tab_for_file, editor_tabs_for_file, EditorTab};
use posto_engine::file_groups::load_physical_groups;
use posto_engine::form::Form;
use posto_engine::mobile;
use posto_engine::schemas::Schemas;
use serde_json::{json, Value};

const ASTRO: &str = "import { defineCollection, reference, z } from 'astro:content';\n\
    import { glob } from 'astro/loaders';\n\
    const at = (folder, pattern) => glob({ base: './src/' + folder, pattern });\n\
    const person = z.object({ name: z.string(), slug: z.string().optional(), tags: z.array(z.string()).optional() });\n\
    export const collections = {\n\
      authors: defineCollection({ loader: at('authors', '**/*.yml'), schema: person }),\n\
      mixed: defineCollection({ loader: at('mixed', '**/*.{md,yml}'), schema: person }),\n\
      docs: defineCollection({ loader: at('docs', '**/*.mdoc'), schema: person }),\n\
      photos: defineCollection({ loader: at('photos', '**/*.{yml,yaml}'), schema: ({ image }) => z.object({ src: image(), by: reference('authors').optional() }) }),\n\
      posts: defineCollection({ loader: at('posts', '**/*.md'), schema: z.object({ title: z.string(), author: reference('authors').optional(), also: z.array(reference('authors')).optional() }) }),\n\
    };";
const JANE: &str = "# Who writes\nname: Jane   # her name\nage: 007\ntags: [a,  b]";

struct Site {
    _dir: tempfile::TempDir,
    root: String,
    project: Project,
    config: SiteConfig,
}

impl Site {
    fn new(files: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        for (path, content) in files {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
            std::fs::write(path, content).expect("file");
        }
        let root = dir.path().canonical().expect("root").to_text();
        let project = Project::from(&detect_project(&root, &NativeIo).expect("project"));
        let config = Schemas::load(&root, &project, &NativeIo, None).config;
        Self {
            _dir: dir,
            config: (*config).clone(),
            root,
            project,
        }
    }

    fn astro(files: &[(&str, &str)]) -> Self {
        let base = [
            ("astro.config.mjs", "export default {};"),
            ("src/content.config.ts", ASTRO),
        ];
        Self::new(&[&base, files].concat())
    }

    fn at(&self, path: &str) -> String {
        format!("{}/{path}", self.root)
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.at(path)).expect(path)
    }

    fn short(&self, path: &str) -> String {
        path.strip_prefix(&self.root).expect("inside")[1..].to_string()
    }

    fn owner(&self, path: &str) -> Option<&str> {
        let entry = match_entry(&self.config, &self.root, &self.at(path))?;
        Some(&entry.name)
    }

    /// `collection: file (title)` for all that's listed.
    fn listed(&self) -> Vec<String> {
        let site = mobile::list_site(self.root.clone(), self.config.clone()).expect("listed");
        let files = site.groups.into_iter().flat_map(|group| group.files);
        let mut listed: Vec<_> = files
            .filter_map(|entry| {
                let title = entry.file.title.unwrap_or_default();
                let path = self.short(&entry.file.path);
                Some(format!("{}: {path} ({title})", entry.collection?))
            })
            .collect();
        listed.sort();
        listed
    }

    fn create_in(&self, folder: &str) -> String {
        let group = FileGroup {
            path: self.at(folder),
            ..FileGroup::default()
        };
        let made = mobile::create_file(
            self.root.clone(),
            self.project.clone(),
            self.config.clone(),
            group,
        );
        self.short(&made.expect("made").path)
    }

    fn rename(&self, path: &str, name: &str) -> (String, Option<String>) {
        let renamed = mobile::rename_entry(
            self.root.clone(),
            self.project.clone(),
            self.config.clone(),
            self.at(path),
            name.into(),
        );
        let renamed = renamed.expect("an answer");
        (self.short(&renamed.path), renamed.problem)
    }

    fn form(&self, path: &str) -> Form {
        let path = self.at(path);
        let entry = match_entry(&self.config, &self.root, &path).cloned();
        let content = std::fs::read_to_string(&path).expect("read");
        Form::frontmatter(&path, &content, entry)
    }

    fn tabs(&self, path: &str) -> Vec<EditorTab> {
        let path = self.at(path);
        let entry = match_entry(&self.config, &self.root, &path);
        let content = std::fs::read_to_string(&path).expect("read");
        editor_tabs_for_file(Some(&path), &content, entry, false)
    }
}

fn path(name: &str) -> Vec<PathSegment> {
    vec![name.into()]
}

#[test]
fn astro_collections_of_data_files_have_entries() {
    let site = Site::astro(&[
        ("src/authors/jane.yml", JANE),
        ("src/authors/sub/Bob B.yml", "name: Bob\n"),
        ("src/authors/notes.json", "{}"),
        ("src/mixed/a.md", "---\nname: A\n---\n"),
        ("src/mixed/b.yml", "name: B\n"),
        ("src/docs/one.mdoc", "---\nname: One\n---\n{% tag %}\n"),
        ("src/photos/cat.yml", "src: ./cat.jpg\n"),
        ("src/photos/cat.jpg", "jpg"),
        ("src/posts/x.md", "---\ntitle: X\nauthor: jane\n---\n"),
    ]);
    // The photo is in the media views, and nowhere else.
    assert_eq!(
        site.listed(),
        [
            "authors: src/authors/jane.yml (Jane)",
            "authors: src/authors/sub/Bob B.yml (Bob)",
            "docs: src/docs/one.mdoc (One)",
            "mixed: src/mixed/a.md (A)",
            "mixed: src/mixed/b.yml (B)",
            "posts: src/posts/x.md (X)",
        ]
    );
    assert_eq!(site.owner("src/photos/cat.yml"), None);
    let libraries = site.config.media_libraries.iter().flatten();
    let libraries: Vec<_> = libraries.map(|library| &library.collection).collect();
    assert_eq!(libraries, ["photos"]);
    let posts = site
        .config
        .content
        .iter()
        .find(|entry| entry.name == "posts");
    let author = &posts.expect("posts").fields[1];
    assert_eq!(author.kind, "reference");
    // Its options are the IDs that Astro gives them.
    let authors = site
        .config
        .content
        .iter()
        .find(|entry| entry.name == "authors");
    let listed = mobile::list_site(site.root.clone(), site.config.clone()).expect("listed");
    let files = listed.groups.into_iter().flat_map(|group| group.files);
    let files: Vec<FileEntry> = files.map(|entry| entry.file).collect();
    let options = mobile::reference_options(
        site.root.clone(),
        site.project.clone(),
        site.config.clone(),
        authors.expect("authors").clone(),
        author.clone(),
        files,
    );
    let mut options: Vec<_> = options.into_iter().map(|option| option.value).collect();
    options.sort();
    assert_eq!(options, ["jane", "sub/bob-b"]);
}

/// Comments, order, digits, spacing and the missing final line break stay.
#[test]
fn an_edit_changes_nothing_else_in_the_file() {
    let site = Site::astro(&[("src/authors/jane.yml", JANE)]);
    let mut form = site.form("src/authors/jane.yml");
    assert_eq!(form.body(), None);
    assert_eq!(form.edit_body("text"), None);
    assert_eq!(form.content(), JANE);
    let change = form.set_text(&path("name"), "Janet").expect("editable");
    assert_eq!(change.content, JANE.replace("Jane ", "\"Janet\" "));
    form.sync("name: Outside\n");
    assert_eq!(form.value(&path("name")), Some(json!("Outside")));

    for (name, before, after) in [
        (
            "a.json",
            "{\n    \"name\": \"A\",\n    \"n\": 1.0, \"big\": 12345678901234567890\n}",
            "{\n    \"name\": \"B\",\n    \"n\": 1.0, \"big\": 12345678901234567890\n}",
        ),
        (
            "a.toml",
            "# c\nname = 'A' # d\n[x]\ny = 0x1F\n",
            "# c\nname = \"B\" # d\n[x]\ny = 0x1F\n",
        ),
        (
            "a.yml",
            "\u{feff}name: A\r\nn: 1\r\n",
            "\u{feff}name: \"B\"\r\nn: 1\r\n",
        ),
        ("a.yaml", "---\nname: A\n...\n", "---\nname: \"B\"\n...\n"),
    ] {
        let mut form = Form::frontmatter(&format!("/site/{name}"), before, None);
        assert_eq!(form.content(), before, "{name}");
        let change = form.set_text(&path("name"), "B").expect("editable");
        assert_eq!(change.content, after, "{name}");
        assert_eq!(form.set_text(&path("name"), "A").map(|_| ()), Some(()));
    }
}

#[test]
fn new_entries_have_the_type_of_the_others() {
    let site = Site::astro(&[
        ("src/authors/jane.yml", JANE),
        ("src/mixed/a.md", "---\nname: A\n---\n"),
        ("src/mixed/b.yml", "name: B\n"),
        ("src/mixed/c.yml", "name: C\n"),
        ("src/docs/one.mdoc", "text"),
    ]);
    let made = site.create_in("src/authors");
    assert_eq!(made, "src/authors/untitled.yml");
    assert_eq!(site.read(&made), "name: \"Untitled\"\n");
    let made = site.create_in("src/mixed");
    assert_eq!(made, "src/mixed/untitled.yml");
    let made = site.create_in("src/docs");
    assert_eq!(made, "src/docs/untitled.mdoc");
    assert_eq!(site.read(&made), "---\nname: \"Untitled\"\n---\n");
}

#[test]
fn posto_describes_a_folder_of_data_files() {
    let settings = |include: &str, more: &str| {
        format!(r#"{{ "path": "people", "include": [{include}]{more} }}"#)
    };
    let fields = r#", "fields": { "name": { "type": "string" }, "age": { "type": "number", "default": 1 } }, "filename": "{fields.name|slug}.json""#;
    let files = |settings: String| -> Vec<(String, String)> {
        vec![
            (".posto/collections/people.json".into(), settings),
            ("people/jane.json".into(), "{ \"name\": \"Jane\" }\n".into()),
            ("people/list.json".into(), "[1, 2]\n".into()),
            ("people/broken.json".into(), "{ \"name\": \n".into()),
            ("people/package.json".into(), "{}".into()),
            ("people/.hidden.json".into(), "{}".into()),
        ]
    };
    let open = |settings: String| {
        let files = files(settings);
        let files: Vec<_> = files
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect();
        Site::new(&files)
    };
    let site = open(settings("\"*.json\"", fields));
    assert_eq!(site.config.diagnostics.iter().flatten().count(), 0);
    assert_eq!(
        site.listed(),
        [
            "people: people/broken.json ()",
            "people: people/jane.json (Jane)",
            "people: people/list.json ()",
        ]
    );
    // What is no object has no form, and says so.
    assert_eq!(site.tabs("people/jane.json"), [EditorTab::Content]);
    assert_eq!(site.tabs("people/list.json"), [EditorTab::Raw]);
    assert_eq!(site.tabs("people/broken.json"), [EditorTab::Raw]);
    assert_eq!(
        default_editor_tab_for_file("people/jane.json", None),
        EditorTab::Content
    );
    let notice = site
        .form("people/list.json")
        .notice()
        .expect("a reason")
        .message();
    assert!(
        notice.contains("the file isn't an object with fields"),
        "{notice}"
    );

    let field = Field {
        kind: "reference".into(),
        ..Field::default()
    };
    let made = mobile::create_referenced_entry(
        site.root.clone(),
        site.project.clone(),
        site.config.clone(),
        "people".into(),
        field,
        json!({ "name": "Bob B", "age": 5 })
            .as_object()
            .unwrap()
            .clone(),
    );
    assert_eq!(made.expect("made").value, "people/bob-b.json");
    assert_eq!(
        site.read("people/bob-b.json"),
        "{\n  \"name\": \"Bob B\",\n  \"age\": 5\n}\n"
    );
    // Its name follows its fields, as the template says.
    let path = site.at("people/bob-b.json");
    let content = site.read("people/bob-b.json").replace("Bob B", "Rob");
    std::fs::write(&path, &content).unwrap();
    let followed =
        mobile::follow_filename_template(site.root.clone(), site.config.clone(), path, content);
    assert_eq!(
        site.short(&followed.expect("renamed").path),
        "people/rob.json"
    );

    // A folder without a glob for its data has text, as it always did.
    let site = open(r#"{ "path": "people" }"#.into());
    assert!(site.listed().is_empty());
    let site = open(settings("\"**/*\"", ""));
    assert!(site.listed().is_empty());
    // One that names a file means it.
    let site = open(settings("\"package.json\"", ""));
    assert_eq!(site.listed(), ["people: people/package.json ()"]);
}

/// Text of a type that Posto doesn't know has a form if it has frontmatter.
#[test]
fn a_glob_can_name_any_type_of_text() {
    let site = Site::new(&[
        (
            ".posto/collections/blog.json",
            r#"{ "path": "blog", "include": ["**/*.svx"], "fields": { "title": { "type": "string" } } }"#,
        ),
        ("blog/a.svx", "---\ntitle: A\n---\n<Counter />\n"),
        ("blog/b.svx", "<script>\nlet a = 1;\n</script>\n"),
        ("blog/c.svx", "---\nconst a = [;\n---\n"),
        ("blog/a.md", "---\ntitle: B\n---\n"),
        ("blog/a.png", "png"),
    ]);
    assert_eq!(
        site.listed(),
        [
            "blog: blog/a.svx (A)",
            "blog: blog/b.svx ()",
            "blog: blog/c.svx ()"
        ]
    );
    assert_eq!(site.tabs("blog/a.svx"), [EditorTab::Content]);
    assert_eq!(site.tabs("blog/b.svx"), [EditorTab::Raw]);
    assert_eq!(site.tabs("blog/c.svx"), [EditorTab::Raw]);
    let mut form = site.form("blog/a.svx");
    assert_eq!(form.body(), Some("<Counter />\n"));
    let change = form.set_text(&path("title"), "B").expect("editable");
    assert_eq!(change.content, "---\ntitle: \"B\"\n---\n<Counter />\n");
    assert_eq!(site.create_in("blog"), "blog/untitled.svx");
}

#[test]
fn references_follow_a_rename() {
    let post = "---\ntitle: X\nauthor: jane # who\nalso: [jane, bob]\n---\nBy jane\n";
    let site = Site::astro(&[
        ("src/authors/jane.yml", JANE),
        ("src/authors/bob.yml", "name: Bob\n"),
        ("src/posts/x.md", post),
        // Its file is a library's, whose fields refer to entries too.
        ("src/photos/cat.yml", "src: ./cat.jpg\nby: jane\n"),
        ("src/photos/cat.jpg", "jpg"),
        (
            "src/pages/index.astro",
            "---\nconst jane = await getEntry('authors', 'jane');\n---\n",
        ),
    ]);
    let (to, problem) = site.rename("src/authors/jane.yml", "Janet J.yml");
    assert_eq!((to.as_str(), problem), ("src/authors/Janet J.yml", None));
    let after = site.read("src/posts/x.md").replace('"', "");
    assert_eq!(
        after,
        post.replace("author: jane", "author: janet-j")
            .replace("[jane", "[janet-j")
    );
    let photo = site.read("src/photos/cat.yml").replace('"', "");
    assert_eq!(photo, "src: ./cat.jpg\nby: janet-j\n");
    assert!(site
        .read("src/pages/index.astro")
        .contains("'authors', 'janet-j'"));
    assert_eq!(site.read(&to), JANE);

    // Two files can't have one ID.
    let (kept, problem) = site.rename("src/authors/bob.yml", "janet j.yml");
    assert_eq!(kept, "src/authors/bob.yml");
    assert!(problem.is_some());

    let file = FileEntry {
        path: site.at("src/authors/bob.yml"),
        ..FileEntry::default()
    };
    let deletion = mobile::entry_deletion(site.root.clone(), site.config.clone(), file.clone());
    let question = deletion.question.expect("asked").message;
    assert!(question.contains("src/posts/x.md"), "{question}");
    mobile::delete_entry(file, deletion.folder).expect("deleted");
    assert_eq!(site.owner("src/authors/bob.yml"), Some("authors"));
    assert!(!std::path::Path::new(&site.at("src/authors/bob.yml")).exists());
}

/// References between data files, by an ID that one gives itself.
#[test]
fn an_entry_can_have_an_id_of_its_own() {
    let site = Site::astro(&[
        ("src/authors/jane.yml", "name: Jane\nslug: The Jane\n"),
        ("src/posts/x.md", "---\ntitle: X\nauthor: The Jane\n---\n"),
    ]);
    let (to, problem) = site.rename("src/authors/jane.yml", "j.yml");
    assert_eq!((to.as_str(), problem), ("src/authors/j.yml", None));
    assert!(site.read("src/posts/x.md").contains("author: The Jane\n"));
}

/// Before loaders, a data collection's IDs were its paths as they're written.
#[test]
fn old_data_collections_have_plain_ids() {
    let config = "import { defineCollection, reference, z } from 'astro:content';\n\
        const authors = defineCollection({ type: 'data', schema: z.object({ name: z.string() }) });\n\
        const posts = defineCollection({ type: 'content', schema: z.object({ author: reference('authors') }) });\n\
        export const collections = { authors, posts };";
    let site = Site::new(&[
        ("astro.config.mjs", "export default {};"),
        (
            "package.json",
            r#"{ "dependencies": { "astro": "^4.0.0" } }"#,
        ),
        ("src/content/config.ts", config),
        (
            "src/content/authors/Jane Doe.json",
            "{ \"name\": \"Jane\" }\n",
        ),
        ("src/content/authors/_draft.json", "{ \"name\": \"No\" }\n"),
        ("src/content/posts/x.md", "---\nauthor: Jane Doe\n---\n"),
    ]);
    assert_eq!(
        site.listed(),
        [
            "authors: src/content/authors/Jane Doe.json (Jane)",
            "posts: src/content/posts/x.md ()"
        ]
    );
    let (_, problem) = site.rename("src/content/authors/Jane Doe.json", "Jane D.json");
    assert_eq!(problem, None);
    assert_eq!(
        site.read("src/content/posts/x.md"),
        "---\nauthor: \"Jane D\"\n---\n"
    );
}

/// Two versions merged by line can be no JSON at all.
#[test]
fn both_sides_of_a_change_are_merged_by_value() {
    let site = Site::new(&[("a.json", "")]);
    let path = site.at("a.json");
    let base = "{\n  \"a\": 1,\n  \"b\": 2\n}\n";
    let ours = "{\n  \"a\": 1,\n  \"b\": 2,\n  \"ours\": 3\n}\n";
    let theirs = "{\n  \"a\": 9,\n  \"b\": 2,\n  \"theirs\": 4\n}\n";
    let both = json!({ "a": 9, "b": 2, "theirs": 4, "ours": 3 });
    let value = |text: &str| serde_json::from_str::<Value>(text).expect(text);

    std::fs::write(&path, theirs).unwrap();
    save_over(&path, &base.into(), ours, None).expect("saved");
    assert_eq!(value(&site.read("a.json")), both);

    std::fs::write(&path, theirs).unwrap();
    let saved = mobile::save_file(path.clone(), base.into(), ours.into()).expect("saved");
    assert_eq!(value(&saved), both);
    assert_eq!(saved, site.read("a.json"));

    // Text that isn't a set of fields is merged like any other.
    std::fs::write(&path, "[1,\n2,\n3]\n").unwrap();
    mobile::save_file(path, "[1,\n2,\n4]\n".into(), "[0,\n2,\n4]\n".into()).expect("saved");
    assert_eq!(site.read("a.json"), "[0,\n2,\n3]\n");
}

#[test]
fn a_site_s_own_config_is_no_entry() {
    let all = r#"{ "path": ".", "include": ["*.{toml,json,yml,yaml}"] }"#;
    let site = Site::new(&[
        (".posto/collections/all.json", all),
        ("hugo.toml", "title = 'A'\n"),
        ("package.json", "{}"),
        ("package-lock.json", "{}"),
        ("pnpm-lock.yaml", "a: 1\n"),
        ("tsconfig.app.json", "{}"),
        ("links.yml", "title: Links\n"),
    ]);
    assert_eq!(site.listed(), ["all: links.yml (Links)"]);
}

#[test]
fn a_data_folder_with_records_alike_is_one_collection() {
    let person = |name: &str| format!("name: {name}\nrole: Editor\n");
    let (ada, bob, cyd) = (person("Ada"), person("Bob"), person("Cyd"));
    let files = |config: (&'static str, &'static str), data: &str| -> Vec<(String, String)> {
        let post = "---\ntitle: A\nauthor: ada\nperson: ada\n---\n".to_string();
        let mut files = vec![(config.0.to_string(), config.1.to_string())];
        for (path, text) in [
            ("people/ada.yml", ada.as_str()),
            ("people/bob.yml", bob.as_str()),
            ("people/cyd.yml", cyd.as_str()),
            // Two aren't enough, and these have nothing in common.
            ("nav/a.yml", ada.as_str()),
            ("nav/b.yml", bob.as_str()),
            ("mix/a.yml", "title: A\n"),
            ("mix/b.yml", "color: red\n"),
            ("mix/c.yml", "size: 1\n"),
        ] {
            files.push((format!("{data}/{path}"), text.to_string()));
        }
        files.push(("_posts/2024-01-01-a.md".into(), post.clone()));
        files.push(("content/posts/a.md".into(), post.clone()));
        files.push(("posts/a.md".into(), post));
        files
    };
    for (config, data) in [
        (("_config.yml", "title: A\n"), "_data"),
        (("hugo.toml", "title = 'A'\n"), "data"),
        (
            ("eleventy.config.js", "export default () => ({});\n"),
            "_data",
        ),
    ] {
        let files = files(config, data);
        let files: Vec<_> = files
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect();
        let site = Site::new(&files);
        let entry = |name: &str| site.config.content.iter().find(|entry| entry.name == name);
        let people = entry("people").unwrap_or_else(|| panic!("{data}: people"));
        assert_eq!(people.path, format!("{data}/people"));
        let fields: Vec<_> = people
            .fields
            .iter()
            .map(|field| field.name.as_str())
            .collect();
        assert_eq!(fields, ["name", "role"]);
        for name in ["nav-a", "nav-b", "mix-a", "mix-b", "mix-c"] {
            assert!(entry(name).is_some(), "{}: {name}", config.0);
        }
        let listed = site.listed();
        let listed = listed.iter().filter(|line| line.starts_with("people:"));
        assert_eq!(listed.count(), 3, "{}", config.0);
        let made = site.create_in(&format!("{data}/people"));
        assert_eq!(made, format!("{data}/people/untitled.yml"));
        assert!(!site.read(&made).contains("---"), "{}", site.read(&made));
    }
}

#[test]
fn an_entry_has_the_page_that_posto_says() {
    let of = |route: &str| {
        let settings = format!(
            r#"{{ "path": "people", "include": ["**/*.yml", "**/*.svx"], "route": "{route}",
                 "fields": {{ "slug": {{ "type": "string" }} }} }}"#
        );
        let site = Site::new(&[
            (
                ".posto/index.json",
                r#"{ "languages": [{ "code": "en" }, { "code": "fr" }] }"#,
            ),
            (".posto/collections/people.json", settings.as_str()),
            ("people/team/jane.yml", "slug: Jane D\n"),
            ("people/team/jane.fr.yml", "slug: Jane F\n"),
            ("people/bob/index.svx", "---\nslug: bob\n---\n"),
        ]);
        let groups = load_physical_groups(&site.root, &site.config).expect("listed");
        let pages = site.project.file_routes(&SiteFiles {
            root: &site.root,
            config: &site.config,
            groups: &groups,
            io: &NativeIo,
        });
        let mut pages: Vec<_> = pages.into_iter().map(|page| page.route).collect();
        pages.sort();
        pages
    };
    assert_eq!(
        of("/p/{lang}/{path}"),
        ["/p/bob", "/p/fr/team/jane", "/p/team/jane"]
    );
    assert_eq!(of("/p/{folder}/{name}.{lang}")[1], "/p/team/jane.");
    assert_eq!(
        of("/{fields.slug|slug}/"),
        ["/bob/", "/jane-d/", "/jane-f/"]
    );
}
