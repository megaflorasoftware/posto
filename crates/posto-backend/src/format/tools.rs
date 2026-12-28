//! The formatters Posto can run, and how to tell which ones a site uses.
//!
//! They come from the site's packages, from its configuration files, or from
//! `.pre-commit-config.yaml`, which sites without Node.js often have instead.

use super::{prettier, trust};
use crate::devserver::own_process_group;
use crate::env::setup_path;
use crate::paths::PathExt as _;
use crate::Backend;
use posto_core::document::{DocumentFormat, EditableDoc};
use posto_core::patterns::{finds, is_listed, without_comments};
use posto_core::project::package_json::PackageJson;
use posto_core::yaml::parse_value;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Formatter {
    Prettier,
    Oxfmt,
    VitePlus,
    Biome,
    Dprint,
    Deno,
    Mdformat,
    Rumdl,
    Taplo,
    /// Only its rules for layout.
    Eslint,
}

const PRETTIER_CONFIGS: &[&str] = &[
    ".prettierrc",
    ".prettierrc.json",
    ".prettierrc.json5",
    ".prettierrc.yaml",
    ".prettierrc.yml",
    ".prettierrc.toml",
    ".prettierrc.js",
    ".prettierrc.cjs",
    ".prettierrc.mjs",
    ".prettierrc.ts",
    ".prettierrc.cts",
    ".prettierrc.mts",
    "prettier.config.js",
    "prettier.config.cjs",
    "prettier.config.mjs",
    "prettier.config.ts",
    "prettier.config.cts",
    "prettier.config.mts",
];

