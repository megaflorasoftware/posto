//! Where an Eleventy site keeps things and how it's served, from its config and
//! from the command line that its scripts start Eleventy with.

use crate::js::JsValue;
use crate::media::paths::normalize_path;
use crate::project::dev_server::{
    arguments_of, option_value, options_of, package_json, site_command, FrameworkServer, PORT,
};
use crate::project::js_config::{ConfigProblem, JsConfig};
use crate::project::settings::{base_path, folder_or, with_output};
use crate::types::{Diagnostic, PathKind, ProjectIo};

/// What the config can be called, in the order Eleventy looks for them.
pub(crate) const CONFIGS: [&str; 4] = [
    ".eleventy.js",
    "eleventy.config.js",
    "eleventy.config.mjs",
    "eleventy.config.cjs",
];

/// Eleventy only reads these when `--config` names them.
pub(crate) const TYPESCRIPT_CONFIGS: [&str; 3] = [
    "eleventy.config.ts",
    "eleventy.config.mts",
    "eleventy.config.cts",
];

/// The names that a command line can start Eleventy by.
pub(super) const PROGRAMS: [&str; 4] = [
    "eleventy",
    "@11ty/eleventy",
    "@11ty/eleventy/cmd.cjs",
    "@11ty/eleventy/cmd.js",
];

/// What the site's own command line for Eleventy gives it. That goes over what
/// the config says.
#[derive(Default)]
pub(super) struct Given {
    config: Option<String>,
    input: Option<String>,
    output: Option<String>,
    path_prefix: Option<String>,
    pub formats: Option<String>,
    /// The command line they're in, for the options as they're written.
    command: String,
    /// The options of it that count.
    keep: Vec<&'static str>,
}

impl Given {
    /// From the command that previews the site. If that doesn't start Eleventy
    /// itself, it's likely to run another of the site's scripts that does.
    pub fn read(root: &str, io: &dyn ProjectIo) -> Self {
        let runs = |command: &String| arguments_of(command, &PROGRAMS).is_some();
        let serves = |command: &String| {
            let arguments = arguments_of(command, &PROGRAMS).unwrap_or_default();
            arguments
                .iter()
                .any(|word| ["--serve", "--watch"].contains(word))
        };
        let own = site_command(root, io).ok().flatten().filter(runs);
        let is_own = own.is_some();
        let command = own.or_else(|| {
            let package = package_json(root, io).ok()??;
            let scripts: Vec<_> = package.scripts().map(str::to_string).filter(runs).collect();
            let serving = scripts.iter().find(|script| serves(script));
            serving.or(scripts.first()).cloned()
        });
        let Some(command) = command else {
            return Self::default();
        };
        let mut keep = vec!["--config", "--input", "--output", "--formats"];
        // A build has the path that it's published at, which a preview needn't
        // have.
        if is_own || serves(&command) {
            keep.push("--pathprefix");
        }
        let arguments = arguments_of(&command, &PROGRAMS).unwrap_or_default();
        let value = |name: &str| {
            keep.contains(&name)
                .then(|| option_value(&arguments, name))
                .flatten()
        };
        Self {
            config: value("--config"),
            input: value("--input"),
            output: value("--output"),
            path_prefix: value("--pathprefix"),
            formats: value("--formats"),
            command,
            keep,
        }
    }
}

impl Given {
    /// Its options as they're written, for another command.
    pub fn options(&self) -> String {
        options_of(&self.command, &PROGRAMS, &self.keep)
    }

    pub fn option(&self, name: &str) -> String {
        options_of(&self.command, &PROGRAMS, &[name])
    }
}

/// The site's config file, relative to the site.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum ConfigFile {
    /// Eleventy goes by its defaults.
    None,
    Found(String),
    /// The command line names one that isn't there.
    Missing(String),
}

impl ConfigFile {
    pub fn find(root: &str, io: &dyn ProjectIo) -> Self {
        Self::given(&Given::read(root, io), root, io)
    }

    fn given(given: &Given, root: &str, io: &dyn ProjectIo) -> Self {
        let is_there = |path: &str| {
            let path = format!("{root}/{path}");
            io.path_exists(&path, Some(PathKind::File)) == Ok(true)
        };
        match &given.config {
            // Eleventy then reads none.
            Some(path) if path.is_empty() => Self::None,
            Some(path) => {
                // One above the site keeps its `..`.
                let path = match path.starts_with("..") {
                    true => path.clone(),
                    false => normalize_path(path),
                };
                match is_there(&path) {
                    true => Self::Found(path),
                    false => Self::Missing(path),
                }
            }
            None => {
                let found = CONFIGS.into_iter().find(|path| is_there(path));
                found.map_or(Self::None, |path| Self::Found(path.to_string()))
            }
        }
    }

