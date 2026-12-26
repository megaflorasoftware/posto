//! Nobody's files are lost, copied or overwritten: what happens on a real disk
//! when folders move, files change elsewhere, or can't be read or written.

mod media_common;

use media_common::Site;
use posto_core::project::detect::ProjectType;
use posto_core::{FileEntry, FileGroup, SiteConfig};
use posto_engine::current_file::{CurrentFile, FileChanges, FileEvent, StepOutput};
use posto_engine::entry_files::{deletion, rename_entries, translation_renames};
use posto_engine::file_actions::{rename_for_template, TemplateRename};
use posto_engine::media::image_library_references::LeftBehind;
use posto_engine::media::media_manage::{
    delete_file_media_items, other_files_text, rename_file_media_item,
};
use posto_engine::media::media_moves::{prepare_file_media_move, FileMediaMoveInput};
use posto_engine::media::public_media_files::MediaFolder;
use serde_json::json;

const POST: &str = "---\ntitle: Trip\n---\n\nFirst.\n\nSecond.\n\nThird.\n";

/// Posts that are files or folders, named after their titles.
fn mixed() -> SiteConfig {
    serde_json::from_value(json!({ "media": [], "content": [{
        "name": "posts", "type": "collection", "path": "posts", "layout": "mixed",
        "filename": "{fields.title|slug}.md",
        "fields": [{ "name": "title", "type": "string" }],
    }]}))
    .expect("config")
}

fn groups(site: &Site) -> Vec<FileGroup> {
    posto_backend::fs::list_files(site.root.clone()).expect("files")
}

fn open(site: &Site, path: &str) -> CurrentFile {
    let mut file = CurrentFile::new();
    file.open_file(site.abs(path));
    file.run_until_idle();
    assert_eq!(file.file_path(), Some(&*site.abs(path)));
    file
}

fn type_and_save(file: &mut CurrentFile, content: &str) -> Vec<FileEvent> {
    let token = file.on_edit(content.to_string());
    file.autosave_elapsed(token);
    file.run_until_idle()
}

/// The disk may take two spellings of a name for one.
fn ignores_case(site: &Site) -> bool {
    site.write("case-probe", "");
    let ignores = site.exists("CASE-PROBE");
    std::fs::remove_file(site.path("case-probe")).expect("probe");
    ignores
}

#[test]
fn a_page_in_a_folder_that_is_renamed_goes_with_it() {
    let site = Site::new();
    site.write("posts/trip/index.md", POST);
    site.write("posts/trip/day-one.md", "One.\n");
    let mut file = open(&site, "posts/trip/index.md");
    let token = file.on_edit(POST.replace("Trip", "Tour"));
    // Before the pause that saves it is over.
    file.open_file(site.abs("posts/trip/day-one.md"));
    file.autosave_elapsed(token);
    let step = file.next_step().expect("a save");
    file.finish(step.id, step.run());
    let saved = file.take_events();
    let [FileEvent::Saved { path, content }] = &saved[..] else {
        panic!("{saved:?}");
    };
    let open = file.file_path().map(str::to_string);
    let rename = rename_for_template(
        &site.root,
        open.as_deref(),
        path,
        content,
        &mixed(),
        &groups(&site),
        &ProjectType::Generic.into(),
    );
    let TemplateRename::Rename { from, to } = rename else {
        panic!("{rename:?}");
    };
    file.rename_open_file(&from, &to);
    // The other page opens, and is typed in while the folder waits.
    let step = file.next_step().expect("a read");
    file.finish(step.id, step.run());
    let step = file.next_step().expect("a rename");
    let token = file.on_edit("One, edited.\n".into());
    file.autosave_elapsed(token);
    file.finish(step.id, step.run());
    file.run_until_idle();
    assert_eq!(
        file.file_path(),
        Some(&*site.abs("posts/tour/day-one.md")),
        "the open page is where the folder went"
    );
    assert_eq!(file.active_key(), Some(&*site.abs("posts/tour/day-one.md")));
    type_and_save(&mut file, "One, edited twice.\n");
    assert!(
        !site.exists("posts/trip"),
        "nothing brought the folder back"
    );
    assert_eq!(site.read("posts/tour/day-one.md"), "One, edited twice.\n");
}

