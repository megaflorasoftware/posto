//! What Posto makes of real Eleventy and Jekyll sites. Prints each site's
//! collections, and with `POSTO_EDIT` also edits, adds and renames entries, so
//! that the framework can build the result:
//!
//! ```sh
//! POSTO_SITES=/tmp/a:/tmp/b cargo test -p posto-engine --test real_folder_sites -- --ignored --nocapture
//! ```
//!
//! With `POSTO_BUILT`, a folder with what each site was built into, it compares
//! that with where Posto expects the pages instead.

use posto_backend::NativeIo;
use posto_core::project::adapter::ProjectAdapter;
use posto_core::project::detect::detect_project;
use posto_core::project::registry::project_adapter;
use posto_core::project::routes::{readable_route, SiteFiles};
use posto_core::schema::inherited::for_file;
use posto_core::schema::matching::{collection_files, new_entry_folder, takes_entries};
use posto_core::{Collection, Field, FileGroup, PathSegment};
use posto_engine::file_actions::{
    create_new_file, rename_open_filename, CreatedFile, FilenameRename,
};
use posto_engine::file_groups::{load_data_groups, load_physical_groups};
use posto_engine::form::Form;
use posto_engine::schemas::Schemas;

fn shown(field: &Field) -> String {
    let list = if field.is_list() { "[]" } else { "" };
    let options = &field.options;
    let mut more = options.collection.iter().map(|to| format!("->{to}"));
    let some = options
        .suggestions
        .iter()
        .map(|all| format!("~{}", all.len()));
    let more: String = more.by_ref().chain(some).collect();
    format!("{}:{}{list}{more}", field.name, field.kind)
}

fn describe(entry: &Collection, root: &str, groups: &[FileGroup]) {
    let files: Vec<_> = collection_files(entry, root, groups).collect();
    let fields: Vec<_> = entry.fields.iter().map(shown).collect();
    println!(
        "  {} [{}] {} entries, new: {} in {:?}\n      {}",
        entry.name,
        entry.path,
        files.len(),
        entry.filename_fallback.as_deref().unwrap_or("-"),
        new_entry_folder(entry).filter(|_| takes_entries(entry)),
        fields.join(" ")
    );
    for file in files
        .iter()
        .take(1)
        .filter(|file| file.data_entry.is_none())
    {
        let entry = for_file(entry, root, &file.path);
        let inherited = entry.fields.iter().filter_map(|field| {
            let from = field.options.inherited.as_ref()?;
            let value = from.value.as_ref().map(ToString::to_string);
            Some(format!("{}={}", field.name, value.unwrap_or("?".into())))
        });
        let inherited: Vec<_> = inherited.collect();
        println!("      {} inherits {}", file.name, inherited.join(" "));
    }
}

/// Every file whose fields aren't touched has to stay as it is.
fn check_forms(entry: &Collection, root: &str, groups: &[FileGroup]) {
    for file in collection_files(entry, root, groups) {
        let content = std::fs::read_to_string(&file.path).expect("readable");
        let form = match &file.data_entry {
            Some(data) => Form::data(&file.path, &content, entry.clone(), data.clone()),
            None => {
                let entry = for_file(entry, root, &file.path);
                Form::frontmatter(&file.path, &content, Some(entry))
            }
        };
        if file.data_entry.is_none() {
            assert_eq!(form.content(), content, "{}", file.path);
        }
        if form.notice().is_none() {
            let errors = form.errors();
            assert!(errors.is_empty(), "{}: {errors:?}", file.path);
        }
    }
}

