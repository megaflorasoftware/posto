//! CDN-backed media sources. A site's schema declares that a field or library
//! uses a source by name; `.posto/index.json` supplies that source's
//! connection details. Secrets are never part of this model: they stay in each
//! device's keychain.

use crate::jsext::{as_integer, js_trim, skip_js_whitespace};
use crate::posto::annotations::media_source_from_description;
use crate::types::{CdnImageSizes, CdnProvider, CdnSource, ImageFormat};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::LazyLock;

/// WebP can't store larger images.
const MAX_IMAGE_SIDE: u32 = 16_383;
/// Formats Posto can decode to make sizes from.
const RESIZABLE: [&str; 5] = [
    "image/jpeg",
    "image/png",
    "image/webp",
    "image/tiff",
    "image/bmp",
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DerivedImageSize {
    pub key: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageDimensions {
    pub width: u32,
    pub height: u32,
}

/// The sizes Publish makes of one original. Each is named after the original's
/// key, which already holds its content hash, plus the width and quality, so
/// changing a setting gives new URLs and a size's name says what made it:
/// `photo/harbor-1a2b3c4d.jpg` gets `photo/harbor-1a2b3c4d-1600w-q80.webp`.
pub fn derived_image_sizes(
    images: Option<&CdnImageSizes>,
    key: &str,
    content_type: &str,
    dimensions: Option<ImageDimensions>,
) -> Vec<DerivedImageSize> {
    let (Some(images), Some(dimensions)) = (images, dimensions) else {
        return Vec::new();
    };
    if dimensions.width < 1 || !RESIZABLE.contains(&content_type) {
        return Vec::new();
    }
    // Never upscale. A photo narrower than every width gets one at its own size.
    let fitting: Vec<u32> = images
        .widths
        .iter()
        .copied()
        .filter(|width| *width <= dimensions.width)
        .collect();
    let widths = if fitting.is_empty() {
        vec![dimensions.width.min(MAX_IMAGE_SIDE)]
    } else {
        fitting
    };
    static EXTENSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.[^./]+$").unwrap());
    let base = EXTENSION.replace(key, "");
    let extension = match images.format {
        ImageFormat::Jpeg => "jpg",
        ImageFormat::Webp => "webp",
    };
    widths
        .into_iter()
        .map(|width| {
            let scaled =
                (f64::from(width) * f64::from(dimensions.height)) / f64::from(dimensions.width);
            // `Math.round` rounds halves up.
            let height = (scaled + 0.5)
                .floor()
                .max(1.0)
                .min(f64::from(MAX_IMAGE_SIDE));
            DerivedImageSize {
                key: format!("{base}-{width}w-q{}.{extension}", images.quality),
                width,
                height: height as u32,
            }
        })
        .collect()
}

/// A `srcset` attribute value listing each size by its width.
pub fn srcset_for(public_url: &str, sizes: &[DerivedImageSize]) -> String {
    sizes
        .iter()
        .map(|size| format!("{} {}w", cdn_object_url(public_url, &size.key), size.width))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The URL in a `srcset` for showing an image `width` pixels wide: the smallest
/// size that's wide enough, or else the largest.
pub fn closest_size(srcset: &str, width: u32) -> Option<&str> {
    let sizes = srcset.split(',').filter_map(|size| {
        let (url, size) = size.trim().rsplit_once(char::is_whitespace)?;
        let size: u32 = size.strip_suffix('w')?.parse().ok()?;
        Some((url.trim_end(), size))
    });
    let closest = sizes.min_by_key(|(_, size)| match *size >= width {
        true => (false, *size),
        false => (true, u32::MAX - *size),
    });
    closest.map(|(url, _)| url)
}

/// Reads `images`. Invalid widths are dropped; without any, there are no sizes.
fn image_sizes(value: Option<&Value>) -> Option<CdnImageSizes> {
    let doc = value?.as_object()?;
    let mut widths: Vec<u32> = Vec::new();
    for width in doc
        .get("widths")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(width) = as_integer(Some(width)) else {
            continue;
        };
        if (1.0..=f64::from(MAX_IMAGE_SIDE)).contains(&width) && !widths.contains(&(width as u32)) {
            widths.push(width as u32);
        }
    }
    widths.sort_unstable();
    if widths.is_empty() {
        return None;
    }
    let quality = as_integer(doc.get("quality"))
        .filter(|quality| (1.0..=100.0).contains(quality))
        .map_or(80, |quality| quality as u32);
    let format = if doc.get("format").and_then(Value::as_str) == Some("jpeg") {
        ImageFormat::Jpeg
    } else {
        ImageFormat::Webp
    };
    Some(CdnImageSizes {
        widths,
        format,
        quality,
    })
}

/// Whether a stored media value is an absolute URL rather than a local path.
pub fn is_remote_media_url(value: &str) -> bool {
    let value = js_trim(value).as_bytes();
    let starts = |prefix: &[u8]| {
        value.len() >= prefix.len() && value[..prefix.len()].eq_ignore_ascii_case(prefix)
    };
    starts(b"http://") || starts(b"https://")
}

fn safe_key_segment(segment: &str) -> String {
    static UNSAFE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^A-Za-z0-9._-]+").unwrap());
    static DASHES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"-{2,}").unwrap());
    let replaced = UNSAFE.replace_all(js_trim(segment), "-");
    let collapsed = DASHES.replace_all(&replaced, "-");
    collapsed.trim_matches(['.', '-']).to_string()
}

