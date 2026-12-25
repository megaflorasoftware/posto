//! Entries of data files while the files change: whatever happens to one, an edit
//! or a delete reaches the entry the user meant, or nothing.

use posto_backend::paths::PathExt as _;
use posto_core::{Collection, FileEntry, PathSegment};
use posto_engine::current_file::{save_over, CurrentFile, FileEvent};
use posto_engine::data_entries::create_data_document_entry;
use posto_engine::file_groups::data_group;
use posto_engine::form::{Form, FormChange, LeftForms};
use serde_json::{json, Value};

/// The parts of a window that have to do with entries, wired as the app does.
struct Window {
    dir: tempfile::TempDir,
    collection: Collection,
    session: CurrentFile,
    form: Option<Form>,
    left: LeftForms,
    /// As it was last read.
    sidebar: Vec<FileEntry>,
    errors: Vec<String>,
    conflicts: usize,
}

fn key(name: &str) -> Vec<PathSegment> {
    vec![name.into()]
}

impl Window {
    fn new(file: &str, content: &str, positional: bool) -> Self {
        let format = match file.rsplit('.').next() {
            Some("yml") => "yaml",
            other => other.expect("an extension"),
        };
        let collection = serde_json::from_value(json!({
            "name": "nav", "type": "collection", "path": "data",
            "dataFile": {"format": format, "path": file, "positional": positional},
            "fields": [
                {"name": "id", "type": "string"},
                {"name": "label", "type": "string"},
                {"name": "url", "type": "string"},
                {"name": "kind", "type": "string"},
                {"name": "price", "type": "number", "options": {"min": 1}},
                {"name": "draft", "type": "boolean"}
            ]
        }));
        let mut window = Self {
            dir: tempfile::tempdir().expect("temp dir"),
            collection: collection.expect("collection"),
            session: CurrentFile::new(),
            form: None,
            left: LeftForms::default(),
            sidebar: Vec::new(),
            errors: Vec::new(),
            conflicts: 0,
        };
        window.write(content);
        window.list();
        window
    }

    fn root(&self) -> String {
        self.dir.path().to_text()
    }

    fn path(&self) -> String {
        let file = self.collection.data_file.as_ref().expect("a data file");
        format!("{}/{}", self.root(), file.path)
    }

    /// Someone else writes the file.
    fn write(&self, content: &str) {
        std::fs::write(self.path(), content).expect("written");
    }

    fn read(&self) -> String {
        std::fs::read_to_string(self.path()).expect("the file")
    }

    /// The sidebar reads the file.
    fn list(&mut self) {
        let group = data_group(&self.root(), &self.collection, &self.read());
        if let Some(group) = group {
            self.sidebar = group.files;
        }
    }

    fn row(&self, name: &str) -> FileEntry {
        let mut rows = self.sidebar.iter();
        rows.find(|file| file.title.as_deref() == Some(name) || file.name == name)
            .expect("a row")
            .clone()
    }

    fn settle(&mut self) {
        loop {
            let (events, step) = self.session.poll();
            events.into_iter().for_each(|event| self.on_event(event));
            let Some(step) = step else { return };
            let result = step.run();
            self.session.finish(step.id, result);
        }
    }

    fn on_event(&mut self, event: FileEvent) {
        match event {
            FileEvent::Opened {
                path,
                content,
                file,
            } => {
                self.left.extend(self.form.take());
                let entry = file.and_then(|file| file.data_entry).expect("an entry");
                let form = self.left.take(&path, &content, Some(&entry));
                self.form = Some(form.unwrap_or_else(|| {
                    Form::data(&path, &content, self.collection.clone(), entry)
                }));
            }
            FileEvent::Reloaded { path, content } => {
                self.left.sync(&path, &content);
                let found = self.session.found_entry().expect("an entry");
                self.form().sync_entry(&content, found);
            }
            FileEvent::DeleteFinished { file, result, .. } => match result {
                Ok(()) => {
                    self.left.forget(&file);
                    if self.session.file_path().is_none() {
                        self.form = None;
                    }
                }
                Err(error) => self.errors.push(error),
            },
            FileEvent::OpenFailed { error, .. } | FileEvent::SaveFailed { error, .. } => {
                self.errors.push(error)
            }
            FileEvent::SaveConflict { .. } => self.conflicts += 1,
            _ => {}
        }
    }

    fn form(&mut self) -> &mut Form {
        self.form.as_mut().expect("an open form")
    }

