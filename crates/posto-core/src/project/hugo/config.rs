//! A Hugo site's settings: `hugo.toml` or `config.toml` at the top, and the
//! files in `config/`, which can each hold a part.

use crate::project::data_document::{data_document_format, parse_data_document};
use crate::project::settings::folder_or;
use crate::types::{Language, ProjectIo};
use serde_json::{Map, Value};

const EXTENSIONS: [&str; 4] = ["toml", "yaml", "yml", "json"];

/// What the config can be called, in the order Hugo looks for them.
pub(crate) const CONFIGS: [&str; 4] = ["hugo.toml", "hugo.yaml", "hugo.yml", "hugo.json"];
pub(crate) const OLD_CONFIGS: [&str; 4] =
    ["config.toml", "config.yaml", "config.yml", "config.json"];

/// What `hugo server` and `hugo` run as.
pub(crate) const DEVELOPMENT: &str = "development";
pub(crate) const PRODUCTION: &str = "production";

/// The settings with their names in lower case, as they come in any.
#[derive(Clone, Debug, Default)]
pub(crate) struct HugoConfig {
    settings: Value,
}

/// A folder that has content, and where in the site's content that goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ContentFolder {
    /// Relative to the site.
    pub path: String,
    /// `docs` for a folder that's mounted at `content/docs`, else empty.
    pub section: String,
    /// The language of all that's in it.
    pub language: Option<String>,
}

/// The language in a file's name, as in `first.fr.md`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum NameLanguage<'a> {
    None,
    /// The name without it, and the language.
    Is(&'a str, String),
    /// One that the site doesn't show.
    Off,
}

/// A name without its extension as the name without its language, and that
/// language. Any other dot belongs to the name: `announcing-3.6`, `node.js`.
pub(super) fn split_language(
    name: &str,
    is_known: impl Fn(&str) -> bool,
) -> Option<(&str, String)> {
    let mut dots = name.match_indices('.').map(|(at, _)| at).rev();
    let mut end = name.len();
    dots.find_map(|dot| {
        let code = name[dot + 1..end].to_lowercase();
        end = dot;
        is_known(&code).then_some((&name[..dot], code))
    })
}

fn lower_case(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let map = map.into_iter();
            Value::Object(
                map.map(|(name, value)| (name.to_lowercase(), lower_case(value)))
                    .collect(),
            )
        }
        Value::Array(items) => Value::Array(items.into_iter().map(lower_case).collect()),
        value => value,
    }
}

fn merge(into: &mut Value, from: Value) {
    match (into, from) {
        (Value::Object(into), Value::Object(from)) => {
            for (name, value) in from {
                merge(into.entry(name).or_insert(Value::Null), value);
            }
        }
        (into, from) => *into = from,
    }
}

impl HugoConfig {
    pub fn read(root: &str, environment: &str, io: &dyn ProjectIo) -> Self {
        let mut settings = Value::Object(Map::new());
        let mut add = |path: &str, names: &[&str]| {
            let source = io.read_text_file_optional(path).ok().flatten();
            let Some((source, format)) = source.zip(data_document_format(path)) else {
                return false;
            };
            let Some(value) = parse_data_document(&source, format).current_value() else {
                return false;
            };
            let nested = names.iter().rev().fold(lower_case(value), |value, name| {
                Value::Object(Map::from_iter([(name.to_lowercase(), value)]))
            });
            merge(&mut settings, nested);
            true
        };
        // Only the first of these counts.
        let mut main = CONFIGS.iter().chain(&OLD_CONFIGS);
        main.any(|name| add(&format!("{root}/{name}"), &[]));
        for folder in ["_default", environment] {
            let folder = format!("{root}/config/{folder}");
            let files = io.list_dir_files_optional(&folder, &EXTENSIONS);
            let mut files = files.ok().flatten().unwrap_or_default();
            files.retain(|file| file.path == format!("{folder}/{}", file.name));
            // The parts go into what the whole ones say.
            let is_part = |name: &str| !name.starts_with("hugo.") && !name.starts_with("config.");
            files.sort_by_key(|file| (is_part(&file.name), file.name.clone()));
            for file in files {
                let stem = file.name.rsplit_once('.').map_or("", |(stem, _)| stem);
                let names: Vec<&str> = match stem.split_once('.') {
                    _ if !is_part(&file.name) => Vec::new(),
                    None => vec![stem],
                    Some(("languages", language)) => vec!["languages", language],
                    // `menus.fr.toml` has those of one language.
                    Some((name, language)) => vec!["languages", language, name],
                };
                add(&file.path, &names);
            }
        }
        Self { settings }
    }

