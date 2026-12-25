//! What pages get from the `cascade` of the sections above them, and of the
//! site's config.

use super::config::HugoConfig;
use crate::types::InheritedValues;
use serde_json::{Map, Value};

/// A section's page that can have a cascade.
pub(super) struct SectionPage<'a> {
    /// Its file, relative to the site.
    pub path: &'a str,
    pub values: &'a Map<String, Value>,
}

/// The values and what they're for: a map with an optional target, or a list
/// of those.
fn cascades(value: &Value) -> Vec<&Map<String, Value>> {
    match value {
        Value::Array(items) => items.iter().filter_map(Value::as_object).collect(),
        value => value.as_object().into_iter().collect(),
    }
}

/// The folder in `folder` that a target picks, both relative to the site.
/// `None` when that isn't all pages in some folder.
fn target_folder(target: Option<&Value>, folder: &str, content: &str) -> Option<String> {
    let Some(target) = target.and_then(Value::as_object) else {
        return Some(folder.to_string());
    };
    let mut chosen = folder.to_string();
    for (name, value) in target {
        match (name.to_lowercase().as_str(), value.as_str()?) {
            ("kind", "page" | "{page}") => {}
            ("path", pattern) => {
                let inside = pattern.strip_prefix('/')?.strip_suffix("**")?;
                let inside = inside.trim_end_matches('/');
                if inside.contains(['*', '?', '{', '[']) {
                    return None;
                }
                let path = format!("{content}/{inside}");
                chosen = path.trim_end_matches('/').to_string();
            }
            _ => return None,
        }
    }
    Some(chosen)
}

/// The files in a folder that are in one language, where that's in their
/// names.
fn in_language(folder: &str, name: &str, others: &[String]) -> String {
    if others.is_empty() {
        return folder.to_string();
    }
    let extension = name.rsplit('.').next().unwrap_or("md");
    let own = others.iter().find(|code| {
        let suffix = format!(".{code}.{extension}");
        name.to_lowercase().ends_with(&suffix)
    });
    match own {
        Some(code) => format!("{folder}/**/*.{code}.{extension}"),
        None => {
            let others: Vec<_> = others.iter().map(|code| format!("*.{code}")).collect();
            format!("{folder}/**/!({}).{extension}", others.join("|"))
        }
    }
}

/// Everything that's cascaded, those from further up first, as the ones below
/// go over them.
pub(super) fn inherited(config: &HugoConfig, pages: &[SectionPage]) -> Vec<InheritedValues> {
    let folders = config.content_folders();
    let in_names = folders.iter().all(|folder| folder.language.is_none());
    let languages: Vec<String> = match in_names {
        true => config
            .languages()
            .into_iter()
            .map(|known| known.code)
            .collect(),
        false => Vec::new(),
    };
    let mut found = Vec::new();
    let mut add = |value: &Value, folder: &str, content: &str, name: &str, source: &str| {
        for cascade in cascades(value) {
            let target = cascade
                .iter()
                .find(|(name, _)| matches!(name.to_lowercase().as_str(), "target" | "_target"));
            let target = target.map(|(_, target)| target);
            let Some(folder) = target_folder(target, folder, content) else {
                continue;
            };
            let values: Map<_, _> = cascade
                .iter()
                .filter(|(name, _)| !matches!(name.to_lowercase().as_str(), "target" | "_target"))
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect();
            let path = match name {
                "" => folder,
                name => in_language(&folder, name, &languages),
            };
            found.push(InheritedValues {
                path,
                source: source.to_string(),
                values,
                joined: Vec::new(),
            });
        }
    };
    if let Some(cascade) = config.get(&["cascade"]) {
        for folder in &folders {
            add(cascade, &folder.path, &folder.path, "", "the site's config");
        }
    }
    let mut pages: Vec<_> = pages.iter().collect();
    pages.sort_by_key(|page| page.path.matches('/').count());
    for page in pages {
        let cascade = page
            .values
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("cascade"));
        let (Some((_, cascade)), Some((folder, name))) = (cascade, page.path.rsplit_once('/'))
        else {
            continue;
        };
        let mut content = folders
            .iter()
            .filter(|content| crate::project::folders::is_within(folder, &content.path));
        let content = content.next().map_or("", |content| content.path.as_str());
        add(cascade, folder, content, name, page.path);
    }
    found
}
