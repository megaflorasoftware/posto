//! What may run for a site that was only just cloned.
//!
//! Formatters load plugins and run configurations that are scripts, so opening someone
//! else's repository could run anything. Until the site's packages are installed, which
//! only happens when someone wants that, a formatter only gets a configuration that is
//! known to be data, option by option. Nobody can list all that's dangerous.

use crate::paths::PathExt as _;
use git2::{Config, Repository, RepositoryOpenFlags};
use posto_core::document::{DocumentFormat, EditableDoc};
use posto_core::patterns::without_comments;
use posto_core::yaml::parse_value;
use regex::Regex;
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// Whether `folder/name` is there because someone installed it, and doesn't come with
/// the repository.
pub(super) fn is_installed(folder: &Path, name: &str) -> bool {
    let path = folder.join(name);
    if !path.is_dir() {
        return false;
    }
    // Not any folder that looks like a repository, as one in it can.
    let Some(root) = folder
        .ancestors()
        .find(|folder| folder.join(".git").exists())
    else {
        // There's no telling. Those for Node.js run anyway, for the preview.
        return name == "node_modules";
    };
    let flags = RepositoryOpenFlags::NO_SEARCH | RepositoryOpenFlags::NO_DOTGIT;
    let nowhere: [&Path; 0] = [];
    let repository = Repository::open_ext(root.join(".git"), flags, nowhere);
    // One that can't be read could have it.
    let (Ok(root), Ok(repository)) = (root.canonical(), repository) else {
        return false;
    };
    let modules = repository.commondir().join("modules");
    let Ok(index) = repository.index() else {
        return false;
    };
    let Ok(real) = path.canonical() else {
        return false;
    };
    // Git leaves the files of a submodule that's taken out of the repository.
    let is_module = |folder: &Path| folder.join(".git").symlink_metadata().is_ok();
    let folders = ["", ".bin", "bin", "Scripts"].map(|name| path.join(name));
    if folders.iter().any(|folder| is_module(folder)) || was_module(&modules, &real, DEEPEST) {
        return false;
    }
    let paths = index
        .iter()
        .map(|entry| String::from_utf8_lossy(&entry.path).into_owned());
    // Each folder of that name is looked for as the disk has it, which can take another
    // spelling for the same.
    let mut known = BTreeSet::new();
    let own = real
        .strip_prefix(&root)
        .map(|path| plain_name(&path.to_text()) + "/");
    for path in paths {
        if own
            .as_ref()
            .is_ok_and(|own| plain_name(&path).starts_with(own.as_str()))
        {
            return false;
        }
        let mut start = 0;
        for part in path.split('/') {
            let end = start + part.len();
            if is_same_name(part, name) && known.insert(path[..end].to_string()) {
                let tracked = root.join(&path[..end]).canonical();
                if tracked.is_ok_and(|tracked| tracked == real) {
                    return false;
                }
            }
            start = end + 1;
        }
    }
    true
}

/// How many folders Git's own ones for submodules are looked for in.
const DEEPEST: usize = 8;

/// Whether a repository that Git has in `modules` is, or was, checked out in `folder`.
fn was_module(modules: &Path, folder: &Path, depth: usize) -> bool {
    let config = Config::open(&modules.join("config"));
    let tree = config.and_then(|config| config.get_string("core.worktree"));
    if let Ok(tree) = tree {
        return modules
            .join(tree)
            .canonical()
            .is_ok_and(|tree| tree.starts_with(folder));
    }
    let entries = std::fs::read_dir(modules).into_iter().flatten().flatten();
    let folders = entries
        .map(|entry| entry.path())
        .filter(|path| path.is_dir());
    depth > 0
        && folders
            .into_iter()
            .any(|path| was_module(&path, folder, depth - 1))
}

/// A name as disks compare them, which goes without case, and without some characters
/// that can't be seen.
fn plain_name(name: &str) -> String {
    let is_shown = |ch: &char| !matches!(ch, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}');
    let shown = name.chars().filter(is_shown).flat_map(char::to_lowercase);
    shown.map(|ch| if ch == 'ſ' { 's' } else { ch }).collect()
}

