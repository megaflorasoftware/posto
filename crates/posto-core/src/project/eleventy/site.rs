//! Which files an Eleventy site's pages are made of, and the data files that
//! give them values.

use super::config::{eleventy_input, ConfigFile};
use super::content::{known_field, Known};
use crate::js::{glob_match, JsValue};
use crate::jsext::parse_json;
use crate::media::paths::normalize_path;
use crate::paths::{below, name_of};
use crate::project::folders::is_within;
use crate::project::js_config::{exported_data, text, JsConfig};
use crate::types::{InheritedValues, ProjectIo};
use serde_json::{Map, Value};

pub(crate) const TEMPLATES: [&str; 4] = ["md", "njk", "html", "liquid"];
pub(super) const DATA: [&str; 4] = ["json", "mjs", "cjs", "js"];

/// Its templates are pages where the site has this.
pub(super) const WEBC_PLUGIN: &str = "@11ty/eleventy-plugin-webc";

/// The components that the WebC plugin keeps from being pages.
fn webc_components(config: &JsConfig) -> Vec<String> {
    let mut options = config
        .calls_of("addPlugin")
        .filter_map(|given| given.get(1));
    let given = options.find_map(|options| match options.get("components") {
        JsValue::Undefined => None,
        given => Some(given),
    });
    let globs = match given {
        None => vec!["_components/**/*.webc"],
        Some(JsValue::Array(globs)) => globs.iter().filter_map(text).collect(),
        Some(glob) => text(glob).into_iter().collect(),
    };
    let globs = globs.into_iter().filter(|glob| !glob.starts_with("npm:"));
    globs.map(|glob| resolved("", glob)).collect()
}

/// What the config says about where things are. Folders are relative to the
/// site.
pub(crate) struct EleventySite {
    pub input: String,
    pub includes: String,
    pub layouts: String,
    pub data: String,
    pub config: JsConfig,
    config_file: String,
    /// The types of files that are templates, of those Posto knows.
    pub templates: Vec<&'static str>,
    /// What a folder's data file is called, instead of after the folder.
    data_name: Option<String>,
    ignores: Vec<String>,
}

/// A path that `folder` gives, which can lead out of it with `..`.
pub(super) fn resolved(folder: &str, path: &str) -> String {
    let path = normalize_path(&format!("{folder}/{path}"));
    path.trim_matches('/').to_string()
}

impl EleventySite {
    pub fn read(root: &str, io: &dyn ProjectIo) -> Self {
        let config_file = ConfigFile::find(root, io).path();
        let config = JsConfig::read(root, config_file.as_ref(), io);
        let input = eleventy_input(root, io);
        let folder = |key: &str, method: &str, default: &str| {
            let configured = config.text(&["dir", key]).or_else(|| config.given(method));
            resolved(&input, configured.as_deref().unwrap_or(default))
        };
        let includes = folder("includes", "setIncludesDirectory", "_includes");
        let layouts = match config.text(&["dir", "layouts"]).is_some()
            || config.given("setLayoutsDirectory").is_some()
        {
            true => folder("layouts", "setLayoutsDirectory", ""),
            false => includes.clone(),
        };
        let mut ignores = Vec::new();
        let git = (!config.given_false("setUseGitIgnore")).then_some(("", ".gitignore"));
        let own = [("", ".eleventyignore"), (&*input, ".eleventyignore")];
        for (folder, file) in git.into_iter().chain(own) {
            let source = io.read_text_file_optional(&format!("{root}/{}", resolved(folder, file)));
            let source = source.ok().flatten().unwrap_or_default();
            let lines = source.lines().map(str::trim);
            let lines = lines.filter(|line| !line.is_empty() && !line.starts_with(['#', '!']));
            ignores.extend(lines.map(|line| resolved(folder, line)));
        }
        ignores.extend(config.ignores().iter().map(|path| resolved("", path)));
        let mut templates = TEMPLATES.to_vec();
        if config.imports(WEBC_PLUGIN) {
            templates.push("webc");
            ignores.extend(webc_components(&config));
        }
        Self {
            data: folder("data", "setDataDirectory", "_data"),
            config_file: config_file.unwrap_or_else(|| "the site's config".into()),
            templates,
            data_name: config.given("setDataFileBaseName"),
            includes,
            layouts,
            ignores,
            input,
            config,
        }
    }

