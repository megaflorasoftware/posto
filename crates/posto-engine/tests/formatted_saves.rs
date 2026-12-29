//! Saves in a site that has a formatter, together with changes from elsewhere.
#![cfg(unix)]

use posto_backend::media::publish::{execute, Hooks, PlannedWrite, PublishRequest};
use posto_backend::save::{save_formatted, tidy, Base, SaveOutcome};
use posto_backend::{format, paths::PathExt as _, AppDirs, Backend};
use posto_engine::current_file::{save_over, CurrentFile, FileEvent, Unwritten};
use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt as _;

struct Site {
    _dir: tempfile::TempDir,
    root: String,
}

impl Site {
    /// `script` is what formats, from its input to its output. `$F` is the site.
    fn new(script: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().join("site");
        git2::Repository::init(&root).unwrap();
        std::fs::create_dir_all(root.join("node_modules/.bin")).unwrap();
        std::fs::write(root.join(".prettierrc"), "{}").unwrap();
        let program = root.join("node_modules/.bin/prettier");
        let script = format!("#!/bin/sh\nF='{}'\n{script}\n", root.display());
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let backend = Backend::new(AppDirs::in_root(&dir.path().join("app")));
        posto_backend::trust::trust(&backend, &root.to_text(), &root.to_text()).unwrap();
        format::use_in(&backend, &root.to_text());
        Self {
            root: root.to_text(),
            _dir: dir,
        }
    }

    fn path(&self, path: &str) -> String {
        format!("{}/{path}", self.root)
    }

    fn put(&self, path: &str, text: &str) {
        std::fs::write(self.path(path), text).unwrap();
    }

    fn get(&self, path: &str) -> String {
        std::fs::read_to_string(self.path(path)).unwrap()
    }

    fn open(&self, path: &str) -> CurrentFile {
        let mut file = CurrentFile::new();
        file.open_file(self.path(path));
        file.run_until_idle();
        file
    }
}

/// As Prettier has emphasis.
const EMPHASIS: &str = "sed 's/\\*/_/g'";

fn edit(file: &mut CurrentFile, text: &str) {
    let token = file.on_edit(text.into());
    file.autosave_elapsed(token);
}

fn asks(events: &[FileEvent]) -> bool {
    let asks = |event: &FileEvent| matches!(event, FileEvent::SaveConflict { .. });
    events.iter().any(asks)
}

/// What the app does when it quits, before it formats anything.
fn write_all(file: &mut CurrentFile) -> BTreeMap<String, Base> {
    let mut written: BTreeMap<String, Base> = BTreeMap::new();
    for write in file.unwritten() {
        let Unwritten {
            path,
            content,
            base,
            entry,
        } = write;
        let base = written.remove(&path).or(base).unwrap();
        let next = save_over(&path, &base, &content, entry.as_ref()).unwrap();
        written.insert(path, next);
    }
    written
}

fn quit(file: &mut CurrentFile) {
    write_all(file).keys().for_each(|path| tidy(path));
}

const LIST: &str = "- a *a*\n- b *b*\n- c *c*\n- d *d*\n- e *e*\n";

/// Where every line is next to one that the formatter changed.
#[test]
fn quitting_keeps_what_was_pulled_into_a_formatted_list() {
    for (script, text) in [
        (EMPHASIS, LIST.to_string()),
        (EMPHASIS, LIST.replace('\n', "\n\n")),
        ("tr -d '\\r'", LIST.replace('\n', "\r\n")),
    ] {
        let site = Site::new(script);
        site.put("a.md", &text);
        let mut file = site.open("a.md");
        edit(&mut file, &text.replace("- a", "- a1"));
        file.run_until_idle();
        let formatted = site.get("a.md");
        assert_ne!(formatted, text.replace("- a", "- a1"));
        site.put("a.md", &formatted.replace("- e", "- e pulled"));
        file.on_edit(text.replace("- a", "- a12"));
        quit(&mut file);
        let expected = formatted
            .replace("- a1", "- a12")
            .replace("- e", "- e pulled");
        assert_eq!(site.get("a.md"), expected);
    }
}

