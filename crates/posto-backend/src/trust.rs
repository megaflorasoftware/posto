//! Which sites may run something on this computer.
//!
//! A site says itself what starts its preview, formats its files and lists its pages, so
//! opening someone else's could run anything. Nothing does before the user trusts it: what
//! starts a program for a site asks [`is_trusted`] or [`require`] first. Reading and editing
//! a site, and Posto's own handling of its files, take no trust.

use crate::paths::PathExt as _;
use crate::{settings, Backend};
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{PoisonError, RwLock};

/// The trusted folders that were asked about, for what doesn't know the settings.
static KNOWN: RwLock<BTreeSet<String>> = RwLock::new(BTreeSet::new());

/// Whether the user trusts the site at `root`: its folder, or one that has it, up to its
/// repository. Another repository in a trusted folder is someone else's.
pub fn is_trusted(backend: &Backend, root: &str) -> bool {
    let trusted = settings::get_trusted_roots(backend);
    let trusted: BTreeSet<String> = trusted.iter().map(|root| resolved(root)).collect();
    let is_trusted = is_in(&trusted, root);
    if is_trusted {
        let mut known = KNOWN.write().unwrap_or_else(PoisonError::into_inner);
        known.extend(trusted);
    }
    is_trusted
}

/// The same for what has no settings at hand, once [`is_trusted`] was asked.
#[cfg(feature = "desktop")]
pub(crate) fn is_known(root: &Path) -> bool {
    let known = KNOWN.read().unwrap_or_else(PoisonError::into_inner);
    is_in(&known, &root.to_text())
}

/// Fails if the user doesn't trust the site at `root`.
pub fn require(backend: &Backend, root: &str) -> Result<(), String> {
    match is_trusted(backend, root) {
        true => Ok(()),
        false => Err("This site isn't trusted".to_string()),
    }
}

/// Trusts the site at `root`, and the rest of the repository if that was opened for it. A
/// folder of projects can get others, which nobody was asked about.
pub fn trust(backend: &Backend, opened: &str, root: &str) -> Result<(), String> {
    let opened = Some(opened).filter(|opened| is_repository(opened));
    settings::add_trusted_roots(backend, opened.into_iter().chain([root]).map(resolved))
}

pub(crate) fn is_repository(folder: &str) -> bool {
    Path::new(folder).join(".git").exists()
}

fn resolved(root: &str) -> String {
    let path = Path::new(root).canonical();
    path.map_or_else(|_| root.to_string(), |path| path.to_text())
}

fn is_in(trusted: &BTreeSet<String>, root: &str) -> bool {
    let root = resolved(root);
    for folder in Path::new(&root).ancestors() {
        if trusted.contains(&folder.to_text()) {
            return true;
        }
        if folder.join(".git").symlink_metadata().is_ok() {
            return false;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AppDirs;

    #[test]
    fn trust_is_for_one_repository() {
        let dir = tempfile::tempdir().unwrap();
        let backend = Backend::new(AppDirs::in_root(&dir.path().join("app")));
        let folder = |path: &str| {
            let path = dir.path().join(path);
            std::fs::create_dir_all(&path).unwrap();
            path.to_text()
        };
        for repository in ["sites/a", "sites/b", "sites/a/vendor/c"] {
            folder(&format!("{repository}/.git"));
        }
        let (a, docs) = (folder("sites/a"), folder("sites/a/apps/docs"));
        let blog = folder("sites/a/apps/blog");
        assert!(!is_trusted(&backend, &a));
        assert!(require(&backend, &a).is_err());

        trust(&backend, &a, &docs).unwrap();
        for root in [&a, &docs, &blog] {
            assert!(is_trusted(&backend, root), "{root}");
        }
        for root in ["sites", "sites/b", "sites/a/vendor/c", "sites/ab"] {
            assert!(!is_trusted(&backend, &folder(root)), "{root}");
        }
        // Only a project of it was opened.
        let b = folder("sites/b/one");
        trust(&backend, &b, &b).unwrap();
        assert!(is_trusted(&backend, &folder("sites/b/one/more")));
        assert!(!is_trusted(&backend, &folder("sites/b/two")));
        // A folder of projects, of which one was chosen.
        let (sites, plain) = (folder("sites"), folder("sites/plain"));
        trust(&backend, &sites, &plain).unwrap();
        assert!(is_trusted(&backend, &plain));
        for other in ["sites/other", "sites/a/vendor/c", "sites/b"] {
            assert!(!is_trusted(&backend, &folder(other)), "{other}");
        }
    }

    #[test]
    fn sites_from_before_there_was_trust_have_it() {
        let dir = tempfile::tempdir().unwrap();
        let backend = Backend::new(AppDirs::in_root(&dir.path().join("app")));
        let folder = |name: &str| {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.join("site")).unwrap();
            path.to_text()
        };
        let (old, new) = (folder("old"), folder("new"));
        std::fs::create_dir(dir.path().join("old/.git")).unwrap();
        // A folder of projects, and a site from before its place in there was kept.
        let (projects, plain) = (folder("projects"), folder("plain"));
        let site = format!("{projects}/site");
        let settings = dir.path().join("app/config/settings.json");
        std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
        let saved = serde_json::json!({
            "recent_roots": [old, projects, plain],
            "last_root": projects,
            "work_dirs": { projects.clone(): site },
        });
        std::fs::write(settings, saved.to_string()).unwrap();

        assert!(is_trusted(&backend, &format!("{old}/site")));
        assert!(is_trusted(&backend, &site) && is_trusted(&backend, &plain));
        assert!(!is_trusted(&backend, &projects));
        assert!(!is_trusted(&backend, &folder("projects/other")));
        // Opening another doesn't make it one of those.
        settings::set_last_root(&backend, new.clone(), Some(format!("{new}/site")));
        assert!(is_trusted(&backend, &old));
        assert!(!is_trusted(&backend, &new));
        assert!(!is_trusted(&backend, &format!("{new}/site")));
        trust(&backend, &new, &format!("{new}/site")).unwrap();
        assert!(is_trusted(&backend, &old) && is_trusted(&backend, &format!("{new}/site")));
        assert!(!is_trusted(&backend, &new));
    }

    #[test]
    fn a_first_site_isnt_trusted_for_being_opened() {
        let dir = tempfile::tempdir().unwrap();
        let backend = Backend::new(AppDirs::in_root(&dir.path().join("app")));
        let root = dir.path().to_text();
        settings::set_last_root(&backend, root.clone(), None);
        assert!(!is_trusted(&backend, &root));
    }
}