    /// Whether a template makes a page, as others are only used by those.
    pub fn is_page(&self, path: &str) -> bool {
        let Some(inside) = below(&self.input, path) else {
            return false;
        };
        let extension = path.rsplit_once('.').map_or("", |(_, extension)| extension);
        let used = [&self.includes, &self.layouts, &self.data];
        self.templates.contains(&extension)
            // Posto lists no hidden files, though Eleventy has pages of them.
            && !inside.split('/').any(|name| name.starts_with('.'))
            && !used
                .iter()
                .any(|folder| !folder.is_empty() && is_within(path, folder))
            && !self.ignores.iter().any(|pattern| {
                // Unlike in git, a name is only one beside the file that has it.
                is_within(path, pattern)
                    || (pattern.contains('*')
                        && (glob_match(pattern, path)
                            || glob_match(&format!("{pattern}/**"), path)))
            })
    }

    /// The data files that can be there for a folder or a template, the ones
    /// that count most last. `base` is without their extension.
    fn data_paths(base: &str, plain: bool) -> impl Iterator<Item = String> + '_ {
        let plain = plain.then(|| format!("{base}.json"));
        let others = DATA
            .iter()
            .map(move |extension| format!("{base}.11tydata.{extension}"));
        plain.into_iter().chain(others)
    }

    /// What `folder` gives to the files in it, by data file.
    pub fn folder_data(
        &self,
        root: &str,
        folder: &str,
        io: &dyn ProjectIo,
    ) -> Vec<InheritedValues> {
        // The site's own folder has no name.
        if folder.is_empty() && self.data_name.is_none() {
            return Vec::new();
        }
        let name = self.data_name.as_deref().unwrap_or(name_of(folder));
        let base = resolved(folder, name);
        let paths = Self::data_paths(&base, self.data_name.is_none());
        paths
            .filter_map(|path| self.data(root, &path, folder, io))
            .collect()
    }

    pub fn data(
        &self,
        root: &str,
        source: &str,
        applies_to: &str,
        io: &dyn ProjectIo,
    ) -> Option<InheritedValues> {
        let path = format!("{root}/{source}");
        let values = if source.ends_with(".json") {
            let text = io.read_text_file_optional(&path).ok()??;
            parse_json(&text).ok()?.as_object()?.clone()
        } else {
            values_of(&exported_data(&path, io)?)
        };
        Some(self.given(applies_to, source, values))
    }

    fn given(&self, path: &str, source: &str, values: Map<String, Value>) -> InheritedValues {
        let merges = self.config.given_false("setDataDeepMerge");
        let is_joined = |(name, value): &(&String, &Value)| *name == "tags" || value.is_array();
        let joined = values.iter().filter(is_joined);
        InheritedValues {
            path: path.to_string(),
            source: source.to_string(),
            joined: match merges {
                true => Vec::new(),
                false => joined.map(|(name, _)| name.clone()).collect(),
            },
            values,
        }
    }

    /// What all of the site's files get from the config.
    pub fn global_data(&self) -> Option<InheritedValues> {
        let values = self.config.calls_of("addGlobalData").filter_map(|given| {
            let name = text(given.first()?)?;
            // Others are for templates to use.
            known_field(name, &Known::default())?;
            Some((
                name.to_string(),
                given.get(1)?.to_json().unwrap_or(Value::Null),
            ))
        });
        let values: Map<_, _> = values.collect();
        (!values.is_empty()).then(|| self.given("", &self.config_file, values))
    }
}

/// `null` for what isn't known.
fn values_of(exported: &JsValue) -> Map<String, Value> {
    let JsValue::Object(entries) = exported else {
        return Map::new();
    };
    let values = entries.iter();
    values
        .map(|(name, value)| (name.clone(), value.to_json().unwrap_or(Value::Null)))
        .collect()
}
