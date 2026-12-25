//! Folders that hold no source, whatever the framework. What one framework's
//! build writes, which may be another's source (`public/`), comes from
//! [`ProjectAdapter::output_paths`].

use crate::project::adapter::{IgnoreRule, ProjectAdapter};
use crate::types::ProjectIo;

/// Installed packages and build output, at any depth. Left out when listing
/// files, watching, and looking for projects.
pub const SKIPPED_FOLDERS: [&str; 7] = [
    "node_modules",
    "_vendor",
    "_site",
    "dist",
    "build",
    "out",
    "target",
];

/// Also not watched. These change by themselves.
const UNWATCHED: [&str; 5] = [".git", ".DS_Store", ".vercel", ".netlify", "cache"];

pub fn is_skipped_folder(name: &str) -> bool {
    SKIPPED_FOLDERS.contains(&name)
}

/// Whether `path` is `folder` or something in it.
fn is_within(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// What not to watch in the site at `root`: the adapter's own rules, and
/// what the framework's build writes.
pub fn watch_ignores(
    adapter: &dyn ProjectAdapter,
    root: &str,
    io: &dyn ProjectIo,
) -> Vec<IgnoreRule> {
    let output = adapter.output_paths(root, io).into_iter();
    let mut rules = adapter.watch_ignores();
    rules.extend(output.map(|path| IgnoreRule {
        path,
        except: Vec::new(),
    }));
    rules
}

/// Whether a change to `path`, relative to the site, is of no interest.
pub fn is_unwatched(path: &str, rules: &[IgnoreRule]) -> bool {
    let ruled_out = rules.iter().any(|rule| {
        is_within(path, &rule.path) && !rule.except.iter().any(|except| is_within(path, except))
    });
    ruled_out
        || path
            .split('/')
            .any(|name| UNWATCHED.contains(&name) || is_skipped_folder(name))
}
