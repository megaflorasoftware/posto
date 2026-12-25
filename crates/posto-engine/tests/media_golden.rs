//! Compares what the media and publish port writes with what the TypeScript
//! wrote for the same sites (tests/golden/media.json, made by
//! scripts/golden/media.test.ts).

mod media_common;

use media_common::{rooted, unrooted, FakeMedia, Site};
use posto_core::frontmatter::parse_file;
use posto_core::project::data_document::{data_document_format, parse_data_document};
use posto_core::project::entry_ids::PATH_ENTRY_IDS;
use posto_core::project::layout::{SiteLayout, SourceFolder};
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

/// Files the port knowingly writes differently, all from posto-core's
/// serializers, which leave the user's bytes alone where npm `yaml` and the
/// TOML library reformat (see posto-core's tests/yaml_golden.rs). For these
/// the values and Markdown body must still match the TypeScript's exactly.
/// Each is (case, file, why).
const KNOWN_DIFFERENCES: &[(&str, &str, &str)] = &[
    (
        "changing alt text rewrites the entry and its images",
        "public/images/old/photo.yml",
        "The TypeScript drops the entry's comments.",
    ),
    (
        "renaming a relative library image",
        "src/content/photos/trips/port.yaml",
        "The TypeScript drops the entry's comments.",
    ),
    (
        "*",
        "src/content/posts/crlf-body.md",
        "the closing fence keeps its own line break",
    ),
    (
        "*",
        "src/content/posts/crlf.md",
        "frontmatter fences keep CRLF; the TypeScript writes LF",
    ),
    (
        "*",
        "src/content/posts/hello.md",
        "keeps the spaces before a trailing comment",
    ),
    (
        "*",
        "src/content/posts/untouched.md",
        "unedited frontmatter isn't reformatted, so the file isn't rewritten",
    ),
    (
        "*",
        "src/data/places.toml",
        "TOML comments survive an edit; the TypeScript drops them",
    ),
    (
        "*",
        "src/data/team.yml",
        "a comment on an edited line survives; npm yaml drops it",
    ),
    (
        "*",
        "src/media/shots/a.yml",
        "a comment on an edited line survives; npm yaml drops it",
    ),
];

/// References the TypeScript leaves broken when a library's images move, which
/// the port has follow them: links, `src` attributes, and image fields with a
/// path from the document. Each is (case, file, the TypeScript's, the port's),
/// and one reference.
const FOLLOWED: &[(&str, &str, &str, &str)] = &[
    (
        "public library entries move to another folder",
        "src/content/posts/hello.md",
        "[Link to photo](/images/old/photo.jpg)",
        "[Link to photo](/images/archive/photo.jpg)",
    ),
    (
        "public library entries move to another folder",
        "src/content/posts/hello.md",
        "<img src=\"/images/old/photo.jpg\"",
        "<img src=\"/images/archive/photo.jpg\"",
    ),
    (
        "public library entries move to another folder",
        "src/content/posts/nested/deep/post.mdx",
        "<Figure src=\"/images/old/photo.jpg\"",
        "<Figure src=\"/images/archive/photo.jpg\"",
    ),
    (
        "library entries and folders move together",
        "src/content/posts/hello.md",
        "[Link to photo](/images/old/photo.jpg)",
        "[Link to photo](/images/archive/photo.jpg)",
    ),
    (
        "library entries and folders move together",
        "src/content/posts/hello.md",
        "<img src=\"/images/old/photo.jpg\"",
        "<img src=\"/images/archive/photo.jpg\"",
    ),
    (
        "library entries and folders move together",
        "src/content/posts/nested/deep/post.mdx",
        "<Figure src=\"/images/old/photo.jpg\"",
        "<Figure src=\"/images/archive/photo.jpg\"",
    ),
    (
        "relative library images follow at every depth",
        "src/content/posts/one.md",
        "cover: ../photos/trips/harbor.jpg",
        "cover: \"../photos/archive/harbor.jpg\"",
    ),
    (
        "relative library images follow at every depth",
        "src/content/posts/2026/nested/two.mdx",
        "cover: ../../../photos/trips/old/dock.jpg",
        "cover: \"../../../photos/archive/old/dock.jpg\"",
    ),
    (
        "relative library images follow at every depth",
        "src/content/posts/2026/nested/two.mdx",
        "<img src=\"../../../photos/trips/harbor.jpg\"",
        "<img src=\"../../../photos/archive/harbor.jpg\"",
    ),
    (
        "relative library entries move",
        "src/content/posts/one.md",
        "cover: ../photos/trips/harbor.jpg",
        "cover: \"../photos/archive/harbor.jpg\"",
    ),
    (
        "relative library entries move",
        "src/content/posts/2026/nested/two.mdx",
        "cover: ../../../photos/trips/old/dock.jpg",
        "cover: \"../../../photos/archive/old/dock.jpg\"",
    ),
    (
        "relative library entries move",
        "src/content/posts/2026/nested/two.mdx",
        "<img src=\"../../../photos/trips/harbor.jpg\"",
        "<img src=\"../../../photos/archive/harbor.jpg\"",
    ),
    (
        "renaming a relative library image",
        "src/content/posts/one.md",
        "cover: ../photos/trips/harbor.jpg",
        "cover: \"../photos/trips/port.jpg\"",
    ),
    (
        "renaming a relative library image",
        "src/content/posts/2026/nested/two.mdx",
        "<img src=\"../../../photos/trips/harbor.jpg\"",
        "<img src=\"../../../photos/trips/port.jpg\"",
    ),
];

