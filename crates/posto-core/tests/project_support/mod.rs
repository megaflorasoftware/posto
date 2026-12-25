//! Test helpers for the project and config ports: an in-memory `ProjectIo`
//! and fixture paths. Each test binary uses part of it.
#![allow(dead_code)]

use posto_core::astro::config_source::load_content_config;
use posto_core::astro::content_config::ContentConfig;
use posto_core::{DirFile, Field, PathKind, ProjectIo};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Files by absolute path, like the TypeScript tests' `tree()`.
#[derive(Default)]
pub struct MemoryIo {
    pub files: BTreeMap<String, String>,
}

impl MemoryIo {
    pub fn new<'a>(files: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        Self {
            files: files
                .into_iter()
                .map(|(path, content)| (path.to_string(), content.to_string()))
                .collect(),
        }
    }
}

impl ProjectIo for MemoryIo {
    fn path_exists(&self, path: &str, kind: Option<PathKind>) -> Result<bool, String> {
        if kind == Some(PathKind::Directory) {
            let prefix = format!("{}/", path.trim_end_matches('/'));
            return Ok(self
                .files
                .keys()
                .any(|candidate| candidate.starts_with(&prefix)));
        }
        Ok(self.files.contains_key(path))
    }

    fn read_text_file_optional(&self, path: &str) -> Result<Option<String>, String> {
        Ok(self.files.get(path).cloned())
    }

    fn list_dir_files_optional(
        &self,
        dir: &str,
        extensions: &[&str],
    ) -> Result<Option<Vec<DirFile>>, String> {
        let prefix = format!("{}/", dir.trim_end_matches('/'));
        let listed: Vec<DirFile> = self
            .files
            .keys()
            .filter_map(|path| {
                let name = path.strip_prefix(&prefix)?.rsplit('/').next()?;
                let extension = name.rsplit_once('.')?.1;
                let wanted = extensions.is_empty() || extensions.contains(&extension);
                wanted.then(|| DirFile {
                    name: name.to_string(),
                    path: path.clone(),
                })
            })
            .collect();
        Ok((!listed.is_empty()).then_some(listed))
    }
}

/// The real file system, listing directories in name order.
pub struct DiskIo;

impl ProjectIo for DiskIo {
    fn path_exists(&self, path: &str, kind: Option<PathKind>) -> Result<bool, String> {
        let metadata = std::fs::metadata(path);
        Ok(match kind {
            Some(PathKind::File) => metadata.is_ok_and(|metadata| metadata.is_file()),
            Some(PathKind::Directory) => metadata.is_ok_and(|metadata| metadata.is_dir()),
            None => metadata.is_ok(),
        })
    }

    fn read_text_file_optional(&self, path: &str) -> Result<Option<String>, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => Ok(Some(text)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }

    fn list_dir_files_optional(
        &self,
        dir: &str,
        extensions: &[&str],
    ) -> Result<Option<Vec<DirFile>>, String> {
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.to_string()),
        };
        let mut files: Vec<DirFile> = entries
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                let extension = name.rsplit_once('.')?.1.to_string();
                extensions.contains(&extension.as_str()).then(|| DirFile {
                    path: format!("{dir}/{name}"),
                    name,
                })
            })
            .collect();
        files.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(Some(files))
    }
}

/// A path under `packages/core/test`, whose fixtures the Rust tests share.
pub fn core_test_path(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../packages/core/test")
        .join(relative)
}

pub fn read_core_fixture(relative: &str) -> String {
    let path = core_test_path(relative);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

pub fn field(name: &str, kind: &str) -> Field {
    Field {
        name: name.into(),
        kind: kind.into(),
        ..Field::default()
    }
}

pub fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| item.to_string()).collect()
}

/// Fields of generated schemas, as `build_astro_config` takes them.
pub fn schemas<const N: usize>(
    schemas: [(&str, Vec<Field>); N],
) -> BTreeMap<String, Option<Vec<Field>>> {
    schemas
        .into_iter()
        .map(|(name, fields)| (name.to_string(), Some(fields)))
        .collect()
}

/// What a site whose content config is `source` says.
pub fn content_config(source: &str) -> ContentConfig {
    content_config_of([("/site/src/content.config.ts", source)])
}

pub fn content_config_of<const N: usize>(files: [(&str, &str); N]) -> ContentConfig {
    load_content_config("/site", &MemoryIo::new(files)).unwrap()
}
