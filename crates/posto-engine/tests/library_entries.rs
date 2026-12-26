//! The entries of content libraries, which are files of data as well as text, all
//! the way from the config to what's written.

use posto_backend::paths::PathExt as _;
use posto_backend::NativeIo;
use posto_core::project::detect::detect_project;
use posto_core::project::Project;
use posto_core::{FileEntry, FileGroup, SiteConfig};
use posto_engine::form::Form;
use posto_engine::mobile;
use posto_engine::schemas::Schemas;

struct Site {
    _dir: tempfile::TempDir,
    root: String,
    project: Project,
    config: SiteConfig,
}

impl Site {
    /// A site of `library`, with posts whose `author` `.posto/` says is one of
    /// `authors`.
    fn new(library: &str, files: &[(&str, &str)]) -> Self {
        let (name, version) = library.split_once(' ').expect("a version");
        let package = format!(
            r#"{{"scripts": {{"dev": "next dev"}}, "dependencies": {{"next": "16", "zod": "^4.0.0", "{name}": "{version}"}}}}"#
        );
        let dir = tempfile::tempdir().expect("temp dir");
        let own = [
            ("package.json", package.as_str()),
            (
                ".posto/collections/posts.json",
                r#"{"fields": {"author": {"type": "reference", "options": {"collection": "authors", "value": "{id}"}}}}"#,
            ),
        ];
        for (path, content) in own.iter().chain(files) {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
            std::fs::write(path, content).expect("file");
        }
        let root = dir.path().canonicalize().expect("root").to_text();
        let project = Project::from(&detect_project(&root, &NativeIo).expect("project"));
        let config = Schemas::load(&root, &project, &NativeIo, None).config;
        Self {
            _dir: dir,
            config: (*config).clone(),
            root,
            project,
        }
    }

    fn at(&self, path: &str) -> String {
        format!("{}/{path}", self.root)
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.at(path)).expect(path)
    }

    fn files(&self) -> Vec<(Option<String>, FileEntry)> {
        let site = mobile::list_site(self.root.clone(), self.config.clone()).expect("listed");
        let files = site.groups.into_iter().flat_map(|group| group.files);
        files.map(|entry| (entry.collection, entry.file)).collect()
    }

    /// `collection: file` for all that's in one.
    fn listed(&self) -> Vec<String> {
        let short = |path: &str| path[self.root.len() + 1..].to_string();
        let files = self.files().into_iter();
        let mut listed: Vec<_> = files
            .filter_map(|(name, file)| Some(format!("{}: {}", name?, short(&file.path))))
            .collect();
        listed.sort();
        listed
    }

    /// What can be chosen for `author`.
    fn choices(&self) -> Vec<String> {
        let collection = |name: &str| {
            let mut content = self.config.content.iter();
            content.find(|entry| entry.name == name).expect(name)
        };
        let fields = &collection("posts").fields;
        let author = fields.iter().find(|field| field.name == "author");
        let options = mobile::reference_options(
            self.root.clone(),
            self.project.clone(),
            self.config.clone(),
            collection("authors").clone(),
            author.expect("author").clone(),
            self.files().into_iter().map(|(_, file)| file).collect(),
        );
        let mut options: Vec<_> = options.into_iter().map(|option| option.value).collect();
        options.sort();
        options
    }

    /// Opens, edits, adds, renames and deletes an author, whose files are in
    /// `folder` and end in `extension`.
    #[track_caller]
    fn try_authors(&self, folder: &str, extension: &str, renamed: &str) {
        // None of them is a library of images, which are Astro's.
        assert_eq!(self.config.media_libraries.iter().flatten().count(), 0);
        let path = format!("{folder}/jane.{extension}");
        let before = self.read(&path);
        let entry =
            posto_core::schema::matching::match_entry(&self.config, &self.root, &self.at(&path));
        let mut form = Form::frontmatter(&self.at(&path), &before, entry.cloned());
        assert_eq!((form.content(), form.body()), (before.clone(), None));
        let change = form.set_text(&["name".into()], "Janet").expect("editable");
        assert!(change.content.contains("Janet") && change.content.contains("./jane.png"));

        let group = FileGroup {
            path: self.at(folder),
            ..FileGroup::default()
        };
        let (root, project, config) = (&self.root, &self.project, &self.config);
        let made = mobile::create_file(root.clone(), project.clone(), config.clone(), group);
        let made = made.expect("made").path;
        assert_eq!(made, self.at(&format!("{folder}/untitled.{extension}")));
        assert!(std::fs::read_to_string(&made).unwrap().contains("Untitled"));

        let to = format!("janet.{extension}");
        let moved = mobile::rename_entry(
            root.clone(),
            project.clone(),
            config.clone(),
            self.at(&path),
            to.clone(),
        );
        let moved = moved.expect("an answer");
        assert_eq!(moved.problem, None);
        assert_eq!(moved.path, self.at(&format!("{folder}/{to}")));
        assert_eq!(std::fs::read_to_string(&moved.path).unwrap(), before);
        let posts = self.files().into_iter();
        let post = posts
            .filter(|(name, _)| name.as_deref() == Some("posts"))
            .map(|(_, file)| std::fs::read_to_string(file.path).unwrap())
            .next();
        assert!(post.as_ref().unwrap().contains(renamed), "{post:?}");

        let file = FileEntry {
            path: moved.path.clone(),
            ..FileEntry::default()
        };
        let deletion = mobile::entry_deletion(root.clone(), config.clone(), file.clone());
        mobile::delete_entry(file, deletion.folder).expect("deleted");
        assert!(!std::path::Path::new(&moved.path).exists());
    }
}

