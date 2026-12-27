//! posto-core's file access, backed by the real file system.

use posto_core::frontmatter::FrontMatter;
use posto_core::{DirFile, PathKind, ProjectIo};

use crate::fs;
use std::sync::Arc;

/// [`ProjectIo`] on this machine's files, with the same semantics and error
/// messages as the `fs` functions it wraps. Calls block.
#[derive(Clone, Copy, Debug, Default)]
pub struct NativeIo;

impl ProjectIo for NativeIo {
    fn path_exists(&self, path: &str, kind: Option<PathKind>) -> Result<bool, String> {
        let kind = kind.map(|kind| match kind {
            PathKind::File => "file".to_string(),
            PathKind::Directory => "directory".to_string(),
        });
        fs::path_exists(path.to_string(), kind)
    }

    fn read_text_file_optional(&self, path: &str) -> Result<Option<String>, String> {
        fs::read_text_file_optional(path.to_string())
    }

    fn front_matter(&self, path: &str) -> Option<Arc<FrontMatter>> {
        crate::front_matter::front_matter(path)
    }

    fn prepare_front_matter(&self, paths: &[String]) {
        crate::front_matter::prepare(paths);
    }

    fn list_dir_files_optional(
        &self,
        dir: &str,
        extensions: &[&str],
    ) -> Result<Option<Vec<DirFile>>, String> {
        let extensions = extensions.iter().map(|ext| ext.to_string()).collect();
        let files = fs::list_dir_files_optional(dir.to_string(), extensions)?;
        Ok(files.map(|files| {
            files
                .into_iter()
                .map(|file| DirFile {
                    name: file.name,
                    path: file.path,
                })
                .collect()
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::PathExt as _;

    #[test]
    fn native_io_reads_the_real_file_system() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_text();
        std::fs::create_dir_all(dir.path().join("src/content")).unwrap();
        std::fs::write(dir.path().join("src/content/post.md"), "# Hi").unwrap();
        std::fs::write(dir.path().join("src/content/notes.txt"), "notes").unwrap();
        let io = NativeIo;

        assert!(io.path_exists(&root, Some(PathKind::Directory)).unwrap());
        assert!(!io.path_exists(&root, Some(PathKind::File)).unwrap());
        assert!(!io.path_exists(&format!("{root}/missing"), None).unwrap());

        let post = format!("{root}/src/content/post.md");
        assert_eq!(
            io.read_text_file_optional(&post).unwrap().as_deref(),
            Some("# Hi")
        );
        assert_eq!(
            io.read_text_file_optional(&format!("{root}/missing.md"))
                .unwrap(),
            None
        );

        let files = io
            .list_dir_files_optional(&format!("{root}/src"), &["md"])
            .unwrap()
            .unwrap();
        assert_eq!(
            files,
            [DirFile {
                name: "post.md".to_string(),
                path: post,
            }]
        );
        assert_eq!(
            io.list_dir_files_optional(&format!("{root}/missing"), &[])
                .unwrap(),
            None
        );
    }
}
