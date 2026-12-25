//! Folders that hold no source, whatever the framework. What one framework's
//! build writes, which may be another's source (`public/`), comes from
//! [`ProjectAdapter::output_paths`].

use crate::project::adapter::{IgnoreRule, ProjectAdapter};
use crate::types::ProjectIo;

/// Installed packages. Left out at any depth when listing files, watching, and
/// looking for projects.
const PACKAGES: &str = "node_modules";

/// Where tools put what they build or fetch, by the usual names. That's only
/// so in a project's own folder: deeper down, `build` may well be a page's.
const BUILT: [&str; 6] = ["_vendor", "_site", "dist", "build", "out", "target"];

/// Not watched, at any depth. These change by themselves.
const UNWATCHED: [&str; 4] = [".git", ".DS_Store", ".vercel", ".netlify"];

pub fn is_package_folder(name: &str) -> bool {
    name == PACKAGES
}

/// Whether a folder with this name in a project's own folder is what the
/// project was built into.
pub fn is_build_folder(name: &str) -> bool {
    BUILT.contains(&name)
}

/// Whether a file or folder, relative to the site, is in one with packages or
/// build output.
pub fn is_skipped(path: &str) -> bool {
    path.split('/').any(is_package_folder) || path.split('/').next().is_some_and(is_build_folder)
}

/// Whether `path` is `folder` or something in it.
pub fn is_within(path: &str, folder: &str) -> bool {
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

/// Written at the top of a site that's deployed from this machine.
const DEPLOYED: [&str; 2] = [".vercel", ".netlify"];

/// What the tools of the site at `root` write into it, which isn't published
/// unless the site commits it.
pub fn unpublished(
    adapter: &dyn ProjectAdapter,
    root: &str,
    io: &dyn ProjectIo,
) -> Vec<IgnoreRule> {
    let mut rules = watch_ignores(adapter, root, io);
    for folder in [PACKAGES].into_iter().chain(BUILT).chain(DEPLOYED) {
        if !rules.iter().any(|rule| rule.path == folder) {
            rules.push(IgnoreRule {
                path: folder.into(),
                except: Vec::new(),
            });
        }
    }
    rules
}

/// Whether a change to `path`, relative to the site, is of no interest.
pub fn is_unwatched(path: &str, rules: &[IgnoreRule]) -> bool {
    let ruled_out = rules.iter().any(|rule| {
        is_within(path, &rule.path) && !rule.except.iter().any(|except| is_within(path, except))
    });
    ruled_out
        || is_skipped(path)
        || is_within(path, "cache")
        || path.split('/').any(|name| UNWATCHED.contains(&name))
}
