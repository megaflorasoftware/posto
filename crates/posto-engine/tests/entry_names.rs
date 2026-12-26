//! No two entries get the same name, by the framework's rules for those: a
//! rename or a new file would take over the references to another entry.

use posto_backend::paths::PathExt as _;
use posto_backend::NativeIo;
use posto_core::project::detect::{detect_project, ProjectType};
use posto_core::project::Project;
use posto_core::{Field, SiteConfig};
use posto_engine::file_groups::load_physical_groups;
use posto_engine::mobile;
use posto_engine::schemas::Schemas;
use serde_json::{json, Value};

const ASTRO: &[(&str, &str)] = &[
    ("astro.config.mjs", "export default {};"),
    (
        "src/content.config.ts",
        "import { defineCollection, reference, z } from 'astro:content';\n\
         import { glob } from 'astro/loaders';\n\
         const people = defineCollection({ loader: glob({ pattern: '**/*.{md,mdx}', base: './src/people' }), schema: z.object({ name: z.string() }) });\n\
         const own = defineCollection({ loader: glob({ pattern: '**/*.{md,mdx}', base: './src/own', generateId: ({ entry }) => entry }), schema: z.object({ name: z.string() }) });\n\
         export const collections = { people, own };",
    ),
    (
        ".astro/collections/people.schema.json",
        r#"{ "type": "object", "properties": { "name": { "type": "string" } } }"#,
    ),
    (
        ".astro/collections/own.schema.json",
        r#"{ "type": "object", "properties": { "name": { "type": "string" } } }"#,
    ),
    (
        ".posto/collections/people.json",
        r#"{ "filename": "{fields.name|slug}.md" }"#,
    ),
];
const HUGO: &[(&str, &str)] = &[(
    "hugo.toml",
    "[languages.en]\nweight = 1\n[languages.fr]\nweight = 2\n",
)];
const PAGE: &str = "---\nname: Page\n---\n";

struct Site {
    _dir: tempfile::TempDir,
    root: String,
    kind: ProjectType,
    config: SiteConfig,
}

impl Site {
    fn new(site: &[(&str, &str)], files: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        for (path, content) in site.iter().chain(files) {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
            std::fs::write(path, content).expect("file");
        }
        let root = dir.path().canonicalize().expect("root").to_text();
        let kind = detect_project(&root, &NativeIo).expect("project").kind;
        let config = Schemas::load(&root, &Project::from(kind), &NativeIo, None).config;
        Self {
            _dir: dir,
            root,
            kind,
            config: (*config).clone(),
        }
    }

    fn at(&self, path: &str) -> String {
        format!("{}/{path}", self.root)
    }

    fn short(&self, path: &str) -> String {
        path.strip_prefix(&self.root).expect("inside")[1..].to_string()
    }

    /// Where an entry is after the user typed a name for it, and what they're
    /// told.
    fn rename(&self, path: &str, name: &str) -> (String, Option<String>) {
        let (root, config) = (self.root.clone(), self.config.clone());
        let renamed =
            mobile::rename_entry(root, self.kind.into(), config, self.at(path), name.into());
        let renamed = renamed.expect("an answer");
        assert!(std::path::Path::new(&renamed.path).exists());
        (self.short(&renamed.path), renamed.problem)
    }

    fn create(&self, collection: &str, values: Value) -> String {
        let (root, config) = (self.root.clone(), self.config.clone());
        let values = values.as_object().expect("values").clone();
        // Without a scheme of its own, it stores the path.
        let field = Field {
            kind: "reference".into(),
            ..Field::default()
        };
        let (kind, collection) = (self.kind, collection.into());
        let made =
            mobile::create_referenced_entry(root, kind.into(), config, collection, field, values);
        made.expect("made").value
    }
}

#[test]
fn a_rename_does_not_give_an_entry_the_id_of_another() {
    for (other, content, name) in [
        ("src/people/ada.mdx", PAGE, "ada.md"),
        ("src/people/ada.mdx", PAGE, "Ada.md"),
        ("src/people/ada/index.md", PAGE, "ada.md"),
        ("src/people/x/y.md", "---\nslug: ada\n---\n", "ada.md"),
    ] {
        let site = Site::new(ASTRO, &[("src/people/bob.md", PAGE), (other, content)]);
        let (path, problem) = site.rename("src/people/bob.md", name);
        assert_eq!(path, "src/people/bob.md", "{other}");
        let problem = problem.expect("told");
        assert!(problem.contains(&other["src/people/".len()..]), "{problem}");
    }
}