fn edit(
    entry: &Collection,
    root: &str,
    groups: &[FileGroup],
    schemas: &Schemas,
    adapter: &dyn ProjectAdapter,
) {
    if entry.data_file.is_some() {
        return edit_data(entry, root, groups);
    }
    if !takes_entries(entry) {
        return;
    }
    if let Some(file) = collection_files(entry, root, groups).next() {
        let content = std::fs::read_to_string(&file.path).expect("readable");
        let found = for_file(entry, root, &file.path);
        let mut form = Form::frontmatter(&file.path, &content, Some(found));
        let title: [PathSegment; 1] = ["title".into()];
        if let Some(change) = form.set_text(&title, "Edited by Posto") {
            std::fs::write(&file.path, change.content).expect("written");
            println!("  edited {}", file.path);
        }
    }
    let folder = new_entry_folder(entry).expect("folder");
    let group = FileGroup {
        path: format!("{root}/{folder}").trim_end_matches('/').to_string(),
        ..FileGroup::default()
    };
    match create_new_file(root, &group, &schemas.config, adapter).expect("created") {
        Some(CreatedFile::File { path, .. }) => {
            println!(
                "  new {path}\n{}",
                std::fs::read_to_string(&path).expect("readable")
            );
            let name = match path.ends_with("/index.md") {
                true => "renamed",
                false => "renamed.md",
            };
            match rename_open_filename(root, Some(&path), name, &schemas.config, groups, adapter) {
                FilenameRename::Rename { from, to } => {
                    // A bundle's folder is what's renamed.
                    let folder = |path: &str| path.trim_end_matches("/index.md").to_string();
                    std::fs::rename(folder(&from), folder(&to)).expect("renamed");
                    println!("  renamed {to}");
                }
                other => println!("  {other:?}"),
            }
        }
        other => println!("  {other:?}"),
    }
}

/// Every page Posto expects has to be in what the framework built. Those that
/// the site itself leaves out are only printed.
fn check_built(root: &str, built: &str, groups: &[FileGroup], schemas: &Schemas) {
    let kind = detect_project(root, &NativeIo).expect("detected").kind;
    let routes = project_adapter(kind).file_routes(&SiteFiles {
        root,
        config: &schemas.config,
        groups,
        io: &NativeIo,
    });
    let site = root.rsplit('/').next().unwrap_or_default();
    let is_there = |route: &str| {
        let path = format!("{built}/{site}{}", readable_route(route));
        let mut names = ["", ".html", "/index.html"].iter();
        names.any(|end| std::path::Path::new(&format!("{path}{end}")).is_file())
    };
    let missing = routes.iter().filter(|page| !is_there(&page.route));
    let missing: Vec<_> = missing.collect();
    println!("  {} routes, {} not built", routes.len(), missing.len());
    for page in missing {
        println!("    ? {} -> {}", page.file, page.route);
        assert!(!page.certain, "{} -> {}", page.file, page.route);
    }
}

/// Changes the title or name in the first entry of a data file.
fn edit_data(entry: &Collection, root: &str, groups: &[FileGroup]) {
    let Some(file) = collection_files(entry, root, groups).next() else {
        return;
    };
    let content = std::fs::read_to_string(&file.path).expect("readable");
    let data = file.data_entry.clone().expect("an entry");
    let mut form = Form::data(&file.path, &content, entry.clone(), data);
    let text = form.fields().into_iter();
    let text = text.filter(|field| ["title", "name"].contains(&field.name.as_str()));
    let name = text.map(|field| field.name).next();
    if let Some(change) = name.and_then(|name| form.set_text(&[name.into()], "Edited")) {
        std::fs::write(&file.path, change.content).expect("written");
        println!("  edited {}", file.path);
    }
}

#[test]
#[ignore = "needs sites in POSTO_SITES"]
fn real_sites_have_collections() {
    let sites = std::env::var("POSTO_SITES").unwrap_or_default();
    let edits = std::env::var("POSTO_EDIT").is_ok();
    for root in sites.split(':').filter(|root| !root.is_empty()) {
        let project = detect_project(root, &NativeIo).expect("detected");
        let adapter = project_adapter(project.kind);
        let schemas = Schemas::load(root, adapter, &NativeIo, None);
        let mut groups = load_physical_groups(root).expect("listed");
        groups.extend(load_data_groups(root, Some(&schemas.config)));
        println!("== {root} ({})", project.kind.as_str());
        if let Ok(built) = std::env::var("POSTO_BUILT") {
            check_built(root, &built, &groups, &schemas);
            continue;
        }
        for diagnostic in schemas.config.diagnostics.iter().flatten() {
            println!("  ! {}", diagnostic.message);
        }
        for entry in &schemas.config.content {
            describe(entry, root, &groups);
            check_forms(entry, root, &groups);
            if edits {
                edit(entry, root, &groups, &schemas, adapter);
            }
        }
    }
}