/// Cases whose error comes from the YAML parser, whose wording differs from
/// npm `yaml`'s. The text before the parser's message must match.
const PARSER_ERRORS: &[&str] = &["content that can't be parsed blocks"];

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

/// Cases where Posto knowingly does something else than the TypeScript, which
/// tests/media_references.rs covers: references are followed in every file, and
/// one that can't be parsed doesn't stop a change.
const REPLACED: &[&str] = &[
    "public media rewrites in md and mdx only",
    "document-relative rewrites for media outside public",
    "a file that can't be parsed stops the plan",
];

fn cases() -> Vec<Case> {
    let records: Vec<Value> = serde_json::from_str(GOLDEN).expect("golden json");
    records
        .into_iter()
        .filter(|recorded| !REPLACED.contains(&recorded["name"].as_str().unwrap_or_default()))
        .map(|recorded| {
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
            Case {
                name: recorded["name"].as_str().unwrap_or_default().to_string(),
                kind: recorded["kind"].as_str().unwrap_or_default().to_string(),
                config: SiteConfig {
                    layout: SiteLayout {
                        source_folders: vec![SourceFolder {
                            path: "src".into(),
                            url: None,
                        }],
                        ..SiteLayout::default()
                    },
                    ..parse(&recorded["config"])
                },
                groups: parse(&rooted(&recorded["groups"], &root)),
                input: rooted(&recorded["input"], &root),
                site,
                recorded,
            }
        })
        .collect()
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

fn error_text(result: &Result<Value, String>) -> Value {
    match result {
        Ok(_) => Value::Null,
        Err(error) => Value::String(error.clone()),
    }
}

/// Runs one case, returning its result (when it has one worth comparing) or
/// error.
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
            // The TypeScript looked for a content config in any site.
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
        _ if actual != expected => {
            out.push(format!("{path}\n  rust: {actual}\n  ts:   {expected}"))
        }
        _ => {}
    }
}

fn known_difference(case: &str, path: &str) -> bool {
    KNOWN_DIFFERENCES.iter().any(|(name, file, _)| {
        (*name == "*" || *name == case) && (*file == path || path.ends_with(&format!("/{file}")))
    })
}

/// Addresses the TypeScript gives a leading slash when their file moves, and
/// the port writes as they were.
const SPELLED: &[(&str, &str)] = &[(
    "src: \"/images/archive/deeper/gull.jpg\"",
    "src: \"images/archive/deeper/gull.jpg\"",
)];

/// Has the references of [`FOLLOWED`] follow in what was recorded, so all the
/// rest still has to match. Files that the TypeScript only laid out anew are
/// left alone.
fn follow(case: &mut Case) {
    let spelled = |content: &mut Value| {
        let mut text = content.as_str().unwrap_or_default().to_string();
        for (theirs, ours) in SPELLED {
            text = text.replace(theirs, ours);
        }
        *content = json!(text);
    };
    if ["references", "moveLibrary", "editLibrary"].contains(&case.kind.as_str()) {
        let mut same = Vec::new();
        let site = case.recorded["site"]["files"].clone();
        for (path, content) in case.recorded["files"].as_object_mut().expect("files") {
            spelled(content);
            let before = &site[path];
            let (Some(before), Some(after)) = (before.as_str(), content.as_str()) else {
                continue;
            };
            if before != after && meaning(path, before) == meaning(path, after) {
                same.push(format!("/site/{path}"));
                *content = json!(before);
            }
        }
        let writes = case.recorded.pointer_mut("/result/writes");
        if let Some(writes) = writes.and_then(Value::as_array_mut) {
            writes.retain(|write| !same.iter().any(|path| write["path"] == *path));
            writes
                .iter_mut()
                .for_each(|write| spelled(&mut write["content"]));
        }
    }
    for (_, file, theirs, ours) in FOLLOWED.iter().filter(|(name, ..)| *name == case.name) {
        let content = &mut case.recorded["files"][*file];
        let before = content.as_str().unwrap_or_default().to_string();
        assert_eq!(before.matches(theirs).count(), 1, "{}: {file}", case.name);
        let after = before.replace(theirs, ours);
        *content = json!(after);
        let result = &mut case.recorded["result"];
        if result.is_null() {
            continue;
        }
        result["replacements"] = json!(result["replacements"].as_u64().unwrap_or(0) + 1);
        let path = format!("/site/{file}");
        let writes = result["writes"].as_array_mut().expect("writes");
        match writes.iter_mut().find(|write| write["path"] == path) {
            Some(write) => write["content"] = json!(after),
            // It had nothing else to write there. That's the last document.
            None => writes.push(json!({ "path": path, "previous": before, "content": after })),
        }
    }
}

