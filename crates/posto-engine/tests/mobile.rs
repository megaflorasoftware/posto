//! What the iOS and Android apps get for a site.

use posto_backend::paths::PathExt as _;
use posto_backend::NativeIo;
use posto_core::project::adapter::{ComponentRef, InvalidationScope};
use posto_core::project::detect::{detect_project, ProjectType};
use posto_core::project::registry::project_adapter;
use posto_core::project::routes::{RouteIndex, SiteFiles};
use posto_core::schema::matching::match_entry;
use posto_core::{DirFile, FileEntry, FileGroup, PathKind, ProjectIo, SiteConfig};
use posto_engine::file_groups::{load_data_groups, load_physical_groups};
use posto_engine::mobile::{self, CollectionPreferences, EntryFile, SavedDataFile};
use posto_engine::schemas::Schemas;
use serde_json::{json, Value};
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
    let kind = project.project.kind;
    let document = format!("{ROOT}/src/blog/post.mdx");
    let list = mobile::list_components_from(ROOT, kind, &document, &io).expect("components");
    let refs: Vec<ComponentRef> = list.iter().map(|listed| listed.component.clone()).collect();
    let fields = mobile::component_fields_from(kind, &project.config, &refs, &io);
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
        let adapter = project_adapter(project.kind);
        let schemas = Schemas::load(root, adapter, &NativeIo, None);
        let mut groups = load_physical_groups(root).expect("files");
        groups.extend(load_data_groups(root, Some(&schemas.config)));

        let loaded = mobile::load_project(root.to_string()).expect("project");
        assert_eq!(loaded.project, project, "{root}");
        assert_eq!(loaded.error, schemas.error, "{root}");
        let config = sent(serde_json::to_value(&loaded.config).expect("json"));
        let config: SiteConfig = serde_json::from_value(config).expect("config");
        assert_eq!(config, *schemas.config, "{root}");

        let listed = mobile::list_site(root.to_string(), config.clone()).expect("files");
        assert_eq!(listed.len(), groups.len(), "{root}");
        let (mut files, mut owned) = (Vec::new(), 0);
        for (mobile, desktop) in listed.iter().zip(&groups) {
            assert_eq!(
                (&mobile.path, &mobile.label),
                (&desktop.path, &desktop.label)
            );
            assert_eq!(mobile.files.len(), desktop.files.len(), "{}", desktop.path);
            for (entry, file) in mobile.files.iter().zip(&desktop.files) {
                assert_eq!(entry.file, *file);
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
                mobile::page_of_file(root, project.kind, config.clone(), file.to_string())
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
        mobile::page_of_file(root, ProjectType::Hugo, config, site.at(file)).expect("page")
    };
    let page = ask("content/posts/one.md").expect("page");
    assert_eq!(page.route.trim_end_matches('/'), "/posts/one");
    let (root, config) = (site.root.clone(), project.config.clone());
    let file = mobile::file_of_page(root, ProjectType::Hugo, config, page.route);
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
    let folder = &project.folders["posts"];
    assert_eq!(folder.folder, "content/posts");
    assert_eq!(folder.new_entries.as_deref(), Some("content/posts"));

    let groups = mobile::list_site(site.root.clone(), project.config.clone()).expect("listed");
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
    assert_eq!(owners["_index.md"], Some("_index"));
    let data = group("data/authors.yaml");
    assert_eq!(data.data_collection.as_deref(), Some("authors"));
    assert_eq!(data.files[0].file.title.as_deref(), Some("Ada"));
    assert_eq!(data.files[0].collection.as_deref(), Some("authors"));

    let paths = vec![site.at("content/posts/new.md"), site.at("content/new.md")];
    let matches = mobile::match_files(site.root.clone(), project.config, paths);
    let expected = ["posts", "_pages"].map(|name| Some(name.to_string()));
    assert_eq!(matches, expected);
}