#[test]
fn keeping_ours_after_typing_on_keeps_what_was_pulled() {
    let site = Site::new(EMPHASIS);
    site.put("a.md", LIST);
    let mut file = site.open("a.md");
    edit(&mut file, &LIST.replace("- a", "- a1"));
    file.run_until_idle();
    let theirs = site.get("a.md").replace("- a1", "- a theirs");
    site.put("a.md", &theirs.replace("- e", "- e pulled"));
    edit(&mut file, &LIST.replace("- a", "- a12"));
    let step = file.next_step().unwrap();
    file.on_edit(LIST.replace("- a", "- a123"));
    let result = step.run();
    file.finish(step.id, result);
    assert!(asks(&file.take_events()));
    file.resolve_conflict(&site.path("a.md"), true);
    file.run_until_idle();
    let expected = "- a123 _a_\n- b _b_\n- c _c_\n- d _d_\n- e pulled _e_\n";
    assert_eq!(site.get("a.md"), expected);
}

/// A formatter that changes every line leaves only blank ones that are the same.
#[test]
fn the_same_paragraph_changed_twice_is_asked_about() {
    let text = "## One *a*\n\n- two *b*\n\nThree *c*.\n\nFour *d*.\n";
    for at in ["One", "two", "Three", "Four"] {
        let site = Site::new(EMPHASIS);
        site.put("a.md", text);
        let mut file = site.open("a.md");
        let first = text.replace("*d*", "*d* 1");
        edit(&mut file, &first);
        file.run_until_idle();
        let theirs = site.get("a.md").replace(at, &format!("{at} pulled"));
        site.put("a.md", &theirs);
        let ours = first.replace(at, &format!("{at} typed"));
        edit(&mut file, &ours);
        assert!(asks(&file.run_until_idle()), "{at}");
        assert_eq!(site.get("a.md"), theirs);
        file.resolve_conflict(&site.path("a.md"), true);
        file.run_until_idle();
        assert_eq!(site.get("a.md"), ours.replace('*', "_"));
        assert_eq!(file.content(), site.get("a.md"));
    }
}

/// Quitting without a formatter that works, all the same.
#[test]
fn nothing_is_there_twice_after_quitting() {
    let site = Site::new("if [ -f \"$F/off\" ]; then exit 2; fi; sed 's/\\*/_/g'");
    let text = "One *a*\n\nTwo *b*\n\nThree *c*\n";
    site.put("a.md", text);
    let mut file = site.open("a.md");
    edit(&mut file, &text.replace("Three", "Three 1"));
    file.run_until_idle();
    site.put("off", "");
    site.put("a.md", &site.get("a.md").replace("Two", "Two pulled"));
    file.on_edit(text.replace("Three", "Three 2").replace("Two", "Two typed"));
    quit(&mut file);
    assert_eq!(
        site.get("a.md"),
        "One _a_\n\nTwo typed *b*\n\nThree 2 *c*\n"
    );
}

#[test]
fn options_that_change_in_a_pull_make_no_conflict() {
    let script = "if [ -f \"$F/new\" ]; then sed 's/_/*/g'; else sed 's/\\*/_/g'; fi";
    let site = Site::new(script);
    site.put("a.md", LIST);
    let mut file = site.open("a.md");
    edit(&mut file, &LIST.replace("- a", "- a1"));
    file.run_until_idle();
    site.put("new", "");
    let pulled = site
        .get("a.md")
        .replace('_', "*")
        .replace("- e", "- e pulled");
    site.put("a.md", &pulled);
    edit(&mut file, &LIST.replace("- a", "- a12"));
    assert!(!asks(&file.run_until_idle()));
    assert_eq!(site.get("a.md"), pulled.replace("- a1", "- a12"));
}

#[test]
fn quitting_keeps_what_a_question_about_another_file_is_for() {
    let site = Site::new("cat");
    site.put("a.md", "One.\n");
    site.put("b.md", "B.\n");
    let mut file = site.open("a.md");
    site.put("a.md", "Theirs.\n");
    file.on_edit("Ours.\n".into());
    file.open_file(site.path("b.md"));
    assert!(asks(&file.run_until_idle()));
    quit(&mut file);
    assert_eq!(site.get("a.md"), "Ours.\n");
}

#[test]
fn typing_on_while_a_save_merges_is_no_conflict() {
    let site = Site::new(EMPHASIS);
    site.put("a.md", "One.\n\nTwo.\n\nThree.\n");
    let mut file = site.open("a.md");
    edit(&mut file, "One *x*.\n\nTwo.\n\nThree.\n");
    let step = file.next_step().unwrap();
    site.put("a.md", "One.\n\nTwo.\n\nThree, pulled.\n");
    edit(&mut file, "One *x* y.\n\nTwo.\n\nThree.\n");
    let result = step.run();
    file.finish(step.id, result);
    assert!(!asks(&file.run_until_idle()));
    assert_eq!(site.get("a.md"), "One _x_ y.\n\nTwo.\n\nThree, pulled.\n");
}

