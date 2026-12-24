//! Paths as Posto writes them: with `/` on every platform, so one inside a
//! site is the site's root, a `/` and the rest. Windows takes `/` as well.

use std::io;
use std::path::{Path, PathBuf};

pub trait PathExt {
    /// The path as text, with `/` between its parts.
    fn to_text(&self) -> String;

    /// The real path, with links resolved and the drive's own spelling.
    fn canonical(&self) -> io::Result<PathBuf>;
}

impl PathExt for Path {
    fn to_text(&self) -> String {
        let text = self.to_string_lossy();
        match cfg!(windows) {
            true => text.replace('\\', "/"),
            false => text.into_owned(),
        }
    }

    fn canonical(&self) -> io::Result<PathBuf> {
        let path = std::fs::canonicalize(self)?;
        Ok(match path.to_str().filter(|_| cfg!(windows)) {
            Some(text) => plain(text).into(),
            None => path,
        })
    }
}

/// Windows resolves paths to its `\\?\` form, which allows no `/` and isn't
/// equal to the same path without it.
fn plain(text: &str) -> String {
    match (text.strip_prefix(r"\\?\UNC\"), text.strip_prefix(r"\\?\")) {
        (Some(share), _) => format!(r"\\{share}"),
        (None, Some(path)) => path.to_string(),
        (None, None) => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolved_windows_paths_lose_their_prefix() {
        assert_eq!(plain(r"\\?\C:\site"), r"C:\site");
        assert_eq!(plain(r"\\?\UNC\server\share\site"), r"\\server\share\site");
        assert_eq!(plain(r"C:\site"), r"C:\site");
    }

    #[test]
    fn text_joins_with_slashes() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("a/b")).unwrap();
        let root = dir.path().canonical().unwrap();
        let inner = root.join("a").join("b").canonical().unwrap();
        assert_eq!(inner.to_text(), format!("{}/a/b", root.to_text()));
    }
}
