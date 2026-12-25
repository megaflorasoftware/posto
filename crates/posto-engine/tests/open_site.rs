//! How long reading a real site takes, as the app does when it opens one and
//! after a save. Runs on the sites `POSTO_SITES` names:
//!
//! ```sh
//! POSTO_SITES=/tmp/a:/tmp/b cargo test --release -p posto-engine --test open_site -- --ignored --nocapture
//! ```

use posto_backend::NativeIo;
use posto_core::project::detect::detect_project;
use posto_core::project::registry::project_adapter;
use posto_core::project::routes::SiteFiles;
use posto_core::SiteConfig;
use posto_engine::file_groups::{load_data_groups, load_physical_groups};
use posto_engine::schemas::Schemas;
use posto_engine::sidebar_tree::{sidebar_display_tree, visible_rows, OpenFolders};
use std::time::Instant;

/// What the site is made of, with `POSTO_SHOW` set.
fn show(config: &SiteConfig) {
    let languages: Vec<_> = config.languages.iter().map(|known| &known.code).collect();
    println!("  languages: {languages:?}");
    for entry in &config.content {
        let fields: Vec<_> = entry
            .fields
            .iter()
            .map(|field| {
                let list = if field.is_list() { "[]" } else { "" };
                let known = field.options.suggestions.as_ref().map_or(0, Vec::len);
                let known = (known > 0).then(|| format!("({known})"));
                format!(
                    "{}:{}{list}{}",
                    field.name,
                    field.kind,
                    known.unwrap_or_default()
                )
            })
            .collect();
        println!(
            "  {} \"{}\" at {:?}, new: {:?}, include {:?}, {} excluded\n    {}",
            entry.name,
            entry.label.as_deref().unwrap_or_default(),
            entry.path,
            entry.filename_fallback,
            entry.include,
            entry.exclude.as_ref().map_or(0, Vec::len),
            fields.join(" ")
        );
    }
    for notice in config.diagnostics.iter().flatten() {
        println!("  notice: {}", notice.message);
    }
}

#[test]
#[ignore = "needs sites in POSTO_SITES"]
fn reads_real_sites() {
    let sites = std::env::var("POSTO_SITES").unwrap_or_default();
    for root in sites.split(':').filter(|root| !root.is_empty()) {
        let mut previous = None;
        for pass in ["open", "after a save"] {
            let mut steps = Vec::new();
            let mut last = Instant::now();
            let mut step = |name| {
                steps.push(format!("{name} {} ms", last.elapsed().as_millis()));
                last = Instant::now();
            };
            let started = Instant::now();
            let project = detect_project(root, &NativeIo).unwrap();
            let adapter = project_adapter(project.kind);
            let schemas = Schemas::load(root, adapter, &NativeIo, previous.as_ref());
            step("schemas");
            let mut groups = load_physical_groups(root).unwrap();
            groups.extend(load_data_groups(root, Some(&schemas.config)));
            step("files");
            let site = SiteFiles {
                root,
                config: &schemas.config,
                groups: &groups,
                io: &NativeIo,
            };
            let routes = adapter.file_routes(&site).len();
            step("routes");
            let tree = sidebar_display_tree(&groups, Some(&schemas.config), root);
            step("sidebar");
            let files: usize = groups.iter().map(|group| group.files.len()).sum();
            println!(
                "{root}, {pass}: {} ms ({}); {} collections, {files} files, {routes} routes, {} roots",
                started.elapsed().as_millis(),
                steps.join(", "),
                schemas.config.content.len(),
                tree.len(),
            );
            if pass == "open" && std::env::var_os("POSTO_SHOW").is_some() {
                show(&schemas.config);
                let rows = visible_rows(&tree, &OpenFolders::default());
                for row in rows.iter().take(60) {
                    println!("  | {}{}", "  ".repeat(row.depth), row.label);
                }
            }
            previous = Some(schemas);
        }
    }
}