    fn open(&mut self, row: FileEntry) {
        self.session.open_file(row);
        self.settle();
    }

    fn delete(&mut self, row: FileEntry) {
        self.session.delete_file(row);
        self.settle();
    }

    /// The watcher saw that the file changed.
    fn reload(&mut self) {
        self.session.reload_from_disk();
        self.settle();
    }

    fn edit(&mut self, edit: impl FnOnce(&mut Form) -> Option<FormChange>) -> bool {
        let Some(change) = edit(self.form()) else {
            return false;
        };
        if change.content != self.session.content() {
            self.session.on_form_edit(change);
        }
        true
    }

    fn type_text(&mut self, field: &str, text: &str) -> bool {
        self.edit(|form| form.set_text(&key(field), text))
    }

    fn save(&mut self) {
        self.session.flush_pending_save();
        self.settle();
    }

    fn shown(&mut self, field: &str) -> Option<Value> {
        self.form().value(&key(field))
    }

    fn notice(&mut self) -> Option<String> {
        self.form().notice().map(|notice| notice.message())
    }
}

const NAV: &str = "- label: Home\n  url: /\n- label: About\n  url: /about\n\
                   - label: Blog\n  url: /blog\n- label: Contact\n  url: /contact\n";

fn nav() -> Window {
    Window::new("nav.yml", NAV, true)
}

const HOME: &str = "- label: Home\n  url: /\n";
const ABOUT: &str = "- label: About\n  url: /about\n";

const PEOPLE: &str = "[\n  { \"id\": \"ada\", \"label\": \"Ada\" },\n  \
                      { \"id\": \"bob\", \"label\": \"Bob\" },\n  { \"id\": \"cy\", \"label\": \"Cy\" }\n]\n";

fn people() -> Window {
    Window::new("people.json", PEOPLE, false)
}

const BOB: &str = "  { \"id\": \"bob\", \"label\": \"Bob\" },\n";

#[test]
fn an_open_entry_stays_open_when_one_before_it_goes() {
    // Deleted from the sidebar, and pulled.
    for pulled in [false, true] {
        let mut window = nav();
        window.open(window.row("About"));
        match pulled {
            true => {
                window.write(&NAV.replace(HOME, ""));
                window.reload();
            }
            false => window.delete(window.row("Home")),
        }
        assert_eq!(window.shown("label"), Some(json!("About")));
        assert!(window.type_text("label", "About us"));
        window.save();
        let expected = NAV.replace(HOME, "").replace("About", "\"About us\"");
        assert_eq!(window.read(), expected);
        // The sidebar marks the right one.
        window.list();
        let row = window.row("About us");
        assert_eq!(window.session.active_key(), Some(row.key()));
        assert!(window.session.is_open(&row));
        assert!(!window.session.is_open(&window.row("Blog")));
    }
}

#[test]
fn deletes_in_a_row_remove_what_was_clicked() {
    let mut window = nav();
    window.delete(window.row("Home"));
    window.delete(window.row("About"));
    assert_eq!(window.read(), NAV.replace(HOME, "").replace(ABOUT, ""));
    // The same one again is gone.
    window.delete(window.row("About"));
    assert_eq!(
        window.errors,
        ["“About” is no longer in nav.yml as it was. Nothing was deleted."]
    );

    let mut window = people();
    window.delete(window.row("ada"));
    window.delete(window.row("bob"));
    let read: Value = serde_json::from_str(&window.read()).expect("json");
    assert_eq!(read, json!([{"id": "cy", "label": "Cy"}]));
}

#[test]
fn a_rejected_value_stays_with_its_entry() {
    let list = "- label: Cake\n  price: 5\n- label: Pie\n  price: 3\n- label: Tea\n  price: 2\n";
    let mut window = Window::new("menu.yml", list, true);
    window.open(window.row("Pie"));
    assert!(window.edit(|form| form.set_number(&key("price"), Some(0.0))));
    window.delete(window.row("Cake"));
    assert_eq!(window.shown("label"), Some(json!("Pie")));
    assert_eq!(window.shown("price"), Some(json!(0)));

    // Put away while another is open, it isn't given to who has its place.
    window.list();
    window.open(window.row("Tea"));
    window.write("- label: Tea\n  price: 2\n- label: Pie\n  price: 3\n");
    window.reload();
    window.list();
    assert_eq!(window.shown("price"), Some(json!(2)));
    assert_eq!(window.left.unsaved().len(), 1);
    window.open(window.row("Pie"));
    assert_eq!(window.shown("price"), Some(json!(0)));
    assert!(window.left.unsaved().is_empty());

    // It goes with the entry.
    window.delete(window.row("Pie"));
    assert!(window.form.is_none() && window.left.unsaved().is_empty());
    assert_eq!(window.read(), "- label: Tea\n  price: 2\n");
}