#[test]
fn a_changed_file_says_what_to_read_again() {
    let site = hugo_site();
    let config = loaded(&site);
    let affected = |path: &str| {
        let paths = vec![site.at(path)];
        mobile::affected_by(site.root.clone(), ProjectType::Hugo, config.clone(), paths)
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
fn a_documents_components_are_found_through_its_imports() {
    let card = "---\ninterface Props { title: string }\n---\n<slot />\n";
    let paths = r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#;
    let site = Site::new(&[
        ("astro.config.mjs", "export default {}"),
        ("tsconfig.json", paths),
        ("src/components/Card.astro", card),
    ]);
    let imported = mobile::imported_components(
        ProjectType::Astro,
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
        let listed = mobile::list_components(site.root.clone(), kind, document.clone());
        assert_eq!(listed.expect("components"), []);
        let statements = vec!["import note from './note';".to_string()];
        let config = SiteConfig::default();
        let imported = mobile::imported_components(kind, config.clone(), document, statements);
        assert!(imported.is_empty());
        let shortcode = ComponentRef {
            name: "figure".into(),
            path: String::new(),
            export: None,
        };
        assert_eq!(
            mobile::component_fields(kind, config, vec![shortcode]),
            [None]
        );
    }
}

#[test]
fn references_name_the_entries_a_collection_has() {
    let collection = serde_json::from_value(json!({
        "name": "authors", "path": "src/authors", "include": ["**/*.md"],
        "exclude": ["drafts/**"], "fields": []
    }))
    .expect("collection");
    let file = |path: &str, slug: Option<&str>| EntryFile {
        path: format!("/site/src/authors/{path}"),
        slug: slug.map(String::from),
    };
    let files = vec![
        file("Ada Lovelace.md", None),
        file("bob.md", Some("robert")),
        file("drafts/c.md", None),
        file("photo.jpg", None),
    ];
    let entries = |project| {
        mobile::reference_entries(
            "/site".into(),
            project,
            Clone::clone(&collection),
            files.clone(),
        )
        .into_iter()
        .map(|entry| entry.id)
        .collect::<Vec<_>>()
    };
    assert_eq!(
        entries(ProjectType::Astro),
        [Some("ada-lovelace".into()), Some("robert".into())]
    );
    assert_eq!(entries(ProjectType::Generic), [None, None]);
}

#[test]
fn new_files_have_the_sites_frontmatter() {
    let site = hugo_site();
    let config = loaded(&site);
    let group = FileGroup {
        path: site.at("content/posts"),
        ..FileGroup::default()
    };
    let file = mobile::plan_new_file(site.root.clone(), config.clone(), group).expect("a file");
    assert_eq!(file.path, site.at("content/posts/untitled.md"));
    // What Hugo starts a page with, in the site's format.
    let start = "+++\ntitle = \"Untitled\"\ndate = 20";
    assert!(file.content.starts_with(start), "{}", file.content);
    assert!(file.content.ends_with("draft = true\n+++\n"));

    let values = json!({ "title": "One" })
        .as_object()
        .cloned()
        .expect("values");
    let entry = mobile::plan_new_entry(
        site.root.clone(),
        config.clone(),
        "posts".into(),
        values.clone(),
    )
    .expect("entry");
    // `one.md` is taken.
    assert_eq!(entry.path, site.at("content/posts/one-2.md"));
    let missing = mobile::plan_new_entry(site.root.clone(), config.clone(), "x".into(), values);
    assert!(missing.is_err());

    let target = mobile::rename_target(
        site.root.clone(),
        config,
        site.at("content/posts/untitled.md"),
        "+++\ntitle = 'Two'\n+++\n".into(),
    );
    assert_eq!(target, Some(site.at("content/posts/two.md")));
}

#[test]
fn a_template_leaves_the_fields_definition() {
    let schema = serde_json::from_value(json!({
        "template": "{fields.name}", "editBehavior": "manual"
    }))
    .expect("schema");
    let updated = mobile::update_field_template(Some(POSTS.into()), "title".into(), Some(schema));
    let updated: Value = serde_json::from_str(&updated).expect("json");
    assert_eq!(
        updated["fields"]["title"],
        json!({ "type": "string", "label": "Title", "template": "{fields.name}", "editBehavior": "manual" })
    );
    let preferences = CollectionPreferences {
        display_name: Some("Writing".into()),
        ..CollectionPreferences::default()
    };
    let updated = mobile::update_collection_preferences(Some(POSTS.into()), preferences);
    let updated: Value = serde_json::from_str(&updated).expect("json");
    let read = mobile::collection_preferences(updated.to_string());
    assert_eq!(read.display_name.as_deref(), Some("Writing"));
    assert_eq!(updated["displayName"], "Writing");
    assert_eq!(updated["path"], "content/posts");
    let updated = mobile::update_collection_order(None, vec!["posts".into()]);
    assert!(updated.contains("\"order\""));
}

/// Entries come back from JavaScript as they were listed, after the file changed.
#[test]
fn data_entries_are_found_where_they_are_by_now() {
    let nav = "- label: Home\n  url: /\n- label: About\n  url: /about\n- label: Blog\n";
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
        .into_iter()
        .find(|group| group.data_collection.is_some());
    // As JavaScript has them, whose numbers are doubles.
    let files = serde_json::to_value(group.expect("a data file").files).expect("json");
    let file = |index: usize| -> FileEntry {
        let mut file = files[index].clone();
        file.as_object_mut().expect("a file").remove("collection");
        serde_json::from_value(file).expect("a file")
    };
    mobile::delete_data_entry(file(0)).expect("deleted");
    let about = file(1).data_entry.expect("an entry");
    let base = std::fs::read_to_string(site.at("nav.yml")).expect("read");
    let found = mobile::find_data_entry(None, base.clone(), about.clone()).expect("found");
    assert_eq!(found.path, [0.into()]);
    assert!(mobile::delete_data_entry(file(0)).is_err());

    let ours = base.replace("About", "Us");
    let edited = mobile::find_data_entry(Some(base.clone()), ours.clone(), found.clone());
    assert!(edited.is_err(), "it has another name");
    let theirs = base.replace("Blog", "News");
    std::fs::write(site.at("nav.yml"), &theirs).expect("written");
    let path = site.at("nav.yml");
    let save = |content: &str, keep_ours| {
        let (base, content) = (base.clone(), content.to_string());
        mobile::save_data_entry(path.clone(), base, content, found.clone(), keep_ours)
    };
    let both = theirs.replace("About", "Us");
    assert_eq!(save(&ours, false), Ok(SavedDataFile::Merged(both.clone())));
    // The other one's value was edited here too by now.
    let again = base.replace("About", "We");
    assert_eq!(save(&again, false), Ok(SavedDataFile::Conflict(both)));

    let name = "nav".to_string();
    let created = mobile::create_data_entry(site.root.clone(), config, name, None);
    assert_eq!(created.expect("created").path, [2.into()]);
}