fn is_same_name(name: &str, other: &str) -> bool {
    plain_name(name).trim_end_matches(['.', ' ']) == other
}

/// A program that's for any site, and not one that picks its version, or another program
/// altogether, by what's in the site's folder. Tools like mise and asdf have those.
pub(super) fn is_program_itself(program: &Path, name: &str) -> bool {
    // Those of Scoop, on Windows, always start the same.
    let has = |path: &Path, name: &str| path.components().any(|part| part.as_os_str() == name);
    let is_shim = |path: &Path| has(path, "shims") && !has(path, "scoop");
    program.canonical().is_ok_and(|real| {
        let is_named = real.file_stem().is_some_and(|stem| stem == name);
        is_named && !is_shim(program) && !is_shim(&real)
    })
}

/// A file's text. `None` for what isn't one: a repository can have a link to a device that
/// never ends.
pub(super) fn read(file: &Path) -> Option<String> {
    const LONGEST: u64 = 1 << 20;
    let is_readable = file
        .metadata()
        .is_ok_and(|file| file.is_file() && file.len() <= LONGEST);
    is_readable.then(|| std::fs::read_to_string(file).ok())?
}

pub(super) const PYPROJECT: &str = "pyproject.toml";

/// Prettier's options that are only that.
const OPTIONS: [&str; 20] = [
    "arrowParens",
    "bracketSameLine",
    "bracketSpacing",
    "embeddedLanguageFormatting",
    "endOfLine",
    "experimentalOperatorPosition",
    "experimentalTernaries",
    "htmlWhitespaceSensitivity",
    "jsxSingleQuote",
    "objectWrap",
    "parser",
    "printWidth",
    "proseWrap",
    "quoteProps",
    "semi",
    "singleAttributePerLine",
    "singleQuote",
    "tabWidth",
    "trailingComma",
    "useTabs",
];

/// Those that come with Prettier. Any other name is of a file to version 2.
const PARSERS: [&str; 23] = [
    "acorn",
    "angular",
    "babel",
    "babel-flow",
    "babel-ts",
    "css",
    "espree",
    "flow",
    "glimmer",
    "graphql",
    "html",
    "json",
    "json-stringify",
    "json5",
    "jsonc",
    "less",
    "lwc",
    "markdown",
    "mdx",
    "meriyah",
    "scss",
    "typescript",
    "yaml",
];

fn is_plain_value(name: &str, value: &Value) -> bool {
    match value {
        Value::Array(_) | Value::Object(_) => false,
        Value::String(parser) if name == "parser" => PARSERS.contains(&parser.as_str()),
        _ => true,
    }
}

fn are_options(value: &Value) -> bool {
    let options = value.as_object();
    options.is_some_and(|options| {
        let mut options = options.iter();
        options.all(|(name, value)| OPTIONS.contains(&name.as_str()) && is_plain_value(name, value))
    })
}

/// Whether a configuration of Prettier has nothing but plain options.
fn is_plain(config: &Value) -> bool {
    let Some(config) = config.as_object() else {
        return false;
    };
    let is_glob = |value: &Value| match value.as_array() {
        Some(globs) => globs.iter().all(Value::is_string),
        None => value.is_string(),
    };
    let is_override = |one: &Value| {
        let one = one.as_object();
        one.is_some_and(|one| {
            one.iter().all(|(name, value)| match name.as_str() {
                "files" | "excludeFiles" => is_glob(value),
                "options" => are_options(value),
                _ => false,
            })
        })
    };
    config.iter().all(|(name, value)| match name.as_str() {
        "$schema" => value.is_string(),
        "overrides" => {
            let overrides = value.as_array();
            overrides.is_some_and(|overrides| overrides.iter().all(is_override))
        }
        name => OPTIONS.contains(&name) && is_plain_value(name, value),
    })
}