/// What a file says rather than how: its values, and its Markdown body.
fn meaning(path: &str, content: &str) -> Value {
    if let Some(format) = data_document_format(path) {
        return parse_data_document(content, format)
            .current_value()
            .unwrap_or(Value::Null);
    }
    let parsed = parse_file(content);
    json!({ "values": parsed.doc.to_value(), "body": parsed.body })
}

/// Compares a planned write or a file. Known differences compare meaning.
fn same_file(case: &str, path: &str, actual: Option<&str>, expected: &str) -> bool {
    if actual == Some(expected) {
        return true;
    }
    if !known_difference(case, path) {
        return false;
    }
    let actual = actual.unwrap_or_default();
    meaning(path, actual) == meaning(path, expected)
}

/// Before the parser's own words, such as "Could not read <path>: ".
fn before_parser_message(text: &str) -> &str {
    text.find(".md: ").map_or(text, |index| &text[..index + 5])
}

/// Brings known differences in a recorded result to what the port writes,
/// once their meaning has been checked.
fn writes_of(value: &mut Value) -> Option<&mut Vec<Value>> {
    let holder = if value.get("plan").is_some() {
        value.get_mut("plan")?
    } else {
        value
    };
    holder.get_mut("writes")?.as_array_mut()
}

fn reconcile(case: &str, actual: &mut Value, expected: &mut Value, failures: &mut Vec<String>) {
    let Some(actual_writes) = writes_of(actual).map(std::mem::take) else {
        return;
    };
    let Some(expected_writes) = writes_of(expected) else {
        return;
    };
    expected_writes.retain(|write| {
        let path = write["path"].as_str().unwrap_or_default();
        let rewritten = actual_writes
            .iter()
            .any(|ours| ours["path"] == write["path"]);
        if rewritten || !known_difference(case, path) {
            return true;
        }
        // The TypeScript rewrote a file only to reformat it.
        let previous = write["previous"].as_str().unwrap_or_default();
        let content = write["content"].as_str().unwrap_or_default();
        if meaning(path, previous) != meaning(path, content) {
            failures.push(format!(
                "{case}: {path} changed meaning but the port left it"
            ));
        }
        false
    });
    for (ours, theirs) in actual_writes.iter().zip(expected_writes.iter_mut()) {
        let path = theirs["path"].as_str().unwrap_or_default().to_string();
        if ours["path"] != theirs["path"] {
            continue;
        }
        if same_file(
            case,
            &path,
            ours["content"].as_str(),
            theirs["content"].as_str().unwrap_or_default(),
        ) {
            theirs["content"] = ours["content"].clone();
        }
    }
    if let Some(writes) = writes_of(actual) {
        *writes = actual_writes;
    }
}

fn reconcile_blockers(actual: &Value, expected: &mut Value) {
    let ours = actual["plan"]["blockers"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if let Some(theirs) = expected["plan"]["blockers"].as_array_mut() {
        for (mine, recorded) in ours.iter().zip(theirs.iter_mut()) {
            let (Some(mine_text), Some(recorded_text)) = (mine.as_str(), recorded.as_str()) else {
                continue;
            };
            if before_parser_message(mine_text) == before_parser_message(recorded_text) {
                *recorded = mine.clone();
            }
        }
    }
}

#[test]
fn media_writes_match_the_typescript() {
    let mut failures = Vec::new();
    for mut case in cases() {
        follow(&mut case);
        let root = case.site.root.clone();
        let outcome = run(&case);
        let error = unrooted(&error_text(&outcome), &root);
        let mut recorded_error = case.recorded["error"].clone();
        if PARSER_ERRORS.contains(&case.name.as_str()) {
            if let (Some(ours), Some(theirs)) = (error.as_str(), recorded_error.as_str()) {
                if before_parser_message(ours) == before_parser_message(theirs) {
                    recorded_error = error.clone();
                }
            }
        }
        if error != recorded_error {
            failures.push(format!(
                "{}: error\n  rust: {error}\n  ts:   {}",
                case.name, case.recorded["error"]
            ));
        }
        if let Ok(result) = &outcome {
            if !result.is_null() && !case.recorded["result"].is_null() {
                let mut result = unrooted(result, &root);
                let mut expected = case.recorded["result"].clone();
                reconcile(&case.name, &mut result, &mut expected, &mut failures);
                if PARSER_ERRORS.contains(&case.name.as_str()) {
                    reconcile_blockers(&result, &mut expected);
                }
                let mut differences = Vec::new();
                diff(&result, &expected, "result", &mut differences);
                for difference in differences {
                    failures.push(format!("{}: {difference}", case.name));
                }
            }
        }
        let files = case.site.files();
        let expected = case.recorded["files"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        for (path, content) in &expected {
            let actual = files.get(path).map(String::as_str);
            if !same_file(
                &case.name,
                path,
                actual,
                content.as_str().unwrap_or_default(),
            ) {
                failures.push(format!(
                    "{}: {path}\n  rust: {actual:?}\n  ts:   {content}",
                    case.name
                ));
            }
        }
        for path in files.keys() {
            if !expected.contains_key(path) {
                failures.push(format!("{}: unexpected file {path}", case.name));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}
