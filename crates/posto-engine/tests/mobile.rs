//! What the iOS and Android apps get for a site.

use posto_backend::paths::PathExt as _;
use posto_backend::NativeIo;
use posto_core::project::adapter::{ComponentRef, InvalidationScope};
use posto_core::project::detect::{detect_project, ProjectType};
use posto_core::project::routes::{RouteIndex, SiteFiles};
use posto_core::project::Project;
use posto_core::schema::matching::match_entry;
use posto_core::{DirFile, Field, FileEntry, FileGroup, PathKind, ProjectIo, SiteConfig};
use posto_engine::file_groups::{load_data_groups, load_physical_groups};
use posto_engine::media::image_library_assets::load_library;
use posto_engine::mobile::{
    self, CollectionPreferences, CreatedEntry, KnownEntry, MediaChanged, SidebarNode,
};
use posto_engine::notices::site_notices;
use posto_engine::schemas::Schemas;
use posto_engine::sidebar_tree::{sidebar_display_tree, with_folder_entries};
use serde_json::{json, Value};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The demo site's files, which live in the TypeScript.
struct DemoFiles(BTreeMap<String, String>);

impl ProjectIo for DemoFiles {
    fn path_exists(&self, path: &str, kind: Option<PathKind>) -> Result<bool, String> {
        let is_file = self.0.contains_key(path);
        let is_folder = || self.0.keys().any(|file| Path::new(file).starts_with(path));
        Ok(match kind {
            Some(PathKind::File) => is_file,
            Some(PathKind::Directory) => !is_file && is_folder(),
            None => is_file || is_folder(),
        })
    }

    fn read_text_file_optional(&self, path: &str) -> Result<Option<String>, String> {
        Ok(self.0.get(path).cloned())
    }

    fn list_dir_files_optional(
        &self,
        dir: &str,
        extensions: &[&str],
    ) -> Result<Option<Vec<DirFile>>, String> {
        let files: Vec<_> = self
            .0
            .keys()
            .filter_map(|path| {
                let inner = path.strip_prefix(dir)?.strip_prefix('/')?;
                let name = inner.rsplit('/').next()?;
                let (_, extension) = name.rsplit_once('.')?;
                extensions.contains(&extension).then(|| DirFile {
                    name: name.to_string(),
                    path: path.clone(),
                })
            })
            .collect();
        Ok((!files.is_empty()).then_some(files))
    }
}

fn ipc_source(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../packages/ipc/src")
        .join(name)
}

/// The demo has no Rust behind it, so it answers with what's recorded here.
/// `POSTO_RECORD=1 cargo test -p posto-engine --test mobile` writes it again;
/// then format it with `pnpm exec vp fmt packages/ipc`.
#[test]
fn the_demo_answers_what_rust_does() {
    const ROOT: &str = "/mock/site";
    let files = std::fs::read_to_string(ipc_source("demo-site.json")).expect("demo site");
    let io = DemoFiles(serde_json::from_str(&files).expect("files"));
    let project = mobile::load_project_from(ROOT, &io).expect("project");
    assert_eq!(project.error, None);
    let own = Project::from(&project.project);
    let document = format!("{ROOT}/src/blog/post.mdx");
    let list = mobile::list_components_from(ROOT, &own, &project.config, &document, &io)
        .expect("components");
    let refs: Vec<ComponentRef> = list.iter().map(|listed| listed.component.clone()).collect();
    let fields = mobile::component_fields_from(&own, &project.config, &refs, &io);
    let fields: BTreeMap<_, _> = refs
        .iter()
        .map(|component| &component.path)
        .zip(fields)
        .collect();
    let answers = json!({ "project": project, "components": list, "componentFields": fields });

    let path = ipc_source("demo-project.json");
    if std::env::var_os("POSTO_RECORD").is_some() {
        let text = serde_json::to_string_pretty(&answers).expect("json") + "\n";
        std::fs::write(&path, text).expect("written");
    }
    let recorded = std::fs::read_to_string(&path).expect("demo-project.json");
    let recorded: Value = serde_json::from_str(&recorded).expect("json");
    assert!(
        recorded == answers,
        "demo-project.json is out of date; record it again"
    );
}

struct Site {
    dir: tempfile::TempDir,
    root: String,
}

impl Site {
    fn new(files: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        for (path, content) in files {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
            std::fs::write(path, content).expect("file");
        }
        Self {
            root: dir.path().to_text(),
            dir,
        }
    }

    fn at(&self, path: &str) -> String {
        format!("{}/{path}", self.root)
    }
}

/// Every site in `POSTO_SITES` (separated by `:`) is read only.
///
/// `POSTO_SITES=~/Code/a:~/Code/b cargo test -p posto-engine --test mobile -- --ignored`
#[test]
#[ignore = "needs real sites"]
fn real_sites_get_what_desktop_has() {
    let sites = std::env::var("POSTO_SITES").expect("POSTO_SITES");
    for root in sites.split(':') {
        let sent = |value: Value| -> Value {
            serde_json::from_str(&value.to_string()).expect("what JavaScript sends back")
        };
        // As `SiteData::load` in the desktop app.
        let project = detect_project(root, &NativeIo).expect("project");
        let adapter = &Project::from(project.kind);
        let schemas = Schemas::load(root, adapter, &NativeIo, None);
        let mut groups = load_physical_groups(root, &schemas.config).expect("files");
        groups.extend(load_data_groups(root, Some(&schemas.config)));
        let shown = with_folder_entries(&groups, &schemas.config, root);
        let shown = shown.map(|shown| shown.into_iter().map(Cow::into_owned).collect());
        let shown: Vec<FileGroup> = shown.unwrap_or_else(|| groups.clone());

        let loaded = mobile::load_project(root.to_string()).expect("project");
        assert_eq!(loaded.project, project, "{root}");
        assert_eq!(loaded.error, schemas.error, "{root}");
        let config = sent(serde_json::to_value(&loaded.config).expect("json"));
        let config: SiteConfig = serde_json::from_value(config).expect("config");
        assert_eq!(config, *schemas.config, "{root}");

        let listing = mobile::list_site(root.to_string(), config.clone()).expect("files");
        let listed = listing.groups;
        let tree = sidebar_display_tree(&groups, Some(&schemas.config), root);
        let labels: Vec<_> = tree.iter().map(|node| &node.display.group.label).collect();
        let shown_labels: Vec<_> = listing
            .sidebar
            .nodes
            .iter()
            .map(|node| &node.label)
            .collect();
        assert_eq!(shown_labels, labels, "{root}");
        assert_eq!(listed.len(), shown.len(), "{root}");
        let (mut files, mut owned) = (Vec::new(), 0);
        for (mobile, desktop) in listed.iter().zip(&shown) {
            assert_eq!(
                (&mobile.path, &mobile.label),
                (&desktop.path, &desktop.label)
            );
            assert_eq!(mobile.files.len(), desktop.files.len(), "{}", desktop.path);
            for (entry, file) in mobile.files.iter().zip(&desktop.files) {
                let without_folder = FileEntry {
                    folder: None,
                    ..entry.file.clone()
                };
                assert_eq!(without_folder, *file);
                let owner = match &desktop.data_collection {
                    Some(name) => Some(name.clone()),
                    None => match_entry(&schemas.config, root, &file.path).map(|c| c.name.clone()),
                };
                assert_eq!(entry.collection, owner, "{}", file.path);
                owned += usize::from(owner.is_some());
                files.push(file.key().to_string());
            }
        }
        let index = RouteIndex::new(
            adapter.file_routes(&SiteFiles {
                root,
                config: &schemas.config,
                groups: &groups,
                io: &NativeIo,
            }),
            &[],
        );
        let mut routes = 0;
        for file in &files {
            let ask = |file: &str| {
                let root = root.to_string();
                mobile::page_of_file(root, (&project).into(), config.clone(), file.to_string())
            };
            let page = ask(file).expect("page");
            let desktop = index.routes_of(file).into_iter().next();
            let desktop = desktop.map(|page| (page.route, page.certain));
            assert_eq!(page.map(|page| (page.route, page.certain)), desktop);
            routes += usize::from(desktop.is_some());
        }
        println!(
            "{root}: {:?}, {} collections, {} files ({owned} in a collection), {} routes",
            project.kind,
            config.content.len(),
            files.len(),
            routes
        );
    }
}

