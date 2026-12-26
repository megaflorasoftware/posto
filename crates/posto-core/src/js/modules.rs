//! Finding the file behind an import: relative paths, left-off extensions,
//! index files and the aliases in `tsconfig.json` or `jsconfig.json`, and
//! following an export to the file that declares it. Packages aren't looked up.

use super::ast::{Arena, ExportName, ExportSource, Module};
use super::value::JsValue;
use crate::types::{PathKind, ProjectIo};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Extensions an import may leave off, in the order they're tried.
const EXTENSIONS: [&str; 8] = ["ts", "tsx", "d.ts", "mts", "js", "jsx", "mjs", "cjs"];
/// How many re-exports, or configs extending each other, are followed.
const MAX_DEPTH: usize = 16;

/// Resolves `.` and `..` in `path` against the directory `dir`.
pub fn join_path(dir: &str, path: &str) -> String {
    let mut segments: Vec<&str> = match path.starts_with('/') {
        true => vec![""],
        false => dir.split('/').collect(),
    };
    for part in path.split('/') {
        match part {
            "." | "" => {}
            ".." => {
                segments.pop();
            }
            _ => segments.push(part),
        }
    }
    segments.join("/")
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

fn is_relative(spec: &str) -> bool {
    matches!(spec, "." | "..") || spec.starts_with("./") || spec.starts_with("../")
}

/// The import settings of a `tsconfig.json`, with absolute paths.
#[derive(Clone, Default)]
struct Aliases {
    base_url: Option<String>,
    /// Pattern and targets, each with at most one `*`.
    paths: Vec<(String, Vec<String>)>,
}

/// An export, followed through re-exports to the file that has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Located {
    pub path: String,
    /// The name that file exports it as.
    pub export: ExportName,
    /// The name it's declared with there. `None` for a default export without
    /// one, and for a component file, whose default export is itself.
    pub local: Option<String>,
}

/// Some of what packages export, in Posto's words: their names and the source of
/// a module each. All else that they export is only known by name.
pub type Packages = &'static [(&'static str, &'static str)];

/// What the path of such a package's module starts with.
const PACKAGE: &str = "package:";

pub(super) fn is_package(path: &str) -> bool {
    path.starts_with(PACKAGE)
}

/// The modules of a project, each read and parsed once.
pub struct Modules<'a> {
    arena: &'a Arena,
    io: &'a dyn ProjectIo,
    packages: Packages,
    files: RefCell<HashMap<String, Option<Module<'a>>>>,
    aliases: RefCell<HashMap<String, Rc<Aliases>>>,
}

impl<'a> Modules<'a> {
    pub fn new(arena: &'a Arena, io: &'a dyn ProjectIo) -> Self {
        Self::with_packages(arena, io, &[])
    }

    /// Those of a project where the source of these packages is known. Of any
    /// other package, only its name is.
    pub fn with_packages(arena: &'a Arena, io: &'a dyn ProjectIo, packages: Packages) -> Self {
        Modules {
            arena,
            io,
            packages,
            files: RefCell::default(),
            aliases: RefCell::default(),
        }
    }

