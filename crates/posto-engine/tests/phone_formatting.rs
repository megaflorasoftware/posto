//! Saving on a phone, where the app itself is what formats. It's one for the whole
//! process, so these tests have a file of their own.

use posto_backend::format::{host, use_in};
use posto_backend::{settings, AppDirs, Backend};
use posto_engine::mobile::{self, SavedFile};
use serde_json::{json, Value};
use std::any::Any;
use std::path::Path;
use std::sync::{Mutex, Once, PoisonError, RwLock};
use std::time::{Duration, Instant};

/// The options of each text that the app was asked to format, by path.
static ASKED: Mutex<Vec<(String, Value)>> = Mutex::new(Vec::new());

/// Makes `*` that of a list `-`, as Prettier does. A text with `hang` is never answered.
fn offer() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        host::offer(|request| {
            let options = Value::Object(request.options);
            ASKED.lock().unwrap().push((request.path, options));
            let text = request.text;
            std::thread::spawn(move || {
                if text.contains("hang") {
                    return;
                }
                let answer = match text.contains("fail") {
                    true => Err("a mistake".to_string()),
                    false => Ok(text.replace("\n* ", "\n- ").replace("a:   ", "a: ")),
                };
                host::answer(request.id, answer);
            });
        });
    });
}

/// One that hangs is in the way of all others.
static TURNS: RwLock<()> = RwLock::new(());

struct Site {
    dir: tempfile::TempDir,
    backend: Backend,
    _turn: Box<dyn Any>,
}

impl Site {
    fn new(files: &[(&str, &str)]) -> Self {
        let turn = TURNS.read().unwrap_or_else(PoisonError::into_inner);
        Self::with(files, Box::new(turn))
    }

    /// The only one meanwhile.
    fn alone(files: &[(&str, &str)]) -> Self {
        let turn = TURNS.write().unwrap_or_else(PoisonError::into_inner);
        Self::with(files, Box::new(turn))
    }

    fn with(files: &[(&str, &str)], turn: Box<dyn Any>) -> Self {
        offer();
        let dir = tempfile::tempdir().unwrap();
        git2::Repository::init(dir.path().join("site")).unwrap();
        let backend = Backend::new(AppDirs::in_root(&dir.path().join("app")));
        let site = Self {
            dir,
            backend,
            _turn: turn,
        };
        for (path, text) in files {
            site.write(path, text);
        }
        use_in(&site.backend, site.path("").trim_end_matches('/'));
        site
    }

    fn path(&self, path: &str) -> String {
        let root = self.dir.path().join("site");
        root.join(path).to_string_lossy().replace('\\', "/")
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.path(path);
        std::fs::create_dir_all(Path::new(&path).parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.path(path)).unwrap()
    }

    /// Saves text without formatting it yet.
    fn write_edit(&self, path: &str, base: &str, disk: Option<&str>, text: &str) -> SavedFile {
        let disk = disk.map(str::to_string);
        mobile::save_formatted_file(self.path(path), base.into(), disk, text.into()).unwrap()
    }

    fn format(&self, path: &str, disk: &str) -> Option<String> {
        mobile::format_saved_file(self.path(path), disk.into()).unwrap()
    }

    fn save(&self, path: &str, base: &str, disk: Option<&str>, text: &str) -> SavedFile {
        let mut saved = self.write_edit(path, base, disk, text);
        if let Some(disk) = self.format(path, &saved.disk) {
            saved.disk = disk;
        }
        saved
    }

    /// The options that a page is formatted with. `None` if it isn't.
    fn options(&self, path: &str) -> Option<Value> {
        self.write(path, "\n* a\n");
        self.save(path, "\n* a\n", None, "\n* a\n* b\n");
        let asked = ASKED.lock().unwrap();
        let is_it = |(asked, _): &&(String, Value)| asked.ends_with(&self.path(path));
        let options = asked.iter().rev().find(is_it).map(|(_, options)| options);
        options.cloned()
    }
}

