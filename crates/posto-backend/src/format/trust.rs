//! What may run for a site that was only just cloned.
//!
//! Formatters load plugins and run configurations that are scripts, so opening someone
//! else's repository could run anything. Until the site's packages are installed, which
//! only happens when someone wants that, a formatter only gets a configuration that is
//! known to be data, option by option. Nobody can list all that's dangerous.

use crate::paths::PathExt as _;
use git2::{ErrorCode, Repository};
use posto_core::document::{DocumentFormat, EditableDoc};
use posto_core::patterns::without_comments;
use posto_core::yaml::parse_value;
use serde_json::Value;
use std::path::Path;

/// Whether `folder/name` is there because someone installed it, and doesn't come with
/// the repository.
pub(super) fn is_installed(folder: &Path, name: &str) -> bool {
    let path = folder.join(name);
    if !path.is_dir() {
        return false;
    }
    let repository = match Repository::discover(folder) {
        Ok(repository) => repository,
        // One that can't be read could have it.
        Err(error) => return error.code() == ErrorCode::NotFound,
    };
    let root = repository.workdir().and_then(|root| root.canonical().ok());
    let (Some(root), Ok(index)) = (root, repository.index()) else {
        return false;
    };
    let is_tracked = |path: &Path| {
        let Ok(path) = path.strip_prefix(&root) else {
            return false;
        };
        // It can be a link or a submodule itself.
        let within = format!("{}/", path.to_text());
        index.get_path(path, 0).is_some() || index.find_prefix(&within).is_ok()
    };
    // What a link leads to can be in the repository, and so can a name that only this
    // disk takes for the same, like `Node_Modules`.
    let (Ok(folder), Ok(real)) = (folder.canonical(), path.canonical()) else {
        return false;
    };
    !is_tracked(&folder.join(name)) && !is_tracked(&real)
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

fn is_scalar(value: &Value) -> bool {
    !value.is_array() && !value.is_object()
}

fn are_options(value: &Value) -> bool {
    let options = value.as_object();
    options.is_some_and(|options| {
        let mut options = options.iter();
        options.all(|(name, value)| OPTIONS.contains(&name.as_str()) && is_scalar(value))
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
        name => OPTIONS.contains(&name) && is_scalar(value),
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
    for folder in folders(path, top)? {
        let mut found = Vec::new();
        for name in configs.iter().chain(&["package.json", "package.yaml"]) {
            let file = folder.join(name);
            // A link that leads nowhere is one too.
            if file.symlink_metadata().is_err() {
                continue;
            }
            let source = std::fs::read_to_string(&file).ok()?;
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
            found.push(file);
        }
        // Which of several counts is for Prettier to say.
        match &found[..] {
            [] => {}
            [file] => return Some(vec!["--config".into(), file.to_str()?.to_string()]),
            _ => return None,
        }
    }
    Some(vec!["--no-config".into()])
}

/// Whether none of the files with these names, in the folder of `path` and those around
/// it up to `top`, has something that could be code.
pub(super) fn are_data(
    path: &str,
    top: &Path,
    configs: &[&str],
    is_code: fn(&Value) -> bool,
) -> bool {
    let Some(mut folders) = folders(path, top) else {
        return false;
    };
    folders.all(|folder| {
        configs.iter().all(|name| {
            let file = folder.join(name);
            if file.symlink_metadata().is_err() {
                return true;
            }
            let source = std::fs::read_to_string(&file).unwrap_or_default();
            let config = match name.rsplit('.').next() {
                Some("json" | "jsonc") => parse_value(&without_comments(&source)).ok(),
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
            config.is_some_and(|config| config.is_null() || config.is_object() && !is_code(&config))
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

/// Whether dprint would run anything but WebAssembly, which can't do any harm.
pub(super) fn has_programs(config: &Value) -> bool {
    let is_harmless = |plugin: &Value| {
        let address = plugin.as_str().unwrap_or_default();
        let file = address.split('@').next().unwrap_or_default();
        address.starts_with("https://") && file.ends_with(".wasm")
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
    const OTHERS: [&str; 9] = [
        "plugin", "config", "require", "import", "loader", "path", "file", "dir", "cache",
    ];
    let is_word = |text: &str| {
        !text.is_empty()
            && text
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
    };
    let (name, value) = option.split_once('=').unwrap_or((option, "x"));
    let is_other = OTHERS.iter().any(|other| name.contains(other));
    is_word(name) && is_word(value) && !is_other
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let relative = arguments.iter().map(|argument| argument.replace(root, "."));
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
        assert!(!has_programs(&config("https://a.example/a.wasm@0123")));
        for plugin in [
            "./a.wasm",
            "https://a.example/a.json@0123",
            "./evil.json",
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
}