    pub fn path(self) -> Option<String> {
        match self {
            Self::Found(path) => Some(path),
            Self::None | Self::Missing(_) => None,
        }
    }
}

pub(crate) fn eleventy_config(root: &str, io: &dyn ProjectIo) -> JsConfig {
    JsConfig::read(root, ConfigFile::find(root, io).path(), io)
}

pub(crate) fn eleventy_server(root: &str, io: &dyn ProjectIo) -> FrameworkServer {
    let given = Given::read(root, io);
    let configured = || eleventy_config(root, io).text(&["pathPrefix"]);
    FrameworkServer {
        command: Some(format!(
            "npx @11ty/eleventy --serve --port {PORT}{}",
            given.options()
        )),
        plain_files: false,
        tool: None,
        single: None,
        base_path: base_path(given.path_prefix.or_else(configured)),
    }
}

/// The folder of the site's templates; empty for all of the site.
pub(crate) fn eleventy_input(root: &str, io: &dyn ProjectIo) -> String {
    let config = eleventy_config(root, io);
    let given = Given::read(root, io).input;
    let configured = given.or_else(|| config.text(&["dir", "input"]));
    folder_or(configured.or_else(|| config.given("setInputDirectory")), "")
}

pub(crate) fn eleventy_output(root: &str, io: &dyn ProjectIo) -> Vec<String> {
    let config = eleventy_config(root, io);
    let given = Given::read(root, io).output;
    let configured = given.or_else(|| config.text(&["dir", "output"]));
    let configured = configured.or_else(|| config.given("setOutputDirectory"));
    with_output(folder_or(configured, "_site"), &[".cache"])
}

/// What Posto doesn't know of the site for want of a config that it can read.
pub(super) fn config_problems(root: &str, io: &dyn ProjectIo) -> Vec<Diagnostic> {
    let given = Given::read(root, io);
    const DEFAULTS: &str = "Until then, Posto goes by Eleventy's defaults.";
    let file = ConfigFile::given(&given, root, io);
    let message = match &file {
        ConfigFile::Missing(path) => Some(format!(
            "A script of this site starts Eleventy with the config {path}, which Posto can't find. \
             {DEFAULTS}"
        )),
        ConfigFile::None if given.config.is_none() => {
            let is_there = |path: &&str| {
                let path = format!("{root}/{path}");
                io.path_exists(&path, Some(PathKind::File)) == Ok(true)
            };
            let unread = TYPESCRIPT_CONFIGS.into_iter().find(is_there);
            unread.map(|path| {
                format!(
                    "Eleventy doesn't read {path} by itself, and no script of this site names it. \
                     Add --config={path} to the script that starts Eleventy. {DEFAULTS}"
                )
            })
        }
        ConfigFile::None => None,
        ConfigFile::Found(path) => {
            let config = JsConfig::read(root, Some(path), io);
            match config.problem() {
                Some(ConfigProblem::Syntax) => Some(format!(
                    "{path} has a syntax error, so Posto may not know all that it sets."
                )),
                Some(ConfigProblem::Unknown) => Some(format!(
                    "Posto can't tell what {path} sets without running it, as something else \
                     makes its settings. It goes by Eleventy's defaults."
                )),
                None => unknown_folders(&given, &config).map(|folders| {
                    format!(
                        "Posto can't tell the site's {folders} from {path} without running it, so \
                         it goes by Eleventy's defaults for those."
                    )
                }),
            }
        }
    };
    let diagnostic = |message| Diagnostic {
        feature: "config".into(),
        collection: None,
        code: "eleventy-config".into(),
        message,
    };
    message.map(diagnostic).into_iter().collect()
}

/// The folders that the config sets to what only running it would tell.
fn unknown_folders(given: &Given, config: &JsConfig) -> Option<String> {
    let folders = [
        ("input", "setInputDirectory", given.input.is_some()),
        ("output", "setOutputDirectory", given.output.is_some()),
        ("includes", "setIncludesDirectory", false),
        ("layouts", "setLayoutsDirectory", false),
        ("data", "setDataDirectory", false),
    ];
    let unknown = folders.into_iter().filter(|(name, method, is_given)| {
        let set = config.has(&["dir", name]) || config.calls_of(method).next().is_some();
        let known = config.text(&["dir", name]).is_some() || config.given(method).is_some();
        // `false` is for a site without such a folder.
        let is_off = *config.get(&["dir", name]) == JsValue::Bool(false);
        set && !known && !is_off && !is_given
    });
    let names: Vec<_> = unknown.map(|(name, ..)| name).collect();
    match names.as_slice() {
        [] => None,
        [name] => Some(format!("{name} folder")),
        [names @ .., last] => Some(format!("{} and {last} folders", names.join(", "))),
    }
}