const POSTS: &str = r#"{"path":"content/posts","filename":"{fields.title|slug}.md",
    "exclude":["**/_index.md"],"fields":{"title":{"type":"string","label":"Title"}}}"#;

fn hugo_site() -> Site {
    Site::new(&[
        ("hugo.toml", "baseURL = 'https://example.com/'\n"),
        (".posto/index.json", r#"{"frontmatter":"toml"}"#),
        (".posto/collections/posts.json", POSTS),
        ("content/posts/_index.md", "+++\ntitle = 'All'\n+++\n"),
        ("content/posts/one.md", "+++\ntitle = 'One'\n+++\n"),
    ])
}

fn loaded(site: &Site) -> SiteConfig {
    let project = mobile::load_project(site.root.clone()).expect("project");
    assert_eq!(project.error, None);
    project.config
}

#[test]
fn a_site_comes_with_everything_it_defines() {
    let site = hugo_site();
    let project = mobile::load_project(site.root.clone()).expect("project");
    assert_eq!(project.project.kind, ProjectType::Hugo);
    assert_eq!(project.config.content[0].name, "posts");
    assert!(project.has_derived);
    assert!(!project.capabilities.component_blocks);
    let json = serde_json::to_value(&project).expect("json");
    assert_eq!(json["frontmatter"], "toml");
    assert_eq!(json["project"]["type"], "hugo");
    assert_eq!(
        json["config"]["layout"]["staticFolders"][0]["path"],
        "static"
    );
    let ask = |file: &str| {
        let (root, config) = (site.root.clone(), project.config.clone());
        mobile::page_of_file(root, ProjectType::Hugo.into(), config, site.at(file)).expect("page")
    };
    let page = ask("content/posts/one.md").expect("page");
    assert_eq!(page.route.trim_end_matches('/'), "/posts/one");
    let (root, config) = (site.root.clone(), project.config.clone());
    let file = mobile::file_of_page(root, ProjectType::Hugo.into(), config, page.route);
    assert_eq!(file.expect("file"), Some(site.at("content/posts/one.md")));
    let ignored = json["watch"]["ignore"].as_array().expect("rules");
    assert!(ignored.iter().any(|rule| rule["path"] == "public"));

    // What a client sends back is what it was given.
    let sent: SiteConfig = serde_json::from_value(json["config"].clone()).expect("config");
    assert_eq!(sent, project.config);
}

#[test]
fn unreadable_settings_are_an_error_beside_the_rest() {
    let site = hugo_site();
    let path = site.dir.path().join(".posto/collections/posts.json");
    std::fs::write(path, [0xff, 0xfe, 0x00]).expect("written");
    let project = mobile::load_project(site.root.clone()).expect("project");
    assert!(project.error.is_some());
    assert_eq!(project.project.kind, ProjectType::Hugo);
}

#[test]
fn files_come_with_the_collection_they_belong_to() {
    let site = hugo_site();
    let authors = r#"{"dataFile":"data/authors.yaml","fields":{"name":{"type":"string"}}}"#;
    for (path, content) in [
        ("data/authors.yaml", "ada:\n  name: Ada\n"),
        (".posto/collections/authors.json", authors),
    ] {
        let path = site.dir.path().join(path);
        std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
        std::fs::write(path, content).expect("file");
    }
    let project = mobile::load_project(site.root.clone()).expect("project");
    assert_eq!(project.new_entry_folders["posts"], "content/posts");
    assert!(!project.new_entry_folders.contains_key("_index"));

    let listing = mobile::list_site(site.root.clone(), project.config.clone()).expect("listed");
    let groups = listing.groups;
    let group = |path: &str| {
        let path = site.at(path);
        groups
            .iter()
            .find(|group| group.path == path)
            .expect("group")
    };
    let posts = group("content/posts");
    assert_eq!(posts.collection.as_deref(), Some("posts"));
    let owners: BTreeMap<_, _> = posts
        .files
        .iter()
        .map(|entry| (entry.file.name.as_str(), entry.collection.as_deref()))
        .collect();
    assert_eq!(owners["one.md"], Some("posts"));
    // The page of the folder itself goes by its name.
    let section = &group("content").files[0];
    assert_eq!(section.file.path, site.at("content/posts/_index.md"));
    assert_eq!(section.file.name, "posts");
    assert_eq!(section.collection.as_deref(), Some("_index"));
    let data = group("data/authors.yaml");
    assert_eq!(data.data_collection.as_deref(), Some("authors"));
    assert_eq!(data.files[0].file.title.as_deref(), Some("Ada"));
    assert_eq!(data.files[0].collection.as_deref(), Some("authors"));

    let paths = vec![site.at("content/posts/new.md"), site.at("content/new.md")];
    let matches = mobile::match_files(site.root.clone(), project.config, paths);
    let matches: Vec<_> = matches.iter().map(|at| at.collection.as_deref()).collect();
    assert_eq!(matches, [Some("posts"), Some("_pages")]);
}

#[test]
fn a_changed_file_says_what_to_read_again() {
    let site = hugo_site();
    let config = loaded(&site);
    let affected = |path: &str| {
        let paths = vec![site.at(path)];
        mobile::affected_by(
            site.root.clone(),
            ProjectType::Hugo.into(),
            config.clone(),
            paths,
        )
    };
    assert_eq!(
        affected(".posto/collections/posts.json"),
        [InvalidationScope::DerivedConfig]
    );
    assert!(affected("hugo.toml").contains(&InvalidationScope::ProjectType));
    // Its fields are part of what the section's are taken from.
    let fields = [InvalidationScope::DerivedConfig];
    assert_eq!(affected("content/posts/one.md"), fields);
    assert_eq!(affected("static/a.jpg"), []);
}

#[test]
fn links_to_a_renamed_page_follow_it() {
    let site = Site::new(&[
        ("hugo.toml", "baseURL = 'https://example.com/'\n"),
        ("content/posts/one.md", "+++\ntitle = 'One'\n+++\n"),
        ("content/about.md", "+++\n+++\n{{< ref \"posts/one\" >}}\n"),
        (
            "content/links.md",
            "+++\n+++\n{{< ref \"../posts/one\" >}}\n",
        ),
    ]);
    let config = loaded(&site);
    let path = site.at("content/posts/one.md");
    let name = "two.md".to_string();
    let renamed = mobile::rename_entry(
        site.root.clone(),
        ProjectType::Hugo.into(),
        config,
        path,
        name,
    )
    .unwrap();
    assert_eq!(renamed.path, site.at("content/posts/two.md"));
    let problem = renamed.problem.expect("a link that stays");
    assert!(problem.contains("content/links.md") && !problem.contains("about.md"));
    let about = std::fs::read_to_string(site.at("content/about.md")).unwrap();
    assert!(about.contains("ref \"posts/two\""), "{about}");
}

/// Collections that follow from folders change with them.
#[test]
fn a_new_folder_can_be_a_collection() {
    let site = Site::new(&[
        ("eleventy.config.js", "export default () => {};"),
        ("posts/one.md", "---\ntitle: One\n---\n"),
        ("posts/two.md", "---\ntitle: Two\n---\n"),
        ("notes/first.md", "---\ntitle: First\n---\n"),
        ("notes/a.jpg", ""),
    ]);
    let config = loaded(&site);
    let derives = |path: &str| {
        let kind = Project::from(ProjectType::Eleventy);
        mobile::affected_by(site.root.clone(), kind, config.clone(), vec![site.at(path)])
            .contains(&InvalidationScope::DerivedConfig)
    };
    assert!(derives("notes/first.md") && derives("notes") && derives("gone/a.md"));
    assert!(!derives("posts/one.md") && !derives("notes/a.jpg") && !derives("notes/gone.jpg"));
}

#[test]
fn a_documents_components_are_found_through_its_imports() {
    let card = "---\ninterface Props { title: string }\n---\n<slot />\n";
    let paths = r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#;
    let site = Site::new(&[
        ("astro.config.mjs", "export default {}"),
        ("tsconfig.json", paths),
        ("src/components/Card.astro", card),
    ]);
    let imported = mobile::imported_components(
        site.root.clone(),
        ProjectType::Astro.into(),
        SiteConfig::default(),
        site.at("src/content/posts/a.mdx"),
        vec![
            "import Card from '../../components/Card.astro';".into(),
            "import Aliased from '@/components/Card.astro';".into(),
            "import { nothing } from './missing';".into(),
        ],
    );
    assert_eq!(imported.keys().collect::<Vec<_>>(), ["Aliased", "Card"]);
    for component in imported.values() {
        assert_eq!(component.path, site.at("src/components/Card.astro"));
        let schema = component.schema.as_ref().expect("schema");
        assert_eq!(schema.fields[0].name, "title");
    }
}

/// They're nothing to import, and mobile's editor keeps them as they are.
#[test]
fn shortcodes_are_not_components_there() {
    let hugo = Site::new(&[
        ("hugo.toml", "title = 'x'"),
        (
            "layouts/_shortcodes/note.html",
            "{{ .Get \"kind\" }}{{ .Inner }}",
        ),
    ]);
    let config = "export default (c) => { c.addShortcode('user', (name) => name); };";
    let eleventy = Site::new(&[("eleventy.config.js", config)]);
    for (site, kind) in [(hugo, ProjectType::Hugo), (eleventy, ProjectType::Eleventy)] {
        let project = mobile::load_project(site.root.clone()).expect("project");
        assert_eq!(project.project.kind, kind);
        assert!(!project.capabilities.component_blocks);
        let document = site.at("content/a.md");
        let (root, own) = (site.root.clone(), Project::from(kind));
        let config = SiteConfig::default();
        let listed =
            mobile::list_components(root.clone(), own.clone(), config.clone(), document.clone());
        assert_eq!(listed.expect("components"), []);
        let statements = vec!["import note from './note';".to_string()];
        let imported =
            mobile::imported_components(root, own.clone(), config.clone(), document, statements);
        assert!(imported.is_empty());
        let shortcode = ComponentRef {
            name: "figure".into(),
            path: String::new(),
            export: None,
        };
        assert_eq!(
            mobile::component_fields(own, config, vec![shortcode]),
            [None]
        );
    }
}

/// In the order and by the labels that the sidebar has.
#[test]
fn references_offer_the_entries_a_collection_has() {
    let site = Site::new(&[
        ("src/authors/Ada Lovelace.md", "---\ntitle: Ada\n---\n"),
        ("src/authors/bob.md", "---\ntitle: Bob\nslug: robert\n---\n"),
        ("src/authors/drafts/c.md", "---\ntitle: C\n---\n"),
    ]);
    let config: SiteConfig = serde_json::from_value(json!({ "content": [{
        "name": "authors", "path": "src/authors", "include": ["**/*.md"],
        "exclude": ["drafts/**"], "pinned": ["bob.md"], "entryName": "By {title}",
        "fields": [{"name": "title", "type": "string", "required": true}]
    }] }))
    .expect("config");
    let field = |options: Value| -> Field {
        let field = json!({ "name": "author", "type": "reference", "options": options });
        serde_json::from_value(field).expect("field")
    };
    let listing = mobile::list_site(site.root.clone(), config.clone()).expect("listed");
    // As JavaScript hands them back.
    let files = listing.groups.iter().flat_map(|group| &group.files);
    let files = serde_json::to_value(files.collect::<Vec<_>>()).expect("json");
    let files: Vec<FileEntry> = serde_json::from_value(files).expect("files");
    let offered = |project: ProjectType, field: &Field| {
        let (root, collection) = (site.root.clone(), config.content[0].clone());
        let options = mobile::reference_options(
            root,
            project.into(),
            config.clone(),
            collection,
            field.clone(),
            files.clone(),
        );
        let options = options.into_iter();
        options
            .map(|option| (option.value, option.label))
            .collect::<Vec<_>>()
    };
    let pair = |value: &str, label: &str| (value.to_string(), label.to_string());
    let by_id = field(json!({ "collection": "authors", "idScheme": "framework" }));
    assert_eq!(
        offered(ProjectType::Astro, &by_id),
        [pair("robert", "By Bob"), pair("ada-lovelace", "By Ada")]
    );
    let by_path = field(json!({ "collection": "authors" }));
    assert_eq!(
        offered(ProjectType::Generic, &by_path)[0],
        pair("src/authors/bob.md", "By Bob")
    );

    let create = |field: &Field| {
        let values = json!({ "title": "Eve" }).as_object().cloned();
        mobile::create_referenced_entry(
            site.root.clone(),
            ProjectType::Astro.into(),
            config.clone(),
            "authors".into(),
            field.clone(),
            values.expect("values"),
        )
    };
    let made = create(&by_path).expect("made");
    assert!(made.value.starts_with("src/authors/"), "{}", made.value);
    assert!(Path::new(&site.at(&made.value)).exists());
}

#[test]
fn new_files_have_the_sites_frontmatter() {
    let site = hugo_site();
    let config = loaded(&site);
    let group = FileGroup {
        path: site.at("content/posts"),
        ..FileGroup::default()
    };
    let made = |entry: CreatedEntry| (std::fs::read_to_string(&entry.path).expect("made"), entry);
    let kind = Project::from(ProjectType::Hugo);
    let file = mobile::create_file(site.root.clone(), kind.clone(), config.clone(), group);
    let (content, file) = made(file.expect("a file"));
    assert_eq!(file.path, site.at("content/posts/untitled.md"));
    // What Hugo starts a page with, in the site's format.
    let start = "+++\ntitle = \"Untitled\"\ndate = 20";
    assert!(content.starts_with(start), "{content}");
    assert!(content.ends_with("draft = true\n+++\n"));

    let entry = |collection: &str| {
        let values = json!({ "title": "One" });
        let values = values.as_object().cloned().expect("values");
        let (root, config) = (site.root.clone(), config.clone());
        let field = json!({ "name": "post", "type": "reference" });
        let field = serde_json::from_value(field).expect("field");
        mobile::create_referenced_entry(
            root,
            kind.clone(),
            config,
            collection.into(),
            field,
            values,
        )
    };
    // `one.md` is taken.
    let made = entry("posts").expect("entry");
    assert_eq!(made.value, "content/posts/one-2.md");
    assert!(Path::new(&site.at(&made.value)).exists());
    assert!(entry("x").is_err() && entry("_index").is_err());
}

/// `name: type` for each field, with where an inherited value is from.
fn shown(fields: &[Field]) -> Vec<String> {
    let shown = fields.iter().map(|field| {
        let list = if field.is_list() { "[]" } else { "" };
        let inherited = field.options.inherited.as_ref();
        let inherited = inherited.map(|given| {
            let value = given.value.as_ref();
            let value = value.map_or("?".to_string(), Value::to_string);
            format!(" = {value} from {}", given.source)
        });
        let inherited = inherited.unwrap_or_default();
        format!("{}: {}{list}{inherited}", field.name, field.kind)
    });
    shown.collect()
}

fn fields_of(site: &Site, config: &SiteConfig, path: &str, content: &str) -> Vec<String> {
    let path = site.at(path);
    let entry = match_entry(config, &site.root, &path).cloned();
    let form = mobile::form_fields(site.root.clone(), entry, path, content.into(), None);
    assert_eq!(form.error, None);
    shown(&form.fields)
}

#[test]
fn a_form_has_the_fields_that_fit_its_file() {
    let post = "---\ntitle: A\ntags: [a, b]\nweight: 1\n---\n";
    let site = Site::new(&[
        ("hugo.toml", "baseURL = 'https://example.com/'\n"),
        (
            "content/posts/_index.md",
            "---\ntitle: All\ncascade:\n  weight: 5\n---\n",
        ),
        ("content/posts/one.md", post),
        ("content/posts/two.md", post),
    ]);
    let config = loaded(&site);
    let fields = |content: &str| {
        let mut fields = fields_of(&site, &config, "content/posts/one.md", content);
        fields.retain(|field| {
            let name = field.split(':').next().unwrap_or(field);
            ["title", "tags", "weight", "own"].contains(&name)
        });
        fields.sort();
        fields
    };
    let weight = "weight: number = 5 from content/posts/_index.md";
    let usual = ["tags: string[]", "title: string", weight];
    assert_eq!(fields(post), usual);
    // Values of other kinds, and one that no form can edit.
    let other = "---\r\ntitle: A\r\ntags: a\r\nweight: [[1], [2]]\r\nown: true\r\n---\r\n";
    let fitted = [
        "own: boolean",
        "tags: string[]",
        "title: string",
        "weight: unsupported[]",
    ];
    assert_eq!(fields(other), fitted);
    // In no collection, a file's own values say what there is.
    let own = fields_of(&site, &SiteConfig::default(), "a.md", post);
    assert_eq!(own, ["title: string", "tags: string[]", "weight: number"]);
    let broken = "---\ntitle: [\n---\n".to_string();
    let form = mobile::form_fields(site.root.clone(), None, site.at("a.md"), broken, None);
    assert!(form.error.is_some());
}

#[test]
fn a_form_for_an_entry_of_a_data_file_has_its_collections_fields() {
    let collection = serde_json::from_value(json!({
        "name": "people", "dataFile": { "path": "people.yml", "format": "yaml" },
        "fields": [{ "name": "name", "type": "string" }, { "name": "born", "type": "date" }]
    }));
    let entry = json!({ "collection": "people", "id": "ada", "path": ["ada"], "format": "yaml" });
    let form = mobile::form_fields(
        "/site".into(),
        Some(collection.expect("collection")),
        "/site/people.yml".into(),
        "ada:\n  name: Ada\n".into(),
        Some(KnownEntry {
            entry: serde_json::from_value(entry).expect("entry"),
            text: Some("ada:\n  name: A\n".into()),
            edited: true,
        }),
    );
    assert_eq!(shown(&form.fields), ["name: string", "born: date"]);
}

/// A site in two languages, whose trips are folders with a picture each.
fn trips() -> Site {
    let trip = "---\ntitle: \"{{ .Name }}\"\nid: \"{{ .File.UniqueID }}\"\n---\n";
    Site::new(&[
        (
            "hugo.toml",
            "baseURL = '/'\n[languages.en]\nweight = 1\n[languages.fr]\nweight = 2\n",
        ),
        ("archetypes/trips/index.md", trip),
        ("archetypes/trips/cover.jpg", "picture"),
        ("content/_index.md", "---\ntitle: Home\n---\n"),
        ("content/trips/_index.md", "---\ntitle: Trips\n---\n"),
        ("content/trips/rome/index.md", "---\ntitle: Rome\n---\n"),
        ("content/trips/rome/index.fr.md", "---\ntitle: Rome\n---\n"),
        ("content/trips/rome/more/a.jpg", "picture"),
        ("content/trips/oslo/index.md", "---\ntitle: Oslo\n---\n"),
        ("content/notes/a.md", "---\ntitle: A\n---\n"),
        ("content/notes/a.fr.md", "---\ntitle: A\n---\n"),
    ])
}

#[test]
fn an_entry_that_is_a_folder_is_listed_as_one_and_made_with_its_files() {
    let site = trips();
    let config = loaded(&site);
    let listing = mobile::list_site(site.root.clone(), config.clone()).expect("listed");
    let groups = listing.groups;
    let group = groups
        .iter()
        .find(|group| group.path == site.at("content/trips"));
    let group = group.expect("trips");
    let listed: Vec<_> = group.files.iter().map(|entry| &entry.file).collect();
    let names: Vec<_> = listed.iter().map(|file| file.name.as_str()).collect();
    assert_eq!(names, ["oslo", "rome", "rome (fr)"]);
    let folder = Some(site.at("content/trips/oslo"));
    assert_eq!(listed[0].folder, folder);
    let paths = vec![site.at("content/trips/oslo/index.md")];
    let place = mobile::match_files(site.root.clone(), config.clone(), paths).remove(0);
    assert_eq!(
        (place.collection.as_deref(), place.folder),
        (Some("trips"), folder)
    );

    let group = FileGroup {
        path: site.at("content/trips"),
        ..FileGroup::default()
    };
    let made = mobile::create_file(site.root.clone(), ProjectType::Hugo.into(), config, group);
    let made = made.expect("made");
    assert_eq!(made.path, site.at("content/trips/untitled/index.md"));
    let copied = std::fs::read_to_string(site.at("content/trips/untitled/cover.jpg"));
    assert_eq!(copied.expect("copied"), "picture");
    assert_eq!(made.notices.len(), 1);
    assert!(made.notices[0].contains("{{ .File.UniqueID }}"));
}

/// A list whose entries go by their place gets no `id`.
#[test]
fn entries_of_data_files_are_made_and_deleted_in_place() {
    let people = "# Who\n- name: Ada # first\n- name: Bob\n";
    let site = Site::new(&[
        ("_config.yml", "title: Site\n"),
        ("_data/people.yml", people),
    ]);
    let config = loaded(&site);
    let groups = || {
        let listing = mobile::list_site(site.root.clone(), config.clone());
        listing.expect("listed").groups
    };
    let listed = groups();
    let group = listed.iter().find(|group| group.data_collection.is_some());
    let group = group.expect("people");
    let asked = FileGroup {
        path: group.path.clone(),
        data_collection: group.data_collection.clone(),
        ..FileGroup::default()
    };
    let kind = Project::from(ProjectType::Jekyll);
    let made = mobile::create_file(site.root.clone(), kind, config.clone(), asked);
    let made = made.expect("made").data_entry.expect("an entry");
    let read = || std::fs::read_to_string(site.at("_data/people.yml")).expect("people");
    let added = read();
    let added = added.strip_prefix(people).expect("the others stay");
    assert!(added == "- name: \"Untitled\"\n", "{added}");
    let after = groups();
    let mut files = after.iter().flat_map(|group| &group.files);
    let made = files.find(|entry| {
        let entry = entry.file.data_entry.as_ref();
        entry == Some(&made)
    });
    mobile::delete_entry(made.expect("listed").file.clone(), None).expect("deleted");
    assert_eq!(read(), people);
}

#[test]
fn renaming_an_entry_takes_all_of_it_along() {
    let site = trips();
    let config = loaded(&site);
    let rename = |path: &str, name: &str| {
        let (root, config) = (site.root.clone(), config.clone());
        let done = mobile::rename_entry(
            root,
            ProjectType::Hugo.into(),
            config,
            site.at(path),
            name.into(),
        );
        done.expect("answer")
    };
    let exists = |path: &str| Path::new(&site.at(path)).exists();
    let renamed = rename("content/trips/rome/index.md", "roma");
    assert_eq!(renamed.path, site.at("content/trips/roma/index.md"));
    assert_eq!(renamed.place.folder, Some(site.at("content/trips/roma")));
    assert_eq!(renamed.problem, None);
    assert!(exists("content/trips/roma/more/a.jpg") && !exists("content/trips/rome"));

    let taken = rename("content/trips/roma/index.md", "oslo");
    assert_eq!(taken.path, site.at("content/trips/roma/index.md"));
    let problem = taken.problem.as_deref();
    assert_eq!(problem, Some("A folder named oslo already exists."));
    let outside = rename("content/trips/roma/index.md", "../roma");
    assert!(outside.problem.expect("problem").contains("can't contain"));

    let note = rename("content/notes/a.md", "b.md");
    assert_eq!(note.path, site.at("content/notes/b.md"));
    assert!(exists("content/notes/b.fr.md") && !exists("content/notes/a.fr.md"));
}

#[test]
fn a_name_follows_its_template() {
    let site = hugo_site();
    let config = loaded(&site);
    let (one, two) = (
        site.at("content/posts/one.md"),
        site.at("content/posts/two.md"),
    );
    let follow = |path: &str, title: &str| {
        let content = format!("+++\ntitle = '{title}'\n+++\n");
        let (root, config) = (site.root.clone(), config.clone());
        mobile::follow_filename_template(root, config, path.into(), content).expect("answer")
    };
    assert_eq!(follow(&one, "One").path, one);
    assert_eq!(follow(&one, "Two").path, two);
    std::fs::write(&one, "+++\n+++\n").expect("file");
    let taken = follow(&one, "Two");
    assert_eq!(taken.path, one);
    assert_eq!(
        taken.problem.as_deref(),
        Some("A file named two.md already exists.")
    );
    let regenerate = |content: &str| {
        let (root, config) = (site.root.clone(), config.clone());
        let (content, template) = (content.to_string(), "{fields.title|slug}-x.md".to_string());
        let kind = Project::from(ProjectType::Hugo);
        mobile::regenerate_filename(root, kind, config, two.clone(), content, template)
    };
    let broken = regenerate("+++\ntitle = \n+++\n").expect("answer");
    assert!(broken.problem.expect("problem").starts_with("Fix the file"));
    let renamed = regenerate("+++\ntitle = 'New'\n+++\n").expect("answer");
    assert_eq!(renamed.path, site.at("content/posts/new-x.md"));
}

#[test]
fn a_jekyll_post_keeps_its_date_and_one_without_is_reported() {
    let site = Site::new(&[
        ("_config.yml", "title: Site\n"),
        ("_posts/2024-01-05-a.md", "---\ntitle: A\n---\n"),
        ("_posts/lost.md", "---\ntitle: Lost\n---\n"),
    ]);
    let project = mobile::load_project(site.root.clone()).expect("project");
    let diagnostics = project.config.diagnostics.clone().expect("diagnostics");
    assert_eq!(diagnostics[0].code, "undated-post");
    assert!(diagnostics[0].message.contains("_posts/lost.md"));
    let renamed = mobile::rename_entry(
        site.root.clone(),
        ProjectType::Jekyll.into(),
        project.config,
        site.at("_posts/2024-01-05-a.md"),
        "b.md".into(),
    );
    let renamed = renamed.expect("answer");
    assert_eq!(renamed.path, site.at("_posts/2024-01-05-b.md"));
}

#[test]
fn deleting_an_entry_says_what_else_goes() {
    let site = trips();
    let config = loaded(&site);
    let ask = |path: &str| {
        let file = FileEntry {
            path: site.at(path),
            ..FileEntry::default()
        };
        mobile::entry_deletion(site.root.clone(), config.clone(), file)
    };
    let rome = ask("content/trips/rome/index.md");
    let question = rome.question.expect("question");
    assert_eq!(question.title, "Delete rome?");
    assert!(question.message.contains("index.fr.md, more/a.jpg"));
    // Only one language of it.
    let french = ask("content/trips/rome/index.fr.md");
    assert_eq!((french.folder, french.question), (None, None));
    let oslo = ask("content/trips/oslo/index.md");
    assert!(oslo.folder.is_some() && oslo.question.is_none());

    let delete = |path: &str, folder| {
        let path = site.at(path);
        let file = FileEntry {
            path,
            ..FileEntry::default()
        };
        mobile::delete_entry(file, folder)
    };
    delete("content/trips/rome/index.md", rome.folder).expect("deleted");
    assert!(!Path::new(&site.at("content/trips/rome")).exists());
    delete("content/notes/a.md", ask("content/notes/a.md").folder).expect("deleted");
    assert!(!Path::new(&site.at("content/notes/a.md")).exists());
    assert!(Path::new(&site.at("content/notes/a.fr.md")).exists());
}

#[test]
fn settings_are_saved_beside_what_a_file_has() {
    let site = hugo_site();
    let posts = ".posto/collections/posts.json";
    let read = |path: &str| -> Value {
        let text = std::fs::read_to_string(site.at(path)).expect("settings");
        serde_json::from_str(&text).expect("json")
    };
    let schema = serde_json::from_value(json!({
        "template": "{fields.name}", "editBehavior": "manual"
    }))
    .expect("schema");
    let root = || site.root.clone();
    mobile::save_field_template(root(), "posts".into(), vec!["title".into()], Some(schema))
        .expect("saved");
    assert_eq!(
        read(posts)["fields"]["title"],
        json!({ "type": "string", "label": "Title", "template": "{fields.name}", "editBehavior": "manual" })
    );
    let preferences = CollectionPreferences {
        display_name: Some("Writing".into()),
        ..CollectionPreferences::default()
    };
    mobile::save_collection_preferences(root(), "posts".into(), preferences).expect("saved");
    let updated = read(posts);
    let preferences = mobile::collection_preferences(updated.to_string());
    assert_eq!(preferences.display_name.as_deref(), Some("Writing"));
    assert_eq!(updated["path"], "content/posts");
    mobile::save_collection_order(root(), vec!["posts".into()]).expect("saved");
    let index = read(".posto/index.json");
    assert_eq!(index["collections"]["order"], json!(["posts"]));
    assert_eq!(index["frontmatter"], "toml");
}

/// Phones and desktop list the same ones, whoever is looking.
#[test]
fn a_site_comes_with_what_is_wrong_with_it() {
    let site = Site::new(&[
        (".posto/index.json", r#"{"project": "gatsby", "colour": 1}"#),
        (".posto/collections/posts.json", r#"{"path": "gone"}"#),
    ]);
    let notices = |site: &Site| {
        let project = mobile::load_project(site.root.clone()).expect("project");
        let info = detect_project(&site.root, &NativeIo).expect("project");
        let adapter = &Project::from(info.kind);
        let schemas = Schemas::load(&site.root, adapter, &NativeIo, None);
        assert_eq!(project.notices, site_notices(&info, &schemas, &[]));
        project.notices
    };
    let codes: Vec<_> = notices(&site)
        .into_iter()
        .map(|notice| {
            assert!(notice.is_shown(false), "{notice:?}");
            notice.diagnostic.code
        })
        .collect();
    assert_eq!(
        codes,
        ["project-type", "bad-value", "unknown-key", "missing-place"]
    );

    // What can't be read is one of them, and what's only technical is told apart.
    std::fs::write(site.at(".posto/collections/posts.json"), [0xff]).expect("written");
    assert_eq!(notices(&site)[0].diagnostic.code, "unreadable");
    let schema = "z.object({ author: reference(process.env.AUTHORS) })";
    let site = Site::new(&[
        ("package.json", r#"{"dependencies": {"astro": "^6"}}"#),
        ("src/content/posts/a.md", "---\nauthor: jane\n---\n"),
        (
            "src/content.config.ts",
            &format!(
                "import {{ defineCollection, reference, z }} from 'astro:content';\n\
                 import {{ glob }} from 'astro/loaders';\n\
                 const loader = glob({{ pattern: '**/*.md', base: 'src/content/posts' }});\n\
                 export const collections = {{ posts: defineCollection({{ loader, schema: {schema} }}) }};\n"
            ),
        ),
    ]);
    let found = notices(&site);
    let mut reference = found
        .iter()
        .filter(|found| found.diagnostic.code == "unresolved-reference");
    let reference = reference.next().expect("which collection isn't known");
    assert!(reference.technical && !reference.is_shown(false) && reference.is_shown(true));
}

/// It used to start afresh, so a comma too many cost the site all of its
/// settings.
#[test]
fn settings_that_cannot_be_read_are_not_saved_over() {
    const INDEX: &str = ".posto/index.json";
    const POSTS_FILE: &str = ".posto/collections/posts.json";
    let save = |site: &Site| {
        let (root, name) = (|| site.root.clone(), || "posts".to_string());
        [
            mobile::save_collection_order(root(), vec![name()]),
            mobile::save_collection_preferences(root(), name(), CollectionPreferences::default()),
            mobile::save_field_template(root(), name(), vec!["title".into()], None),
        ]
    };
    let malformed = r#"{"project": "hugo", "dev": {"command": "make"},}"#;
    let newer = r#"{"version": 99, "project": "hugo"}"#;
    for index in [malformed, newer] {
        let site = Site::new(&[(INDEX, index), (POSTS_FILE, POSTS)]);
        for saved in save(&site) {
            assert!(saved.expect_err("refused").contains(INDEX));
        }
        for (path, content) in [(INDEX, index), (POSTS_FILE, POSTS)] {
            let now = std::fs::read_to_string(site.at(path)).expect("settings");
            assert_eq!(now, content);
        }
    }
    let site = Site::new(&[(INDEX, "{}"), (POSTS_FILE, "{\"path\": \"posts\"")]);
    let [order, preferences, template] = save(&site);
    order.expect("its own file is fine");
    assert!(preferences.is_err() && template.is_err());
    let now = std::fs::read_to_string(site.at(POSTS_FILE)).expect("settings");
    assert_eq!(now, "{\"path\": \"posts\"");
}

/// Entries come back from JavaScript as they were listed, after the file changed.
#[test]
fn data_entries_are_found_where_they_are_by_now() {
    let nav =
        "- label: Home\n  url: /\n- label: About\n  url: /about\n- label: Blog\n  url: /blog\n";
    let site = Site::new(&[("nav.yml", nav)]);
    let config: SiteConfig = serde_json::from_value(json!({
        "content": [{
            "name": "nav", "path": "nav.yml", "fields": [{"name": "label", "type": "string"}],
            "dataFile": {"path": "nav.yml", "format": "yaml", "positional": true}
        }]
    }))
    .expect("config");
    let listed = mobile::list_site(site.root.clone(), config.clone()).expect("listed");
    let group = listed
        .groups
        .into_iter()
        .find(|group| group.data_collection.is_some());
    let files = serde_json::to_value(group.expect("a data file").files).expect("json");
    // JavaScript only has doubles.
    let file = |index: usize| -> FileEntry {
        fn no_big_numbers(value: &Value) -> bool {
            match value {
                Value::Number(number) => number.as_u64().is_some_and(|number| number < 1 << 53),
                Value::Array(items) => items.iter().all(no_big_numbers),
                Value::Object(map) => map.values().all(no_big_numbers),
                _ => true,
            }
        }
        assert!(no_big_numbers(&files[index]));
        serde_json::from_value(files[index].clone()).expect("a file")
    };
    let path = site.at("nav.yml");
    let read = || std::fs::read_to_string(&path).expect("read");
    let about = |text: Option<&str>, edited| KnownEntry {
        entry: file(1).data_entry.expect("an entry"),
        text: text.map(str::to_string),
        edited,
    };
    let form = |content: &str, known: KnownEntry| {
        let collection = Some(config.content[0].clone());
        let (root, path) = (site.root.clone(), path.clone());
        mobile::form_fields(root, collection, path, content.into(), Some(known))
    };

    // The same one twice, as with a list that's behind.
    mobile::delete_entry(file(0), None).expect("deleted");
    assert!(mobile::delete_entry(file(0), None).is_err());
    let base = read();
    assert_eq!(base, nav.replace("- label: Home\n  url: /\n", ""));
    let found = form(&base, about(None, false)).data_entry.expect("found");
    assert_eq!(found.path, [0.into()]);

    // Its name is all that tells it from another, unless it was typed here.
    let renamed = nav.replace("About", "Us");
    assert!(form(&renamed, about(Some(nav), false)).missing.is_some());
    let edited = form(&renamed, about(Some(nav), true));
    assert_eq!(edited.data_entry.expect("the same").path, [1.into()]);

    let save = |content: &str| {
        let (path, content) = (path.clone(), content.to_string());
        mobile::save_data_entry(path, base.clone(), None, content, found.clone()).expect("saved")
    };
    // Something was added before it, and its other value changed, too.
    let theirs = format!("- label: New\n{}", base.replace("/about", "/en/about"));
    std::fs::write(&path, &theirs).expect("written");
    let saved = save(&base.replace("About", "Us"));
    assert_eq!(saved.problem, None);
    assert_eq!(saved.data_entry.expect("found").path, [1.into()]);
    assert_eq!(saved.content, theirs.replace("About", "\"Us\""));
    assert_eq!(read(), saved.content);

    // It was removed: the edit doesn't bring it back, and goes to no other.
    let theirs = "- label: Blog\n  url: /blog\n";
    std::fs::write(&path, theirs).expect("written");
    let saved = save(&base.replace("/about", "/us"));
    assert!(saved.problem.is_some() && saved.data_entry.is_none());
    assert_eq!((saved.content.as_str(), read().as_str()), (theirs, theirs));
}

/// A site with an image that its content, data, templates and styles mention.
fn site_with_media() -> Site {
    Site::new(&[
        ("hugo.toml", "baseURL = 'https://x.dev/'\n"),
        ("static/img/x.png", "x"),
        ("static/img/deep/z.png", "z"),
        ("static/keep/.gitkeep", ""),
        (
            "content/a.md",
            "---\nimage: /img/x.png\n---\n![](/img/x.png)\n",
        ),
        ("content/t.md", "+++\nimage = '/img/x.png'\n+++\n"),
        ("data/team.yaml", "- photo: /img/x.png\n"),
        ("layouts/baseof.html", "<img src=\"/img/x.png\">\n"),
        ("static/site.css", "a { background: url(img/x.png) }\n"),
    ])
}

fn text_of(site: &Site) -> String {
    let files = [
        "content/a.md",
        "content/t.md",
        "data/team.yaml",
        "layouts/baseof.html",
        "static/site.css",
    ];
    let read = |file: &&str| std::fs::read_to_string(site.at(file)).expect("file");
    files.iter().map(read).collect()
}

#[test]
fn a_site_comes_with_every_static_folder_that_has_media() {
    let folders = |files: &[(&str, &str)]| -> Vec<String> {
        let loaded = mobile::load_project(Site::new(files).root.clone()).unwrap();
        let folders = loaded.static_folders.into_iter();
        folders.map(|folder| folder.label).collect()
    };
    assert_eq!(folders(&[("astro.config.mjs", "")]), ["public"]);
    let copies = "export default (c) => { c.addPassthroughCopy('img'); c.addPassthroughCopy('css'); c.addPassthroughCopy('files'); }";
    let eleventy = [
        ("eleventy.config.js", copies),
        ("img/a.png", ""),
        ("css/a.css", ""),
        ("files/a.pdf", ""),
    ];
    assert_eq!(folders(&eleventy), ["img", "files"]);
}

fn done(changed: Result<MediaChanged, String>) -> MediaChanged {
    let changed = changed.expect("changed");
    assert_eq!((&changed.question, &changed.error), (&None, &None));
    changed
}

#[test]
fn everything_that_mentions_media_follows_it() {
    let site = site_with_media();
    let config = || mobile::load_project(site.root.clone()).unwrap().config;
    let rename = |from: &str, to: &str| {
        let (root, folder) = (site.root.clone(), "static".to_string());
        mobile::rename_media(root, config(), folder, site.at(from), to.into(), vec![])
    };
    let before = text_of(&site);
    let renamed = done(rename("static/img/x.png", "y.png"));
    let paths = (site.at("static/img/x.png"), site.at("static/img/y.png"));
    assert_eq!(renamed.moved, [paths]);
    assert_eq!(text_of(&site).matches("img/y.png").count(), 6);
    assert!(!text_of(&site).contains("x.png"));
    assert!(rename("static/img/y.png", "y.jpg").is_err());
    done(rename("static/img/y.png", "x.png"));
    assert_eq!(
        text_of(&site).replace(['"', '\''], ""),
        before.replace(['"', '\''], "")
    );

    let shift = |files: Vec<String>, folders: Vec<String>, to: &str| {
        let (root, folder) = (site.root.clone(), "static".to_string());
        mobile::move_media(root, config(), folder, files, folders, site.at(to), vec![])
    };
    let (image, folder) = (site.at("static/img/x.png"), site.at("static/img/deep"));
    let gone = shift(vec![site.at("static/img/gone.png")], vec![], "static/keep");
    assert!(gone.unwrap_err().contains("aren't there any more"));
    assert!(shift(vec![image.clone()], vec![], "static/img").is_err());
    let moved = done(shift(vec![image], vec![folder.clone()], "static/keep"));
    assert_eq!(moved.moved[1], (folder, site.at("static/keep/deep")));
    assert!(Path::new(&site.at("static/keep/deep/z.png")).exists());
    assert_eq!(text_of(&site).matches("keep/x.png").count(), 6);
}

#[test]
fn what_cannot_follow_media_is_asked_about_first() {
    let site = site_with_media();
    let template = "<img src=\"{{ $folder }}/x.png\">\n";
    std::fs::write(site.at("layouts/list.html"), template).expect("written");
    let config = mobile::load_project(site.root.clone()).unwrap().config;
    let before = text_of(&site);
    let rename = |agreed| {
        let (root, folder) = (site.root.clone(), "static".to_string());
        let path = site.at("static/img/x.png");
        mobile::rename_media(root, config.clone(), folder, path, "y.png".into(), agreed)
    };
    let question = rename(vec![]).expect("asked").question.expect("question");
    assert_eq!(question.files, ["layouts/list.html"]);
    assert!(question.message.ends_with("\n\nlayouts/list.html"));
    assert_eq!(text_of(&site), before);
    assert!(Path::new(&site.at("static/img/x.png")).exists());

    done(rename(question.files));
    assert!(Path::new(&site.at("static/img/y.png")).exists());
    assert!(!text_of(&site).contains("x.png"));
}

#[test]
fn pages_in_a_folder_of_media_are_not_deleted_unasked() {
    // Jekyll serves the whole of its folder.
    let site = Site::new(&[
        ("_config.yml", ""),
        ("_posts/2026-01-01-a.md", "---\ntitle: A\n---\n"),
        ("notes/page.md", "---\ntitle: Page\n---\n"),
        ("trips/a.jpg", "a"),
        ("trips/rome/index.md", "---\ntitle: Rome\n---\n"),
        ("trips/rome/b.jpg", "b"),
        ("trips/data.txt", "text"),
    ]);
    let config = mobile::load_project(site.root.clone()).unwrap().config;
    let listed = mobile::list_media(site.root.clone(), config.clone(), String::new()).unwrap();
    // A folder of pages isn't one of media.
    assert_eq!(
        listed.directories,
        [site.at("trips"), site.at("trips/rome")]
    );
    let files: Vec<_> = listed.files.into_iter().map(|file| file.path).collect();
    assert_eq!(files, [site.at("trips/a.jpg"), site.at("trips/rome/b.jpg")]);

    let delete = |agreed| {
        let folders = vec![site.at("trips")];
        let (root, config) = (site.root.clone(), config.clone());
        mobile::delete_media(root, config, String::new(), vec![], folders, agreed)
    };
    let asked = delete(vec![]);
    let question = asked.question.expect("question");
    assert_eq!(question.title, "Delete item?");
    assert!(question.message.contains("2 files that aren't media"));
    assert!(asked.removed.is_empty() && Path::new(&site.at("trips/a.jpg")).exists());
    assert_eq!(question.files.len(), 2);

    let gone = done(Ok(delete(question.files)));
    assert_eq!(gone.removed, [site.at("trips")]);
    assert!(!Path::new(&site.at("trips")).exists());
}

/// An Astro site with a library of photos, whose schema `.posto/` gives.
fn site_with_library() -> (Site, SiteConfig) {
    let site = Site::new(&[
        ("astro.config.mjs", "export default {};\n"),
        ("src/photos/harbor.jpg", "IMAGE"),
        (
            "src/photos/harbor.yaml",
            "src: ./harbor.jpg\nalt: Boats # shown\n",
        ),
        ("src/photos/old/.gitkeep", ""),
        (
            "src/content/posts/a.md",
            "---\nphoto: harbor\n---\n![Boats](../../photos/harbor.jpg)\n",
        ),
        (
            "src/pages/index.astro",
            "---\nimport h from \"../photos/harbor.jpg\";\n---\n",
        ),
    ]);
    let mut config = mobile::load_project(site.root.clone()).unwrap().config;
    let library = json!([{
        "collection": "photos",
        "base": "src/photos",
        "patterns": ["**/*.yaml"],
        "metadataExtensions": ["yaml"],
        "imageFieldPath": ["src"],
        "mediaSource": "cdn",
        "fields": [{ "name": "src", "type": "image" }, { "name": "alt", "type": "string" }],
    }]);
    config.media_libraries = serde_json::from_value(library).expect("library");
    config.content = serde_json::from_value(json!([{
        "name": "posts",
        "type": "collection",
        "path": "src/content/posts",
        "fields": [{ "name": "photo", "type": "reference", "options": { "collection": "photos" } }],
    }]))
    .expect("collection");
    (site, config)
}

#[test]
fn a_librarys_images_are_saved_and_moved_with_what_refers_to_them() {
    let (site, config) = site_with_library();
    let read = |path: &str| std::fs::read_to_string(site.at(path)).expect("file");
    let assets = || {
        let library = &config.media_libraries.as_ref().unwrap()[0];
        load_library(&site.root, library).expect("library").0
    };
    let save = |alt: &str, filename: Option<&str>| {
        let (root, library) = (site.root.clone(), "photos".to_string());
        let asset = assets().remove(0);
        let mut values = asset.metadata.clone();
        values.insert("alt".into(), json!(alt));
        let filename = filename.map(String::from);
        let kind = Project::from(ProjectType::Astro);
        mobile::save_library_image(
            root,
            kind,
            config.clone(),
            library,
            asset,
            values,
            filename,
            vec![],
        )
    };
    done(save("Dawn", None));
    assert_eq!(
        read("src/photos/harbor.yaml"),
        "src: ./harbor.jpg\nalt: Dawn # shown\n"
    );
    assert!(read("src/content/posts/a.md").contains("![Dawn](../../photos/harbor.jpg)"));

    done(save("Dawn", Some("port.jpg")));
    assert!(read("src/photos/port.yaml").contains("./port.jpg"));
    let post = read("src/content/posts/a.md");
    assert!(
        post.contains("port\n") || post.contains("\"port\""),
        "{post}"
    );
    assert!(post.contains("(../../photos/port.jpg)"), "{post}");
    assert!(read("src/pages/index.astro").contains("../photos/port.jpg"));

    let moved = mobile::move_library_images(
        site.root.clone(),
        ProjectType::Astro.into(),
        config.clone(),
        "photos".into(),
        vec![site.at("src/photos/port.yaml")],
        Vec::new(),
        site.at("src/photos/old"),
        vec![],
    );
    let moved = done(moved).moved;
    assert_eq!(moved[1].1, site.at("src/photos/old/port.yaml"));
    let post = read("src/content/posts/a.md");
    assert!(post.contains("old/port"), "{post}");
    assert!(post.contains("(../../photos/old/port.jpg)"), "{post}");
    assert!(read("src/pages/index.astro").contains("../photos/old/port.jpg"));
}

#[test]
fn a_librarys_images_are_deleted_with_their_entries() {
    let (site, config) = site_with_library();
    std::fs::write(site.at("src/photos/old/notes.md"), "Notes\n").expect("written");
    let delete = |entries: &[&str], agreed| {
        let entries = entries.iter().map(|entry| site.at(entry)).collect();
        let (root, folders) = (site.root.clone(), vec![site.at("src/photos/old")]);
        mobile::delete_library_images(
            root,
            config.clone(),
            "photos".into(),
            entries,
            folders,
            agreed,
        )
    };
    let entry = "src/photos/harbor.yaml";
    let question = delete(&[entry], vec![])
        .unwrap()
        .question
        .expect("question");
    assert_eq!(question.title, "Delete 2 items?");
    assert!(Path::new(&site.at(entry)).exists());
    done(delete(&[entry], question.files));
    for gone in [entry, "src/photos/harbor.jpg", "src/photos/old"] {
        assert!(!Path::new(&site.at(gone)).exists(), "{gone}");
    }
}

#[test]
fn validating_keeps_what_changed_since_the_library_was_shown() {
    let (site, mut config) = site_with_library();
    let validate = |config: &SiteConfig, folders: Vec<String>| {
        let (root, library) = (site.root.clone(), "photos".to_string());
        let needs = mobile::library_validation_needs(
            root.clone(),
            config.clone(),
            library.clone(),
            vec![],
            folders.clone(),
        );
        let mut progress = Vec::new();
        let report = |now| progress.push(now);
        let result =
            mobile::validate_library_images(root, config.clone(), library, vec![], folders, report);
        (needs.expect("needs"), result.expect("validated"), progress)
    };
    let folder = || vec![site.at("src/photos")];
    let (needs, ..) = validate(&config, folder());
    assert!(needs.not_applicable.expect("reason").contains("no fields"));

    let width = json!({ "name": "width", "type": "number",
        "options": { "defaultFrom": { "field": ["src"], "value": "width", "locked": true } } });
    let library = &mut config.media_libraries.as_mut().unwrap()[0];
    library
        .fields
        .push(serde_json::from_value(width).expect("field"));
    // A picture of two pixels, and an entry that someone else edited just now.
    let gif = b"GIF89a\x02\0\x01\0\x80\0\0\0\0\0\xff\xff\xff!\xf9\x04\x01\0\0\0\0,\0\0\0\0\x02\0\x01\0\0\x02\x02\x04\n\0;";
    std::fs::write(site.at("src/photos/harbor.jpg"), gif).expect("written");
    let entry = site.at("src/photos/harbor.yaml");
    std::fs::write(&entry, "src: ./harbor.jpg\nalt: Theirs # kept\n").expect("written");
    let (needs, result, progress) = validate(&config, folder());
    assert_eq!((needs.not_applicable, needs.sources), (None, vec![]));
    assert_eq!(
        (result.updated, result.failed),
        (vec!["harbor".to_string()], vec![])
    );
    assert_eq!((progress[0].done, progress[0].total), (1, 1));
    assert_eq!(
        std::fs::read_to_string(&entry).expect("entry"),
        "src: ./harbor.jpg\nalt: Theirs # kept\nwidth: 2\n"
    );
}

#[test]
fn an_image_that_anything_mentions_keeps_its_local_copy() {
    let (site, mut config) = site_with_library();
    let source = json!([{
        "name": "cdn",
        "label": "Media CDN",
        "provider": "bunny",
        "bucket": "site-media",
        "publicUrl": "https://media.example.com",
    }]);
    config.cdn_sources = serde_json::from_value(source).expect("source");
    git2::Repository::init(&site.root).expect("repository");
    let plan = || mobile::plan_media_publish(site.root.clone(), config.clone()).expect("plan");
    let count = mobile::count_pending_media(site.root.clone(), config.clone());
    assert_eq!(count, Ok(1));

    std::fs::remove_file(site.at("src/pages/index.astro")).expect("removed");
    let planned = plan();
    assert_eq!(
        planned.upload_notes,
        ["1 image will be uploaded to Media CDN"]
    );
    assert_eq!(planned.plan.removals, [site.at("src/photos/harbor.jpg")]);
    assert_eq!(planned.kept_notes, Vec::<String>::new());

    let manifest = r#"{ "icons": [{ "src": "/harbor.jpg" }] }"#;
    std::fs::write(site.at("src/app.webmanifest"), manifest).expect("written");
    let planned = plan();
    assert!(planned.plan.removals.is_empty());
    assert!(planned.kept_notes[0].contains("src/app.webmanifest still mentions it"));
    // As the phones get it: the plan, with its notes beside it.
    let json = serde_json::to_value(&planned).expect("json");
    assert!(json["uploads"][0]["sourceName"] == "cdn" && json["keptNotes"].is_array());
}

fn node<'a>(nodes: &'a [SidebarNode], label: &str) -> &'a SidebarNode {
    let found = nodes.iter().find(|node| node.label == label);
    found.unwrap_or_else(|| panic!("no {label} in {nodes:#?}"))
}

fn file_labels(node: &SidebarNode) -> Vec<&str> {
    node.files.iter().map(|file| file.label.as_str()).collect()
}

/// By the collection of each file, not by the folder they share.
#[test]
fn the_sidebar_is_the_one_desktop_has() {
    let site = trips();
    let empty = r#"{"path":"content/recipes","fields":{"title":{"type":"string"}}}"#;
    std::fs::create_dir_all(site.at(".posto/collections")).expect("folder");
    std::fs::write(site.at(".posto/collections/recipes.json"), empty).expect("file");
    let config = loaded(&site);
    let listing = mobile::list_site(site.root.clone(), config).expect("listed");
    let nodes = &listing.sidebar.nodes;

    let sections = node(nodes, "Section pages");
    assert_eq!(file_labels(sections), ["Home", "trips"]);
    assert!(!sections.can_create);
    let trips = node(nodes, "Trips");
    assert_eq!(file_labels(trips), ["oslo", "rome", "rome (fr)"]);
    assert!(trips.can_create && trips.open);
    assert_eq!(trips.collection.as_ref().expect("trips").name, "trips");
    assert_eq!(file_labels(node(nodes, "Notes")), ["a.md", "a.fr.md"]);
    // The place to make the first one.
    let recipes = node(nodes, "Recipes");
    assert!(recipes.can_create && recipes.files.is_empty());
    assert_eq!(recipes.path, site.at("content/recipes"));
    let mut order = listing.sidebar.collections.iter();
    assert!(order.any(|collection| collection.name == "recipes"));

    // Each file is one of those that are listed.
    let files = listing.groups.iter().flat_map(|group| &group.files);
    let keys: Vec<_> = files.map(|entry| entry.file.key()).collect();
    for node in nodes {
        for file in &node.files {
            assert!(keys.contains(&file.key.as_str()), "{}", file.key);
        }
    }
}

#[test]
fn the_sidebar_sorts_by_what_the_build_gives_an_entry() {
    let order = |order: &str| format!("---\norder: {order}\n---\n");
    let site = Site::new(&[
        ("posts/last.md", &order("10")),
        ("posts/default.md", "---\ntitle: x\n---\n"),
        ("posts/first.md", &order("2")),
    ]);
    let config = serde_json::from_value(json!({ "content": [{
        "name": "posts", "path": "posts", "pinned": ["last.md"],
        "sort": {"by": "fields.order", "direction": "asc"},
        "fields": [{"name": "order", "type": "number", "options": {"buildDefault": 5}}]
    }] }))
    .expect("config");
    let listing = mobile::list_site(site.root.clone(), config).expect("listed");
    let posts = node(&listing.sidebar.nodes, "posts");
    assert_eq!(file_labels(posts), ["last.md", "first.md", "default.md"]);
    let pinned: Vec<_> = posts.files.iter().map(|file| file.pinned).collect();
    assert_eq!(pinned, [true, false, false]);
}

/// The page's own links change along with its name, and an edit that was made
/// of the text from before doesn't take that back.
#[test]
fn an_edit_after_a_rename_keeps_the_pages_own_links() {
    let before = "---\ntitle: One\n---\nIntro.\n\n[top](/one/#top)\n";
    let site = Site::new(&[
        ("astro.config.mjs", "export default {}"),
        ("src/pages/one.md", before),
    ]);
    let config = loaded(&site);
    let path = site.at("src/pages/one.md");
    let (root, name) = (site.root.clone(), "two.md".to_string());
    let renamed = mobile::rename_entry(root, ProjectType::Astro.into(), config, path, name);
    let path = renamed.expect("renamed").path;
    let followed = before.replace("/one/", "/two/");
    assert_eq!(std::fs::read_to_string(&path).expect("file"), followed);

    let edited = before.replace("Intro.", "Hello.");
    let saved = mobile::save_file(path.clone(), before.into(), edited).expect("saved");
    assert_eq!(saved, followed.replace("Intro.", "Hello."));
    assert_eq!(std::fs::read_to_string(&path).expect("file"), saved);

    // The user's own change to that line wins.
    let edited = before.replace("[top]", "[up]");
    let own = mobile::save_file(path, before.into(), edited.clone()).expect("saved");
    assert!(own.contains("[up](/one/#top)"), "{own}");
}

#[test]
fn a_site_says_which_template_tags_its_markdown_has() {
    let openings = |file: &str, text: &str| {
        let site = Site::new(&[(file, text)]);
        let project = mobile::load_project(site.root.clone()).expect("project");
        project.templates.openings
    };
    assert_eq!(openings("astro.config.mjs", ""), [""; 0]);
    assert_eq!(openings("hugo.toml", "title = 'x'"), ["{{<", "{{%"]);
    assert_eq!(openings("_config.yml", "title: x"), ["{{{", "{{", "{%"]);
}

#[test]
fn a_repositorys_picture_is_in_its_static_folder() {
    let site = Site::new(&[("hugo.toml", "title = 'x'"), ("static/favicon.ico", "icon")]);
    let backend = posto_backend::Backend::new(Default::default());
    let found = mobile::favicon(&backend, site.root.clone());
    assert_eq!(found, Some(site.at("static/favicon.ico")));
    let none = Site::new(&[("astro.config.mjs", "")]);
    assert_eq!(mobile::favicon(&backend, none.root.clone()), None);
}