    /// The setting with this name, in the setting with the one before it.
    pub fn get(&self, path: &[&str]) -> Option<&Value> {
        path.iter()
            .try_fold(&self.settings, |value, name| value.get(name.to_lowercase()))
    }

    pub fn text(&self, name: &str) -> Option<String> {
        self.get(&[name])?.as_str().map(str::to_string)
    }

    fn texts(&self, name: &str) -> Vec<String> {
        match self.get(&[name]) {
            Some(Value::String(text)) => vec![text.clone()],
            Some(Value::Array(items)) => {
                let items = items.iter().filter_map(Value::as_str);
                items.map(str::to_string).collect()
            }
            _ => Vec::new(),
        }
    }

    /// The folders that take the place of one of Hugo's own, and where in it
    /// they go: `docs` for a target of `content/docs`.
    pub fn mounts(&self, component: &str) -> Vec<(String, String)> {
        let mounts = self.get(&["module", "mounts"]).and_then(Value::as_array);
        mounts
            .into_iter()
            .flatten()
            .filter_map(|mount| {
                let target = mount.get("target")?.as_str()?.trim_matches('/');
                let inside = match target == component {
                    true => "",
                    false => target.strip_prefix(component)?.strip_prefix('/')?,
                };
                let source = folder_or(mount.get("source")?.as_str().map(str::to_string), "");
                (!source.is_empty()).then(|| (source, inside.to_string()))
            })
            .collect()
    }

    /// The languages that are on, the default one first.
    fn language_codes(&self) -> Vec<String> {
        let off = self.texts("disableLanguages");
        let languages = self.get(&["languages"]).and_then(Value::as_object);
        let is_on = |code: &str, settings: &Value| {
            let disabled = settings.get("disabled") == Some(&Value::Bool(true));
            !disabled && !off.iter().any(|off| off.eq_ignore_ascii_case(code))
        };
        let mut codes: Vec<_> = languages
            .into_iter()
            .flatten()
            .filter(|(code, settings)| is_on(code, settings))
            .map(|(code, settings)| {
                let weight = settings.get("weight").and_then(Value::as_f64);
                (code.clone(), weight.unwrap_or(f64::INFINITY))
            })
            .collect();
        let default = self.default_language();
        codes.sort_by(|(a, a_weight), (b, b_weight)| {
            (*b == default)
                .cmp(&(*a == default))
                .then(a_weight.total_cmp(b_weight))
                .then_with(|| a.cmp(b))
        });
        codes.into_iter().map(|(code, _)| code).collect()
    }

    pub fn default_language(&self) -> String {
        let default = self.text("defaultContentLanguage");
        default.unwrap_or_else(|| "en".into()).to_lowercase()
    }

    /// What a file's name can have as its language: the ones that are off too,
    /// and the default one even if no other is set up.
    pub fn name_languages(&self) -> Vec<String> {
        let known = self.get(&["languages"]).and_then(Value::as_object);
        let mut codes = vec![self.default_language()];
        for code in known.into_iter().flat_map(|known| known.keys()) {
            if !codes.contains(code) {
                codes.push(code.clone());
            }
        }
        codes
    }