/// Builds a stable object key. The content hash gives replaced images a new URL,
/// so CDN caches can't serve stale files and retries reuse finished uploads.
pub fn cdn_object_key(prefix: Option<&str>, folder: &str, filename: &str, sha256: &str) -> String {
    let dot = filename.rfind('.').filter(|dot| *dot > 0);
    let stem = dot.map_or(filename, |dot| &filename[..dot]);
    let extension = dot.map_or(String::new(), |dot| {
        safe_key_segment(&filename[dot + 1..]).to_lowercase()
    });
    let stem = safe_key_segment(stem);
    let hash: String = sha256.chars().take(8).collect();
    let name = format!("{}-{hash}", if stem.is_empty() { "image" } else { &stem });
    let mut parts: Vec<String> = Vec::new();
    if let Some(prefix) = prefix.filter(|prefix| !prefix.is_empty()) {
        parts.push(prefix.to_string());
    }
    parts.extend(
        folder
            .split(['\\', '/'])
            .map(safe_key_segment)
            .filter(|part| !part.is_empty()),
    );
    parts.push(if extension.is_empty() {
        name
    } else {
        format!("{name}.{extension}")
    });
    parts.join("/")
}

/// Public URL stored in content for an object key.
pub fn cdn_object_url(public_url: &str, key: &str) -> String {
    let encoded: Vec<String> = key
        .split('/')
        .map(crate::js::encode_uri_component)
        .collect();
    format!("{public_url}/{}", encoded.join("/"))
}

/// The source and object key behind a public CDN URL.
#[derive(Clone, Debug, PartialEq)]
pub struct CdnObject<'a> {
    pub source: &'a CdnSource,
    pub key: String,
}

/// The source and object key behind a public CDN URL, when it is one of ours.
pub fn cdn_object_for_url<'a>(sources: &'a [CdnSource], url: &str) -> Option<CdnObject<'a>> {
    for source in sources {
        let base = format!("{}/", source.public_url);
        let Some(rest) = url.strip_prefix(&base) else {
            continue;
        };
        let key = rest
            .split('/')
            .map(crate::js::decode_uri_component)
            .collect::<Option<Vec<_>>>()?
            .join("/");
        let safe = key
            .split('/')
            .all(|segment| !matches!(segment, "" | "." | ".."));
        let in_prefix = match source.prefix.as_deref().filter(|prefix| !prefix.is_empty()) {
            Some(prefix) => key.starts_with(&format!("{prefix}/")),
            None => true,
        };
        return (safe && in_prefix).then_some(CdnObject { source, key });
    }
    None
}

/// Reads the CDN source named by a schema expression's `.describe()` text, as
/// in `image().describe("value=posto.media.cdn")`.
pub fn media_source_annotation(expression: &str) -> Option<String> {
    describe_calls(expression)
        .into_iter()
        .find_map(|text| media_source_from_description(&text))
}

