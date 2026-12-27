//! What an Eleventy site copies as it is, and to where.

use super::config::{eleventy_config, eleventy_input, eleventy_server, ConfigFile};
use crate::js::JsValue;
use crate::paths::below;
use crate::project::folders::is_skipped;
use crate::project::layout::{is_folder, mounted_at, SiteLayout, StaticFile, StaticFolder};
use crate::types::{PathKind, ProjectIo};

enum Copied {
    Folder(StaticFolder),
    File(StaticFile),
}

/// What a copied path is, and where it's served: `src/img/**` is `src/img`.
fn eleventy_copy(
    root: &str,
    input: &str,
    path: &str,
    to: Option<&str>,
    io: &dyn ProjectIo,
) -> Option<Copied> {
    let path = path.trim_start_matches("./");
    let parts: Vec<_> = path.split('/').filter(|part| !part.is_empty()).collect();
    let fixed = parts
        .iter()
        .position(|part| part.contains(['*', '{', '[', '?', '!']))
        .unwrap_or(parts.len());
    let folder = parts[..fixed].join("/");
    if folder.split('/').any(|part| part == "..") {
        return None;
    }
    if fixed == parts.len() {
        let is_file = io.path_exists(&format!("{root}/{folder}"), Some(PathKind::File));
        let named_as_file = || {
            let name = parts.last().copied().unwrap_or_default();
            name.contains('.') && !is_folder(root, &folder, io)
        };
        if is_file.unwrap_or(false) || named_as_file() {
            let name = parts.last()?;
            let url = match to {
                Some(to) if to.ends_with('/') => mounted_at(&format!("{to}{name}")),
                Some(to) => mounted_at(to),
                None => mounted_at(below(input, &folder).unwrap_or(&folder)),
            };
            return Some(Copied::File(StaticFile { path: folder, url }));
        }
    } else if to.is_some() && path.contains("**") {
        // These are all copied into the same folder, whatever theirs is.
        return None;
    }
    if is_skipped(&folder) {
        return None;
    }
    let url = match to {
        Some(to) => to,
        // Left out of the address, as it is for pages.
        None if folder == input => "",
        None => below(input, &folder).unwrap_or(&folder),
    };
    Some(Copied::Folder(StaticFolder::at(&folder, url)))
}

/// Whether a plugin adds the base path to addresses in pages.
pub(crate) fn adds_base(root: &str, io: &dyn ProjectIo) -> bool {
    eleventy_config(root, io).has_plugin("HtmlBasePlugin")
}

pub(crate) fn eleventy_layout(root: &str, io: &dyn ProjectIo, output: &[String]) -> SiteLayout {
    let config = eleventy_config(root, io);
    let input = eleventy_input(root, io);
    let mut folders: Vec<StaticFolder> = Vec::new();
    let mut files: Vec<StaticFile> = Vec::new();
    let mut copy = |path: &str, to: Option<&str>| match eleventy_copy(root, &input, path, to, io) {
        Some(Copied::Folder(folder)) if !folders.contains(&folder) => folders.push(folder),
        Some(Copied::File(file)) => files.push(file),
        _ => {}
    };
    for given in config.all_given("addPassthroughCopy") {
        match given {
            JsValue::String(path) => copy(path, None),
            JsValue::Object(paths) => {
                for (path, to) in paths {
                    if let JsValue::String(to) = to {
                        copy(path, Some(to));
                    }
                }
            }
            _ => {}
        }
    }
    // New files go where the others of their kind are.
    let rank = |folder: &StaticFolder| {
        let name = folder.path.rsplit('/').next().unwrap_or_default();
        let holds = |words: &[&str]| words.iter().any(|word| name.contains(word));
        match () {
            () if holds(&["css", "js", "style", "script", "font"]) => 3,
            () if folder.path.is_empty() => 2,
            () if folder.url.is_empty() => 0,
            () => 1,
        }
    };
    folders.sort_by_key(rank);
    let copies_none = folders.is_empty();
    let mut layout = SiteLayout {
        base: match adds_base(root, io) {
            true => String::new(),
            false => eleventy_server(root, io).base_path,
        },
        files,
        ..SiteLayout::of(folders)
    }
    .outside(output);
    if let (true, Some(folder)) = (copies_none, layout.static_folders.first_mut()) {
        let path = &folder.path;
        let known = match ConfigFile::find(root, io) {
            ConfigFile::Found(_) => {
                format!("Eleventy doesn't copy {path}/ to the site, as far as Posto can tell")
            }
            _ => format!(
                "Posto found no Eleventy config, and without one Eleventy doesn't copy {path}/ to \
                 the site"
            ),
        };
        folder.unserved = Some(format!(
            "{known}, so files in it won't show. To copy it, add \
             eleventyConfig.addPassthroughCopy({{ \"{path}\": \"/\" }}) to the site's Eleventy \
             config."
        ));
    }
    layout
}