#[test]
fn an_entry_that_is_gone_says_so_and_keeps_what_was_typed() {
    let mut window = people();
    window.open(window.row("bob"));
    assert!(window.type_text("label", "Bobby"));
    window.save();
    assert!(window.edit(|form| form.set_number(&key("price"), Some(0.0))));
    let without = PEOPLE.replace(BOB, "");
    window.write(&without);
    window.reload();

    assert_eq!(
        window.notice().as_deref(),
        Some(
            "“bob” is no longer in people.json as it was. It was removed or changed \
             outside of this form, so it can't be edited here."
        )
    );
    assert_eq!(window.session.active_key(), None);
    assert!(!window.type_text("label", "Robert"));
    window.save();
    assert_eq!(window.read(), without);
    let kept = window.form().left_over().expect("what it had");
    assert_eq!(kept, "id: bob\nlabel: Bobby\nprice: 0");

    // It can be put back, where it was.
    assert!(window.edit(Form::add_again));
    assert_eq!(window.notice(), None);
    assert_eq!(window.shown("price"), Some(json!(0)));
    window.save();
    let read: Value = serde_json::from_str(&window.read()).expect("json");
    assert_eq!(read[1], json!({"id": "bob", "label": "Bobby"}));
    assert_eq!(read.as_array().map(Vec::len), Some(3));
    assert!(window.type_text("label", "Robert"));
    window.save();
    assert!(window.read().contains("Robert"));
}

#[test]
fn an_entry_that_comes_back_can_be_edited_again() {
    let mut window = nav();
    window.open(window.row("About"));
    window.write(&NAV.replace(ABOUT, ""));
    window.reload();
    assert!(window.notice().is_some());
    window.write(NAV);
    window.reload();
    assert_eq!(window.notice(), None);
    // While the file is broken, nothing is known of it.
    window.write("- label: [");
    window.reload();
    assert!(window
        .notice()
        .is_some_and(|text| text.contains("unavailable")));
    window.write(&NAV.replace(HOME, ""));
    window.reload();
    assert!(window.type_text("url", "/us"));
    window.save();
    assert_eq!(
        window.read(),
        NAV.replace(HOME, "").replace("/about", "\"/us\"")
    );
}

#[test]
fn of_two_entries_alike_none_is_guessed() {
    let twins = "- label: New\n- label: New\n- label: Last\n";
    let mut window = Window::new("nav.yml", twins, true);
    // While the file is as it was, its place says which.
    let second = window.sidebar[1].clone();
    window.open(second.clone());
    window.write("- label: New\n- label: Last\n");
    window.reload();
    let notice = window.notice().expect("a notice");
    assert!(notice.contains("could be more than one entry"), "{notice}");
    assert!(!window.form().can_add_again());
    window.delete(second);
    assert_eq!(window.errors.len(), 1);
    assert_eq!(window.read(), "- label: New\n- label: Last\n");

    window.write(twins);
    window.list();
    window.open(window.sidebar[1].clone());
    assert!(window.type_text("label", "Second"));
    window.save();
    assert_eq!(
        window.read(),
        "- label: New\n- label: \"Second\"\n- label: Last\n"
    );
}

/// A site can have two entries with one ID by mistake, and deleting one is how to
/// mend that.
#[test]
fn of_two_entries_with_one_id_the_one_that_was_clicked_goes() {
    let files = [
        (
            "nav.yml",
            "- id: ada # first\n  label: One\n- id: bob\n- id: ada # second\n  label: Two\n",
            "- id: ada # first\n  label: One\n- id: bob\n",
            "- id: bob\n- id: ada # second\n  label: Two\n",
        ),
        (
            "nav.json",
            "[\n  { \"id\": \"ada\", \"label\": \"One\" },\n  { \"id\": \"bob\" },\n  { \"id\": \"ada\", \"label\": \"Two\" }\n]\n",
            "[\n  { \"id\": \"ada\", \"label\": \"One\" },\n  { \"id\": \"bob\" }\n]\n",
            "[\n  { \"id\": \"bob\" },\n  { \"id\": \"ada\", \"label\": \"Two\" }\n]\n",
        ),
    ];
    for (file, twins, without_second, without_first) in files {
        for (row, expected) in [(2, without_second), (0, without_first)] {
            let mut window = Window::new(file, twins, false);
            let clicked = window.sidebar[row].clone();
            window.delete(clicked.clone());
            assert_eq!(window.errors, [""; 0]);
            assert_eq!(window.read(), expected);
            // The other one has the ID to itself now, but it isn't this one.
            window.delete(clicked);
            assert_eq!(window.errors.len(), 1, "{:?}", window.errors);
            assert_eq!(window.read(), expected);
        }
        // Someone else moved them, so nobody knows which is which.
        let mut window = Window::new(file, twins, false);
        let clicked = window.sidebar[2].clone();
        window.write(without_first);
        window.delete(clicked);
        assert_eq!(window.errors.len(), 1);
        assert_eq!(window.read(), without_first);
    }
}

