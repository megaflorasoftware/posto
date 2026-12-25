//! Moves the images of real sites, builds them with their own framework, and
//! checks that every image on every page is still there. Needs a folder of
//! sites that can be changed, each with a `build.sh`:
//!
//! ```sh
//! POSTO_REAL_SITES=/tmp/sites cargo test -p posto-engine --test real_media \
//!     -- --ignored --nocapture
//! ```

#![cfg(unix)]

use posto_backend::NativeIo;
use posto_core::project::detect::detect_project;
use posto_core::project::registry::project_adapter;
use posto_core::{FileEntry, SiteConfig};
use posto_engine::media::image_library_references::{LeftBehind, MediaOutcome};
use posto_engine::media::media_manage::rename_file_media_item;
use posto_engine::media::media_moves::{prepare_file_media_move, FileMediaMoveInput};
use posto_engine::media::public_media_files::MediaFolder;
use posto_engine::schemas::Schemas;
use regex::Regex;
use std::path::Path;

fn config(root: &str) -> SiteConfig {
    let project = detect_project(root, &NativeIo).unwrap();
    let schemas = Schemas::load(root, project_adapter(project.kind), &NativeIo, None);
    (*schemas.config).clone()
}

fn files(folder: &Path) -> Vec<String> {
    let listed = posto_backend::fs::list_dir_files(folder.to_str().unwrap().into(), Vec::new());
    listed.unwrap().into_iter().map(|file| file.path).collect()
}

/// Builds the site. The images its pages and stylesheets have that aren't in
/// what was built, and how many there are in all.
fn build(root: &str, output: &Path, base: &str) -> (Vec<String>, usize) {
    if output != Path::new(root) {
        std::fs::remove_dir_all(output).ok();
    }
    let built = std::process::Command::new("bash")
        .arg("build.sh")
        .current_dir(root)
        .output();
    let built = built.unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let address =
        r#"src="([^"]+\.png)"|url\("([^"]+\.png)"\)|url\('([^']+\.png)'\)|url\(([^"')]+\.png)\)"#;
    let address = Regex::new(address).unwrap();
    let (mut missing, mut count) = (Vec::new(), 0);
    for path in files(output) {
        if !(path.ends_with(".html") || path.ends_with(".css")) {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        for found in address.captures_iter(&text) {
            count += 1;
            let found = found.iter().skip(1).flatten().next().unwrap().as_str();
            let found = found.replace("&amp;", "&").replace("&#43;", "+");
            let decoded = posto_core::js::decode_uri_component(&found).unwrap();
            let plain = decoded.replace("https://example.org", "");
            let file = match plain.strip_prefix('/') {
                Some(_) => match plain.strip_prefix(base) {
                    Some(rest) => output.join(rest.trim_start_matches('/')),
                    None => output.join("outside the site"),
                },
                None => Path::new(&path).parent().unwrap().join(&plain),
            };
            if !file.is_file() {
                missing.push(format!("{plain} in {path}"));
            }
        }
    }
    (missing, count)
}

fn try_site(root: &str) {
    let site = config(root);
    let project = detect_project(root, &NativeIo).unwrap();
    let adapter = project_adapter(project.kind);
    let output = adapter.output_paths(root, &NativeIo);
    let output = Path::new(root).join(output.first().map_or("", |path| path));
    let base = adapter.dev_server(root, &NativeIo).unwrap().base_path;
    let (missing, before) = build(root, &output, &base);
    assert!(missing.is_empty() && before > 0, "before: {missing:#?}");

    let groups = || posto_backend::fs::list_files(root.to_string()).unwrap();
    let mut changes = 0;
    // Every folder's images get another name, then go into a new folder.
    for folder in MediaFolder::of_site(&site)
        .iter()
        .filter(|folder| folder.is_editable())
    {
        let media_root = folder.root(root);
        for file in folder.list(root).unwrap().files {
            let name = file.name.replace(".png", " (2) & é.png");
            let renamed = rename_file_media_item(
                root,
                &media_root,
                &site,
                &groups(),
                &file.path,
                &name,
                LeftBehind::Ask,
            );
            match renamed.unwrap() {
                MediaOutcome::Done { plan, .. } => changes += plan.replacements,
                MediaOutcome::Asks(files) => panic!("{}: {files:#?}", file.path),
            }
        }
        let listed = folder.list(root).unwrap();
        let top: Vec<FileEntry> = listed.files.clone();
        std::fs::create_dir_all(format!("{media_root}/new place")).unwrap();
        let moved = prepare_file_media_move(FileMediaMoveInput {
            root: root.to_string(),
            config: site.clone(),
            media_root: media_root.clone(),
            groups: groups(),
            directories: listed.directories,
            files: listed.files,
            moving_files: top,
            moving_directories: Vec::new(),
            destination_directory: format!("{media_root}/new place"),
        });
        match moved.unwrap().execute(LeftBehind::Ask).unwrap() {
            MediaOutcome::Done { plan, .. } => changes += plan.replacements,
            MediaOutcome::Asks(files) => panic!("moving: {files:#?}"),
        }
    }
    let (missing, after) = build(root, &output, &base);
    println!("{root}: {changes} references changed, {after} images on its pages");
    assert!(missing.is_empty(), "after: {missing:#?}");
    assert_eq!(before, after);
}

#[test]
#[ignore = "needs real sites and their tools"]
fn images_still_resolve_after_they_move() {
    let sites = std::env::var("POSTO_REAL_SITES").expect("POSTO_REAL_SITES");
    let only = std::env::var("POSTO_REAL_SITE").ok();
    let mut failed = Vec::new();
    for site in std::fs::read_dir(sites).unwrap().flatten() {
        let name = site.file_name().to_string_lossy().into_owned();
        if only.as_ref().is_some_and(|only| *only != name) || !site.path().is_dir() {
            continue;
        }
        let root = site.path().canonicalize().unwrap();
        let root = root.to_string_lossy().into_owned();
        if std::panic::catch_unwind(|| try_site(&root)).is_err() {
            failed.push(name);
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}
