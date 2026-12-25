//! Media folders in the repository: which one a field uses, and converting
//! between file paths and the paths stored in content.

use crate::media::sources::is_remote_media_url;
use crate::schema::filename::expand_field_template;
use crate::types::{Collection, Field, MediaEntry, SiteConfig};
use regex::Regex;
use serde_json::{Map, Value};
use std::sync::LazyLock;

/// Conventional public asset directory when a project declares no media source.
pub fn default_media() -> Vec<MediaEntry> {
    vec![MediaEntry {
        name: "default".into(),
        label: None,
        input: "public".into(),
        output: "/".into(),
        relative: None,
    }]
}

/// Media source for an image field: `options.media` by name, else the entry's
/// collection-scoped source, else the first global.
pub fn resolve_media(
    config: &SiteConfig,
    field: &Field,
    entry: Option<&Collection>,
    values: Option<&Map<String, Value>>,
) -> Option<MediaEntry> {
    let name = field
        .options
        .as_ref()
        .and_then(|options| options.get("media"))
        .and_then(Value::as_str);
    let media = match name {
        Some(name) => config.media.iter().find(|media| media.name == name),
        None => entry
            .and_then(|entry| entry.media.as_ref())
            .or(config.media.first()),
    }?;
    match values {
        Some(values) => expand_media_entry(media, values),
        None => Some(media.clone()),
    }
}

/// Media source that owns an existing stored output path. Explicit
/// `options.media` remains authoritative; otherwise the most specific output
/// prefix wins (`/projects` before `/`). Collection-scoped media participates
/// alongside globals and wins an equal-prefix tie.
pub fn resolve_media_for_value(
    config: &SiteConfig,
    field: &Field,
    output_path: &str,
    entry: Option<&Collection>,
    values: &Map<String, Value>,
) -> Option<MediaEntry> {
    if field
        .options
        .as_ref()
        .and_then(|options| options.get("media"))
        .is_some_and(Value::is_string)
    {
        return resolve_media(config, field, entry, Some(values));
    }
    let value = if output_path.starts_with('/') {
        output_path.to_string()
    } else {
        format!("/{output_path}")
    };
    let mut matches: Vec<(usize, MediaEntry, String)> = entry
        .and_then(|entry| entry.media.as_ref())
        .into_iter()
        .chain(&config.media)
        .filter_map(|media| expand_media_entry(media, values))
        .enumerate()
        .map(|(index, media)| {
            let output = normalized_output(&media);
            (index, media, output)
        })
        .filter(|(_, _, output)| value.starts_with(&format!("{output}/")))
        .collect();
    matches.sort_by(|a, b| b.2.len().cmp(&a.2.len()).then(a.0.cmp(&b.0)));
    match matches.into_iter().next() {
        Some((_, media, _)) => Some(media),
        None => resolve_media(config, field, entry, Some(values)),
    }
}

/// Resolves a media source's input and public output paths for one entry.
/// `None` means a field referenced by either template is not populated yet.
pub fn expand_media_entry(media: &MediaEntry, values: &Map<String, Value>) -> Option<MediaEntry> {
    let input = expand_field_template(&media.input, values)?;
    let output = expand_field_template(&media.output, values)?;
    Some(MediaEntry {
        input,
        output,
        ..media.clone()
    })
}

/// Output prefixes are compared with a leading slash and no trailing slash
/// ("src/media" ≡ "/src/media"; "/" ≡ ""), so values match however
/// the config spells the output path.
fn normalized_output(media: &MediaEntry) -> String {
    let trimmed = media.output.trim_end_matches('/');
    if trimmed.is_empty() {
        String::new()
    } else if trimmed.starts_with('/') {
        trimmed.to_string()
    } else {
        format!("/{trimmed}")
    }
}

fn drive_prefix(source: &str) -> Option<&str> {
    let bytes = source.as_bytes();
    (bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'/')
        .then(|| &source[..3])
}