const POST: &str = "---\ntitle: X\nauthor: jane\n---\nText\n";
const JANE: &str = "name: Jane # her\navatar: ./jane.png\n";

#[test]
fn nuxt_content() {
    let config = "import { defineContentConfig, defineCollection, property } from '@nuxt/content'
        import { z } from 'zod'
        const person = z.object({ name: z.string(), avatar: property(z.string()).editor({ input: 'media' }) })
        export default defineContentConfig({ collections: {
          posts: defineCollection({ type: 'page', source: 'posts/**' }),
          authors: defineCollection({ type: 'data', source: 'authors/**', schema: person }),
        } })";
    let site = Site::new(
        "@nuxt/content ^3.0.0",
        &[
            ("content.config.ts", config),
            (
                "content/posts/1.x.md",
                &POST.replace("jane", "authors/jane"),
            ),
            ("content/posts/2.y.yml", "title: Y\npath: /own\n"),
            ("content/authors/jane.yml", JANE),
            ("content/authors/more/bob.json", "{\"name\": \"Bob\"}"),
            ("content/authors/jane.png", "png"),
        ],
    );
    assert_eq!(
        site.listed(),
        [
            "authors: content/authors/jane.yml",
            "authors: content/authors/more/bob.json",
            "posts: content/posts/1.x.md",
            "posts: content/posts/2.y.yml",
        ]
    );
    // What Nuxt Content calls the `stem`.
    assert_eq!(site.choices(), ["authors/jane", "authors/more/bob"]);
    site.try_authors("content/authors", "yml", "author: \"authors/janet\"");
}

#[test]
fn content_collections() {
    let config = r#"import { defineCollection, defineConfig } from "@content-collections/core";
        import { z } from "zod";
        const posts = defineCollection({ name: "posts", directory: "content/posts", include: "*.md", schema: z.object({ title: z.string(), content: z.string() }) });
        const authors = defineCollection({ name: "authors", directory: "content/authors", include: "**/*.yml", parser: "yaml", schema: z.object({ name: z.string(), avatar: z.string() }) });
        export default defineConfig({ content: [posts, authors] });"#;
    let site = Site::new(
        "@content-collections/core 0.15.0",
        &[
            ("content-collections.ts", config),
            ("content/posts/x.md", POST),
            ("content/authors/jane.yml", JANE),
            ("content/authors/more/index.yml", "name: More\n"),
            ("content/authors/other.json", "{}"),
        ],
    );
    assert_eq!(
        site.listed(),
        [
            "authors: content/authors/jane.yml",
            "authors: content/authors/more/index.yml",
            "posts: content/posts/x.md",
        ]
    );
    assert_eq!(site.choices(), ["jane", "more"]);
    site.try_authors("content/authors", "yml", "author: \"janet\"");
}

/// Astro would take these for a library of images: each has one beside it.
#[test]
fn velite() {
    let config = "import { defineConfig, s } from 'velite'
        export default defineConfig({ collections: {
          posts: { name: 'Post', pattern: 'posts/*.md', schema: s.object({ title: s.string() }) },
          authors: { name: 'Author', pattern: 'authors/*.yml', schema: s.object({ name: s.string(), avatar: s.image() }) },
        } })";
    let site = Site::new(
        "velite 0.4.0",
        &[
            ("velite.config.ts", config),
            ("content/posts/x.md", &POST.replace("jane", "authors/jane")),
            ("content/authors/jane.yml", JANE),
            ("content/authors/jane.png", "png"),
            ("content/authors/_draft.yml", "name: D\n"),
        ],
    );
    assert_eq!(
        site.listed(),
        [
            "authors: content/authors/jane.yml",
            "posts: content/posts/x.md"
        ]
    );
    assert_eq!(site.choices(), ["authors/jane"]);
    site.try_authors("content/authors", "yml", "author: \"authors/janet\"");
}

/// `meta.json` is a setting of the folder it's in.
#[test]
fn fumadocs() {
    let config = r#"import { defineDocs, defineCollections, defineConfig } from "fumadocs-mdx/config";
        import { z } from "zod";
        export const docs = defineDocs({ dir: "content/docs" });
        export const posts = defineCollections({ type: "doc", dir: "content/posts" });
        export const order = defineCollections({ type: "meta", dir: "content/posts" });
        export const authors = defineCollections({ type: "meta", dir: "content/authors", schema: z.object({ name: z.string(), avatar: z.string() }) });
        export default defineConfig();"#;
    let jane = "{ \"name\": \"Jane\",  \"avatar\": \"./jane.png\" }";
    let site = Site::new(
        "fumadocs-mdx ^15.0.0",
        &[
            ("source.config.ts", config),
            ("content/docs/index.mdx", "---\ntitle: Docs\n---\n"),
            ("content/docs/meta.json", "{\"pages\": [\"index\"]}"),
            ("content/posts/x.mdx", POST),
            ("content/posts/meta.json", "{}"),
            ("content/authors/jane.json", jane),
        ],
    );
    let names: Vec<_> = site
        .config
        .content
        .iter()
        .map(|entry| &entry.name)
        .collect();
    assert_eq!(names, ["docs", "posts", "authors"]);
    assert_eq!(
        site.listed(),
        [
            "authors: content/authors/jane.json",
            "docs: content/docs/index.mdx",
            "posts: content/posts/x.mdx",
        ]
    );
    assert_eq!(site.choices(), ["jane"]);
    site.try_authors("content/authors", "json", "author: \"janet\"");
}