/// The sidebar shows an entry as it was before the last save.
#[test]
fn a_row_still_names_the_entry_that_was_edited_here() {
    let mut window = nav();
    window.open(window.row("About"));
    assert!(window.type_text("label", "A"));
    window.save();
    assert!(window.type_text("label", "Us"));
    assert!(window.session.is_open(&window.row("About")));
    window.open(window.row("Blog"));
    window.open(window.row("About"));
    assert_eq!(window.shown("label"), Some(json!("Us")));
    window.delete(window.row("About"));
    assert_eq!(window.read(), NAV.replace(ABOUT, ""));
    assert!(
        window.form.is_none() && window.errors.is_empty(),
        "{:?}",
        window.errors
    );
}

#[test]
fn a_new_entry_never_takes_the_place_of_another() {
    let files = [
        ("people.json", "{ \"ada\": { \"label\": \"Ada\" } }"),
        ("people.yml", "ada:\n  label: Ada\nbob: soon\n"),
        ("people.yml", "- id: ada\n  label: Ada\n- id: bob\n"),
    ];
    for (file, content) in files {
        let window = Window::new(file, content, false);
        let (path, collection) = (window.path(), &window.collection);
        let create = |id: &str| {
            let draft = json!({"id": id, "label": "New"});
            create_data_document_entry(&path, collection, draft.as_object())
        };
        // Neither is one the sidebar would know of.
        if content.contains("bob") {
            assert_eq!(
                create("bob"),
                Err("An entry named bob already exists".into())
            );
        }
        assert_eq!(
            create("ada"),
            Err("An entry named ada already exists".into())
        );
        assert_eq!(window.read(), content);
        assert_eq!(create("cy").map(|entry| entry.id), Ok("cy".into()));
        assert!(window.read().contains("Ada"));
        // Nor does one that's named here.
        let names = [0, 1].map(|_| create_data_document_entry(&path, collection, None));
        let names = names.map(|entry| entry.map(|entry| entry.id));
        assert_eq!(names, [Ok("untitled".into()), Ok("untitled-2".into())]);
    }
}

/// Lines of one entry can read like those of the next, so merging lines alone
/// puts an edit in the wrong one.
#[test]
fn a_merge_keeps_an_edit_in_its_entry() {
    let list = "- draft: true\n  kind: x\n  label: A\n- draft: true\n  kind: x\n  label: B\n\
                - draft: true\n  kind: x\n  label: C\n";
    for (gone, edited) in [
        ("A", "B"),
        ("A", "A"),
        ("B", "A"),
        ("B", "C"),
        ("C", "A"),
        ("A", "C"),
    ] {
        let mut window = Window::new("nav.yml", list, true);
        window.open(window.row(edited));
        assert!(window.edit(|form| form.set_bool(&key("draft"), false)));
        let entry = |name: &str| format!("- draft: true\n  kind: x\n  label: {name}\n");
        let pulled = list.replace(&entry(gone), "");
        window.write(&pulled);
        window.save();
        let done = entry(edited).replace("true", "false");
        let merged = pulled.replace(&entry(edited), &done);
        let read = window.read();
        assert!(
            read == pulled && window.conflicts == 1 || read == merged && merged != pulled,
            "{gone} went, {edited} was edited:\n{read}"
        );
    }
}

