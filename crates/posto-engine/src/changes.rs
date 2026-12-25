//! What to read again after files of a site changed.

use posto_backend::fs::names_in;
use posto_core::posto::config::POSTO_DIR;
use posto_core::project::adapter::{
    invalidation_scopes_for_paths, InvalidationScope, ProjectAdapter,
};
use posto_core::schema::matching::is_content_file;
use posto_core::SiteConfig;
use std::path::Path;

/// The parts of a site that `paths` affect: by the framework's rules, and by
/// Posto's own. Blocks.
pub fn affected_by<S: AsRef<str>>(
    root: &str,
    adapter: &dyn ProjectAdapter,
    config: &SiteConfig,
    paths: &[S],
) -> Vec<InvalidationScope> {
    let mut scopes = invalidation_scopes_for_paths(adapter, root, paths, Some(config));
    let preferences = format!("{root}/{POSTO_DIR}/");
    let mut paths = paths.iter().map(AsRef::as_ref);
    let derives = |path: &str| {
        path.starts_with(&preferences) || (has_guesses(config) && changes_folders(path))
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
