//! The formatters Posto can run, and how to tell which one a site uses.

use super::prettier;
use crate::env::setup_path;
use crate::Backend;
use posto_core::project::package_json::PackageJson;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Formatter {
    Prettier,
    Oxfmt,
    VitePlus,
    Biome,
    Dprint,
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
    pub const ALL: [Self; 5] = [
        Self::Prettier,
        Self::Oxfmt,
        Self::VitePlus,
        Self::Biome,
        Self::Dprint,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Prettier => "Prettier",
            Self::Oxfmt => "Oxfmt",
            Self::VitePlus => "Vite+",
            Self::Biome => "Biome",
            Self::Dprint => "dprint",
        }
    }

    fn program_name(self) -> &'static str {
        match self {
            Self::Prettier => "prettier",
            Self::Oxfmt => "oxfmt",
            Self::VitePlus => "vp",
            Self::Biome => "biome",
            Self::Dprint => "dprint",
        }
    }

    fn package(self) -> &'static str {
        match self {
            Self::Prettier => "prettier",
            Self::Oxfmt => "oxfmt",
            Self::VitePlus => "vite-plus",
            Self::Biome => "@biomejs/biome",
            Self::Dprint => "dprint",
        }
    }

    /// Files that only this one reads.
    fn configs(self) -> &'static [&'static str] {
        match self {
            Self::Prettier => PRETTIER_CONFIGS,
            Self::Oxfmt => &[".oxfmtrc.json", ".oxfmtrc.jsonc", "oxfmt.config.ts"],
            // It's in Vite's configuration, which many sites have without it.
            Self::VitePlus => &[],
            Self::Biome => &["biome.json", "biome.jsonc", ".biome.json", ".biome.jsonc"],
            Self::Dprint => &[
                "dprint.json",
                "dprint.jsonc",
                ".dprint.json",
                ".dprint.jsonc",
            ],
        }
    }

    /// What makes it format its input as the file at `path`.
    pub(super) fn arguments(self, path: &str) -> Vec<String> {
        let arguments = match self {
            Self::Prettier | Self::Oxfmt => vec!["--stdin-filepath", path],
            Self::VitePlus => vec!["fmt", "--stdin-filepath", path],
            Self::Biome => vec!["format", "--stdin-file-path", path],
            Self::Dprint => vec!["fmt", "--stdin", path],
        };
        arguments.into_iter().map(str::to_string).collect()
    }

    fn is_configured_in(self, folder: &Folder) -> bool {
        self.configs()
            .iter()
            .any(|name| folder.path.join(name).is_file())
            || self == Self::Prettier && folder.has_prettier_key
    }

    fn is_dependency_of(self, folder: &Folder) -> bool {
        let package = folder.package.as_ref();
        package.is_some_and(|package| package.depends_on(self.package()))
    }

    /// Whether a script of the folder's package runs it, as in
    /// `prettier . --write`.
    fn is_run_by(self, folder: &Folder) -> bool {
        let is_program = |word: &str| word == self.program_name();
        let package = folder.package.as_ref();
        package.is_some_and(|package| {
            package
                .scripts()
                .any(|script| script.split_whitespace().any(is_program))
        })
    }
}

/// A folder that can say something about how the site is formatted.
struct Folder {
    path: PathBuf,
    package: Option<PackageJson>,
    /// Its `package.json` has Prettier's options.
    has_prettier_key: bool,
}

impl Folder {
    fn read(path: &Path) -> Self {
        let source = std::fs::read_to_string(path.join("package.json")).unwrap_or_default();
        let value = serde_json::from_str::<serde_json::Value>(&source);
        Self {
            path: path.to_path_buf(),
            package: PackageJson::parse(&source).ok(),
            has_prettier_key: value.is_ok_and(|package| package.get("prettier").is_some()),
        }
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

/// The formatter a site is set up for. The closest folder that has one counts.
pub fn configured(root: &str) -> Option<Formatter> {
    folders(root).iter().find_map(|folder| {
        let has = |formatter: &Formatter| {
            formatter.is_configured_in(folder) || formatter.is_dependency_of(folder)
        };
        // Some have more than one, such as Biome for scripts beside Prettier. The
        // first counts of those that are as likely.
        Formatter::ALL
            .into_iter()
            .filter(has)
            .min_by_key(|formatter| {
                !formatter.is_run_by(folder) as u8 * 2 + !formatter.is_configured_in(folder) as u8
            })
    })
}

/// What a site can be formatted with: what it has, and Prettier, which Posto can get.
pub fn usable(root: &str) -> Vec<Formatter> {
    let folders = folders(root);
    let is_usable = |formatter: &Formatter| {
        *formatter == Formatter::Prettier
            || folders.iter().any(|folder| {
                formatter.is_configured_in(folder) || formatter.is_dependency_of(folder)
            })
    };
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
}

impl Setup {
    pub fn find(root: &str, formatter: Formatter) -> Self {
        let folders = folders(root);
        let configured = folders
            .iter()
            .find(|folder| formatter.is_configured_in(folder))
            .or_else(|| {
                folders
                    .iter()
                    .find(|folder| formatter.is_dependency_of(folder))
            });
        Self {
            formatter,
            is_dependency: folders
                .iter()
                .any(|folder| formatter.is_dependency_of(folder)),
            folder: configured.map_or_else(|| PathBuf::from(root), |folder| folder.path.clone()),
            installs: folders
                .iter()
                .map(|folder| folder.path.join("node_modules/.bin"))
                .collect(),
        }
    }

    /// The program to run, and its first arguments. The site's own, one that's
    /// installed for everything, or Posto's Prettier if the site has none.
    pub fn program(&self, backend: &Backend) -> Option<(PathBuf, Vec<PathBuf>)> {
        let path = setup_path(backend);
        let everywhere = std::env::split_paths(&path);
        let mut folders = self.installs.iter().cloned().chain(everywhere);
        let name = self.formatter.program_name();
        if let Some(program) = folders.find_map(|folder| program_in(&folder, name)) {
            return Some((program, Vec::new()));
        }
        let script = prettier::installed(backend)
            .filter(|_| self.formatter == Formatter::Prettier && !self.is_dependency)?;
        let node = std::env::split_paths(&path).find_map(|folder| program_in(&folder, "node"))?;
        Some((node, vec![script]))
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