/// The user is asked when both changed the same value, and keeps theirs. What
/// others did to other entries stays.
#[test]
fn keeping_ones_own_version_keeps_what_happened_to_other_entries() {
    let ours = |window: &mut Window| {
        window.open(window.row("About"));
        assert!(window.type_text("url", "/ours"));
    };
    let mut window = nav();
    ours(&mut window);
    let shop = "- label: Shop\n  url: /shop # new\n";
    let theirs = NAV
        .replace("/about", "/theirs")
        .replace("- label: Blog\n  url: /blog\n", shop);
    window.write(&theirs);
    window.save();
    assert_eq!((window.conflicts, window.read()), (1, theirs.clone()));
    let path = window.path();
    window.session.resolve_conflict(&path, true);
    window.settle();
    assert_eq!(window.read(), theirs.replace("/theirs", "\"/ours\""));
    assert_eq!(window.session.content(), window.read());
    assert!(window.type_text("label", "Us"));
    window.save();
    assert!(window
        .read()
        .contains("- label: \"Us\"\n  url: \"/ours\"\n- label: Shop"));

    // The entry itself was removed, and stays that way. What was typed is shown.
    let mut window = nav();
    ours(&mut window);
    window.write(&NAV.replace(HOME, "").replace(ABOUT, ""));
    window.save();
    assert_eq!(window.conflicts, 1);
    let path = window.path();
    window.session.resolve_conflict(&path, true);
    window.settle();
    assert_eq!(window.read(), NAV.replace(HOME, "").replace(ABOUT, ""));
    assert!(window.notice().is_some());
    assert_eq!(
        window.form().left_over().as_deref(),
        Some("label: About\nurl: /ours")
    );
    assert!(window.errors.is_empty() && !window.session.has_unsaved_changes());

    // Left for another one before the answer, there's no form to tell it.
    let mut window = nav();
    ours(&mut window);
    window.write(&NAV.replace(ABOUT, ""));
    window.open(window.row("Blog"));
    let path = window.path();
    window.session.resolve_conflict(&path, true);
    window.settle();
    assert_eq!(window.read(), NAV.replace(ABOUT, ""));
    assert_eq!(window.shown("label"), Some(json!("Blog")));
    assert_eq!(
        window.errors,
        ["An entry you edited isn't in nav.yml any more, so that edit wasn't saved."]
    );
}

#[test]
fn quitting_saves_an_edit_in_its_entry_too() {
    let mut window = nav();
    window.open(window.row("About"));
    assert!(window.type_text("url", "/ours"));
    let theirs = NAV.replace(HOME, "").replace("/about", "/theirs");
    window.write(&theirs);
    for write in window.session.unwritten() {
        let base = write.base.expect("a base");
        save_over(&write.path, &base, &write.content, write.entry.as_ref()).expect("saved");
    }
    assert_eq!(window.read(), theirs.replace("/theirs", "\"/ours\""));
}

/// Renaming an image or publishing it changes many entries at once.
#[test]
fn an_open_entry_is_followed_when_all_of_them_change() {
    let mut window = nav();
    window.open(window.row("Blog"));
    window.write(&NAV.replace("url: /", "url: /en/"));
    window.reload();
    assert_eq!(window.shown("url"), Some(json!("/en/blog")));
    assert!(window.type_text("label", "News"));
    window.save();
    assert_eq!(
        window.read(),
        NAV.replace("url: /", "url: /en/")
            .replace("Blog", "\"News\"")
    );
}

#[test]
fn typing_in_the_raw_file_keeps_hold_of_the_entry() {
    let mut window = nav();
    window.open(window.row("About"));
    let mut text = NAV.replace("About", "");
    for ch in "Us:".chars() {
        window.session.on_edit(text.clone());
        text = text.replacen("- label: \n", &format!("- label: {ch}\n"), 1);
    }
    window.session.on_edit(NAV.replace("About", "Us"));
    window
        .session
        .on_edit(format!("- label: First\n{}", NAV.replace("About", "Us")));
    let content = window.session.content().to_string();
    let found = window.session.found_entry().expect("an entry");
    window.form().sync_entry(&content, found);
    assert_eq!(window.shown("label"), Some(json!("Us")));
    assert!(window.type_text("url", "/us"));
    window.save();
    assert!(window
        .read()
        .contains("- label: Us\n  url: \"/us\"\n- label: Blog"));
}

mod random {
    //! The file as it should be is kept beside the one on disk, with a number for
    //! each entry that nobody else sees. After every step, what's on disk has to
    //! be that, or that with exactly the edit that was meant.

    use super::*;

    struct Rng(u64);

