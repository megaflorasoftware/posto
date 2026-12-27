//! What a Zola site's config says.

use crate::project::settings::{text_of, toml_settings};
use crate::types::{Language, ProjectIo};
use serde_json::{Map, Value};

pub(super) const CONFIG: &str = "zola.toml";
/// Its name before Zola 0.22, which still counts without the other.
pub(super) const OLD_CONFIG: &str = "config.toml";

pub(super) struct ZolaConfig {
    pub file: &'static str,
    settings: Map<String, Value>,
}

impl ZolaConfig {
    pub fn read(root: &str, io: &dyn ProjectIo) -> Self {
        let found = [CONFIG, OLD_CONFIG].into_iter().find_map(|file| {
            let source = io.read_text_file_optional(&format!("{root}/{file}"));
            Some((file, source.ok()??))
        });
        let (file, source) = found.unwrap_or((CONFIG, String::new()));
        Self {
            file,
            settings: toml_settings(&source).unwrap_or_default(),
        }
    }

    pub fn text(&self, name: &str) -> Option<String> {
        text_of(&self.settings, name)
    }

    /// The names of the taxonomies, in any language.
    pub fn taxonomies(&self) -> Vec<String> {
        let languages = self.settings.get("languages").and_then(Value::as_object);
        let languages = languages
            .into_iter()
            .flat_map(|languages| languages.values());
        let own = self.settings.get("taxonomies");
        let lists = languages.map(|language| language.get("taxonomies"));
        let mut names: Vec<String> = Vec::new();
        for taxonomy in [own].into_iter().chain(lists).flatten() {
            for item in taxonomy.as_array().into_iter().flatten() {
                let name = item.get("name").and_then(Value::as_str);
                names.extend(name.map(str::to_string));
            }
        }
        let mut seen = std::collections::HashSet::new();
        names.retain(|name| seen.insert(name.clone()));
        names
    }

    /// The languages, the default one first, if there's more than one. Theirs
    /// is in the files' names.
    pub fn languages(&self) -> Vec<Language> {
        let Some(Value::Object(others)) = self.settings.get("languages") else {
            return Vec::new();
        };
        let default = self.text("default_language");
        let default = default.unwrap_or_else(|| "en".into());
        let others = others.keys().filter(|code| **code != default);
        let codes: Vec<_> = std::iter::once(&default).chain(others).collect();
        let languages = codes.iter().map(|code| Language {
            code: code.to_string(),
            folder: None,
        });
        languages.filter(|_| codes.len() > 1).collect()
    }

    /// Whether the names of files become addresses in Zola's usual way.
    pub fn slugifies(&self) -> bool {
        let slugify = self.settings.get("slugify").and_then(Value::as_object);
        slugify.is_none_or(|slugify| {
            let way = slugify.get("paths").and_then(Value::as_str);
            let keeps = slugify.get("paths_keep_dates");
            way.is_none_or(|way| way == "on") && keeps != Some(&Value::Bool(true))
        })
    }
}