#[test]
fn keeping_ours_keeps_what_changed_elsewhere_in_other_lines() {
    let site = Site::new(EMPHASIS);
    site.put("a.md", "Top.\n\nMid *m*.\n\nEnd.\n");
    let mut file = site.open("a.md");
    edit(&mut file, "Top 1.\n\nMid *m*.\n\nEnd.\n");
    file.run_until_idle();
    assert_eq!(site.get("a.md"), "Top 1.\n\nMid _m_.\n\nEnd.\n");
    site.put("a.md", "Top theirs.\n\nMid _m_, pulled.\n\nEnd.\n");
    edit(&mut file, "Top 2.\n\nMid *m*.\n\nEnd.\n");
    assert!(asks(&file.run_until_idle()));
    file.resolve_conflict(&site.path("a.md"), true);
    file.run_until_idle();
    assert_eq!(site.get("a.md"), "Top 2.\n\nMid _m_, pulled.\n\nEnd.\n");
    assert_eq!(file.content(), site.get("a.md"));
}

#[test]
fn line_endings_that_the_formatter_changes_are_no_edits() {
    let site = Site::new("tr -d '\\r'");
    let base = Base {
        text: "Top 1.\r\n\r\nMid.\r\n\r\nEnd.\r\n".into(),
        disk: "Top 1.\n\nMid.\n\nEnd.\n".into(),
    };
    let ours = base.text.replace("Top 1", "Top 2");
    site.put("a.md", "Top 1.\n\nMid.\n\nEnd, pulled.\n");
    let saved = save_formatted(&site.path("a.md"), &base, &ours).unwrap();
    assert!(matches!(saved, SaveOutcome::Merged { .. }), "{saved:?}");
    assert_eq!(site.get("a.md"), "Top 2.\n\nMid.\n\nEnd, pulled.\n");
}

/// While the formatter can't read what's being typed, too.
#[test]
fn a_formatter_that_fails_makes_no_conflicts() {
    let script = "T=$(cat; echo x); T=${T%x}\n\
        case \"$T\" in *BROKEN*) exit 2;; esac\nprintf '%s' \"$T\" | sed 's/\\*/_/g'";
    let site = Site::new(script);
    site.put("a.md", "Top *t*.\n\nMid *m*.\n\nEnd.\n");
    let mut file = site.open("a.md");
    edit(&mut file, "Top *t*.\n\nMid *m*.\n\nEnd 1.\n");
    file.run_until_idle();
    site.put("a.md", "Top _t_, pulled.\n\nMid _m_.\n\nEnd 1.\n");
    edit(&mut file, "Top *t*.\n\nMid *m*.\n\nEnd BROKEN.\n");
    assert!(!asks(&file.run_until_idle()));
    assert_eq!(
        site.get("a.md"),
        "Top _t_, pulled.\n\nMid _m_.\n\nEnd BROKEN.\n"
    );
}

#[test]
fn a_change_made_while_the_merge_is_formatted_stays() {
    let script = "T=$(cat; echo x); T=${T%x}\n\
        case \"$T\" in *ours*pulled*) printf 'One.\\n\\nMid *m* pulled.\\n\\nThree.\\n\\nNew.\\n' > \"$F/a.md\";; esac\n\
        printf '%s' \"$T\" | sed 's/\\*/_/g'";
    let site = Site::new(script);
    site.put("a.md", "One.\n\nMid *m* pulled.\n\nThree.\n");
    let base = Base::from("One.\n\nMid *m*.\n\nThree.\n");
    let ours = "One, ours.\n\nMid *m*.\n\nThree.\n";
    save_formatted(&site.path("a.md"), &base, ours).unwrap();
    let expected = "One, ours.\n\nMid _m_ pulled.\n\nThree.\n\nNew.\n";
    assert_eq!(site.get("a.md"), expected);
}