/// Resolves `.` and `..` segments and turns backslashes into slashes.
pub(crate) fn normalize_path(path: &str) -> String {
    let source = path.replace('\\', "/");
    let prefix = if source.starts_with('/') {
        "/"
    } else {
        drive_prefix(&source).unwrap_or("")
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in source[prefix.len()..].split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    format!("{prefix}{}", parts.join("/"))
}

pub(crate) fn path_dirname(path: &str) -> String {
    let normalized = normalize_path(path);
    match normalized.rfind('/') {
        Some(index) if index > 0 => normalized[..index].to_string(),
        _ if normalized.starts_with('/') => "/".to_string(),
        _ => String::new(),
    }
}

/// Converts an absolute repository image path to the value stored by an
/// Astro `image()` field for one content document.
pub fn relative_media_path(document_path: &str, absolute_path: &str) -> String {
    let from = path_dirname(document_path);
    let from_parts: Vec<&str> = from.trim_end_matches('/').split('/').collect();
    let to = normalize_path(absolute_path);
    let to_parts: Vec<&str> = to.split('/').collect();
    let first = from_parts.first().copied().unwrap_or_default();
    let windows = first.len() == 2
        && first.as_bytes()[0].is_ascii_alphabetic()
        && first.as_bytes()[1] == b':';
    let equal = |left: &str, right: &str| {
        if windows {
            left.eq_ignore_ascii_case(right)
        } else {
            left == right
        }
    };
    let mut shared = 0;
    while shared < from_parts.len()
        && shared < to_parts.len()
        && equal(from_parts[shared], to_parts[shared])
    {
        shared += 1;
    }
    std::iter::repeat_n("..", from_parts.len() - shared)
        .chain(to_parts[shared..].iter().copied())
        .collect::<Vec<_>>()
        .join("/")
}

/// Resolves a document-relative media value to an absolute filesystem path.
pub fn resolve_relative_media_path(document_path: &str, value: &str) -> Option<String> {
    static DRIVE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z]:[\\/]").unwrap());
    static SCHEME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^[a-z][a-z0-9+.-]*:").unwrap());
    if value.is_empty() || value.starts_with('/') || DRIVE.is_match(value) || SCHEME.is_match(value)
    {
        return None;
    }
    // Keep malformed percent escapes resolvable as their literal filename.
    let decoded = crate::js::decode_uri_component(value).unwrap_or_else(|| value.to_string());
    Some(normalize_path(&format!(
        "{}/{decoded}",
        path_dirname(document_path)
    )))
}

/// Maps an absolute file path inside a media source's input dir to the public
/// output path stored in content (e.g. input `public`, output `/`,
/// `<root>/public/og.png` → `/og.png`).
pub fn media_output_path(
    root: &str,
    media: &MediaEntry,
    absolute_path: &str,
    document_path: Option<&str>,
) -> Option<String> {
    let input_dir = normalize_path(&format!("{root}/{}", media.input))
        .trim_end_matches('/')
        .to_string();
    let path = normalize_path(absolute_path);
    let rel = path.strip_prefix(&format!("{input_dir}/"))?;
    if media.relative == Some(true) {
        return document_path
            .filter(|document| !document.is_empty())
            .map(|document| relative_media_path(document, &path));
    }
    Some(format!("{}/{rel}", normalized_output(media)))
}

/// Inverse of [`media_output_path`]: public output path → absolute file path.
pub fn media_input_path(
    root: &str,
    media: &MediaEntry,
    output_path: &str,
    document_path: Option<&str>,
) -> Option<String> {
    if is_remote_media_url(output_path) {
        return None;
    }
    let input = normalize_path(&format!("{root}/{}", media.input))
        .trim_end_matches('/')
        .to_string();
    let inside = |path: String| path.starts_with(&format!("{input}/")).then_some(path);
    if media.relative == Some(true) {
        let document = document_path.filter(|document| !document.is_empty())?;
        return resolve_relative_media_path(document, output_path).and_then(inside);
    }
    let output = normalized_output(media);
    let value = if output_path.starts_with('/') {
        output_path.to_string()
    } else {
        format!("/{output_path}")
    };
    let rest = value.strip_prefix(&format!("{output}/"))?;
    inside(normalize_path(&format!("{input}/{rest}")))
}
