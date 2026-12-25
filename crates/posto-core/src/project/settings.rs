//! What frameworks' settings have in common, read from their config files as
//! far as that can be done without running them.

use crate::project::data_document::{data_document_format, parse_data_document};
use crate::types::ProjectIo;
use serde_json::{Map, Value};

/// The settings in the first of these YAML, TOML or JSON files for which
/// `found` has something.
pub(crate) fn data_setting<T>(
    root: &str,
    paths: impl IntoIterator<Item = String>,
    io: &dyn ProjectIo,
    found: impl Fn(&Map<String, Value>) -> Option<T>,
) -> Option<T> {
    paths.into_iter().find_map(|path| {
        let source = io
            .read_text_file_optional(&format!("{root}/{path}"))
            .ok()??;
        let parsed = parse_data_document(&source, data_document_format(&path)?);
        match parsed.current_value()? {
            Value::Object(settings) => found(&settings),
            _ => None,
        }
    })
}

/// The top-level settings in a TOML file.
pub(crate) fn toml_settings(source: &str) -> Option<Map<String, Value>> {
    let format = data_document_format("config.toml")?;
    match parse_data_document(source, format).current_value()? {
        Value::Object(settings) => Some(settings),
        _ => None,
    }
}

/// A top-level setting, by a name in any case.
pub(crate) fn value_of<'a>(settings: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    let mut settings = settings.iter();
    let (_, value) = settings.find(|(name, _)| name.eq_ignore_ascii_case(key))?;
    Some(value)
}

pub(crate) fn text_of(settings: &Map<String, Value>, key: &str) -> Option<String> {
    value_of(settings, key)?.as_str().map(str::to_string)
}

/// `/docs` for `docs/`, `/docs/` and `https://example.org/docs/`; nothing for
/// a site at the top.
pub(crate) fn base_path(value: Option<String>) -> String {
    let value = value.unwrap_or_default();
    let path = match value.split_once("//") {
        Some((_, address)) => address.split_once('/').map_or("", |(_, path)| path),
        None => &value,
    };
    let path = path.trim_matches('/');
    if path.is_empty() {
        String::new()
    } else {
        format!("/{path}")
    }
}

/// A configured folder, relative to the site. One outside of the site, or the
/// site itself, is left to its default.
pub(crate) fn folder_or(configured: Option<String>, default: &str) -> String {
    configured
        .map(|path| {
            let path = path.trim_end_matches('/');
            path.strip_prefix("./").unwrap_or(path).to_string()
        })
        .filter(|path| {
            !path.starts_with('/') && !path.split('/').any(|part| matches!(part, "" | "." | ".."))
        })
        .unwrap_or_else(|| default.to_string())
}

pub(crate) fn with_output(folder: String, others: &[&str]) -> Vec<String> {
    let mut paths = vec![folder];
    paths.extend(others.iter().map(|path| path.to_string()));
    paths
}
