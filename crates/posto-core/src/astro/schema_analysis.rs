//! Finds `image()` fields in Astro schema source text, which the generated
//! JSON schemas reduce to plain strings.
//!
//! Positions are byte offsets where the TypeScript uses UTF-16 indexes. Every
//! offset the scanners stop at is an ASCII delimiter, so slices agree.

use crate::jsext::{js_pattern, skip_js_whitespace};
use crate::media::sources::media_source_annotation;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SchemaImageField {
    pub path: Vec<String>,
    /// Imports can assign this field without having to invent list items.
    pub writable: bool,
    /// CDN source named by a `value=posto.media.<name>` schema description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_source: Option<String>,
}

/// `(?:(['"`])([^'"`]+)\1|([A-Za-z_$][\w$]*))\s*:`, with the backreference
/// spelled out as one alternative per quote.
static PROPERTY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&js_pattern(
        r#"(?:'([^'"`]+)'|"([^'"`]+)"|`([^'"`]+)`|([A-Za-z_$][A-Za-z0-9_$]*)){s}*:"#,
    ))
    .unwrap()
});
static IMAGE_CALL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&js_pattern(
        r"(?:^|[^A-Za-z0-9_$.])(?:image|{w}+{s}*\.{s}*image){s}*\(",
    ))
    .unwrap()
});
static OBJECT_CALL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&js_pattern(r"(?:z{s}*\.{s}*)?object{s}*\({s}*\{")).unwrap());
static ARRAY_CALL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&js_pattern(r"(?:z{s}*\.{s}*)?array{s}*\(")).unwrap());

/// Where a property's value ends: the next `,` or unmatched `}` at depth zero,
/// skipping string contents. May pass the end after a trailing backslash.
fn value_end(block: &str, start: usize) -> usize {
    let bytes = block.as_bytes();
    let (mut braces, mut parens, mut brackets) = (0i32, 0i32, 0i32);
    let mut quote: Option<u8> = None;
    let mut end = start;
    while end < bytes.len() {
        let char = bytes[end];
        if let Some(open) = quote {
            if char == b'\\' {
                end += 1;
            } else if char == open {
                quote = None;
            }
            end += 1;
            continue;
        }
        match char {
            b'"' | b'\'' | b'`' => quote = Some(char),
            b'{' => braces += 1,
            b'}' => {
                if braces == 0 && parens == 0 && brackets == 0 {
                    break;
                }
                braces -= 1;
            }
            b'(' => parens += 1,
            b')' => parens -= 1,
            b'[' => brackets += 1,
            b']' => brackets -= 1,
            b',' if braces == 0 && parens == 0 && brackets == 0 => break,
            _ => {}
        }
        end += 1;
    }
    end
}

fn walk(block: &str, prefix: &[String], inside_list: bool, fields: &mut Vec<SchemaImageField>) {
    let mut last_index = 0;
    while last_index <= block.len() {
        let Some(captures) = PROPERTY.captures_at(block, last_index) else {
            break;
        };
        let whole = captures.get(0).map_or(0..0, |whole| whole.range());
        let name = (1..=4)
            .find_map(|group| captures.get(group))
            .map_or("", |name| name.as_str())
            .to_string();
        let start = skip_js_whitespace(block, whole.end);
        let end = value_end(block, start);
        let value = block
            .get(start..end.min(block.len()))
            .unwrap_or_default()
            .trim_matches(crate::jsext::is_js_whitespace);
        let image = IMAGE_CALL.find(value);
        let object = OBJECT_CALL.find(value);
        let image_before_object = match (&image, &object) {
            (Some(image), Some(object)) => image.start() < object.start(),
            (Some(_), None) => true,
            _ => false,
        };
        let list_wrapped = image.is_some_and(|image| ARRAY_CALL.is_match(&value[..image.end()]));
        if image_before_object {
            let mut path = prefix.to_vec();
            path.push(name.clone());
            fields.push(SchemaImageField {
                path,
                writable: !inside_list && !list_wrapped,
                media_source: media_source_annotation(value),
            });
        } else {
            let open = match &object {
                Some(object) => value[object.start()..]
                    .find('{')
                    .map(|offset| object.start() + offset),
                None if value.starts_with('{') => Some(0),
                None => None,
            };
            if let Some(open) = open {
                let mut depth = 0;
                let mut close = None;
                for (index, char) in value.bytes().enumerate().skip(open) {
                    if char == b'{' {
                        depth += 1;
                    } else if char == b'}' {
                        depth -= 1;
                        if depth == 0 {
                            close = Some(index);
                            break;
                        }
                    }
                }
                if let Some(close) = close.filter(|close| *close > open) {
                    let mut next = prefix.to_vec();
                    if name != "schema" {
                        next.push(name.clone());
                    }
                    walk(
                        &value[open + 1..close],
                        &next,
                        inside_list || list_wrapped,
                        fields,
                    );
                }
            }
        }
        last_index = whole.end.max(end + 1);
    }
}

fn image_fields(source: &str) -> Vec<SchemaImageField> {
    let mut fields = Vec::new();
    walk(source, &[], false, &mut fields);
    fields
}

fn declared_schema_source<'a>(source: &'a str, identifier: &str) -> Option<&'a str> {
    let escaped = regex::escape(identifier);
    let constant = Regex::new(&js_pattern(&format!(
        r"(?:export{{s}}+)?const{{s}}+{escaped}{{s}}*="
    )))
    .ok()?;
    if let Some(found) = constant.find(source) {
        let bytes = source.as_bytes();
        let (mut parens, mut braces, mut brackets) = (0i32, 0i32, 0i32);
        let mut quote: Option<u8> = None;
        let mut index = found.start();
        while index < bytes.len() {
            let char = bytes[index];
            if let Some(open) = quote {
                if char == b'\\' {
                    index += 1;
                } else if char == open {
                    quote = None;
                }
                index += 1;
                continue;
            }
            match char {
                b'"' | b'\'' | b'`' => quote = Some(char),
                b'(' => parens += 1,
                b')' => parens -= 1,
                b'{' => braces += 1,
                b'}' => braces -= 1,
                b'[' => brackets += 1,
                b']' => brackets -= 1,
                b';' if parens == 0 && braces == 0 && brackets == 0 => {
                    return Some(&source[found.start()..=index]);
                }
                _ => {}
            }
            index += 1;
        }
    }
    let function = Regex::new(&js_pattern(&format!(
        r"(?:export{{s}}+)?function{{s}}+{escaped}{{s}}*\("
    )))
    .ok()?;
    let found = function.find(source)?;
    let open = found.start() + source[found.start()..].find('{')?;
    let mut depth = 0;
    for (index, char) in source.bytes().enumerate().skip(open) {
        if char == b'{' {
            depth += 1;
        } else if char == b'}' {
            depth -= 1;
            if depth == 0 {
                return Some(&source[found.start()..=index]);
            }
        }
    }
    None
}

fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

/// Best-effort static adapter for ordinary inline or same-file Astro schemas.
/// Keeping source syntax inspection here prevents it from leaking into the
/// canonical collection and image-library models.
pub fn schema_image_fields(
    config_source: &str,
    collection_body: &str,
    schema_expression: Option<&str>,
) -> Vec<SchemaImageField> {
    let inline = image_fields(collection_body);
    match schema_expression {
        Some(expression) if inline.is_empty() && is_identifier(expression) => {
            declared_schema_source(config_source, expression)
                .map(image_fields)
                .unwrap_or_default()
        }
        _ => inline,
    }
}
