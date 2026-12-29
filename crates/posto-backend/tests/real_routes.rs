//! The routes of real sites, next to what their dev servers serve. Needs a
//! folder of sites, with their packages installed, and their tools on PATH:
//!
//! ```sh
//! POSTO_REAL_SITES=/tmp/sites cargo test -p posto-backend --features desktop \
//!     --test real_routes -- --ignored --nocapture
//! ```
//!
//! Every folder in it is tried. `POSTO_REAL_SITE` picks one.

#![cfg(all(unix, feature = "desktop"))]

use std::path::Path;
use std::time::{Duration, Instant};

use posto_backend::devserver::DevServerSession;
use posto_backend::fs::{list_files, read_text_file};
use posto_backend::pages::list_pages;
use posto_backend::{AppDirs, Backend, NativeIo};
use posto_core::project::data_document::{
    data_document_entries, data_document_format, parse_data_document,
};
use posto_core::project::detect::detect_project;
use posto_core::project::routes::{routes_equal, FileRoute, RouteIndex, SiteFiles};
use posto_core::project::Project;
use posto_core::{DataEntryRef, FileEntry, FileGroup, SiteConfig};

/// The entries of the site's data files, as the app lists them.
fn data_groups(root: &str, config: &SiteConfig) -> Vec<FileGroup> {
    let collections = config.content.iter();
    collections
        .filter_map(|collection| {
            let file = collection.data_file.as_ref()?;
            let path = format!("{root}/{}", file.path);
            let source = read_text_file(path.clone()).ok()?;
            let parsed = parse_data_document(&source, data_document_format(&path)?);
            let entries = data_document_entries(&parsed).into_iter();
            let files = entries.map(|entry| FileEntry {
                name: entry.id.clone(),
                path: path.clone(),
                key: Some(format!("{path}#{}", entry.id)),
                data_entry: Some(DataEntryRef {
                    collection: collection.name.clone(),
                    id: entry.id,
                    path: entry.path,
                    format: file.format,
                    identity: Default::default(),
                }),
                ..FileEntry::default()
            });
            Some(FileGroup {
                data_collection: Some(collection.name.clone()),
                files: files.collect(),
                ..FileGroup::default()
            })
        })
        .collect()
}

fn conventional(root: &str) -> Vec<FileRoute> {
    let project = &Project::from(detect_project(root, &NativeIo).unwrap().kind);
    let derived = project.derive(root, &NativeIo, None, &mut Vec::new());
    let config = derived.config.unwrap_or_default();
    let mut groups = list_files(root.to_string()).unwrap();
    groups.extend(data_groups(root, &config));
    project.file_routes(&SiteFiles {
        root,
        config: &config,
        groups: &groups,
        io: &NativeIo,
    })
}

/// Says what's wrong with a site's routes.
fn check(site: &Path, backend: &Backend) -> Vec<String> {
    let root = site.canonicalize().unwrap().to_string_lossy().into_owned();
    let session = DevServerSession::new(backend);
    session.start_dev_server(root.clone()).unwrap();
    let started = Instant::now();
    while !matches!(session.ping_dev_server(), Ok(true)) {
        if started.elapsed() > Duration::from_secs(40) {
            return vec![format!(
                "not up: {}",
                session.get_dev_server_logs().join("\n")
            )];
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let served = |page: &FileRoute| {
        let found = session.fetch_page(page.route.clone());
        found.is_ok_and(|found| routes_equal(&found.route, &page.route))
    };
    // Astro writes its schemas as it renders its first page.
    session.fetch_page("/".into()).ok();
    std::thread::sleep(Duration::from_millis(500));

    let mut wrong = Vec::new();
    let conventional = conventional(&root);
    let asked = Instant::now();
    let listed = list_pages(backend, &root);
    println!("== {} (listed in {:?})", site.display(), asked.elapsed());
    for page in listed.iter().flatten().filter(|page| !served(page)) {
        wrong.push(format!("listed, but not served: {page:?}"));
    }
    for page in &conventional {
        let served = served(page);
        let file = page.file.strip_prefix(&root).unwrap_or(&page.file);
        let mark = match (page.certain, served) {
            (_, true) => "  ",
            (true, false) => "!!",
            (false, false) => "? ",
        };
        println!("{mark} {file} -> {}", page.route);
        // An error page is served as one.
        if page.certain && !served && !page.route.starts_with("/404") {
            wrong.push(format!("certain, but not served: {page:?}"));
        }
    }
    let index = RouteIndex::new(conventional.clone(), listed.as_deref().unwrap_or_default());
    for page in listed.iter().flatten().chain(&conventional) {
        for route in index.routes_of(&page.file) {
            if index.file_at(&route.route) != Some(&page.file) && served(&route) {
                let file = index.file_at(&route.route);
                wrong.push(format!("{} is of {}, not {file:?}", route.route, page.file));
            }
        }
    }
    if let Some(listed) = &listed {
        for page in listed {
            println!(
                "   {} => {}",
                page.file.strip_prefix(&root).unwrap(),
                page.route
            );
        }
    }
    wrong.sort();
    wrong.dedup();
    wrong
}

#[test]
#[ignore = "needs POSTO_REAL_SITES and the frameworks' tools"]
fn routes_are_what_dev_servers_serve() {
    let sites = std::env::var("POSTO_REAL_SITES").expect("POSTO_REAL_SITES");
    let only = std::env::var("POSTO_REAL_SITE").ok();
    let dirs = tempfile::tempdir().unwrap();
    let backend = Backend::new(AppDirs::in_root(dirs.path()));
    let mut wrong = Vec::new();
    for site in std::fs::read_dir(sites).unwrap().flatten() {
        let name = site.file_name().to_string_lossy().into_owned();
        if only.as_ref().is_some_and(|only| *only != name) {
            continue;
        }
        let root = site.path().to_string_lossy().into_owned();
        posto_backend::trust::trust(&backend, &root, &root).unwrap();
        let found = check(&site.path(), &backend);
        wrong.extend(found.into_iter().map(|error| format!("{name}: {error}")));
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}