#[test]
fn names_that_only_look_alike_are_free() {
    for (content, other, name) in [
        // It has an ID of its own, whatever its name.
        ("---\nslug: bob\n---\n", "src/people/ada.mdx", "ada.md"),
        (PAGE, "src/people/x/ada.md", "ada.md"),
        // It already shares its ID, so this is a way out.
        (PAGE, "src/people/bob.mdx", "ada.md"),
        (PAGE, "src/people/bob.mdx", "Bob.md"),
    ] {
        let site = Site::new(ASTRO, &[("src/people/bob.md", content), (other, PAGE)]);
        let (path, problem) = site.rename("src/people/bob.md", name);
        assert_eq!(
            (path, problem),
            (format!("src/people/{name}"), None),
            "{other}"
        );
    }
    // Only the site's own code says what these are called.
    let site = Site::new(
        ASTRO,
        &[("src/own/bob.md", PAGE), ("src/own/ada.mdx", PAGE)],
    );
    assert_eq!(site.rename("src/own/bob.md", "ada.md").0, "src/own/ada.md");
}

/// Hugo has a page in each language, and only one with a name.
#[test]
fn a_page_in_another_language_does_not_take_the_name() {
    let files = [
        ("content/posts/bob.md", PAGE),
        ("content/posts/ada.fr.md", PAGE),
        ("content/posts/eve/index.md", PAGE),
        ("content/posts/dan.html", PAGE),
    ];
    let site = Site::new(HUGO, &files);
    for (name, other) in [("eve.md", "eve/index.md"), ("dan.md", "dan.html")] {
        let (path, problem) = site.rename("content/posts/bob.md", name);
        assert_eq!(path, "content/posts/bob.md");
        assert!(problem.is_some_and(|problem| problem.contains(other)));
    }
    let renamed = site.rename("content/posts/bob.md", "ada.md");
    assert_eq!(renamed, ("content/posts/ada.md".into(), None));
}

/// Typing a title is all it takes when a template names the file.
#[test]
fn a_filename_template_does_not_take_the_id_of_another() {
    for other in ["src/people/ada.mdx", "src/people/ada/index.md"] {
        let site = Site::new(ASTRO, &[("src/people/bob.md", PAGE), (other, PAGE)]);
        let bob = site.at("src/people/bob.md");
        let follow = |name: &str| {
            let content = format!("---\nname: {name}\n---\n");
            let (root, config) = (site.root.clone(), site.config.clone());
            mobile::follow_filename_template(root, config, bob.clone(), content).expect("answer")
        };
        let kept = follow("Ada");
        assert_eq!(kept.path, bob, "{other}");
        assert!(kept
            .problem
            .expect("told")
            .contains(&other["src/people/".len()..]));
        assert_eq!(follow("Ada L").path, site.at("src/people/ada-l.md"));
    }
}

#[test]
fn a_new_file_does_not_take_the_id_of_another() {
    for (other, content) in [
        ("src/people/ada.mdx", PAGE),
        ("src/people/Ada/index.mdx", PAGE),
        ("src/people/x.md", "---\nslug: ada\n---\n"),
    ] {
        let site = Site::new(ASTRO, &[(other, content)]);
        let made = site.create("people", json!({ "name": "Ada" }));
        assert_eq!(made, "src/people/ada-2.md", "{other}");
        assert_eq!(
            site.create("people", json!({ "name": "Bob" })),
            "src/people/bob.md"
        );
    }
    let site = Site::new(ASTRO, &[("src/people/untitled.mdx", PAGE)]);
    let mut groups = load_physical_groups(&site.root)
        .expect("listed")
        .into_iter();
    let group = groups.find(|group| group.path == site.at("src/people"));
    let (root, config) = (site.root.clone(), site.config.clone());
    let made = mobile::create_file(root, site.kind.into(), config, group.expect("a group"));
    assert_eq!(
        site.short(&made.expect("made").path),
        "src/people/untitled-2.md"
    );
}

/// Astro makes text of `slug: 2024`, so the file's name isn't the entry's ID.
#[test]
fn a_slug_can_be_a_number() {
    let files = [
        ("src/people/ada.mdx", PAGE),
        ("src/people/bob.md", "---\nname: Bob\nslug: 2024\n---\n"),
    ];
    let site = Site::new(ASTRO, &files);
    let (root, config) = (site.root.clone(), site.config.clone());
    let content = "---\nname: Ada\nslug: 2024\n---\n".to_string();
    let bob = site.at("src/people/bob.md");
    let kept = mobile::follow_filename_template(root, config, bob, content).expect("answer");
    assert_eq!(kept.problem, None);
    assert_eq!(site.short(&kept.path), "src/people/ada.md");
}