    impl Rng {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n as u64) as usize
        }
    }

    type Entry = (usize, Value);

    struct Run {
        window: Window,
        rng: Rng,
        with_ids: bool,
        truth: Vec<Entry>,
        next: usize,
        /// Which entry each row is, and what it was then.
        rows: Vec<Entry>,
        /// The entry the user opened, and what was typed in it but not saved.
        open: Option<usize>,
        /// Each with what was there before.
        typed: Vec<(&'static str, Option<Value>, Value)>,
        /// Entries with a price that can't be saved.
        held: Vec<usize>,
        log: Vec<String>,
        done: [usize; 2],
    }

    fn text(entries: &[Entry], file: &str) -> String {
        let list: Vec<_> = entries.iter().map(|(_, value)| value.clone()).collect();
        match file.rsplit('.').next() {
            Some("json") => serde_json::to_string_pretty(&list).expect("json"),
            Some("toml") => list.iter().map(toml).collect(),
            _ => list.iter().map(yaml).collect(),
        }
    }

    fn yaml(entry: &Value) -> String {
        let fields = entry.as_object().expect("an entry").iter();
        let lines: Vec<_> = fields
            .map(|(key, value)| format!("{key}: {value}"))
            .collect();
        format!("- {}\n", lines.join("\n  "))
    }

    /// In TOML a list needs a name.
    fn toml(entry: &Value) -> String {
        let fields = entry.as_object().expect("an entry").iter();
        let lines = fields.map(|(key, value)| format!("{key} = {value}\n"));
        format!("[[nav]]\n{}\n", lines.collect::<String>())
    }

    impl Run {
        fn new(seed: u64) -> Self {
            let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
            let with_ids = rng.below(2) == 0;
            let formats = if with_ids { 3 } else { 2 };
            let file = ["list.yml", "list.json", "list.toml"][rng.below(formats)];
            let mut run = Self {
                window: Window::new(file, "", !with_ids),
                rng,
                with_ids,
                truth: Vec::new(),
                next: 0,
                rows: Vec::new(),
                open: None,
                typed: Vec::new(),
                held: Vec::new(),
                log: vec![format!("seed {seed}")],
                done: [0, 0],
            };
            for _ in 0..2 + run.rng.below(4) {
                let entry = run.fresh();
                run.truth.push(entry);
            }
            run.write();
            run.list();
            run
        }

        fn note(&mut self, what: impl Into<String>) {
            self.log.push(what.into());
        }

        /// A new entry. Much of what's in it is in others too.
        fn fresh(&mut self) -> Entry {
            self.next += 1;
            let kind = ["x", "y"][self.rng.below(2)];
            let mut value = json!({
                "draft": true, "kind": kind,
                "label": format!("n{}", self.next),
            });
            if self.rng.below(2) == 0 {
                value["url"] = ["/a", "/b"][self.rng.below(2)].into();
            }
            if self.with_ids {
                value["id"] = format!("i{}", self.next).into();
            }
            (self.next, value)
        }

        fn write(&mut self) {
            // Nobody can see that entries that are alike changed places.
            let mut same = self.truth.iter().zip(&self.rows);
            if self.truth.len() == self.rows.len() && same.all(|(one, two)| one.1 == two.1) {
                self.truth.clone_from(&self.rows);
            }
            self.window.write(&text(&self.truth, &self.window.path()));
        }

        fn list(&mut self) {
            self.window.list();
            self.rows = self.truth.clone();
            assert_eq!(self.window.sidebar.len(), self.rows.len());
        }

        /// A pull, or another editor.
        fn outside(&mut self) {
            for _ in 0..1 + self.rng.below(2) {
                let len = self.truth.len();
                let at = self.rng.below(len.max(1));
                match self.rng.below(6) {
                    0 | 1 if len > 0 => {
                        self.truth.remove(at);
                    }
                    2 => {
                        let entry = self.fresh();
                        self.truth.insert(at, entry);
                    }
                    3 if len > 1 => {
                        let entry = self.truth.remove(at);
                        let to = self.rng.below(len);
                        self.truth.insert(to, entry);
                    }
                    4 if len > 0 => {
                        // Never what another has or had, as an entry goes by that.
                        self.next += 1;
                        self.truth[at].1["url"] = format!("/{}", self.next).into();
                    }
                    5 if len > 0 => {
                        let entry = self.fresh();
                        self.truth[at] = entry;
                    }
                    _ => {}
                }
            }
            self.write();
            self.note(format!("outside: {:?}", self.truth));
        }

        /// An entry is copied where the window sees it. If it doesn't and the
        /// first one then goes, nothing tells that apart from a move.
        fn copy(&mut self) {
            self.save();
            if self.with_ids || self.truth.is_empty() {
                return;
            }
            self.next += 1;
            let at = self.rng.below(self.truth.len());
            let copy = (self.next, self.truth[at].1.clone());
            self.truth.insert(at + self.rng.below(2), copy);
            self.write();
            self.note(format!("copied {at}: {:?}", self.truth));
            self.window.reload();
            self.list();
        }

        fn on_disk(&self) -> Vec<Value> {
            let group = data_group(
                &self.window.root(),
                &self.window.collection,
                &self.window.read(),
            );
            let text = self.window.read();
            assert!(group.is_some(), "broken:\n{text}");
            let format =
                posto_core::project::data_document::data_document_format(&self.window.path());
            let parsed = posto_core::project::data_document::parse_data_document(
                &text,
                format.expect("a format"),
            );
            match parsed.current_value() {
                Some(Value::Array(items)) => items,
                Some(Value::Null) => Vec::new(),
                Some(Value::Object(root)) => {
                    let list = root.get("nav").and_then(Value::as_array);
                    list.cloned().unwrap_or_default()
                }
                other => panic!("not a list: {other:?}"),
            }
        }

        fn check(&self) {
            let truth: Vec<_> = self.truth.iter().map(|(_, value)| value.clone()).collect();
            let disk = self.on_disk();
            assert_eq!(disk, truth, "{}", self.log.join("\n"));
        }

        /// What was typed is on disk now, in its entry, or it's still in the
        /// window.
        fn saved(&mut self) {
            // Typing what was there already is no edit.
            let typed = self.typed.clone();
            self.typed.retain(|(field, ..)| {
                let mut same = typed.iter().filter(|(other, ..)| other == field);
                let first = same.next().and_then(|(_, before, _)| before.as_ref());
                let last = typed.iter().rfind(|(other, ..)| other == field);
                first != last.map(|(.., value)| value)
            });
            if self.typed.is_empty() {
                return;
            }
            let saved = !self.window.session.has_unsaved_changes();
            self.done[usize::from(!saved)] += 1;
            self.note(format!("saved: {saved}"));
            if saved {
                let open = self.open.expect("typed in something");
                let entry = self.truth.iter_mut().find(|(id, _)| *id == open);
                let Some((_, entry)) = entry else {
                    panic!(
                        "saved in an entry that's gone\n{}\n{}",
                        self.log.join("\n"),
                        self.window.read()
                    );
                };
                for (key, _, value) in self.typed.drain(..) {
                    entry[key] = value;
                }
            }
        }

        fn save(&mut self) {
            let conflicts = self.window.conflicts;
            self.window.save();
            self.saved();
            if self.window.conflicts > conflicts {
                let path = self.window.path();
                let keep = self.rng.below(2) == 0;
                self.note(format!("keep: {keep}"));
                self.window.session.resolve_conflict(&path, keep);
                self.window.settle();
                let open = self.open;
                let entry = self.truth.iter_mut().find(|(id, _)| Some(*id) == open);
                let typed = self.typed.drain(..);
                if let (true, Some((_, entry))) = (keep, entry) {
                    // One that can't be told from others stays as it is.
                    let missing = self.window.session.found_entry();
                    if matches!(missing, Some(Ok(_))) {
                        typed.for_each(|(field, _, value)| entry[field] = value);
                    }
                }
            }
        }

        /// Whether anyone could tell which entry the row is.
        fn is_plain(&self, row: usize) -> bool {
            let (id, seen) = &self.rows[row];
            let mut now = self.truth.iter().filter(|(other, _)| other == id);
            let Some((_, now)) = now.next() else {
                return false;
            };
            let alike = |all: &[Entry]| all.iter().filter(|(_, value)| value == seen).count();
            self.with_ids && now["id"] == seen["id"]
                || now == seen && alike(&self.rows) == 1 && alike(&self.truth) == 1
        }

        fn step(&mut self) {
            match self.rng.below(20) {
                9 => self.copy(),
                0 | 1 | 10 | 11 => self.outside(),
                2 | 12 => {
                    self.note("reload");
                    self.window.reload();
                }
                3 | 13 => {
                    self.note("list");
                    self.list();
                }
                4 | 5 | 14 | 15 if !self.rows.is_empty() => {
                    let row = self.rng.below(self.rows.len());
                    self.save();
                    self.note(format!("open {}", self.rows[row].0));
                    let errors = self.window.errors.len();
                    self.window.open(self.window.sidebar[row].clone());
                    if self.window.errors.len() == errors {
                        self.open = Some(self.rows[row].0);
                    }
                    let open = self.open;
                    if self.window.form.is_some() && self.window.notice().is_none() {
                        let held = self.window.shown("price") == Some(json!(0));
                        let known = self.held.iter().any(|id| Some(*id) == open);
                        assert!(known || !held, "held by another\n{}", self.log.join("\n"));
                    }
                }
                6 | 7 | 16 | 17 if self.window.form.is_some() => {
                    self.next += 1;
                    let (field, value) = match self.rng.below(5) {
                        0 => ("draft", json!(false)),
                        1 => ("url", json!(format!("/{}", self.next))),
                        2 => ("price", json!(0)),
                        3 if self.with_ids => ("id", json!(format!("i{}", self.next))),
                        _ => ("label", json!(format!("n{}", self.next))),
                    };
                    let set = value.clone();
                    let before = self.window.shown(field);
                    let content = self.window.session.content().to_string();
                    let took = self.window.edit(|form| form.edit(&key(field), Some(set)));
                    let changed = content != self.window.session.content();
                    self.note(format!("type {field} {value} in {:?}: {took}", self.open));
                    if took && field == "price" {
                        self.held.extend(self.open);
                    } else if changed {
                        self.typed.push((field, before, value));
                    }
                }
                8 | 18 if !self.rows.is_empty() => {
                    let row = self.rng.below(self.rows.len());
                    let gone = self.rows[row].0;
                    if self.open != Some(gone) {
                        self.save();
                    }
                    self.note(format!("delete {gone}"));
                    let errors = self.window.errors.len();
                    self.window.delete(self.window.sidebar[row].clone());
                    let refused = self.window.errors.len() > errors;
                    self.done[usize::from(refused)] += 1;
                    self.note(format!("refused: {refused}"));
                    if refused {
                        assert!(!self.is_plain(row), "no reason\n{}", self.log.join("\n"));
                    } else {
                        self.truth.retain(|(id, _)| *id != gone);
                    }
                    if self.window.form.is_none() {
                        self.typed.clear();
                        self.open = None;
                    }
                    self.saved();
                }
                _ => self.save(),
            }
        }
    }

    fn runs(seeds: impl Iterator<Item = u64>) -> [usize; 2] {
        let mut done = [0, 0];
        for seed in seeds {
            let mut run = Run::new(seed);
            for _ in 0..30 {
                run.step();
                run.check();
            }
            done = [0, 1].map(|index| done[index] + run.done[index]);
        }
        done
    }

    /// `POSTO_SEEDS` runs more of them.
    #[test]
    fn whatever_happens_to_the_file_edits_reach_their_entry_or_none() {
        let seeds = std::env::var("POSTO_SEEDS").ok();
        let seeds: u64 = seeds.and_then(|seeds| seeds.parse().ok()).unwrap_or(600);
        let done = std::thread::scope(|scope| {
            let part = |first: u64| scope.spawn(move || runs((first..seeds).step_by(4)));
            let parts = [0, 1, 2, 3].map(part);
            parts.map(|part| part.join().expect("no failures"))
        });
        // Refusing everything would be right too.
        let sum = |index: usize| done.iter().map(|done| done[index]).sum::<usize>();
        assert!(sum(0) > sum(1), "{} done, {} refused", sum(0), sum(1));
    }
}

#[test]
fn entries_with_only_a_place_go_by_what_they_say() {
    use posto_engine::data_entries::data_entry_name;
    use posto_engine::sidebar_tree::sidebar_file_label;
    let shown = |content: &str, positional: bool| -> Vec<String> {
        let window = Window::new("nav.yml", content, positional);
        let group = data_group(&window.root(), &window.collection, content).expect("entries");
        let files = group.files.iter();
        files
            .map(|file| {
                let label = sidebar_file_label(file, Some(&window.collection));
                let mut values = serde_json::Map::new();
                values.insert("label".into(), file.title.clone().into());
                let entry = file.data_entry.as_ref().expect("an entry");
                assert_eq!(data_entry_name(entry, &values), label);
                label
            })
            .collect()
    };
    let list = "- label: Home\n  url: /\n- label: About\n  url: /about\n";
    assert_eq!(shown(list, true), ["Home", "About"]);
    let named = "ada:\n  label: Ada L.\n";
    assert_eq!(shown(named, false), ["ada"]);
}