#[test]
fn a_page_about_to_open_follows_its_folder() {
    let site = Site::new();
    site.write("posts/trip/index.md", POST);
    site.write("posts/trip/day-one.md", "One.\n");
    let mut file = open(&site, "posts/trip/index.md");
    file.rename_open_file(
        &site.abs("posts/trip/index.md"),
        &site.abs("posts/tour/index.md"),
    );
    file.open_file(site.abs("posts/trip/day-one.md"));
    file.run_until_idle();
    assert_eq!(file.file_path(), Some(&*site.abs("posts/tour/day-one.md")));
}

#[test]
fn a_name_that_only_differs_in_case_can_change() {
    let site = Site::new();
    site.write("posts/trip.md", POST);
    site.write("posts/other.md", POST);
    let mut file = open(&site, "posts/trip.md");
    file.rename_open_file(&site.abs("posts/trip.md"), &site.abs("posts/Trip.md"));
    file.run_until_idle();
    assert_eq!(file.file_path(), Some(&*site.abs("posts/Trip.md")));
    let mut names = posto_backend::fs::names_in(&site.abs("posts"));
    names.sort();
    assert_eq!(names, ["Trip.md", "other.md"]);

    // Another file with that name in another case is still another file.
    if ignores_case(&site) {
        file.rename_open_file(&site.abs("posts/Trip.md"), &site.abs("posts/OTHER.md"));
        let events = file.run_until_idle();
        assert!(matches!(
            &events[..],
            [FileEvent::RenameFinished { result: Err(_), .. }]
        ));
        assert_eq!(site.files().len(), 2);
    }
}

#[test]
fn a_file_that_cannot_be_read_any_more_is_not_overwritten() {
    let site = Site::new();
    site.write("posts/a.md", "Café\n");
    let mut file = open(&site, "posts/a.md");
    let latin = b"Caf\xe9, and a day of work\n";
    std::fs::write(site.path("posts/a.md"), latin).expect("another editor");
    let events = type_and_save(&mut file, "Café au lait\n");
    let [FileEvent::SaveFailed { error, .. }] = &events[..] else {
        panic!("{events:?}");
    };
    assert!(error.contains("a.md") && error.contains("UTF-8"), "{error}");
    assert_eq!(std::fs::read(site.path("posts/a.md")).expect("file"), latin);
    assert!(file.has_unsaved_changes(), "what was typed is still there");
}

#[test]
fn keeping_ones_own_version_keeps_other_changes_from_outside() {
    let site = Site::new();
    site.write("posts/a.md", POST);
    let mut file = open(&site, "posts/a.md");
    let theirs = POST
        .replace("First.", "First, theirs.")
        .replace("Third.", "Third, theirs.");
    site.write("posts/a.md", &theirs);
    let events = type_and_save(&mut file, &POST.replace("First.", "First, ours."));
    let path = site.abs("posts/a.md");
    assert!(events.contains(&FileEvent::SaveConflict { path: path.clone() }));
    file.resolve_conflict(&path, true);
    let events = file.run_until_idle();
    let both = theirs.replace("First, theirs.", "First, ours.");
    assert_eq!(site.read("posts/a.md"), both);
    assert_eq!(file.content(), both);
    // The editor shows what it saved.
    assert!(events
        .iter()
        .any(|event| matches!(event, FileEvent::Reloaded { content, .. } if *content == both)));
    assert!(!file.has_unsaved_changes());
}

#[test]
fn deleting_a_folder_names_everything_in_it() {
    let site = Site::new();
    for path in [
        "index.md",
        "build/plan.jpg",
        "out/route.gpx",
        ".draft/notes.md",
        "node_modules/x.js",
        ".DS_Store",
    ] {
        site.write(&format!("posts/trip/{path}"), "x");
    }
    let file = FileEntry {
        path: site.abs("posts/trip/index.md"),
        ..FileEntry::default()
    };
    let found = deletion(&site.root, &mixed(), &file);
    assert_eq!(
        found.others,
        [
            ".draft/notes.md",
            "build/plan.jpg",
            "node_modules/x.js",
            "out/route.gpx"
        ]
    );
    let (_, question) = found.question().expect("a question");
    assert!(question.contains("4 other files"), "{question}");
}

/// Jekyll serves its whole folder.
fn served_site() -> (Site, MediaFolder) {
    let site = Site::new();
    site.write("_config.yml", "title: Trips\n");
    site.write("about/index.md", POST);
    site.write("about/team.md", POST);
    site.write("trips/rome/index.md", POST);
    site.write("trips/rome/forum.jpg", "x");
    site.write("images/a.png", "x");
    std::fs::create_dir_all(site.path("uploads")).expect("folder");
    let folder = posto_core::project::layout::StaticFolder::at_top("");
    (site, MediaFolder::Static(folder))
}