impl Formatter {
    /// The first counts of those that a site uses as much.
    pub const ALL: [Self; 10] = [
        Self::Prettier,
        Self::Oxfmt,
        Self::VitePlus,
        Self::Biome,
        Self::Dprint,
        Self::Deno,
        Self::Mdformat,
        Self::Rumdl,
        Self::Taplo,
        Self::Eslint,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Prettier => "Prettier",
            Self::Oxfmt => "Oxfmt",
            Self::VitePlus => "Vite+",
            Self::Biome => "Biome",
            Self::Dprint => "dprint",
            Self::Deno => "Deno",
            Self::Mdformat => "mdformat",
            Self::Rumdl => "rumdl",
            Self::Taplo => "Taplo",
            Self::Eslint => "ESLint",
        }
    }

    fn program_name(self) -> &'static str {
        match self {
            Self::Prettier => "prettier",
            Self::Oxfmt => "oxfmt",
            Self::VitePlus => "vp",
            Self::Biome => "biome",
            Self::Dprint => "dprint",
            Self::Deno => "deno",
            Self::Mdformat => "mdformat",
            Self::Rumdl => "rumdl",
            Self::Taplo => "taplo",
            Self::Eslint => "eslint",
        }
    }

    /// The npm packages that a site has it for.
    fn packages(self) -> &'static [&'static str] {
        match self {
            Self::Prettier => &["prettier"],
            Self::Oxfmt => &["oxfmt"],
            Self::VitePlus => &["vite-plus"],
            Self::Biome => &["@biomejs/biome"],
            Self::Dprint => &["dprint"],
            Self::Rumdl => &["rumdl"],
            Self::Taplo => &["@taplo/cli"],
            // Most sites only look for mistakes with it. These format, too.
            Self::Eslint => &["eslint-plugin-format", "@antfu/eslint-config"],
            // Having Deno says nothing of formatting.
            Self::Deno | Self::Mdformat => &[],
        }
    }

    /// Files that only this one reads.
    fn configs(self) -> &'static [&'static str] {
        match self {
            Self::Prettier => PRETTIER_CONFIGS,
            Self::Oxfmt => &[".oxfmtrc.json", ".oxfmtrc.jsonc", "oxfmt.config.ts"],
            Self::Biome => &["biome.json", "biome.jsonc", ".biome.json", ".biome.jsonc"],
            Self::Dprint => &[
                "dprint.json",
                "dprint.jsonc",
                ".dprint.json",
                ".dprint.jsonc",
            ],
            Self::Mdformat => &[".mdformat.toml"],
            Self::Rumdl => &[".rumdl.toml", "rumdl.toml", ".config/rumdl.toml"],
            Self::Taplo => &[".taplo.toml", "taplo.toml"],
            // Vite's configuration has it, and Deno's and ESLint's are for more.
            Self::VitePlus | Self::Deno | Self::Eslint => &[],
        }
    }

    /// Its hooks for pre-commit that format.
    fn hooks(self) -> &'static [&'static str] {
        match self {
            Self::Prettier => &["prettier"],
            Self::Oxfmt => &["oxfmt"],
            Self::Biome => &["biome-format", "biome-check"],
            Self::Dprint => &["dprint", "dprint-fmt"],
            Self::Deno => &["deno-fmt"],
            Self::Mdformat => &["mdformat"],
            Self::Rumdl => &["rumdl-fmt"],
            Self::Taplo => &["taplo-format"],
            Self::VitePlus | Self::Eslint => &[],
        }
    }

    /// Whether it can format files like the one at `path`.
    pub(super) fn takes(self, path: &str) -> bool {
        let name = path.rsplit('/').next().unwrap_or(path);
        let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
        let is = |all: &[&str]| all.iter().any(|one| extension.eq_ignore_ascii_case(one));
        match self {
            Self::Prettier => !is(&["toml"]),
            Self::Biome => !is(&["mdx", "toml"]),
            Self::Deno => is(&["md", "json", "jsonc", "yaml", "yml"]),
            Self::Mdformat => is(&["md", "markdown"]),
            Self::Rumdl => is(&["md", "markdown", "mdx"]),
            Self::Taplo => is(&["toml"]),
            Self::Oxfmt | Self::VitePlus | Self::Dprint | Self::Eslint => true,
        }
    }

    /// What makes it format its input as the file at `path`, with these options.
    pub(super) fn arguments(self, path: &str, options: &[String]) -> Vec<String> {
        let extension = path.rsplit('.').next().unwrap_or("md").to_ascii_lowercase();
        let kind = format!("--ext={extension}");
        let command: &[&str] = match self {
            Self::Biome => &["format"],
            Self::VitePlus | Self::Dprint | Self::Deno | Self::Rumdl | Self::Taplo => &["fmt"],
            Self::Prettier | Self::Oxfmt | Self::Mdformat | Self::Eslint => &[],
        };
        let input = match self {
            Self::Prettier | Self::Oxfmt | Self::VitePlus => vec!["--stdin-filepath", path],
            Self::Biome => vec!["--stdin-file-path", path],
            Self::Dprint => vec!["--stdin", path],
            Self::Deno => vec![&kind, "-"],
            Self::Mdformat => vec!["-"],
            Self::Rumdl => vec!["--silent", "--stdin-filename", path, "-"],
            Self::Taplo => vec!["--stdin-filepath", path, "-"],
            Self::Eslint => vec![
                "--stdin",
                "--stdin-filename",
                path,
                "--fix-dry-run",
                "--fix-type",
                "layout",
                "--format",
                "json",
            ],
        };
        let options = options.iter().map(String::as_str);
        let all = command.iter().copied().chain(options).chain(input);
        all.map(str::to_string).collect()
    }

    fn is_configured_in(self, folder: &Folder) -> bool {
        let configs = self.configs();
        configs.iter().any(|name| folder.path.join(name).is_file())
            || folder.hook(self).is_some()
            || match self {
                Self::Prettier => folder.prettier_key.is_some(),
                Self::Deno => folder.formats_with_deno(),
                Self::Mdformat => folder.python.contains("[tool.mdformat"),
                Self::Rumdl => folder.python.contains("[tool.rumdl"),
                _ => false,
            }
    }

    fn is_dependency_of(self, folder: &Folder) -> bool {
        folder.package.as_ref().is_some_and(|package| {
            let mut packages = self.packages().iter();
            packages.any(|name| package.depends_on(name))
        })
    }

    fn is_used_in(self, folder: &Folder) -> bool {
        self.is_configured_in(folder) || self.is_dependency_of(folder)
    }

    /// Whether a script of the folder's package runs it, as in
    /// `prettier . --write`.
    fn is_run_by(self, folder: &Folder) -> bool {
        // That's mostly for finding mistakes.
        if self == Self::Eslint {
            return false;
        }
        let is_program = |word: &str| word == self.program_name();
        folder.package.as_ref().is_some_and(|package| {
            let mut scripts = package.scripts();
            scripts.any(|script| script.split_whitespace().any(is_program))
        })
    }
}