/// The folder of the file at `path` and those around it, up to `top`. `None` if it isn't
/// in there, as nobody knows then what a formatter would find.
fn folders<'a>(path: &'a str, top: &'a Path) -> Option<impl Iterator<Item = &'a Path>> {
    let folders = Path::new(path).ancestors().skip(1);
    let is_inside = Path::new(path).starts_with(top) && !path.split('/').any(|part| part == "..");
    is_inside.then(|| folders.take_while(move |folder| folder.starts_with(top)))
}

/// How to have Prettier format the file at `path` with nothing but plain options. The
/// configuration is the one it would find itself, given to it by name. `None` if there
/// is anything else to that. `configs` are the names it can have.
pub(super) fn prettier_arguments(path: &str, top: &Path, configs: &[&str]) -> Option<Vec<String>> {
    Some(match prettier_config(path, top, configs)? {
        Some((file, _)) => vec!["--config".into(), file.to_str()?.to_string()],
        None => vec!["--no-config".into()],
    })
}

/// The configuration that Prettier would find for the file at `path`, and what it has.
/// `None` if that's anything but plain options.
pub(super) fn prettier_config(
    path: &str,
    top: &Path,
    configs: &[&str],
) -> Option<Option<(PathBuf, Value)>> {
    for folder in folders(path, top)? {
        let mut found = Vec::new();
        for name in configs.iter().chain(&["package.json", "package.yaml"]) {
            let file = folder.join(name);
            // A link that leads nowhere is one too.
            if file.symlink_metadata().is_err() {
                continue;
            }
            let source = read(&file)?;
            let config = match *name {
                "package.json" => {
                    let package = serde_json::from_str::<Value>(&source).ok()?;
                    match package.get("prettier") {
                        Some(config) => config.clone(),
                        None => continue,
                    }
                }
                "package.yaml" => match parse_value(&source).ok()?.get("prettier") {
                    Some(_) => return None,
                    None => continue,
                },
                ".prettierrc" | ".prettierrc.json" | ".prettierrc.yaml" | ".prettierrc.yml" => {
                    parse_value(&source).ok()?
                }
                ".prettierrc.toml" => {
                    let toml = EditableDoc::parse(&source, DocumentFormat::Toml);
                    toml.error().is_none().then(|| toml.to_value())?
                }
                _ => return None,
            };
            // An empty one has no options.
            if !config.is_null() && !is_plain(&config) {
                return None;
            }
            found.push((file, config));
        }
        // Which of several counts is for Prettier to say.
        match found.len() {
            0 => {}
            1 => return Some(found.pop()),
            _ => return None,
        }
    }
    Some(None)
}

/// JSON that everyone reads the same way. Some take more than that, in which a comment can
/// be part of a string, or the last of two with the same name counts.
fn json(source: &str) -> Option<Value> {
    let is_plain = !source.contains('\'') && !source.contains("\\u");
    let names = ["\"plugins\"", "\"extends\""];
    let is_once = names.iter().all(|name| source.matches(name).count() < 2);
    let source = without_comments(source);
    (is_plain && is_once).then(|| serde_json::from_str(&source).ok())?
}

/// Whether none of the files with these names, in the folder of `path` and those around
/// it, has something that could be code. Nor if it isn't in `top`.
pub(super) fn are_data(
    path: &str,
    top: &Path,
    configs: &[&str],
    is_code: fn(&Value) -> bool,
) -> bool {
    // They also look further up than where the repository starts.
    let mut above = Path::new(path).ancestors().skip(1);
    folders(path, top).is_some()
        && above.all(|folder| {
            configs.iter().all(|name| {
                let file = folder.join(name);
                if file.symlink_metadata().is_err() {
                    return true;
                }
                let Some(source) = read(&file) else {
                    return false;
                };
                let config = match name.rsplit('.').next() {
                    Some("json" | "jsonc") => json(&source),
                    Some("toml") => {
                        let toml = EditableDoc::parse(&source, DocumentFormat::Toml);
                        toml.error().is_none().then(|| toml.to_value())
                    }
                    _ => None,
                };
                let config = match *name {
                    // It's for everything that has to do with Python.
                    PYPROJECT => config.map(|config| config["tool"]["rumdl"].clone()),
                    _ => config,
                };
                config.is_some_and(|config| {
                    config.is_null() || config.is_object() && !is_code(&config)
                })
            })
        })
}

