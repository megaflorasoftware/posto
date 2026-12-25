//! Where a Hugo site keeps its files.

use super::config::HugoConfig;
use crate::project::layout::{is_folder, mounted_at, SiteLayout, SourceFolder, StaticFolder};
use crate::project::settings::folder_or;
use crate::types::ProjectIo;
use serde_json::Value;

pub(crate) fn hugo_layout(
    root: &str,
    config: &HugoConfig,
    base: String,
    io: &dyn ProjectIo,
    output: &[String],
) -> SiteLayout {
    let mounted = |component: &str| -> Vec<(String, String)> {
        let mounts = config.mounts(component).into_iter();
        mounts.map(|(path, url)| (path, mounted_at(&url))).collect()
    };
    let mut folders: Vec<_> = mounted("static")
        .iter()
        .map(|(path, url)| StaticFolder::at(path, url))
        .collect();
    if folders.is_empty() {
        let configured = match config.get(&["staticDir"]) {
            Some(Value::String(path)) => vec![path.clone()],
            Some(Value::Array(paths)) => {
                let paths = paths.iter().filter_map(Value::as_str);
                paths.map(str::to_string).collect()
            }
            _ => vec!["static".to_string()],
        };
        folders = configured
            .into_iter()
            .map(|path| folder_or(Some(path), ""))
            .filter(|path| !path.is_empty())
            .map(|path| StaticFolder::at_top(&path))
            .collect();
    }
    let mut sources = mounted("assets");
    if sources.is_empty() {
        sources.push((folder_or(config.text("assetDir"), "assets"), String::new()));
    }
    SiteLayout {
        source_folders: sources
            .into_iter()
            .filter(|(path, _)| is_folder(root, path, io))
            .map(|(path, url)| SourceFolder {
                path,
                url: Some(url),
            })
            .collect(),
        base,
        page_files: true,
        section_pages: true,
        ..SiteLayout::of(folders)
    }
    .outside(output)
}