/// A formatter in `.pre-commit-config.yaml`.
#[derive(Clone, Debug)]
struct Hook {
    id: String,
    /// The version of the hook, which for some is that of the formatter.
    revision: String,
    /// Python packages to install with it.
    packages: Vec<String>,
    /// Options for the formatter.
    options: Vec<String>,
    /// Regular expressions for its files, and for those it leaves out.
    files: Vec<String>,
    exclude: Vec<String>,
}

impl Hook {
    fn takes(&self, path: &str) -> bool {
        self.files.iter().all(|pattern| finds(pattern, path))
            && !self.exclude.iter().any(|pattern| finds(pattern, path))
    }

    /// What to install for it: packages by name and version, and nothing else, as
    /// others can come from anywhere. `None` if it has others.
    fn requirements(&self, name: &str) -> Option<Vec<String>> {
        let is_version = |text: &str| {
            text.starts_with(|ch: char| ch.is_ascii_digit())
                && text.contains('.')
                && text
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '.')
        };
        let is_plain = |text: &String| {
            text.starts_with(|ch: char| ch.is_ascii_alphanumeric())
                && text
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || "._-[],=<>!~ ".contains(ch))
        };
        let is_known = is_version(&self.revision) && self.packages.iter().all(is_plain);
        is_known.then(|| {
            let own = format!("{name}=={}", self.revision);
            std::iter::once(own).chain(self.packages.clone()).collect()
        })
    }
}