    pub fn arena(&self) -> &'a Arena {
        self.arena
    }

    fn package(&self, path: &str) -> Option<&'static str> {
        let name = path.strip_prefix(PACKAGE)?;
        let mut packages = self.packages.iter();
        packages
            .find(|(known, _)| *known == name)
            .map(|(_, source)| *source)
    }

    /// A script file, or the frontmatter of an `.astro` component. `None` when
    /// it can't be read or isn't either.
    pub fn module(&self, path: &str) -> Option<Module<'a>> {
        if let Some(module) = self.files.borrow().get(path) {
            return *module;
        }
        if let Some(source) = self.package(path) {
            let module = Some(Module::parse(self.arena, "package.ts", source));
            self.files.borrow_mut().insert(path.to_string(), module);
            return module;
        }
        let extension = path.rsplit_once('.').map_or("", |(_, extension)| extension);
        let is_astro = extension == "astro";
        let is_script = matches!(
            extension,
            "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs"
        );
        let module = (is_astro || is_script)
            .then(|| self.io.read_text_file_optional(path).ok().flatten())
            .flatten()
            .map(|source| {
                let script = match is_astro {
                    true => crate::mdx::astro_script(&source).unwrap_or_default(),
                    false => &source,
                };
                Module::parse(self.arena, path, script)
            });
        self.files.borrow_mut().insert(path.to_string(), module);
        module
    }

    fn is_file(&self, path: &str) -> bool {
        self.io
            .path_exists(path, Some(PathKind::File))
            .unwrap_or(false)
    }

    /// The file at `path`, or the one an import of it stands for.
    fn file_at(&self, path: &str) -> Option<String> {
        if self.is_file(path) {
            return Some(path.to_string());
        }
        // TypeScript sources are imported by the name they compile to.
        for (compiled, sources) in [
            (".js", &["ts", "tsx"][..]),
            (".jsx", &["tsx"]),
            (".mjs", &["mts"]),
        ] {
            let Some(stem) = path.strip_suffix(compiled) else {
                continue;
            };
            let source = sources.iter().map(|source| format!("{stem}.{source}"));
            if let Some(found) = source.into_iter().find(|path| self.is_file(path)) {
                return Some(found);
            }
        }
        let with = |path: &str| {
            EXTENSIONS
                .iter()
                .map(|extension| format!("{path}.{extension}"))
                .find(|path| self.is_file(path))
        };
        with(path).or_else(|| with(&format!("{path}/index")))
    }

    /// The file `spec` names when imported from `from`.
    pub fn resolve(&self, from: &str, spec: &str) -> Option<String> {
        // Bundler queries: `./icon.svg?raw`.
        let spec = spec.split('?').next().unwrap_or(spec);
        let package = format!("{PACKAGE}{spec}");
        if self.package(&package).is_some() {
            return Some(package);
        }
        let dir = parent(from);
        if is_relative(spec) {
            return self.file_at(&join_path(dir, spec));
        }
        let aliases = self.aliases_for(dir);
        let matched = aliases
            .paths
            .iter()
            .filter_map(|(pattern, targets)| {
                let (prefix, suffix) = match pattern.split_once('*') {
                    Some(parts) => parts,
                    None => return (pattern == spec).then_some((usize::MAX, "", targets)),
                };
                let rest = spec.strip_prefix(prefix)?.strip_suffix(suffix)?;
                Some((prefix.len(), rest, targets))
            })
            // TypeScript prefers an exact name, then the longest prefix.
            .max_by_key(|(prefix, ..)| *prefix);
        if let Some((_, rest, targets)) = matched {
            let mut targets = targets.iter().map(|target| target.replacen('*', rest, 1));
            return targets.find_map(|target| self.file_at(&target));
        }
        let base = aliases.base_url.as_deref()?;
        self.file_at(&join_path(base, spec))
    }

    /// The nearest `tsconfig.json` or `jsconfig.json` above a directory.
    fn aliases_for(&self, dir: &str) -> Rc<Aliases> {
        if let Some(aliases) = self.aliases.borrow().get(dir) {
            return aliases.clone();
        }
        let config = ["tsconfig.json", "jsconfig.json"]
            .iter()
            .map(|name| format!("{dir}/{name}"))
            .find(|path| self.is_file(path));
        let aliases = match config {
            Some(config) => Rc::new(self.read_aliases(&config, 0)),
            None if dir.contains('/') => self.aliases_for(parent(dir)),
            None => Rc::default(),
        };
        self.aliases
            .borrow_mut()
            .insert(dir.to_string(), aliases.clone());
        aliases
    }

    fn read_aliases(&self, path: &str, depth: usize) -> Aliases {
        let mut aliases = Aliases::default();
        let source = self.io.read_text_file_optional(path).ok().flatten();
        // The file has comments and trailing commas, which JavaScript allows.
        let config = source.and_then(|source| super::ast::parse_literal(&source));
        let Some(config) = config.filter(|_| depth < MAX_DEPTH) else {
            return aliases;
        };
        let dir = parent(path);
        let text = |value: &JsValue| match value {
            JsValue::String(text) => Some(text.replace("${configDir}", ".")),
            _ => None,
        };
        let extended = match config.get("extends") {
            JsValue::Array(paths) => paths.iter().filter_map(text).collect(),
            path => Vec::from_iter(text(path)),
        };
        for spec in extended {
            // A package's base config has no aliases for this site.
            if !is_relative(&spec) && !spec.starts_with('/') {
                continue;
            }
            let path = join_path(dir, &spec);
            let path = match self.is_file(&path) {
                true => path,
                false => format!("{path}.json"),
            };
            let base = self.read_aliases(&path, depth + 1);
            aliases.base_url = base.base_url.or(aliases.base_url);
            if !base.paths.is_empty() {
                aliases.paths = base.paths;
            }
        }
        let options = config.get("compilerOptions");
        if let Some(base) = text(options.get("baseUrl")) {
            aliases.base_url = Some(join_path(dir, &base));
        }
        if let JsValue::Object(paths) = options.get("paths") {
            let base = aliases.base_url.as_deref().unwrap_or(dir);
            aliases.paths = paths
                .iter()
                .filter_map(|(pattern, targets)| match targets {
                    JsValue::Array(targets) => Some((pattern, targets)),
                    _ => None,
                })
                .map(|(pattern, targets)| {
                    let targets = targets.iter().filter_map(text);
                    let targets = targets.map(|target| join_path(base, &target));
                    (pattern.clone(), targets.collect())
                })
                .collect();
        }
        aliases
    }

    /// Finds what `spec`, imported from `from`, exports under a name.
    pub fn import(&self, from: &str, spec: &str, export: &ExportName) -> Option<Located> {
        self.export(&self.resolve(from, spec)?, export)
    }

    /// Finds an export of the file at `path`.
    pub fn export(&self, path: &str, export: &ExportName) -> Option<Located> {
        self.export_at(path, export, 0)
    }

    /// What a JSON file that a module imports has in it.
    pub fn data(&self, path: &str) -> Option<JsValue> {
        path.ends_with(".json").then_some(())?;
        let source = self.io.read_text_file_optional(path).ok().flatten()?;
        let data = crate::jsext::parse_json(&source).ok()?;
        Some(JsValue::from_json(&data))
    }

    /// The package that an export comes from, and its name there, when it's
    /// passed on from one: `export { z } from 'zod'`.
    pub fn external_export(&self, path: &str, export: &ExportName) -> Option<(String, ExportName)> {
        self.external_at(path, export, 0)
    }

    fn external_at(
        &self,
        path: &str,
        export: &ExportName,
        depth: usize,
    ) -> Option<(String, ExportName)> {
        if depth > MAX_DEPTH {
            return None;
        }
        let module = self.module(path)?;
        let found = module.exports().into_iter().find(|e| e.name == *export)?;
        let (spec, name) = match found.source {
            ExportSource::From { spec, export } => (spec, export),
            ExportSource::Expression => return None,
            ExportSource::Local(local) => {
                let mut imports = module.imports().into_iter();
                let import = imports.find(|import| import.local == local)?;
                (import.spec, import.export)
            }
        };
        match self.resolve(path, &spec) {
            Some(path) => self.external_at(&path, &name, depth + 1),
            None => Some((spec, name)),
        }
    }

    fn export_at(&self, path: &str, export: &ExportName, depth: usize) -> Option<Located> {
        if depth > MAX_DEPTH || *export == ExportName::Namespace {
            return None;
        }
        let located = |local| {
            Some(Located {
                path: path.to_string(),
                export: export.clone(),
                local,
            })
        };
        let is_component = [".astro", ".vue", ".svelte"]
            .iter()
            .any(|extension| path.ends_with(extension));
        if is_component && *export == ExportName::Default {
            return located(None);
        }
        let module = self.module(path)?;
        let follow = |spec: &str, export: &ExportName| {
            self.export_at(&self.resolve(path, spec)?, export, depth + 1)
        };
        let found = module.exports().into_iter().find(|e| e.name == *export);
        match found.map(|found| found.source) {
            Some(ExportSource::From { spec, export }) => follow(&spec, &export),
            Some(ExportSource::Expression) => located(None),
            Some(ExportSource::Local(local)) => {
                match module.imports().into_iter().find(|i| i.local == local) {
                    Some(import) => follow(&import.spec, &import.export),
                    None => located(Some(local)),
                }
            }
            None if *export == ExportName::Default => None,
            None => module
                .star_exports()
                .into_iter()
                .find_map(|spec| follow(spec, export)),
        }
    }
}
