//! Tells which framework a folder is a site of, and which content libraries it
//! has, by the markers that each names.

pub use crate::project::registry::{ProjectType, PROJECT_TYPES};

use crate::posto::config::{parse_posto_index, POSTO_DIR, POSTO_INDEX_PATH};
use crate::project::content_source::ContentSource;
use crate::project::dev_server::arguments_of;
use crate::project::package_json::PackageJson;
use crate::project::registry::{project_adapter, CONTENT_LIBRARIES};
use crate::project::workspace::ProjectInventory;
use crate::project::Project;
use crate::types::{PathKind, ProjectIo};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectInfo {
    #[serde(rename = "type")]
    pub kind: ProjectType,
    /// Where its content comes from, by name: the framework, if it has a notion
    /// of content, and any content libraries.
    #[serde(default)]
    pub sources: Vec<String>,
    pub signals: Vec<String>,
    pub has_posto_dir: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<String>,
}

/// What in a folder says that it's a framework's site, or can. A framework's
/// own config file says more than a dependency, and that more than what could
/// be left over or belong to something else.
#[derive(Clone, Copy, Debug)]
pub enum Marker {
    /// A config file that only this framework has.
    Config(&'static str),
    /// A folder that's as good as one.
    ConfigFolder(&'static str),
    /// In the dependencies in `package.json`.
    Package(&'static str),
    /// The same for one that libraries depend on too, such as an app's own
    /// packages. A site also has a script that runs it, by one of these names.
    AppPackage(&'static str, &'static [&'static str]),
    /// A config file that others have by the same name, and whether one is
    /// this framework's.
    SharedConfig(&'static str, fn(&FoundConfig) -> bool),
    /// A folder that it writes, which can be left over.
    Leftover(&'static str),
    /// A folder that says nothing by itself, but that a check of a
    /// [`Marker::SharedConfig`] looks for.
    Nearby(&'static str),
}

/// A config file, and what's around it.
pub struct FoundConfig<'a> {
    pub source: &'a str,
    pub package: Option<&'a PackageJson>,
    has_folder: &'a dyn Fn(&'static str) -> bool,
}

impl FoundConfig<'_> {
    pub fn has_folder(&self, path: &'static str) -> bool {
        (self.has_folder)(path)
    }
}

impl Marker {
    /// Greater for one that says more.
    fn strength(&self) -> u8 {
        match self {
            Self::Config(_) | Self::ConfigFolder(_) => 4,
            Self::Package(_) | Self::AppPackage(..) => 3,
            Self::SharedConfig(..) => 2,
            Self::Leftover(_) => 1,
            Self::Nearby(_) => 0,
        }
    }

    fn path(&self) -> Option<ProjectMarker> {
        let (path, kind) = match self {
            Self::Config(path) | Self::SharedConfig(path, _) => (*path, PathKind::File),
            Self::ConfigFolder(path) | Self::Leftover(path) | Self::Nearby(path) => {
                (*path, PathKind::Directory)
            }
            Self::Package(_) | Self::AppPackage(..) => return None,
        };
        Some(ProjectMarker { path, kind })
    }

    /// What to say of it.
    fn signal(&self) -> String {
        match self {
            Self::Package(name) | Self::AppPackage(name, _) => format!("{name} dependency"),
            Self::Leftover(path) => format!("{path} directory"),
            Self::Config(path)
            | Self::ConfigFolder(path)
            | Self::SharedConfig(path, _)
            | Self::Nearby(path) => path.to_string(),
        }
    }
}

/// A path that detection looks at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProjectMarker {
    pub path: &'static str,
    pub kind: PathKind,
}

const fn file(path: &'static str) -> ProjectMarker {
    ProjectMarker {
        path,
        kind: PathKind::File,
    }
}

const PACKAGE: ProjectMarker = file("package.json");
const POSTO: ProjectMarker = ProjectMarker {
    path: POSTO_DIR,
    kind: PathKind::Directory,
};
const POSTO_INDEX: ProjectMarker = file(POSTO_INDEX_PATH);

/// Files at the top of a repository that say it has several packages.
pub const WORKSPACE_MANIFESTS: [&str; 3] = ["pnpm-workspace.yaml", "lerna.json", "turbo.json"];

fn adapter_markers() -> impl Iterator<Item = (ProjectType, Marker)> {
    PROJECT_TYPES.iter().flat_map(|kind| {
        let markers = project_adapter(*kind).markers().into_iter();
        markers.map(|marker| (*kind, marker))
    })
}

fn library_markers(
    libraries: &[&'static dyn ContentSource],
) -> impl Iterator<Item = (&'static str, Marker)> {
    let markers = libraries.iter().map(|library| {
        let markers = library.markers().into_iter();
        markers.map(|marker| (library.name(), marker))
    });
    markers.collect::<Vec<_>>().into_iter().flatten()
}

/// Every path that detection looks at. Finding projects in a folder, watching
/// it and the rules for what a change affects all use this list.
pub fn project_markers() -> Vec<ProjectMarker> {
    let own = [PACKAGE, POSTO, POSTO_INDEX].into_iter();
    let mut markers: Vec<_> = own.chain(WORKSPACE_MANIFESTS.map(file)).collect();
    let frameworks = adapter_markers().map(|(_, marker)| marker);
    let libraries = library_markers(CONTENT_LIBRARIES).map(|(_, marker)| marker);
    for marker in frameworks
        .chain(libraries)
        .filter_map(|marker| marker.path())
    {
        if !markers.contains(&marker) {
            markers.push(marker);
        }
    }
    markers
}

/// The files that a project of any kind has in its own folder.
pub fn project_files() -> impl Iterator<Item = &'static str> {
    let markers = project_markers().into_iter();
    let files = markers.filter(|marker| marker.kind == PathKind::File);
    files
        .map(|marker| marker.path)
        .chain([".git", "Cargo.toml"])
}

/// What there is in `dir` that says what kind of project it is.
pub fn project_inventory(
    dir: &str,
    io: &dyn ProjectIo,
    is_there: impl Fn(ProjectMarker) -> Result<bool, String>,
) -> Result<ProjectInventory, String> {
    inventory_with(CONTENT_LIBRARIES, dir, io, is_there)
}

fn inventory_with(
    libraries: &[&'static dyn ContentSource],
    dir: &str,
    io: &dyn ProjectIo,
    is_there: impl Fn(ProjectMarker) -> Result<bool, String>,
) -> Result<ProjectInventory, String> {
    let dir = dir.strip_suffix('/').unwrap_or(dir);
    let read = |marker: ProjectMarker| match is_there(marker)? {
        true => io.read_text_file_optional(&format!("{dir}/{}", marker.path)),
        false => Ok(None),
    };
    let package = read(PACKAGE)?;
    let has_package = package.is_some();
    let package = package.and_then(|source| PackageJson::parse(&source).ok());
    let mut has_workspaces = package.as_ref().is_some_and(PackageJson::has_workspaces);
    for manifest in WORKSPACE_MANIFESTS {
        has_workspaces |= is_there(file(manifest))?;
    }
    let has_folder = |path| {
        let kind = PathKind::Directory;
        is_there(ProjectMarker { path, kind }) == Ok(true)
    };
    let is_found = |marker: Marker| -> Result<bool, String> {
        Ok(match (marker, marker.path()) {
            (Marker::Nearby(_), _) => false,
            (Marker::Package(name), _) => {
                let package = package.as_ref();
                package.is_some_and(|package| package.depends_on(name))
            }
            (Marker::AppPackage(name, programs), _) => package.as_ref().is_some_and(|package| {
                let is_run = |script: &str| arguments_of(script, programs).is_some();
                package.depends_on(name) && package.scripts().any(is_run)
            }),
            (Marker::SharedConfig(_, is_own), Some(path)) => read(path)?.is_some_and(|source| {
                is_own(&FoundConfig {
                    source: &source,
                    package: package.as_ref(),
                    has_folder: &has_folder,
                })
            }),
            (_, Some(path)) => is_there(path)?,
            (_, None) => false,
        })
    };
    let mut signals = Vec::new();
    for (kind, marker) in adapter_markers() {
        if is_found(marker)? {
            // A site of a framework has markers of those it's built on too.
            let strength = (project_adapter(kind).precedence(), marker.strength());
            signals.push((strength, kind, marker.signal()));
        }
    }
    let mut sources: Vec<String> = Vec::new();
    for (name, marker) in library_markers(libraries) {
        if !sources.iter().any(|known| known == name) && is_found(marker)? {
            sources.push(name.to_string());
        }
    }
    signals.sort_by_key(|(strength, ..)| std::cmp::Reverse(*strength));
    // Several of one strength say the same.
    signals.dedup_by_key(|(strength, kind, _)| (*strength, *kind));
    Ok(ProjectInventory {
        dir: dir.to_string(),
        signals: signals
            .into_iter()
            .map(|(_, kind, signal)| (kind, signal))
            .collect(),
        sources,
        has_package,
        has_workspaces,
        has_posto: is_there(POSTO)?,
        posto_index: read(POSTO_INDEX)?,
    })
}

/// Classifies one selected working directory.
pub fn detect_project(root: &str, io: &dyn ProjectIo) -> Result<ProjectInfo, String> {
    let dir = root.strip_suffix('/').unwrap_or(root);
    let inventory = project_inventory(root, io, |marker| {
        io.path_exists(&format!("{dir}/{}", marker.path), Some(marker.kind))
    })?;
    Ok(classify(&inventory))
}

/// The kind of project that a folder is: what `.posto/` says, or else what the
/// strongest signal does. Content libraries are those that are there, whatever
/// the framework.
pub fn classify(inventory: &ProjectInventory) -> ProjectInfo {
    let info = |kind: ProjectType, signals: Vec<String>| ProjectInfo {
        kind,
        sources: Project::from(kind)
            .source_names()
            .map(str::to_string)
            .chain(inventory.sources.iter().cloned())
            .collect(),
        signals,
        has_posto_dir: inventory.has_posto || inventory.posto_index.is_some(),
        diagnostic: None,
    };
    let index = inventory.posto_index.as_deref().map(parse_posto_index);
    if let Some(name) = index.and_then(|index| index.project) {
        let known = ProjectType::parse(&name);
        let kind = known.unwrap_or(ProjectType::Generic);
        return ProjectInfo {
            diagnostic: known.is_none().then(|| {
                format!(
                    "Posto doesn't know the project type \"{name}\" from {POSTO_INDEX_PATH}, \
                     so it treats this site as a generic one."
                )
            }),
            ..info(kind, vec!["overridden via .posto".into()])
        };
    }
    let Some((kind, _)) = inventory.signals.first() else {
        return info(ProjectType::Generic, Vec::new());
    };
    let own = inventory.signals.iter().filter(|(other, _)| other == kind);
    info(*kind, own.map(|(_, signal)| signal.clone()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::body_syntax::BodySyntax;
    use crate::project::content_source::BodyFile;
    use std::collections::BTreeMap;

    struct Files(BTreeMap<&'static str, &'static str>);

    impl ProjectIo for Files {
        fn path_exists(&self, path: &str, _: Option<PathKind>) -> Result<bool, String> {
            Ok(self.0.contains_key(path))
        }
        fn read_text_file_optional(&self, path: &str) -> Result<Option<String>, String> {
            Ok(self.0.get(path).map(|text| text.to_string()))
        }
        fn list_dir_files_optional(
            &self,
            _: &str,
            _: &[&str],
        ) -> Result<Option<Vec<crate::DirFile>>, String> {
            Ok(None)
        }
    }

    struct Library;

    impl ContentSource for Library {
        fn name(&self) -> &'static str {
            "library"
        }
        fn markers(&self) -> Vec<Marker> {
            vec![Marker::Config("library.config.ts"), Marker::Package("lib")]
        }
        fn body_syntax(&self, _: &BodyFile) -> BodySyntax {
            BodySyntax::MARKDOWN
        }
    }

    #[test]
    fn libraries_are_found_beside_any_framework() {
        let found = |files: &[(&'static str, &'static str)]| {
            let io = Files(files.iter().copied().collect());
            let is_there = |marker: ProjectMarker| {
                io.path_exists(&format!("/site/{}", marker.path), Some(marker.kind))
            };
            let info = classify(&inventory_with(&[&Library], "/site", &io, is_there).unwrap());
            (info.kind.as_str(), info.sources)
        };
        let config = ("/site/library.config.ts", "");
        let package = (
            "/site/package.json",
            r#"{"scripts": {"dev": "next dev"}, "dependencies": {"lib": "1", "next": "1"}}"#,
        );
        assert_eq!(found(&[config, package]), ("next", vec!["library".into()]));
        assert_eq!(found(&[config]), ("generic", vec!["library".into()]));
        let astro = ("/site/astro.config.mjs", "");
        let both = vec!["astro".to_string(), "library".to_string()];
        assert_eq!(found(&[config, astro]), ("astro", both.clone()));
        // `project` is only about the framework.
        let posto = ("/site/.posto/index.json", r#"{"project": "astro"}"#);
        assert_eq!(found(&[config, package, posto]), ("astro", both));
        assert_eq!(found(&[astro]), ("astro", vec!["astro".into()]));
    }
}
