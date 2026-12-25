//! What media changes, edits and publish plans write to whole sites, as
//! recorded in tests/golden/media.json:
//!
//!   POSTO_RECORD=1 cargo test -p posto-engine --test media_golden
//!
//! Validation also exists in TypeScript, for the mobile apps. What that writes
//! is in tests/golden/media_validation.json (scripts/golden/media.test.ts).

mod media_common;

use media_common::{rooted, unrooted, FakeMedia, Site};
use posto_core::project::entry_ids::PATH_ENTRY_IDS;
use posto_core::project::media_library::{discover_image_library_assets, ImageLibraryMetadataFile};
use posto_core::{FileEntry, FileGroup, MediaLibrary, SiteConfig};
use posto_engine::media::image_library_references::{
    apply_image_library_reference_updates, plan_reference_updates, ImageLibraryRelocation,
    LeftBehind, LibraryChange, MediaChange, MediaOutcome,
};
use posto_engine::media::image_library_validation::validate_image_library_assets;
use posto_engine::media::media_manage::{rename_file_media_item, save_library_edit, LibraryEdit};
use posto_engine::media::media_moves::{
    prepare_file_media_move, prepare_image_library_move, FileMediaMoveInput, ImageLibraryMoveInput,
};
use posto_engine::publish::cdn_plan::{count_pending_cdn_media, plan_cdn_publish};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::collections::BTreeMap;

const GOLDEN: &str = include_str!("golden/media.json");
const VALIDATION: &str = include_str!("golden/media_validation.json");

fn parse<T: DeserializeOwned>(value: &Value) -> T {
    serde_json::from_value(value.clone()).unwrap_or_else(|error| panic!("{error}: {value}"))
}

struct Case {
    name: String,
    kind: String,
    recorded: Value,
    site: Site,
    config: SiteConfig,
    groups: Vec<FileGroup>,
    input: Value,
}

impl Case {
    fn new(recorded: Value) -> Self {
        let site = Site::new();
        let files = recorded["site"]["files"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        for (path, content) in &files {
            site.write(path, content.as_str().unwrap_or_default());
        }
        for dir in recorded["site"]["dirs"].as_array().into_iter().flatten() {
            std::fs::create_dir_all(site.path(dir.as_str().unwrap_or_default())).expect("dir");
        }
        let root = site.root.clone();
        Self {
            name: recorded["name"].as_str().unwrap_or_default().to_string(),
            kind: recorded["kind"].as_str().unwrap_or_default().to_string(),
            config: parse(&recorded["config"]),
            groups: parse(&rooted(&recorded["groups"], &root)),
            input: rooted(&recorded["input"], &root),
            site,
            recorded,
        }
    }
}

fn cases(golden: &str) -> Vec<Case> {
    let records: Vec<Value> = serde_json::from_str(golden).expect("golden json");
    records.into_iter().map(Case::new).collect()
}

fn media_for(case: &Case) -> FakeMedia {
    let site = &case.recorded["site"];
    let by_path = |key: &str| -> BTreeMap<String, Value> {
        site[key]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(path, value)| (case.site.abs(path), value.clone()))
            .collect()
    };
    let by_url = |key: &str| -> BTreeMap<String, Value> {
        site[key]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(url, value)| (url.clone(), value.clone()))
            .collect()
    };
    FakeMedia {
        inspections: by_path("inspections")
            .into_iter()
            .map(|(k, v)| (k, parse(&v)))
            .collect(),
        placeholders: by_path("placeholders")
            .into_iter()
            .map(|(k, v)| (k, parse(&v)))
            .collect(),
        details: by_path("details")
            .into_iter()
            .map(|(k, v)| (k, parse(&v)))
            .collect(),
        remote_details: by_url("remoteDetails")
            .into_iter()
            .map(|(k, v)| (k, parse(&v)))
            .collect(),
        derived: by_url("derived")
            .into_iter()
            .map(|(k, v)| (k, parse(&v)))
            .collect(),
        ..FakeMedia::default()
    }
}