    /// The language in a name without its extension.
    pub fn language_in<'n>(&self, name: &'n str) -> NameLanguage<'n> {
        let known = self.name_languages();
        let default = self.default_language();
        match split_language(name, |code| known.iter().any(|known| known == code)) {
            None => NameLanguage::None,
            Some((name, code)) if code == default || self.language_codes().contains(&code) => {
                NameLanguage::Is(name, code)
            }
            Some(_) => NameLanguage::Off,
        }
    }

    fn folder_of(&self, language: &str) -> String {
        let own = self.get(&["languages", language, "contentDir"]);
        let own = own.and_then(Value::as_str).map(str::to_string);
        let shared = folder_or(self.text("contentDir"), "content");
        folder_or(own, &shared)
    }

    /// The languages, if there's more than one.
    pub fn languages(&self) -> Vec<Language> {
        let codes = self.language_codes();
        if codes.len() < 2 {
            return Vec::new();
        }
        let content = self.content_folders();
        codes
            .into_iter()
            .map(|code| {
                let mut folders = content.iter();
                let folder = folders.find(|folder| folder.language.as_ref() == Some(&code));
                Language {
                    folder: folder.map(|folder| folder.path.clone()),
                    code,
                }
            })
            .collect()
    }

    /// The folders with the site's own content, the default language's first.
    pub fn content_folders(&self) -> Vec<ContentFolder> {
        let codes = self.language_codes();
        let mounts = self.mounts("content");
        let mut folders: Vec<ContentFolder> = Vec::new();
        if mounts.is_empty() {
            let languages: Vec<_> = codes
                .iter()
                .map(|code| (self.folder_of(code), Some(code.clone())))
                .collect();
            // Languages that share a folder have theirs in the files' names.
            let shared = |path: &str| {
                let with = languages.iter().filter(|(folder, _)| folder == path);
                with.count() > 1
            };
            for (path, language) in &languages {
                folders.push(ContentFolder {
                    language: language.clone().filter(|_| !shared(path)),
                    path: path.clone(),
                    section: String::new(),
                });
            }
            if folders.is_empty() {
                folders.push(ContentFolder {
                    path: folder_or(self.text("contentDir"), "content"),
                    section: String::new(),
                    language: None,
                });
            }
        } else {
            for (path, section) in mounts {
                folders.push(ContentFolder {
                    language: self.mounted_language(&path),
                    path,
                    section,
                });
            }
            let default = Some(self.default_language());
            folders.sort_by_key(|folder| folder.language != default);
        }
        let mut seen = Vec::new();
        folders.retain(|folder| {
            let key = (folder.path.clone(), folder.section.clone());
            let new = !seen.contains(&key);
            seen.push(key);
            new
        });
        folders
    }

    fn mounted_language(&self, source: &str) -> Option<String> {
        let mounts = self.get(&["module", "mounts"])?.as_array()?;
        let mount = mounts.iter().find(|mount| {
            let path = mount.get("source").and_then(Value::as_str);
            path.is_some_and(|path| path.trim_start_matches("./").trim_matches('/') == source)
        })?;
        let old = mount.get("lang").and_then(Value::as_str);
        let new = || {
            let languages = mount.get("sites")?.get("matrix")?.get("languages")?;
            match languages.as_array()?.as_slice() {
                [only] => only.as_str(),
                _ => None,
            }
        };
        let language = old.or_else(new)?.to_lowercase();
        // A pattern isn't one language.
        language
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
            .then_some(language)
    }

    /// The frontmatter fields that sort pages into terms, such as `tags`.
    pub fn taxonomies(&self) -> Vec<String> {
        let off = self.texts("disableKinds");
        if off.iter().any(|kind| kind.eq_ignore_ascii_case("term")) {
            return Vec::new();
        }
        match self.get(&["taxonomies"]).and_then(Value::as_object) {
            Some(own) => {
                let names = own.values().filter_map(Value::as_str);
                names.map(str::to_lowercase).collect()
            }
            None => vec!["categories".into(), "tags".into()],
        }
    }

    /// Where the site's themes are, whether or not it uses them.
    pub fn themes_folder(&self) -> String {
        folder_or(self.text("themesDir"), "themes")
    }

    /// The folders of the themes in use, relative to the site.
    pub fn themes(&self) -> Vec<String> {
        let folder = self.themes_folder();
        let named = self.texts("theme").into_iter();
        let named = named.map(|theme| format!("{folder}/{theme}"));
        let imports = self.get(&["module", "imports"]).and_then(Value::as_array);
        let imports = imports.into_iter().flatten().filter_map(|import| {
            let path = import.get("path")?.as_str()?;
            // One that isn't fetched is in the themes folder too.
            Some([format!("_vendor/{path}"), format!("{folder}/{path}")])
        });
        named.chain(imports.flatten()).collect()
    }
}