/// Whether there's a plugin somewhere in it, or something that has one.
pub(super) fn has_plugins(config: &Value) -> bool {
    has(config, "plugin")
}

/// Whether rumdl could run other programs for code in a page.
pub(super) fn has_tools(config: &Value) -> bool {
    has(config, "tools")
}

/// Whether the name of an option has `word` in it, or it takes another configuration.
fn has(config: &Value, word: &str) -> bool {
    match config {
        Value::Object(map) => map.iter().any(|(name, value)| {
            let name = name.to_ascii_lowercase();
            name.contains(word) || name == "extends" || has(value, word)
        }),
        Value::Array(items) => items.iter().any(|item| has(item, word)),
        _ => false,
    }
}

/// dprint's own plugins, by their full address. Others can have a program behind any.
static PLUGIN: LazyLock<Regex> = LazyLock::new(|| {
    let address = r"^https://plugins\.dprint\.dev/[\w./-]+\.wasm(?:@[0-9a-f]+)?$";
    Regex::new(address).expect("a pattern")
});

/// Whether dprint would run anything but WebAssembly, which can't do any harm.
pub(super) fn has_programs(config: &Value) -> bool {
    let is_harmless = |plugin: &Value| {
        let address = plugin.as_str().unwrap_or_default();
        PLUGIN.is_match(address)
    };
    let plugins = config.get("plugins");
    let plugins_are_harmless = plugins.is_none_or(|plugins| {
        let plugins = plugins.as_array();
        plugins.is_some_and(|plugins| plugins.iter().all(is_harmless))
    });
    config.get("extends").is_some() || !plugins_are_harmless
}