const PRETTIER: (&str, &str) = (".prettierrc", "{}");

#[test]
fn a_page_is_formatted_and_the_edit_goes_on_as_it_was() {
    let site = Site::new(&[PRETTIER, ("a.md", "Hi\n\n* a\n")]);
    let saved = site.save("a.md", "Hi\n\n* a\n", None, "Hi\n\n* a\n* b\n");
    assert_eq!(saved.content, "Hi\n\n* a\n* b\n");
    assert_eq!(saved.disk, "Hi\n\n- a\n- b\n");
    assert_eq!(site.read("a.md"), saved.disk);
    // The next edit is made to the text as it was typed.
    let next = "Hi\n\n* a\n* b\n* c\n";
    let saved = site.save("a.md", &saved.content, Some(&saved.disk), next);
    assert_eq!(saved.content, next);
    assert_eq!(site.read("a.md"), "Hi\n\n- a\n- b\n- c\n");
}

/// Saves don't wait for a formatter, so either can come first.
#[test]
fn an_edit_can_be_saved_while_the_last_one_is_formatted() {
    let site = Site::new(&[PRETTIER, ("a.md", "Hi\n\n* a\n")]);
    let first = site.write_edit("a.md", "Hi\n\n* a\n", None, "Hi\n\n* a\n* b\n");
    assert_eq!(first.disk, "Hi\n\n* a\n* b\n");
    assert_eq!(site.read("a.md"), first.disk);
    // It's formatted before the next edit, which doesn't know that.
    assert!(site.format("a.md", &first.disk).is_some());
    let next = "Hi\n\n* a\n* b\n* c\n";
    let second = site.write_edit("a.md", &first.content, Some(&first.disk), next);
    assert_eq!((&*second.content, &*site.read("a.md")), (next, next));
    // Here the edit is first, and what's formatted isn't in the file any more.
    let third = site.write_edit("a.md", next, Some(next), "Hi\n\n* d\n");
    assert_eq!(site.format("a.md", next), None);
    assert_eq!(site.read("a.md"), third.content);
}

#[test]
fn a_change_that_comes_before_the_formatting_stays() {
    let site = Site::new(&[PRETTIER, ("a.md", "One\n\n* a\n")]);
    let first = site.write_edit("a.md", "One\n\n* a\n", None, "One\n\n* b\n");
    site.write("a.md", "One, pulled\n\n* b\n");
    assert_eq!(site.format("a.md", &first.disk), None);
    site.save(
        "a.md",
        &first.content,
        Some(&first.disk),
        "One\n\n* b\n* c\n",
    );
    assert_eq!(site.read("a.md"), "One, pulled\n\n- b\n- c\n");
}

#[test]
fn changes_from_elsewhere_stay() {
    let site = Site::new(&[PRETTIER, ("a.md", "One\n\n* a\n\nTwo\n")]);
    let first = site.save("a.md", "One\n\n* a\n\nTwo\n", None, "One\n\n* b\n\nTwo\n");
    site.write("a.md", "One, pulled\n\n- b\n\nTwo\n");
    let ours = "One\n\n* b\n\nThree\n";
    let saved = site.save("a.md", &first.content, Some(&first.disk), ours);
    assert_eq!(saved.content, "One, pulled\n\n- b\n\nThree\n");
    assert_eq!(saved.disk, "One\n\n- b\n\nThree\n");
    assert_eq!(site.read("a.md"), saved.content);
}

#[test]
fn an_entry_of_a_data_file_is_formatted() {
    let site = Site::new(&[PRETTIER, ("a.yml", "# Mine\na:   1\n")]);
    let saved = site.save("a.yml", "# Mine\na:   1\n", None, "# Mine\na:   2\n");
    assert_eq!(saved.content, "# Mine\na:   2\n");
    assert_eq!(site.read("a.yml"), "# Mine\na: 2\n");
}

