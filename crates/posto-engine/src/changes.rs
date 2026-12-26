//! What to read again after files of a site changed.

use posto_backend::fs::names_in;
use posto_core::posto::config::POSTO_DIR;
use posto_core::posto::places::MISSING_PLACE;
use posto_core::project::adapter::{invalidation_scopes_for_paths, InvalidationScope};
use posto_core::project::folders::is_within;
use posto_core::project::Project;
use posto_core::schema::matching::is_content_file;
use posto_core::SiteConfig;
use std::path::Path;

/// The parts of a site that `paths` affect: by the framework's rules, and by
/// Posto's own. Blocks.
pub fn affected_by<S: AsRef<str>>(
    root: &str,
    project: &Project,
    config: &SiteConfig,
    paths: &[S],
) -> Vec<InvalidationScope> {
    let mut scopes = invalidation_scopes_for_paths(project, root, paths, Some(config));
    let preferences = format!("{root}/{POSTO_DIR}/");
    let mut paths = paths.iter().map(AsRef::as_ref);
    let derives = |path: &str| {
        path.starts_with(&preferences)
            || (has_guesses(config) && changes_folders(path))
            || changes_a_place(config, root, path)
    };
    if !scopes.contains(&InvalidationScope::DerivedConfig) && paths.any(derives) {
        scopes.push(InvalidationScope::DerivedConfig);
    }
    scopes
}

/// Whether collections follow from the site's folders, and change with those.
fn has_guesses(config: &SiteConfig) -> bool {
    let mut content = config.content.iter();
    content.any(|collection| collection.guessed == Some(true))
}

/// Whether what `.posto/` says of a place can be right now where it wasn't, or
/// the other way around. A data file also says how its entries are told apart.
fn changes_a_place(config: &SiteConfig, root: &str, path: &str) -> bool {
    let exists = Path::new(path).exists();
    let mut diagnostics = config.diagnostics.iter().flatten();
    if exists && diagnostics.any(|diagnostic| diagnostic.code == MISSING_PLACE) {
        return true;
    }
    let Some(path) = path
        .strip_prefix(root)
        .and_then(|path| path.strip_prefix('/'))
    else {
        return false;
    };
    // The folders that `.posto/` says the site itself has.
    let folders = config.layout.static_folders.iter().map(|known| &known.path);
    let languages = config.languages.iter();
    let mut folders = folders.chain(languages.filter_map(|language| language.folder.as_ref()));
    if !exists && folders.any(|folder| !folder.is_empty() && is_within(folder, path)) {
        return true;
    }
    config.content.iter().any(|collection| {
        let in_document = collection.data_file.is_some() && collection.path == path;
        in_document || (!exists && is_within(&collection.path, path))
    })
}

/// Whether there can be a folder with content now that wasn't there, or one
/// less: the first file in one, or the last.
fn changes_folders(path: &str) -> bool {
    let file = Path::new(path);
    if file.is_dir() {
        return true;
    }
    // A folder that's gone looks like a file without a type.
    let is_folder = file.extension().is_none();
    if !file.exists() {
        return is_folder || is_content_file(path);
    }
    let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
    let content = names_in(folder).into_iter();
    is_content_file(path) && content.filter(|name| is_content_file(name)).count() == 1
}