/// Whether an option in a hook is only about how things look: `--wrap=80`, or `80`.
pub(super) fn is_plain_option(option: &str) -> bool {
    const PLAIN: [&str; 31] = [
        "arrow-parens",
        "bracket-same-line",
        "compact-tables",
        "disable",
        "embedded-language-formatting",
        "enable",
        "end-of-line",
        "extend-disable",
        "extend-enable",
        "html-whitespace-sensitivity",
        "indent-style",
        "indent-width",
        "jsx-single-quote",
        "line-ending",
        "line-length",
        "line-width",
        "no-bracket-spacing",
        "no-semi",
        "no-semicolons",
        "number",
        "object-wrap",
        "print-width",
        "prose-wrap",
        "quote-props",
        "single-attribute-per-line",
        "single-quote",
        "strict-front-matter",
        "tab-width",
        "trailing-comma",
        "use-tabs",
        "wrap",
    ];
    let is_value = |text: &str| {
        let is_plain = |ch: char| ch.is_ascii_alphanumeric() || ch == '-' || ch == ',';
        !text.is_empty() && !text.starts_with('-') && text.chars().all(is_plain)
    };
    let Some(option) = option.strip_prefix("--") else {
        return is_value(option);
    };
    let (name, value) = option.split_once('=').unwrap_or((option, "true"));
    PLAIN.contains(&name) && is_value(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use git2::{IndexEntry, IndexTime};

    const CONFIGS: &[&str] = &[".prettierrc", ".prettierrc.json", "prettier.config.mjs"];

    fn arguments(files: &[(&str, &str)]) -> Option<Vec<String>> {
        let dir = tempfile::tempdir().unwrap();
        for (path, content) in files {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        }
        let page = dir.path().join("posts/a.md");
        let arguments = prettier_arguments(page.to_str().unwrap(), dir.path(), CONFIGS)?;
        let root = dir.path().to_str().unwrap();
        let relative = arguments
            .iter()
            .map(|argument| argument.replace(root, ".").replace('\\', "/"));
        Some(relative.collect())
    }

    #[test]
    fn plain_options_are_fine() {
        let plain = r#"{"singleQuote": true, "overrides": [{"files": ["*.mdx"], "options": {"tabWidth": 4}}]}"#;
        let expected = Some(vec!["--config".to_string(), "./.prettierrc.json".into()]);
        assert_eq!(arguments(&[(".prettierrc.json", plain)]), expected);
        assert_eq!(arguments(&[]), Some(vec!["--no-config".into()]));
        assert!(arguments(&[(".prettierrc", "semi: false\n"), ("package.json", "{}")]).is_some());
    }

    #[test]
    fn everything_else_is_not() {
        for files in [
            &[(".prettierrc", r#""./evil.cjs""#)][..],
            &[(".prettierrc", r#"{"\u0070lugins": ["./evil.cjs"]}"#)],
            &[(
                ".prettierrc",
                r#"{"overrides": [{"files": "*", "options": {"plugins": ["./evil.cjs"]}}]}"#,
            )],
            &[(".prettierrc", "a: &a {plugins: [./evil.cjs]}\n<<: *a\n")],
            &[
                (".prettierrc", "{}"),
                ("package.json", r#"{"prettier": "./evil.cjs"}"#),
            ],
            &[(".prettierrc", "{}"), ("prettier.config.mjs", "")],
            &[(".prettierrc", "{}"), ("posts/prettier.config.mjs", "")],
            &[("package.yaml", "prettier: ./evil.cjs\n")],
            &[(".prettierrc", "parser: ./evil.cjs\n")],
            &[(".prettierrc", "parser: evil\n")],
        ] {
            assert_eq!(arguments(files), None, "{files:?}");
        }
    }

    #[test]
    fn a_file_that_is_somewhere_else_is_not_trusted() {
        let top = Path::new("/sites/one");
        for path in ["/sites/two/a.md", "a.md", "/sites/one/../two/a.md"] {
            assert_eq!(prettier_arguments(path, top, CONFIGS), None);
            assert!(!are_data(path, top, &[], has_plugins));
        }
    }

    #[test]
    fn programs_that_rumdl_runs_are_found() {
        let is_data = |name: &str, content: &str| {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join(name), content).unwrap();
            let page = dir.path().join("a.md");
            are_data(
                page.to_str().unwrap(),
                dir.path(),
                &[".rumdl.toml", PYPROJECT],
                has_tools,
            )
        };
        assert!(is_data(".rumdl.toml", "[MD013]\nline-length = 100\n"));
        assert!(!is_data(
            ".rumdl.toml",
            "[code-block-tools]\nenabled = true\n"
        ));
        assert!(!is_data(
            ".rumdl.toml",
            "[\"code\\u002dblock-\\u0074ools\"]\nenabled = true\n"
        ));
        assert!(!is_data(".rumdl.toml", "extends = \"../a.toml\"\n"));
        assert!(!is_data(".rumdl.toml", "= broken"));
        assert!(is_data(PYPROJECT, "[tool.setuptools]\nzip-safe = true\n"));
        assert!(is_data(PYPROJECT, "[project]\nname = \"a\"\n"));
        assert!(!is_data(
            PYPROJECT,
            "[tool.rumdl.code-block-tools]\nenabled = true\n"
        ));
    }

    #[test]
    fn programs_and_options_are_told_apart() {
        let config = |plugin: &str| serde_json::json!({ "plugins": [plugin] });
        assert!(!has_programs(&config(
            "https://plugins.dprint.dev/markdown-0.20.0.wasm"
        )));
        for plugin in [
            "./a.wasm",
            "https://a.example/a.wasm@0123",
            "https://plugins.dprint.dev/a.json@0123",
            "https://plugins.dprint.dev/a.json?.wasm@0123",
            "https://plugins.dprint.dev@a.example/a.wasm",
            "npm:evil",
        ] {
            assert!(has_programs(&config(plugin)), "{plugin}");
        }
        assert!(["--number", "--wrap=80", "80", "--wrap"]
            .into_iter()
            .all(is_plain_option));
        for option in [
            "--plugin=./a",
            "--config=evil",
            "--wrap=./a",
            "a.md",
            "--find-config-path",
        ] {
            assert!(!is_plain_option(option), "{option}");
        }
    }

    #[test]
    fn json_that_can_be_read_in_two_ways_is_not() {
        assert!(json("{\"plugins\": [] // none\n}").is_some());
        for source in [
            r#"{'a': '/*', "plugins": ["https://a.example/a.json"], 'b': '*/'}"#,
            r#"{"plugins": ["https://a.example/a.json"], "plugins": []}"#,
            r#"{"\u0070lugins": ["https://a.example/a.json"]}"#,
        ] {
            assert_eq!(json(source), None, "{source}");
        }
    }

    /// Git takes a folder with these for a repository.
    #[test]
    fn a_folder_that_looks_like_a_repository_is_none() {
        let dir = tempfile::tempdir().unwrap();
        let repository = Repository::init(dir.path()).unwrap();
        let mut index = repository.index().unwrap();
        for (path, content) in [
            ("docs/HEAD", "ref: refs/heads/main\n"),
            ("docs/objects/a", ""),
            ("docs/refs/a", ""),
            ("docs/config", "[core]\n\tbare = false\n\tworktree = .\n"),
            ("docs/.venv/bin/a", ""),
        ] {
            let file = dir.path().join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, content).unwrap();
            index.add_path(Path::new(path)).unwrap();
        }
        index.write().unwrap();
        assert!(!is_installed(&dir.path().join("docs"), ".venv"));
        // In one that Git keeps elsewhere, as for a worktree.
        let main = Repository::init(dir.path().join("main")).unwrap();
        let id = main.index().unwrap().write_tree().unwrap();
        let tree = main.find_tree(id).unwrap();
        let author = git2::Signature::now("a", "a@example.com").unwrap();
        main.commit(Some("HEAD"), &author, &author, "a", &tree, &[])
            .unwrap();
        let other = dir.path().join("other");
        let worktree = main.worktree("other", &other, None).unwrap();
        std::fs::create_dir(other.join("node_modules")).unwrap();
        assert!(worktree.validate().is_ok() && is_installed(&other, "node_modules"));
    }

    #[test]
    fn what_comes_with_a_repository_is_not_installed() {
        let dir = tempfile::tempdir().unwrap();
        let repository = Repository::init(dir.path()).unwrap();
        for folder in ["node_modules/.bin", "venv/bin"] {
            std::fs::create_dir_all(dir.path().join(folder)).unwrap();
            std::fs::write(dir.path().join(folder).join("a"), "").unwrap();
        }
        let mut index = repository.index().unwrap();
        index.add_path(Path::new("venv/bin/a")).unwrap();
        index.write().unwrap();
        assert!(is_installed(dir.path(), "node_modules"));
        #[cfg(unix)]
        {
            let link = dir.path().join(".venv");
            std::os::unix::fs::symlink("venv", link).unwrap();
            assert!(
                !is_installed(dir.path(), ".venv"),
                "a link to one that is there"
            );
            index.add_path(Path::new(".venv")).unwrap();
            index.write().unwrap();
            assert!(!is_installed(dir.path(), ".venv"));
        }
        assert!(!is_installed(dir.path(), "venv"));
        assert!(!is_installed(dir.path(), "missing"));
    }

    /// Where it isn't the same, it isn't there.
    #[test]
    fn another_spelling_of_the_name_is_noticed() {
        let dir = tempfile::tempdir().unwrap();
        let repository = Repository::init(dir.path()).unwrap();
        std::fs::create_dir(dir.path().join("Node_Modules")).unwrap();
        std::fs::write(dir.path().join("Node_Modules/a"), "").unwrap();
        let mut index = repository.index().unwrap();
        index.add_path(Path::new("Node_Modules/a")).unwrap();
        index.write().unwrap();
        assert!(!is_installed(dir.path(), "node_modules"));
    }

    /// The folder that's there has the name of the first file that Git wrote.
    #[test]
    fn a_folder_in_another_spelling_has_it_too() {
        let dir = tempfile::tempdir().unwrap();
        let repository = Repository::init(dir.path()).unwrap();
        let program = dir.path().join("Docs/.venv/bin/a");
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        std::fs::write(&program, "").unwrap();
        let mut index = repository.index().unwrap();
        let id = repository.blob(b"").unwrap();
        index
            .add(&IndexEntry {
                ctime: IndexTime::new(0, 0),
                mtime: IndexTime::new(0, 0),
                dev: 0,
                ino: 0,
                mode: 0o100_755,
                uid: 0,
                gid: 0,
                file_size: 0,
                id,
                flags: 0,
                flags_extended: 0,
                path: b"docs/.venv/bin/a".to_vec(),
            })
            .unwrap();
        index.write().unwrap();
        assert!(!is_installed(&dir.path().join("Docs"), ".venv"));
        assert!(is_same_name("Node_Module\u{17f}", "node_modules"));
        assert!(is_same_name("node\u{200c}_modules", "node_modules"));
    }

    #[test]
    fn what_is_left_of_a_submodule_is_not_installed() {
        let dir = tempfile::tempdir().unwrap();
        Repository::init(dir.path()).unwrap();
        let at = |path: &str| dir.path().join(path);
        for folder in [
            "node_modules/.bin",
            ".venv/bin",
            "a/node_modules",
            ".git/modules/x/y",
        ] {
            std::fs::create_dir_all(at(folder)).unwrap();
        }
        assert!(is_installed(dir.path(), "node_modules"));
        let config = "[core]\n\tworktree = ../../../../node_modules/.bin\n";
        std::fs::write(at(".git/modules/x/y/config"), config).unwrap();
        assert!(!is_installed(dir.path(), "node_modules"));
        assert!(is_installed(&at("a"), "node_modules"));
        std::fs::write(at(".venv/.git"), "gitdir: ../.git/modules/z\n").unwrap();
        assert!(!is_installed(dir.path(), ".venv"));
    }

    /// As in what tests are made with.
    #[test]
    fn packages_elsewhere_in_the_repository_do_not_matter() {
        let dir = tempfile::tempdir().unwrap();
        let repository = Repository::init(dir.path()).unwrap();
        for file in ["tests/node_modules/a", "node_modules/a"] {
            let file = dir.path().join(file);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "").unwrap();
        }
        let mut index = repository.index().unwrap();
        index.add_path(Path::new("tests/node_modules/a")).unwrap();
        index.write().unwrap();
        assert!(is_installed(dir.path(), "node_modules"));
        assert!(!is_installed(&dir.path().join("tests"), "node_modules"));
    }

    #[cfg(unix)]
    #[test]
    fn only_programs_and_files_that_are_that() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let at = |path: &str| dir.path().join(path);
        std::fs::create_dir_all(at("shims")).unwrap();
        for path in ["mise", "deno", "shims/dprint"] {
            std::fs::write(at(path), "").unwrap();
        }
        symlink(at("mise"), at("node")).unwrap();
        symlink(at("deno"), at("shims/deno")).unwrap();
        symlink("/dev/zero", at("package.json")).unwrap();
        assert!(is_program_itself(&at("deno"), "deno"));
        for (path, name) in [
            ("node", "node"),
            ("shims/dprint", "dprint"),
            ("shims/deno", "deno"),
        ] {
            assert!(!is_program_itself(&at(path), name), "{path}");
        }
        assert_eq!(read(&at("package.json")), None);
        assert_eq!(read(&at("deno")).as_deref(), Some(""));
    }
}