#[test]
fn folders_of_pages_are_not_media_folders() {
    let (site, folder) = served_site();
    let listed = folder.list(&site.root).expect("listed");
    let expected = ["images", "trips", "trips/rome", "uploads"];
    let expected: Vec<_> = expected.iter().map(|path| site.abs(path)).collect();
    assert_eq!(listed.directories, expected);
}

#[test]
fn deleting_a_media_folder_asks_about_what_is_not_media() {
    let (site, folder) = served_site();
    let root = folder.root(&site.root);
    let folders = [site.abs("trips")];
    let asked = delete_file_media_items(&root, &[], &folders, &[]);
    assert_eq!(asked.asks, ["trips/rome/index.md"]);
    assert!(asked.deleted.is_empty() && site.exists("trips/rome/forum.jpg"));
    let text = other_files_text(&asked.asks).expect("a text");
    assert!(text.contains("trips/rome/index.md"), "{text}");
    // Another page since the question.
    site.write("trips/rome/.draft/day.md", POST);
    let again = delete_file_media_items(&root, &[], &folders, &asked.asks);
    assert_eq!(again.asks.len(), 2);
    assert!(site.exists("trips/rome/index.md"));
    let gone = delete_file_media_items(&root, &[], &folders, &again.asks);
    assert_eq!((gone.asks.len(), gone.error), (0, None));
    assert!(!site.exists("trips"));
    // Nothing but media needs no question.
    let gone = delete_file_media_items(&root, &[], &[site.abs("images")], &[]);
    assert_eq!(gone.deleted, [site.abs("images")]);
}

/// Runs work on files as the app does, between saves.
fn run_exclusive(file: &mut CurrentFile, work: impl FnOnce() -> FileChanges) -> Vec<FileEvent> {
    let id = file.run_exclusive();
    let mut events = Vec::new();
    let mut work = Some(work);
    loop {
        let (mut new, step) = file.poll();
        events.append(&mut new);
        let Some(step) = step else { return events };
        let result = match work.take_if(|_| step.id == id) {
            Some(work) => {
                let changes = work();
                // Typed while it ran, and the pause after it is over.
                let token = file.on_edit(format!("{}\nMore.\n", file.content()));
                file.autosave_elapsed(token);
                Ok(StepOutput::Changed(changes))
            }
            None => step.run(),
        };
        file.finish(step.id, result);
    }
}

#[test]
fn an_open_page_follows_a_media_folder_that_moves() {
    let (site, folder) = served_site();
    let mut file = open(&site, "trips/rome/index.md");
    let listed = folder.list(&site.root).expect("listed");
    let moving = prepare_file_media_move(FileMediaMoveInput {
        root: site.root.clone(),
        media_root: folder.root(&site.root),
        groups: groups(&site),
        directories: listed.directories,
        files: listed.files,
        moving_directories: vec![site.abs("trips/rome")],
        destination_directory: site.abs("images"),
        ..FileMediaMoveInput::default()
    })
    .expect("a move");
    run_exclusive(&mut file, || {
        let moved = moving.execute(LeftBehind::Leave).expect("moved");
        moved.changes()
    });
    assert!(
        !site.exists("trips/rome"),
        "nothing brought the folder back"
    );
    assert_eq!(file.file_path(), Some(&*site.abs("images/rome/index.md")));
    assert!(site.read("images/rome/index.md").ends_with("More.\n"));
}

#[test]
fn an_open_page_keeps_new_addresses_and_what_is_typed_meanwhile() {
    let (site, folder) = served_site();
    site.write(
        "page.md",
        "---\ntitle: P\n---\n![](/trips/rome/a.jpg)\n\nText.\n",
    );
    let root = folder.root(&site.root);
    site.write("trips/rome/a.jpg", "a");
    let mut file = open(&site, "page.md");
    run_exclusive(&mut file, || {
        let config = SiteConfig {
            layout: posto_core::project::layout::SiteLayout {
                static_folders: vec![posto_core::project::layout::StaticFolder::at_top("")],
                ..Default::default()
            },
            ..SiteConfig::default()
        };
        let path = site.abs("trips/rome/a.jpg");
        let left = LeftBehind::Leave;
        let renamed = rename_file_media_item(
            &site.root,
            &root,
            &config,
            &groups(&site),
            &path,
            "b.jpg",
            left,
        );
        renamed.expect("renamed").changes()
    });
    let saved = site.read("page.md");
    assert!(saved.contains("/trips/rome/b.jpg"), "{saved}");
    assert!(saved.ends_with("More.\n"), "{saved}");
}