fn texts(value: &Value) -> Vec<String> {
    let texts = value.as_array().into_iter().flatten();
    texts
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// The arguments of a hook that are about how things look. How a formatter is run is up to
/// Posto, and any file that's named would be formatted too, unseen.
fn options(arguments: Vec<String>) -> Vec<String> {
    const RUNNING: [&str; 16] = [
        "--write",
        "--check",
        "--list-different",
        "--fix",
        "--diff",
        "--staged",
        "--changed",
        "--since",
        "--force",
        "--force-exclude",
        "--watch",
        "--output",
        "--stdin",
        "--stdin-filepath",
        "--cache",
        "--unsafe",
    ];
    /// What's after these is for them.
    const TAKING: [&str; 26] = [
        "--arrow-parens",
        "--config",
        "--config-path",
        "--disable",
        "--enable",
        "--end-of-line",
        "--exclude",
        "--extend-disable",
        "--extend-enable",
        "--extensions",
        "--fixable",
        "--ignore-path",
        "--indent-style",
        "--indent-width",
        "--line-ending",
        "--line-length",
        "--line-width",
        "--option",
        "--parser",
        "--plugin",
        "--print-width",
        "--prose-wrap",
        "--quote-props",
        "--tab-width",
        "--trailing-comma",
        "--wrap",
    ];
    let mut options = Vec::new();
    let mut takes = false;
    for argument in arguments {
        let is_taken = std::mem::take(&mut takes) && !argument.starts_with('-');
        let name = argument.split('=').next().unwrap_or_default();
        let is_option = name.len() > 2 && name.starts_with("--") && !RUNNING.contains(&name);
        takes = is_option && TAKING.contains(&argument.as_str());
        if is_taken || is_option {
            options.push(argument);
        }
    }
    options
}

fn hooks(source: &str) -> Vec<Hook> {
    let config = parse_value(source).unwrap_or_default();
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    let patterns = |key: &str, hook: &Value| {
        let patterns = [&config[key], &hook[key]].into_iter();
        let patterns = patterns.filter_map(Value::as_str);
        patterns.map(str::to_string).collect()
    };
    let mut hooks = Vec::new();
    for repository in list(&config["repos"]) {
        let revision = text(&repository["rev"]);
        for hook in list(&repository["hooks"]) {
            let arguments = list(&hook["args"]).into_iter();
            // `80` is a number.
            let arguments = arguments.map(|argument| match argument {
                Value::String(argument) => argument,
                other => other.to_string(),
            });
            let arguments = arguments.collect();
            hooks.push(Hook {
                id: text(&hook["id"]),
                revision: revision.trim_start_matches('v').to_string(),
                packages: texts(&hook["additional_dependencies"]),
                options: options(arguments),
                files: patterns("files", &hook),
                exclude: patterns("exclude", &hook),
            });
        }
    }
    hooks
}

/// A folder that can say something about how the site is formatted.
struct Folder {
    path: PathBuf,
    package: Option<PackageJson>,
    /// Prettier's options in its `package.json`, or the name of a package with them.
    prettier_key: Option<Value>,
    /// Its Deno configuration.
    deno: Value,
    /// Its `pyproject.toml`.
    python: String,
    hooks: Vec<Hook>,
}

impl Folder {
    fn read(path: &Path) -> Self {
        let read = |name: &str| trust::read(&path.join(name)).unwrap_or_default();
        let source = read("package.json");
        let options = serde_json::from_str::<Value>(&source).unwrap_or_default();
        let deno = ["deno.json", "deno.jsonc"].map(read).concat();
        Self {
            path: path.to_path_buf(),
            package: PackageJson::parse(&source).ok(),
            prettier_key: options.get("prettier").cloned(),
            deno: parse_value(&without_comments(&deno)).unwrap_or_default(),
            python: read("pyproject.toml"),
            hooks: hooks(&read(".pre-commit-config.yaml")),
        }
    }

    /// It has options for formatting, or a task that does it.
    fn formats_with_deno(&self) -> bool {
        let mut tasks = self.deno["tasks"].as_object().into_iter().flatten();
        self.deno.get("fmt").is_some()
            || tasks.any(|(_, task)| task.to_string().contains("deno fmt"))
    }

    fn hook(&self, formatter: Formatter) -> Option<&Hook> {
        let mut hooks = self.hooks.iter();
        hooks.find(|hook| formatter.hooks().contains(&hook.id.as_str()))
    }
}

/// The site's folder and those around it in its repository.
fn folders(root: &str) -> Vec<Folder> {
    let mut folders = Vec::new();
    for path in Path::new(root).ancestors() {
        folders.push(Folder::read(path));
        if path.join(".git").exists() {
            return folders;
        }
    }
    // It isn't in a repository, so what's around it has nothing to do with it.
    folders.truncate(1);
    folders
}

/// The formatters a site is set up for. The first that takes a file is the one for
/// it, as some sites have Biome for scripts and Prettier for the rest. Those of the
/// closest folder come first.
pub fn configured(root: &str) -> Vec<Formatter> {
    let mut all = Vec::new();
    for folder in &folders(root) {
        let is_new = |formatter: &Formatter| !all.contains(formatter);
        let mut used: Vec<_> = Formatter::ALL
            .into_iter()
            .filter(|formatter| is_new(formatter) && formatter.is_used_in(folder))
            .collect();
        used.sort_by_key(|formatter| {
            (
                *formatter == Formatter::Eslint,
                !formatter.is_run_by(folder),
                !formatter.is_configured_in(folder),
            )
        });
        all.extend(used);
    }
    all
}

/// What a site can be formatted with: what it has, and Prettier, which Posto can get.
pub fn usable(root: &str) -> Vec<Formatter> {
    let used = configured(root);
    let is_usable =
        |formatter: &Formatter| *formatter == Formatter::Prettier || used.contains(formatter);
    Formatter::ALL.into_iter().filter(is_usable).collect()
}

/// A formatter as a site has it.
pub(super) struct Setup {
    pub formatter: Formatter,
    /// Where it's configured, which is where people run it. Ignore files are only
    /// read from there.
    pub folder: PathBuf,
    /// The site's packages include it, once they're installed.
    pub is_dependency: bool,
    /// The site has installed packages, which only happens when someone wants that.
    pub has_packages: bool,
    /// It has packages to install.
    pub can_install: bool,
    /// Why its packages aren't used, though they're there.
    pub why_not: Option<&'static str>,
    /// The folders its program can be installed in.
    installs: Vec<PathBuf>,
    /// The folder that all of the site's configuration is in.
    top: PathBuf,
    /// Its hook, and the folder that's in.
    hook: Option<(PathBuf, Hook)>,
    /// Globs of files to format and of those to leave out, which not every formatter
    /// looks at when it isn't given the file itself.
    include: Vec<String>,
    exclude: Vec<String>,
    /// Its configuration, if that says which files it can format.
    config: String,
}

/// A program and its first arguments.
pub(super) type Program = (PathBuf, Vec<OsString>);

impl Setup {
    pub fn find(root: &str, formatter: Formatter) -> Self {
        let folders = folders(root);
        let first = |is: &dyn Fn(&Folder) -> bool| folders.iter().find(|folder| is(folder));
        let used = first(&|folder| formatter.is_configured_in(folder))
            .or_else(|| first(&|folder| formatter.is_dependency_of(folder)));
        let python = if cfg!(windows) { "Scripts" } else { "bin" };
        let programs = [
            ("node_modules", ".bin"),
            (".venv", python),
            ("venv", python),
        ];
        let installed = |folder: &Folder| {
            let path = folder.path.clone();
            let programs = programs.into_iter();
            let programs = programs.filter(|(name, _)| trust::is_installed(&folder.path, name));
            let programs = programs.map(|(name, programs)| path.join(name).join(programs));
            programs.collect::<Vec<_>>()
        };
        let top = folders
            .last()
            .map_or(Path::new(root), |folder| &folder.path);
        let mut setup = Self {
            formatter,
            is_dependency: first(&|folder| formatter.is_dependency_of(folder)).is_some(),
            folder: used.map_or_else(|| PathBuf::from(root), |folder| folder.path.clone()),
            has_packages: first(&|folder| trust::is_installed(&folder.path, "node_modules"))
                .is_some(),
            top: top.canonical().unwrap_or_else(|_| top.to_path_buf()),
            hook: folders.iter().find_map(|folder| {
                let hook = folder.hook(formatter)?.clone();
                Some((folder.path.clone(), hook))
            }),
            why_not: folders.iter().find_map(|folder| {
                let has = |name: &str| folder.path.join(name).exists();
                let is_there = has("node_modules");
                match is_there && !trust::is_installed(&folder.path, "node_modules") {
                    true => Some("its packages could have come with the repository"),
                    false => (!is_there && has(".pnp.cjs"))
                        .then_some("Posto can't use packages that Yarn keeps with Plug'n'Play"),
                }
            }),
            can_install: first(&|folder| {
                let package = folder.package.as_ref();
                package.is_some_and(|package| package.dependencies().next().is_some())
            })
            .is_some(),
            installs: folders.iter().flat_map(installed).collect(),
            include: Vec::new(),
            exclude: Vec::new(),
            config: String::new(),
        };
        if let Some(folder) = used {
            setup.read_config(folder);
        }
        setup
    }

    fn read_config(&mut self, folder: &Folder) {
        let configs = self.formatter.configs().iter();
        let file = configs
            .map(|name| folder.path.join(name))
            .find(|file| file.is_file());
        let read = |file: &PathBuf| trust::read(file).unwrap_or_default();
        let config = file.as_ref().map(read).unwrap_or_default();
        match self.formatter {
            Formatter::Dprint => self.config = config,
            Formatter::Deno => {
                let deno = &folder.deno;
                self.include = texts(&deno["fmt"]["include"]);
                self.exclude = texts(&deno["fmt"]["exclude"]);
                self.exclude.extend(texts(&deno["exclude"]));
            }
            Formatter::Mdformat => {
                let toml = |text: &str| EditableDoc::parse(text, DocumentFormat::Toml).to_value();
                self.exclude = texts(&toml(&config)["exclude"]);
                let python = toml(&folder.python);
                self.exclude
                    .extend(texts(&python["tool"]["mdformat"]["exclude"]));
            }
            _ => {}
        }
    }

    /// Whether the site formats the file at `path` with it.
    pub fn takes(&self, path: &str) -> bool {
        let relative = |folder: &Path| {
            let path = Path::new(path).strip_prefix(folder).ok();
            path.map(|path| path.to_text())
        };
        let own = relative(&self.folder).unwrap_or_else(|| path.to_string());
        let hook = self.hook.as_ref();
        self.formatter.takes(path)
            && self.has_plugin_for(path)
            && (self.include.is_empty() || is_listed(&self.include, &own))
            && !is_listed(&self.exclude, &own)
            && hook
                .is_none_or(|(folder, hook)| relative(folder).is_none_or(|path| hook.takes(&path)))
    }

    /// dprint only formats what it has a plugin for, and gives back all else as it is.
    fn has_plugin_for(&self, path: &str) -> bool {
        let extension = path.rsplit('.').next().unwrap_or_default();
        let extension = extension.to_ascii_lowercase();
        let kind = match extension.as_str() {
            "md" | "markdown" => "markdown",
            "json" | "jsonc" => "json",
            "yaml" | "yml" => "yaml",
            other => other,
        };
        let has = |word: &str| self.config.contains(word);
        self.formatter != Formatter::Dprint
            // These can be for anything.
            || ["prettier", "exec", "extends"].into_iter().any(has)
            || has(kind)
    }

    /// A path in its folder without the links that lead to the folder.
    pub fn real_path(&self, path: &str) -> String {
        let folder = self.folder.canonical();
        match (path.strip_prefix(&self.folder.to_text()), folder) {
            (Some(rest), Ok(folder)) => format!("{}{rest}", folder.to_text()),
            _ => path.to_string(),
        }
    }

    /// What to give it to format the file at `path`. `None` if that could run something
    /// of the site before its packages are installed.
    pub fn arguments(&self, path: &str) -> Option<Vec<String>> {
        let path = &self.real_path(path);
        let hook = self.hook.as_ref();
        let mut options = hook.map_or(Vec::new(), |(_, hook)| hook.options.clone());
        if !self.has_packages {
            let configs = self.formatter.configs();
            let are_data = |is_code| trust::are_data(path, &self.top, configs, is_code);
            let is_harmless = match self.formatter {
                Formatter::Prettier => {
                    let own = trust::prettier_arguments(path, &self.top, configs)?;
                    options.splice(0..0, own);
                    true
                }
                Formatter::Biome => are_data(trust::has_plugins),
                Formatter::Dprint => are_data(trust::has_programs),
                Formatter::Rumdl => {
                    let configs = [configs, &[trust::PYPROJECT]].concat();
                    trust::are_data(path, &self.top, &configs, trust::has_tools)
                }
                // They have nothing to run.
                Formatter::Deno | Formatter::Mdformat | Formatter::Taplo => true,
                // Their options can name scripts in many ways.
                Formatter::Oxfmt | Formatter::VitePlus | Formatter::Eslint => false,
            };
            let mut given = hook.iter().flat_map(|(_, hook)| &hook.options);
            if !is_harmless || !given.all(|option| trust::is_plain_option(option)) {
                return None;
            }
        }
        Some(self.formatter.arguments(path, &options))
    }

    /// The program to run. The site's own, one that's installed for everything, or
    /// else one that can be had without the site: Posto's Prettier, and what `uv` has
    /// for pre-commit's Python hooks.
    pub fn program(&self, backend: &Backend) -> Option<Program> {
        let path = setup_path(backend);
        let everywhere = |name: &str| {
            let found = std::env::split_paths(&path).find_map(|folder| program_in(&folder, name));
            found.filter(|program| self.has_packages || trust::is_program_itself(program, name))
        };
        let name = self.formatter.program_name();
        let mut installs = self.installs.iter();
        if let Some(program) = installs.find_map(|folder| program_in(folder, name)) {
            return Some((program, Vec::new()));
        }
        // It's to be the version that the site asks for.
        if self.is_dependency {
            return None;
        }
        if let Some(program) = everywhere(name) {
            return Some((program, Vec::new()));
        }
        if self.formatter == Formatter::Prettier {
            let script = prettier::installed(backend)?;
            return Some((self.node(backend)?, vec![script.into()]));
        }
        // Only what's there already. Getting it takes someone's permission.
        self.with_uv(backend, &["--offline"])
    }

    /// Node.js, which can be a program that chooses a version by the site's folder. Before
    /// its packages are installed, it's the one for everything.
    pub fn node(&self, backend: &Backend) -> Option<PathBuf> {
        let path = setup_path(backend);
        let found = std::env::split_paths(&path).find_map(|folder| program_in(&folder, "node"))?;
        match self.has_packages {
            true => Some(found),
            false => itself(backend, &found, &path),
        }
    }

    /// The Python packages it's made of, if that's how to get it.
    pub fn requirements(&self) -> Option<Vec<String>> {
        let is_python = matches!(self.formatter, Formatter::Mdformat | Formatter::Rumdl);
        let (_, hook) = self.hook.as_ref().filter(|_| is_python)?;
        hook.requirements(self.formatter.program_name())
    }

    /// The same as `uv` runs it.
    pub fn with_uv(&self, backend: &Backend, options: &[&str]) -> Option<Program> {
        let mut requirements = self.requirements()?.into_iter();
        let path = setup_path(backend);
        let uv = std::env::split_paths(&path).find_map(|folder| program_in(&folder, "uv"));
        let uv = uv.filter(|uv| self.has_packages || trust::is_program_itself(uv, "uv"))?;
        let mut arguments: Vec<OsString> = ["tool", "run"].map(OsString::from).to_vec();
        arguments.extend(options.iter().map(OsString::from));
        arguments.extend(["--from".into(), requirements.next()?.into()]);
        for package in requirements {
            arguments.extend(["--with".into(), package.into()]);
        }
        arguments.push(self.formatter.program_name().into());
        Some((uv, arguments))
    }
}

/// The Node.js that `node` runs in Posto's own folder.
fn itself(backend: &Backend, node: &Path, path: &str) -> Option<PathBuf> {
    /// One that can't be had isn't asked for again right away.
    const AGAIN: Duration = Duration::from_secs(60);
    type Known = BTreeMap<PathBuf, (Option<PathBuf>, Instant)>;
    static KNOWN: Mutex<Known> = Mutex::new(BTreeMap::new());
    let all = || KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    let known = all().get(node).cloned();
    if let Some((node, _)) = known.filter(|(node, at)| node.is_some() || at.elapsed() < AGAIN) {
        return node;
    }
    let real = where_it_is(backend, node, path);
    all().insert(node.to_path_buf(), (real.clone(), Instant::now()));
    real
}

fn where_it_is(backend: &Backend, node: &Path, path: &str) -> Option<PathBuf> {
    const LONGEST: Duration = Duration::from_secs(5);
    let folder = backend.dirs().data_dir().ok()?;
    std::fs::create_dir_all(&folder).ok()?;
    let mut command = Command::new(node);
    command
        .args(["-p", "process.execPath"])
        .current_dir(folder)
        .env("PATH", path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    own_process_group(&mut command);
    let mut child = command.spawn().ok()?;
    let end = Instant::now() + LONGEST;
    let status = loop {
        match child.try_wait().ok()? {
            Some(status) => break status,
            None if Instant::now() > end => {
                super::kill(&mut child);
                return None;
            }
            None => std::thread::sleep(Duration::from_millis(5)),
        }
    };
    // It's one line, which fits in the pipe.
    let mut output = String::new();
    child.stdout.take()?.read_to_string(&mut output).ok()?;
    let real = PathBuf::from(output.trim());
    (status.success() && real.is_file()).then_some(real)
}

fn program_in(folder: &Path, name: &str) -> Option<PathBuf> {
    let endings: &[&str] = if cfg!(windows) {
        &[".exe", ".cmd"]
    } else {
        &[""]
    };
    endings
        .iter()
        .map(|ending| folder.join(format!("{name}{ending}")))
        .find(|program| program.is_file())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::AppDirs;
    use std::os::unix::fs::PermissionsExt as _;

    /// A program that chooses Node.js by the folder it's run in, as those of mise do.
    #[test]
    fn node_is_the_one_for_everything() {
        let dir = tempfile::tempdir().unwrap();
        let backend = Backend::new(AppDirs::in_root(&dir.path().join("app")));
        let add = |name: &str, script: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
            let mode = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(&path, mode).unwrap();
            path
        };
        let path = std::env::var("PATH").unwrap();
        let real = add("real", "");
        let node = add("node", &format!("echo '{}'", real.display()));
        for _ in 0..2 {
            assert_eq!(itself(&backend, &node, &path), Some(real.clone()));
        }
        assert_eq!(itself(&backend, &add("fails", "exit 1"), &path), None);
        let hangs = add("hangs", "sleep 60");
        let start = Instant::now();
        for _ in 0..2 {
            assert_eq!(itself(&backend, &hangs, &path), None);
        }
        assert!(start.elapsed() < Duration::from_secs(8), "it's asked once");
    }
}