fn library_assets(
    case: &Case,
    library: &MediaLibrary,
) -> Vec<posto_core::project::media_library::ImageLibraryAsset> {
    let library_root = case.site.abs(&library.base);
    let files = posto_backend::fs::list_dir_files(library_root, Vec::new()).expect("list");
    let documents: Vec<ImageLibraryMetadataFile> = files
        .iter()
        .filter(|file| {
            let extension = file.name.rsplit('.').next().unwrap_or("").to_lowercase();
            serde_json::to_value(&library.metadata_extensions)
                .ok()
                .and_then(|value| value.as_array().cloned())
                .unwrap_or_default()
                .contains(&Value::String(extension))
        })
        .map(|file| ImageLibraryMetadataFile {
            path: file.path.clone(),
            content: std::fs::read_to_string(&file.path).expect("metadata"),
        })
        .collect();
    let paths: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
    discover_image_library_assets(library, &case.site.root, &documents, &paths)
}

/// Runs one case, returning its result or error.
fn run(case: &Case) -> Result<Value, String> {
    let root = case.site.root.as_str();
    let input = &case.input;
    match case.kind.as_str() {
        "references" => {
            let library: MediaLibrary = parse(&input["library"]);
            let relocations: Vec<ImageLibraryRelocation> = parse(&input["relocations"]);
            let plan = plan_reference_updates(&MediaChange {
                root,
                config: &case.config,
                groups: &case.groups,
                moved: Vec::new(),
                folders: Vec::new(),
                library: Some(LibraryChange {
                    library: &library,
                    entry_ids: &PATH_ENTRY_IDS,
                    relocations: &relocations,
                }),
                mentions: None,
            });
            apply_image_library_reference_updates(&plan)?;
            Ok(json!(plan))
        }
        "moveFiles" => {
            let files: Vec<FileEntry> = parse(&input["files"]);
            let moving_files: Vec<FileEntry> = parse(&input["movingFiles"]);
            let prepared = prepare_file_media_move(FileMediaMoveInput {
                root: root.to_string(),
                config: case.config.clone(),
                media_root: parse(&input["mediaRoot"]),
                groups: case.groups.clone(),
                directories: parse(&input["directories"]),
                files,
                moving_files,
                moving_directories: parse(&input["movingDirectories"]),
                destination_directory: parse(&input["destinationDirectory"]),
            })?;
            prepared.execute(LeftBehind::Leave)?;
            Ok(Value::Null)
        }
        "moveLibrary" => {
            let library: MediaLibrary = parse(&input["library"]);
            let assets = library_assets(case, &library);
            assert_eq!(
                unrooted(&json!(assets), root),
                unrooted(&input["assets"], root),
                "{}: discovered assets",
                case.name
            );
            let moving: Vec<String> = input["movingAssets"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|asset| asset["metadataPath"].as_str().map(str::to_string))
                .collect();
            let prepared = prepare_image_library_move(ImageLibraryMoveInput {
                root: root.to_string(),
                library: library.clone(),
                entry_ids: &PATH_ENTRY_IDS,
                config: case.config.clone(),
                groups: case.groups.clone(),
                library_root: parse(&input["libraryRoot"]),
                directories: parse(&input["directories"]),
                moving_assets: assets
                    .iter()
                    .filter(|asset| moving.contains(&asset.metadata_path))
                    .cloned()
                    .collect(),
                assets,
                moving_directories: parse(&input["movingDirectories"]),
                destination_directory: parse(&input["destinationDirectory"]),
            })?;
            prepared.execute(LeftBehind::Leave)?;
            Ok(Value::Null)
        }
        "renameFile" => {
            rename_file_media_item(
                root,
                input["mediaRoot"].as_str().unwrap_or_default(),
                &case.config,
                &case.groups,
                input["file"].as_str().unwrap_or_default(),
                input["filename"].as_str().unwrap_or_default(),
                LeftBehind::Leave,
            )?;
            Ok(Value::Null)
        }
        "editLibrary" => {
            let library: MediaLibrary = parse(&input["library"]);
            let asset = parse(&input["asset"]);
            let metadata = input["metadata"].as_object().cloned().unwrap_or_default();
            let saved = save_library_edit(LibraryEdit {
                root,
                config: &case.config,
                groups: &case.groups,
                library: &library,
                entry_ids: &PATH_ENTRY_IDS,
                asset: &asset,
                metadata: &metadata,
                filename: input["filename"].as_str().unwrap_or_default(),
                left_behind: LeftBehind::Leave,
            })?;
            let MediaOutcome::Done { plan, .. } = saved else {
                return Err("nothing was saved".to_string());
            };
            Ok(if plan.writes.is_empty() && plan.replacements == 0 {
                Value::Null
            } else {
                json!(plan)
            })
        }
        "cdnPlan" => {
            let ignored = case.recorded["site"]["ignored"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let ignore_file: String = ignored
                .iter()
                .filter_map(Value::as_str)
                .map(|path| format!("/{path}\n"))
                .collect();
            case.site.write(".gitignore", &ignore_file);
            case.site.write("astro.config.mjs", "");
            let git = case.site.init_git();
            for intent in case.recorded["site"]["deletes"]
                .as_array()
                .into_iter()
                .flatten()
            {
                posto_backend::media::media_record_delete(root.to_string(), parse(intent))?;
            }
            let media = media_for(case);
            let plan = plan_cdn_publish(root, &case.config, &case.groups, &media)?;
            let pending = count_pending_cdn_media(root, &case.config)?;
            std::fs::remove_file(case.site.path(".gitignore")).expect("remove .gitignore");
            std::fs::remove_file(case.site.path("astro.config.mjs")).expect("remove config");
            std::fs::remove_dir_all(case.site.path(".git")).expect("remove .git");
            drop(git);
            Ok(json!({ "plan": plan, "pending": pending }))
        }
        "validate" => {
            let library: MediaLibrary = parse(&input["library"]);
            let assets = library_assets(case, &library);
            assert_eq!(
                unrooted(&json!(assets), root),
                unrooted(&input["assets"], root),
                "{}: discovered assets",
                case.name
            );
            let sources = parse::<Vec<posto_core::CdnSource>>(&input["sources"]);
            let media = media_for(case);
            let mut progress = Vec::new();
            let result = validate_image_library_assets(
                &library,
                &assets,
                &sources,
                &media,
                &mut |done, total| {
                    progress.push((done, total));
                },
            );
            assert_eq!(progress.last(), Some(&(assets.len(), assets.len())));
            Ok(json!(result))
        }
        other => panic!("unknown case kind {other}"),
    }
}

/// Where two values differ, by path, so a mismatch in a large plan is
/// readable.
fn diff(actual: &Value, expected: &Value, path: &str, out: &mut Vec<String>) {
    match (actual, expected) {
        (Value::Object(a), Value::Object(b)) => {
            for key in a.keys().chain(b.keys().filter(|key| !a.contains_key(*key))) {
                let (left, right) = (
                    a.get(key).unwrap_or(&Value::Null),
                    b.get(key).unwrap_or(&Value::Null),
                );
                diff(left, right, &format!("{path}.{key}"), out);
            }
        }
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => {
            for (index, (left, right)) in a.iter().zip(b).enumerate() {
                diff(left, right, &format!("{path}[{index}]"), out);
            }
        }
        _ if actual != expected => out.push(format!(
            "{path}\n  now:      {actual}\n  recorded: {expected}"
        )),
        _ => {}
    }
}

#[test]
fn media_changes_write_what_was_recorded() {
    let record = std::env::var_os("POSTO_RECORD").is_some();
    let mut records = Vec::new();
    let mut failures = Vec::new();
    for case in cases(GOLDEN) {
        let outcome = run(&case);
        let mut now = case.recorded.clone();
        now["error"] = json!(outcome.as_ref().err());
        now["result"] = outcome.unwrap_or_default();
        now["files"] = json!(case.site.files());
        let now = unrooted(&now, &case.site.root);
        diff(&now, &case.recorded, &case.name, &mut failures);
        records.push(now);
    }
    if record {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/media.json");
        let text = serde_json::to_string_pretty(&records).expect("json") + "\n";
        std::fs::write(path, text).expect("written");
        return;
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

#[test]
fn validation_writes_what_the_typescript_does() {
    for case in cases(VALIDATION) {
        let result = run(&case).expect("validated");
        assert_eq!(result, case.recorded["result"]);
        assert_eq!(json!(case.site.files()), case.recorded["files"]);
    }
}