/// The string arguments of `.describe("…")` calls. A hand-written scan of
/// the TypeScript's ``/\.describe\(\s*(["'`])((?:\\.|(?!\1)[^\\])*)\1/g``,
/// whose backreference the `regex` crate can't express.
fn describe_calls(expression: &str) -> Vec<String> {
    const CALL: &str = ".describe(";
    let mut calls = Vec::new();
    let mut from = 0;
    while let Some(found) = expression[from..].find(CALL) {
        let start = from + found;
        from = start + 1;
        let open = skip_js_whitespace(expression, start + CALL.len());
        let Some(quote) = expression[open..]
            .chars()
            .next()
            .filter(|c| matches!(c, '"' | '\'' | '`'))
        else {
            continue;
        };
        let mut chars = expression[open + 1..].char_indices();
        let mut text = String::new();
        let mut closed = None;
        while let Some((offset, c)) = chars.next() {
            if c == '\\' {
                // `.` doesn't match a line terminator, so the scan ends there.
                match chars.next() {
                    Some((_, next)) if !matches!(next, '\n' | '\r' | '\u{2028}' | '\u{2029}') => {
                        text.push(c);
                        text.push(next);
                    }
                    _ => break,
                }
            } else if c == quote {
                closed = Some(open + 1 + offset + 1);
                break;
            } else {
                text.push(c);
            }
        }
        if let Some(end) = closed {
            calls.push(text);
            from = end;
        }
    }
    calls
}

fn text(value: Option<&Value>) -> Option<String> {
    let trimmed = js_trim(value?.as_str()?);
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// Normalizes an https base URL. Embedded credentials, queries, and fragments
/// are rejected because the value is committed and prefixed onto stored paths.
fn https_base_url(value: Option<&Value>) -> Option<String> {
    let source = text(value)?;
    let url = url::Url::parse(&source).ok()?;
    // JavaScript's `search` and `hash` are empty for a bare `?` or `#`.
    let has_query = url.query().is_some_and(|query| !query.is_empty());
    let has_fragment = url.fragment().is_some_and(|fragment| !fragment.is_empty());
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || has_query
        || has_fragment
    {
        return None;
    }
    let base = format!("{}{}", url.origin().ascii_serialization(), url.path());
    Some(base.trim_end_matches('/').to_string())
}

/// The normalized object prefix: `Ok(None)` for the bucket root, `Err(())`
/// when it could escape the configured folder.
fn object_prefix(value: Option<&Value>) -> Result<Option<String>, ()> {
    let Some(value) = value else { return Ok(None) };
    let Some(prefix) = value.as_str().filter(|prefix| !prefix.contains('\\')) else {
        return Err(());
    };
    let prefix = js_trim(prefix).trim_matches('/');
    if prefix.is_empty() {
        return Ok(None);
    }
    let safe = prefix
        .split('/')
        .all(|segment| !matches!(segment, "" | "." | ".."));
    if safe {
        Ok(Some(prefix.to_string()))
    } else {
        Err(())
    }
}

fn source_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

fn parse_source(value: &Value) -> Option<CdnSource> {
    let doc = value.as_object()?;
    let name = text(doc.get("name"))?;
    let bucket = text(doc.get("bucket"))?;
    let public_url = https_base_url(doc.get("publicUrl"))?;
    let prefix = object_prefix(doc.get("prefix")).ok()?;
    if !source_name(&name) {
        return None;
    }
    let provider = match doc.get("provider").and_then(Value::as_str) {
        Some("bunny") => CdnProvider::Bunny,
        Some("s3") => CdnProvider::S3,
        _ => return None,
    };
    let mut source = CdnSource {
        name,
        label: text(doc.get("label")),
        bucket,
        region: text(doc.get("region")),
        prefix,
        public_url,
        images: image_sizes(doc.get("images")),
        provider,
        endpoint: None,
        path_style: None,
    };
    if provider == CdnProvider::S3 {
        source.endpoint = Some(https_base_url(doc.get("endpoint"))?);
        source.path_style = doc.get("pathStyle").and_then(Value::as_bool);
    }
    Some(source)
}

/// Parses `media.sources` tolerantly, like the rest of `.posto`: invalid entries
/// are dropped and the first definition of a repeated name wins.
pub fn parse_cdn_sources(value: Option<&Value>) -> Option<Vec<CdnSource>> {
    let items = value?.as_array()?;
    let mut sources: Vec<CdnSource> = Vec::new();
    for source in items.iter().filter_map(parse_source) {
        if !sources.iter().any(|known| known.name == source.name) {
            sources.push(source);
        }
    }
    (!sources.is_empty()).then_some(sources)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describe_scan_handles_escapes() {
        assert_eq!(
            describe_calls(r#"x.describe("a\"b").describe('c')"#),
            ["a\\\"b", "c"]
        );
        assert_eq!(describe_calls(".describe(\"open"), Vec::<String>::new());
    }
}
