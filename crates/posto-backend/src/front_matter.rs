//! The frontmatter of a site's files, remembered. The sidebar, the site's
//! schemas and its routes all read that of every entry, again after each save.

use posto_core::frontmatter::{entry_can_have_fields, opens_frontmatter, FrontMatter};
use posto_core::project::data_document::data_document_format;
use std::collections::HashMap;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::SystemTime;

/// How many files to remember, which is more than any site is likely to have.
const REMEMBERED: usize = 100_000;

type Version = (SystemTime, u64);
type Known = HashMap<String, (Version, Option<Arc<FrontMatter>>)>;

static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Mutex::default);

fn version(path: &str) -> Option<Version> {
    let metadata = std::fs::metadata(path).ok()?;
    Some((metadata.modified().ok()?, metadata.len()))
}

/// The largest data file to read for its fields. An entry of a collection is
/// far smaller.
const LARGEST_DATA: u64 = 2_000_000;

/// A file's frontmatter, or all of a data file, read again only if the file has
/// changed. `None` when it can't be read or has none. Blocks.
pub fn front_matter(path: &str) -> Option<Arc<FrontMatter>> {
    if !entry_can_have_fields(path) {
        return None;
    }
    // From before reading, so that a write in between is noticed next time.
    let version = version(path)?;
    if data_document_format(path).is_some() && version.1 > LARGEST_DATA {
        return None;
    }
    let known = || KNOWN.lock().unwrap_or_else(|error| error.into_inner());
    if let Some((_, found)) = known().get(path).filter(|(known, _)| *known == version) {
        return found.clone();
    }
    let found = read(Path::new(path)).map(Arc::new);
    let mut known = known();
    if known.len() >= REMEMBERED {
        known.clear();
    }
    known.insert(path.to_string(), (version, found.clone()));
    found
}

/// Reads the frontmatter of many files at once, for [`front_matter`] to know.
/// Blocks.
pub fn prepare(paths: &[String]) {
    // Fewer are done before threads would be.
    const EACH: usize = 100;
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let share = paths.len().div_ceil(threads.min(8)).max(EACH);
    std::thread::scope(|scope| {
        for paths in paths.chunks(share) {
            scope.spawn(move || {
                for path in paths {
                    front_matter(path);
                }
            });
        }
    });
}

/// Of text, only files that start like frontmatter are read whole.
fn read(path: &Path) -> Option<FrontMatter> {
    let name = path.to_string_lossy();
    if data_document_format(&name).is_some() {
        let source = std::fs::read_to_string(path).ok()?;
        return FrontMatter::read_entry(&name, &source);
    }
    let mut file = std::fs::File::open(path).ok()?;
    let mut opening = Vec::new();
    file.by_ref().take(256).read_to_end(&mut opening).ok()?;
    if !opens_frontmatter(&String::from_utf8_lossy(&opening)) {
        return None;
    }
    let mut source = String::new();
    file.seek(SeekFrom::Start(0)).ok()?;
    file.read_to_string(&mut source).ok()?;
    FrontMatter::read(&source)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::PathExt as _;
    use serde_json::json;

    #[test]
    fn a_changed_file_is_read_again() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.md");
        let path = file.to_text();
        assert_eq!(front_matter(&path), None);
        std::fs::write(&file, "---\ntitle: One\n---\n").unwrap();
        let first = front_matter(&path).unwrap();
        assert_eq!(first.values.get("title"), Some(&json!("One")));
        assert!(Arc::ptr_eq(&first, &front_matter(&path).unwrap()));
        std::fs::write(&file, "---\ntitle: Other\n---\n").unwrap();
        let next = front_matter(&path).unwrap();
        assert_eq!(next.scalars, [("title".into(), "Other".into())]);
        std::fs::write(&file, "None any more").unwrap();
        assert_eq!(front_matter(&path), None);
    }
}