/// Its formatter would go on with that long after nobody waits for it any more.
#[test]
fn a_long_data_file_is_only_saved() {
    let site = Site::new(&[(".prettierrc", "{}"), ("a.yml", "a: 1\n")]);
    let long = format!("a:   {}\n", "b".repeat(200_000));
    let saved = site.save("a.yml", "a: 1\n", None, &long);
    assert_eq!((site.read("a.yml"), saved.disk), (long.clone(), long));
}

#[test]
fn a_formatter_never_keeps_text_from_being_saved() {
    let site = Site::alone(&[PRETTIER, ("a.md", "\n* a\n")]);
    let saved = site.save("a.md", "\n* a\n", None, "\n* fail\n");
    assert_eq!(saved.disk, "\n* fail\n");
    assert_eq!(site.read("a.md"), "\n* fail\n");
    let start = Instant::now();
    let saved = site.save("a.md", "\n* fail\n", None, "\n* hang\n");
    assert_eq!(site.read("a.md"), "\n* hang\n");
    assert_eq!(saved.disk, "\n* hang\n");
    // Nor is the next one kept waiting.
    let saved = site.save("a.md", "\n* hang\n", None, "\n* hang on\n");
    assert_eq!(saved.disk, "\n* hang on\n");
    assert!(start.elapsed() < Duration::from_secs(8));
    // For the other tests.
    for id in 1..200 {
        host::answer(id, Err("it's stopped".into()));
    }
}

#[test]
fn only_what_the_site_asks_for_is_formatted() {
    let is_formatted = |files: &[(&str, &str)]| Site::new(files).options("a.md").is_some();
    assert!(is_formatted(&[PRETTIER]));
    assert!(is_formatted(&[(
        "package.json",
        r#"{"devDependencies":{"prettier":"^3.1.0"}}"#
    )]));
    assert!(!is_formatted(&[]));
    // Another formatter is the one for it, or it could be another Prettier.
    assert!(!is_formatted(&[("dprint.json", r#"{"markdown":{}}"#)]));
    assert!(!is_formatted(&[(
        "package.json",
        r#"{"devDependencies":{"prettier":"^2.8.0"}}"#
    )]));
    assert!(!is_formatted(&[(
        ".prettierrc",
        r#"{"plugins":["prettier-plugin-astro"]}"#
    )]));
    assert!(!is_formatted(&[(
        "prettier.config.js",
        "export default {}"
    )]));
    // It would take all of a phone's memory.
    assert!(!is_formatted(&[(
        ".prettierrc",
        r#"{"tabWidth":60000000}"#
    )]));
    // It's ignored.
    assert!(!is_formatted(&[
        PRETTIER,
        (".prettierignore", "# Pages\n*.md\n")
    ]));
    assert!(is_formatted(&[
        PRETTIER,
        (".prettierignore", "*.md\n!a.md\n")
    ]));
    let site = Site::new(&[PRETTIER]);
    settings::set_format_on_save(&site.backend, false).unwrap();
    assert_eq!(site.options("a.md"), None);
}

#[test]
fn the_options_are_those_prettier_would_find() {
    let site = Site::new(&[
        (".editorconfig", "root = true\n[*]\nindent_style = tab\n[*.md]\nmax_line_length = 70\n"),
        (
            ".prettierrc.yaml",
            "printWidth: 90\noverrides:\n  - files: '*.md'\n    options:\n      proseWrap: always\n  \
             - files: docs/**\n    excludeFiles: docs/b.md\n    options: { printWidth: 60 }\n",
        ),
        ("inner/.prettierrc.toml", "tabWidth = 3\n"),
    ]);
    let options = |path: &str| site.options(path).unwrap();
    let all = json!({ "useTabs": true, "printWidth": 90, "proseWrap": "always" });
    assert_eq!(options("a.md"), all);
    assert_eq!(options("docs/b.md"), all);
    assert_eq!(options("docs/a.md")["printWidth"], 60);
    let inner = json!({ "useTabs": true, "printWidth": 70, "tabWidth": 3 });
    assert_eq!(options("inner/a.md"), inner);
}