#[test]
fn an_open_page_goes_with_a_media_folder_that_is_deleted() {
    let (site, folder) = served_site();
    let mut file = open(&site, "trips/rome/index.md");
    run_exclusive(&mut file, || {
        let known = ["trips/rome/index.md".to_string()];
        let root = folder.root(&site.root);
        delete_file_media_items(&root, &[], &[site.abs("trips")], &known).changes()
    });
    assert_eq!(file.file_path(), None);
    assert!(!site.exists("trips"), "nothing brought the page back");
}

#[test]
fn what_is_left_to_save_follows_a_rename_that_is_done() {
    let site = Site::new();
    site.write("posts/trip/index.md", POST);
    let mut file = open(&site, "posts/trip/index.md");
    file.rename_open_file(
        &site.abs("posts/trip/index.md"),
        &site.abs("posts/tour/index.md"),
    );
    let step = file.next_step().expect("a rename");
    file.on_edit("Last words.\n".into());
    let result = step.run();
    // The app quits before the result is in, and hands it over then.
    file.finish(step.id, result);
    let left = file.unwritten();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].path, site.abs("posts/tour/index.md"));
    assert_eq!(left[0].base.as_deref(), Some(POST));
}

#[test]
fn an_open_translation_follows_its_entry() {
    let site = Site::new();
    for language in ["en", "fr"] {
        site.write(&format!("content/{language}/trip/index.md"), POST);
        site.write(&format!("content/{language}/trip/day.md"), "One.\n");
    }
    let config: SiteConfig = serde_json::from_value(json!({
        "content": [{ "name": "posts", "path": "content", "layout": "mixed" }],
        "languages": [
            { "code": "en", "folder": "content/en" },
            { "code": "fr", "folder": "content/fr" },
        ],
    }))
    .expect("config");
    let (from, to) = ("content/en/trip/index.md", "content/en/tour/index.md");
    let (from, to) = (site.abs(from), site.abs(to));
    let mut renames = vec![(from.clone(), to.clone())];
    renames.extend(translation_renames(
        &site.root,
        &config,
        &ProjectType::Generic.into(),
        &from,
        &to,
        &groups(&site),
    ));
    let mut file = open(&site, "content/fr/trip/day.md");
    run_exclusive(&mut file, || {
        let (result, changes) = rename_entries(&renames);
        result.expect("renamed");
        changes
    });
    let path = "content/fr/tour/day.md";
    assert_eq!(file.file_path(), Some(&*site.abs(path)));
    assert_eq!(site.read(path), "One.\n\nMore.\n");
    assert!(!site.exists("content/fr/trip"));

    // One that fails doesn't hide that others moved.
    let missing = (site.abs("no.md"), site.abs("nope.md"));
    let back = (to, from);
    let (result, changes) = rename_entries(&[back.clone(), missing]);
    assert!(result.is_err());
    let folder = |path: &str| path.trim_end_matches("/index.md").to_string();
    assert_eq!(changes.moved, [(folder(&back.0), folder(&back.1))]);
}

#[test]
fn edits_that_cannot_be_saved_are_not_left_behind() {
    let site = Site::new();
    site.write("posts/a.md", "One.\n");
    site.write("posts/b.md", "Other.\n");
    let mut file = open(&site, "posts/a.md");
    let set_read_only = |on: bool| {
        let path = site.path("posts/a.md");
        let mut permissions = std::fs::metadata(&path).expect("file").permissions();
        permissions.set_readonly(on);
        std::fs::set_permissions(path, permissions).expect("permissions");
    };
    set_read_only(true);
    file.on_edit("One, edited.\n".into());
    file.open_file(site.abs("posts/b.md"));
    let events = file.run_until_idle();
    assert!(
        matches!(
            &events[..],
            [FileEvent::SaveFailed { .. }, FileEvent::OpenFailed { .. }]
        ),
        "{events:?}"
    );
    assert_eq!(file.file_path(), Some(&*site.abs("posts/a.md")));
    assert_eq!(file.content(), "One, edited.\n");
    assert!(file.could_not_save(), "quitting asks");

    // It's tried again on the way to another file.
    set_read_only(false);
    file.open_file(site.abs("posts/b.md"));
    file.run_until_idle();
    assert_eq!(file.file_path(), Some(&*site.abs("posts/b.md")));
    assert_eq!(site.read("posts/a.md"), "One, edited.\n");
}
