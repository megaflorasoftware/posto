//! The formatters Posto can run, and how to tell which ones a site uses.
//!
//! They come from the site's packages, from its configuration files, or from
//! `.pre-commit-config.yaml`, which sites without Node.js often have instead.

use super::prettier;
use crate::env::setup_path;
use crate::Backend;
use posto_core::project::package_json::PackageJson;
use posto_core::yaml::parse_value;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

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

    /// What makes it format its input as the file at `path`.
    pub(super) fn arguments(self, path: &str) -> Vec<String> {
        let extension = path.rsplit('.').next().unwrap_or("md").to_ascii_lowercase();
        let kind = format!("--ext={extension}");
        let arguments = match self {
            Self::Prettier | Self::Oxfmt => vec!["--stdin-filepath", path],
            Self::VitePlus => vec!["fmt", "--stdin-filepath", path],
            Self::Biome => vec!["format", "--stdin-file-path", path],
            Self::Dprint => vec!["fmt", "--stdin", path],
            Self::Deno => vec!["fmt", &kind, "-"],
            Self::Mdformat => vec!["-"],
            Self::Rumdl => vec!["fmt", "--silent", "--stdin-filename", path, "-"],
            Self::Taplo => vec!["fmt", "--stdin-filepath", path, "-"],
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
        arguments.into_iter().map(str::to_string).collect()
    }

    fn is_configured_in(self, folder: &Folder) -> bool {
        let configs = self.configs();
        configs.iter().any(|name| folder.path.join(name).is_file())
            || folder.hook(self).is_some()
            || match self {
                Self::Prettier => folder.has_prettier_key,
                Self::Deno => folder.formats_with_deno,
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
}

fn hooks(source: &str) -> Vec<Hook> {
    let config = parse_value(source).unwrap_or_default();
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    let repositories = list(&config["repos"]).into_iter();
    let hooks = repositories.flat_map(|repository| {
        let revision = text(&repository["rev"]);
        let hooks = list(&repository["hooks"]).into_iter();
        hooks.map(move |hook| Hook {
            id: text(&hook["id"]),
            revision: revision.trim_start_matches('v').to_string(),
            packages: list(&hook["additional_dependencies"])
                .iter()
                .map(text)
                .collect(),
        })
    });
    hooks.collect()
}

/// A folder that can say something about how the site is formatted.
struct Folder {
    path: PathBuf,
    package: Option<PackageJson>,
    /// Its `package.json` has Prettier's options.
    has_prettier_key: bool,
    /// Its Deno configuration has options for formatting, or a task that does it.
    formats_with_deno: bool,
    /// Its `pyproject.toml`.
    python: String,
    hooks: Vec<Hook>,
}

impl Folder {
    fn read(path: &Path) -> Self {
        let read = |name: &str| std::fs::read_to_string(path.join(name)).unwrap_or_default();
        let source = read("package.json");
        let options = serde_json::from_str::<Value>(&source).unwrap_or_default();
        // It can have comments.
        let deno = read("deno.json") + &read("deno.jsonc");
        Self {
            path: path.to_path_buf(),
            package: PackageJson::parse(&source).ok(),
            has_prettier_key: options.get("prettier").is_some(),
            formats_with_deno: ["\"fmt\"", "deno fmt"]
                .iter()
                .any(|word| deno.contains(word)),
            python: read("pyproject.toml"),
            hooks: hooks(&read(".pre-commit-config.yaml")),
        }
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
    /// The folders its program can be installed in.
    installs: Vec<PathBuf>,
    hook: Option<Hook>,
}

impl Setup {
    pub fn find(root: &str, formatter: Formatter) -> Self {
        let folders = folders(root);
        let first = |is: &dyn Fn(&Folder) -> bool| folders.iter().find(|folder| is(folder));
        let used = first(&|folder| formatter.is_configured_in(folder))
            .or_else(|| first(&|folder| formatter.is_dependency_of(folder)));
        let programs = match cfg!(windows) {
            true => ["node_modules/.bin", ".venv/Scripts", "venv/Scripts"],
            false => ["node_modules/.bin", ".venv/bin", "venv/bin"],
        };
        Self {
            formatter,
            is_dependency: first(&|folder| formatter.is_dependency_of(folder)).is_some(),
            folder: used.map_or_else(|| PathBuf::from(root), |folder| folder.path.clone()),
            hook: folders
                .iter()
                .find_map(|folder| folder.hook(formatter).cloned()),
            installs: folders
                .iter()
                .flat_map(|folder| programs.map(|programs| folder.path.join(programs)))
                .collect(),
        }
    }

    /// The program to run, and its first arguments. The site's own, one that's
    /// installed for everything, or else one that can be had without the site: Posto's
    /// Prettier, and what `uv` runs for pre-commit's Python hooks.
    pub fn program(&self, backend: &Backend) -> Option<(PathBuf, Vec<OsString>)> {
        let path = setup_path(backend);
        let everywhere =
            |name: &str| std::env::split_paths(&path).find_map(|folder| program_in(&folder, name));
        let name = self.formatter.program_name();
        let mut installs = self.installs.iter();
        let own = installs.find_map(|folder| program_in(folder, name));
        if let Some(program) = own.or_else(|| everywhere(name)) {
            return Some((program, Vec::new()));
        }
        if self.is_dependency {
            return None;
        }
        match self.formatter {
            Formatter::Prettier => {
                let script = prettier::installed(backend)?;
                Some((everywhere("node")?, vec![script.into()]))
            }
            Formatter::Mdformat | Formatter::Rumdl => {
                let hook = self.hook.as_ref()?;
                let mut arguments = vec!["tool".to_string(), "run".to_string()];
                let version = format!("{name}=={}", hook.revision);
                arguments.extend(["--from".to_string(), version]);
                for package in &hook.packages {
                    arguments.extend(["--with".to_string(), package.clone()]);
                }
                arguments.push(name.to_string());
                let arguments = arguments.into_iter().map(OsString::from);
                Some((everywhere("uv")?, arguments.collect()))
            }
            _ => None,
        }
    }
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