#[test]
fn quitting_with_two_writes_left_keeps_what_was_pulled() {
    for script in ["cat", EMPHASIS] {
        let site = Site::new(script);
        site.put("a.md", "One *a*.\n\nTwo.\n\nThree.\n");
        let mut file = site.open("a.md");
        edit(&mut file, "One *a* 1.\n\nTwo.\n\nThree.\n");
        site.put("a.md", "One *a*.\n\nTwo.\n\nThree, pulled.\n");
        file.on_edit("One *a* 2.\n\nTwo.\n\nThree.\n".into());
        // Formatted already, as it had to be merged.
        write_all(&mut file);
        let expected = match script {
            "cat" => "One *a* 2.\n\nTwo.\n\nThree, pulled.\n",
            _ => "One _a_ 2.\n\nTwo.\n\nThree, pulled.\n",
        };
        assert_eq!(site.get("a.md"), expected);
        tidy(&site.path("a.md"));
        assert_eq!(site.get("a.md"), expected);
    }
}

#[test]
fn entries_of_a_formatted_data_file_change_apart() {
    let site = Site::new("sed -e 's/^  *//'");
    let raw = "{\n    \"a\": \"1\",\n    \"b\": \"2\",\n    \"c\": \"3\"\n}\n";
    site.put("d.json", raw);
    let mut file = site.open("d.json");
    edit(&mut file, &raw.replace("\"1\"", "\"1x\""));
    file.run_until_idle();
    let theirs = site.get("d.json").replace("\"3\"", "\"3 pulled\"");
    site.put("d.json", &theirs);
    edit(&mut file, &raw.replace("\"1\"", "\"1xy\""));
    assert!(!asks(&file.run_until_idle()));
    let expected = "{\n\"a\": \"1xy\",\n\"b\": \"2\",\n\"c\": \"3 pulled\"\n}\n";
    assert_eq!(site.get("d.json"), expected);
}

#[test]
fn a_file_that_goes_back_to_what_the_editor_has_is_known() {
    let site = Site::new(EMPHASIS);
    let raw = "Top *t*.\n\nEnd.\n";
    site.put("a.md", raw);
    let mut file = site.open("a.md");
    edit(&mut file, "Top *t*!\n\nEnd.\n");
    file.run_until_idle();
    edit(&mut file, raw);
    file.run_until_idle();
    assert_eq!(site.get("a.md"), "Top _t_.\n\nEnd.\n");
    // As `git checkout` does.
    site.put("a.md", raw);
    file.reload_from_disk();
    file.run_until_idle();
    edit(&mut file, "Top *t* more.\n\nEnd.\n");
    assert!(!asks(&file.run_until_idle()));
    assert_eq!(site.get("a.md"), "Top _t_ more.\n\nEnd.\n");
}

#[test]
fn tidying_leaves_a_file_that_changes_meanwhile() {
    let site = Site::new("cat > /dev/null; echo 'Typed.' > \"$F/a.md\"; echo 'Hi _you_.'");
    site.put("a.md", "Hi *you*.\n");
    tidy(&site.path("a.md"));
    assert_eq!(site.get("a.md"), "Typed.\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_publish_notices_an_edit_made_while_it_formats() {
    let script = "T=$(cat; echo x); T=${T%x}\n\
        printf 'image: ./a.jpg\\nalt: Edited\\n' > \"$F/a.yml\"\nprintf '%s' \"$T\"";
    let site = Site::new(script);
    std::fs::remove_dir_all(site.path(".git")).unwrap();
    let repository = git2::Repository::init(&site.root).unwrap();
    let mut config = repository.config().unwrap();
    config.set_str("user.name", "Test").unwrap();
    config.set_str("user.email", "test@example.com").unwrap();
    let origin = tempfile::tempdir().unwrap();
    git2::Repository::init_bare(origin.path()).unwrap();
    let address = origin.path().to_str().unwrap();
    repository.remote("origin", address).unwrap();
    let previous = "image: ./a.jpg\nalt: Old\n";
    site.put("a.yml", previous);
    let request = PublishRequest {
        root: site.root.clone(),
        message: "Publish".into(),
        sources: Vec::new(),
        uploads: Vec::new(),
        removals: Vec::new(),
        deletes: Vec::new(),
        writes: vec![PlannedWrite {
            path: site.path("a.yml"),
            previous: previous.into(),
            content: "image: https://cdn/a.jpg\nalt: Old\n".into(),
        }],
    };
    let progress = std::sync::Arc::new(|_| {});
    let published = execute(request, Default::default(), progress, Hooks::default()).await;
    assert!(published.is_err());
    assert_eq!(site.get("a.yml"), "image: ./a.jpg\nalt: Edited\n");
}
