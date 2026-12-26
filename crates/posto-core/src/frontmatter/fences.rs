//! Finds the block a file starts with.

use super::FrontmatterFormat;
use crate::document::DocumentFormat;
use serde_json::Value;

/// Where the parts of a block end.
pub(super) struct Split {
    /// The opening fence's line, up to the fields.
    pub open: usize,
    /// The fields, up to the closing fence.
    pub close: usize,
    /// The closing fence's line, up to the body.
    pub body: usize,
}

pub(super) enum Block {
    Fields {
        split: Split,
        format: DocumentFormat,
    },
    Unclosed {
        fence: String,
    },
    Unsupported {
        fence: String,
        split: Split,
    },
}

/// Whether a fence is for JavaScript, which Eleventy runs.
pub(super) fn is_javascript(fence: &str) -> bool {
    let label = fence.strip_prefix("---").map(str::trim);
    label.is_some_and(|label| {
        ["js", "javascript"]
            .iter()
            .any(|js| label.eq_ignore_ascii_case(js))
    })
}

/// Whether an object in JavaScript is also the same one in JSON, so that it can
/// be edited as that.
fn is_json(block: &str) -> bool {
    // JavaScript has a use of its own for this key.
    !block.contains("__proto__") && matches!(serde_json::from_str(block), Ok(Value::Object(_)))
}

/// How a line opens a block.
pub(super) enum Opening<'a> {
    Fence {
        /// The line that ends the block.
        close: &'static str,
        /// `None` for a format Posto doesn't read.
        format: Option<DocumentFormat>,
        /// Whether it can't be anything else, so that it has to be closed.
        certain: bool,
        text: &'a str,
    },
    /// The first line of a bare JSON object.
    Object,
}

/// The start of the first line that isn't blank.
pub(super) fn first_line(text: &str) -> usize {
    let blank = text.len() - text.trim_start().len();
    text[..blank].rfind('\n').map_or(0, |at| at + 1)
}

/// The text up to a line's end, and the length with its line break.
fn line(text: &str) -> (&str, usize) {
    match text.find('\n') {
        Some(at) => (&text[..at], at + 1),
        None => (text, text.len()),
    }
}

pub(super) fn opening(text: &str) -> Option<Opening<'_>> {
    let fence = line(text).0.trim_end();
    let known = |close, format| {
        Some(Opening::Fence {
            close,
            format,
            certain: true,
            text: fence,
        })
    };
    if fence == "+++" {
        return known("+++", Some(DocumentFormat::Toml));
    }
    if fence == ";;;" {
        return Some(Opening::Fence {
            close: ";;;",
            format: None,
            certain: false,
            text: fence,
        });
    }
    if let Some(label) = fence.strip_prefix("---") {
        // `----` is a rule.
        if label.starts_with('-') {
            return None;
        }
        let format = match label.trim().to_ascii_lowercase().as_str() {
            "" | "yaml" | "yml" => Some(DocumentFormat::Yaml),
            "json" => Some(DocumentFormat::Json),
            "toml" => Some(DocumentFormat::Toml),
            _ => None,
        };
        return Some(Opening::Fence {
            close: "---",
            format,
            // `--- text` could be the body's.
            certain: format.is_some() || !label.contains(char::is_whitespace),
            text: fence,
        });
    }
    // `{{ template }}`, `{% tag %}` and MDX's `{expression}` aren't objects.
    let inside = text.strip_prefix('{')?.trim_start();
    if inside.starts_with('}') {
        return Some(Opening::Object);
    }
    let mut key = serde_json::Deserializer::from_str(inside).into_iter::<Value>();
    let is_key = inside.starts_with('"') && matches!(key.next(), Some(Ok(Value::String(_))));
    let colon = inside.get(key.byte_offset()..)?.trim_start();
    (is_key && colon.starts_with(':')).then_some(Opening::Object)
}

pub(super) fn opening_format(text: &str) -> Option<FrontmatterFormat> {
    let text = text.trim_start_matches('\u{feff}');
    match opening(&text[first_line(text)..])? {
        Opening::Object => Some(FrontmatterFormat::Json),
        Opening::Fence { format, text, .. } => match format? {
            DocumentFormat::Yaml => Some(FrontmatterFormat::Yaml),
            DocumentFormat::Json => Some(FrontmatterFormat::FencedJson),
            // `---toml` needs a plugin, which new files shouldn't rely on.
            DocumentFormat::Toml => (text == "+++").then_some(FrontmatterFormat::Toml),
        },
    }
}

/// The line that is only `fence`, as where it starts and where the next does.
fn closing(text: &str, from: usize, fence: &str) -> Option<(usize, usize)> {
    let mut at = from;
    while at < text.len() {
        let (content, length) = line(&text[at..]);
        if content.trim_end() == fence {
            return Some((at, at + length));
        }
        at += length;
    }
    None
}

pub(super) fn find(text: &str) -> Option<Block> {
    match opening(text)? {
        Opening::Fence {
            close,
            format,
            certain,
            text: fence,
        } => {
            let open = line(text).1;
            // Jekyll and Pandoc also end YAML with `...`.
            let end = closing(text, open, close).or_else(|| {
                (format == Some(DocumentFormat::Yaml))
                    .then(|| closing(text, open, "..."))
                    .flatten()
            });
            let Some((close, body)) = end else {
                return certain.then(|| Block::Unclosed {
                    fence: fence.to_string(),
                });
            };
            let split = Split { open, close, body };
            let format = format.or_else(|| {
                let can_edit = is_javascript(fence) && is_json(&text[open..close]);
                can_edit.then_some(DocumentFormat::Json)
            });
            Some(match format {
                Some(format) => Block::Fields { split, format },
                None => Block::Unsupported {
                    fence: fence.to_string(),
                    split,
                },
            })
        }
        Opening::Object => {
            let mut values = serde_json::Deserializer::from_str(text).into_iter::<Value>();
            let close = match values.next() {
                Some(Ok(_)) => values.byte_offset(),
                // Where a broken object ends isn't known.
                _ => text.len(),
            };
            let (rest, length) = line(&text[close..]);
            let split = Split {
                open: 0,
                close,
                body: close + length,
            };
            Some(if rest.trim().is_empty() {
                Block::Fields {
                    split,
                    format: DocumentFormat::Json,
                }
            } else {
                Block::Unsupported {
                    fence: "{".to_string(),
                    split: Split {
                        body: close,
                        ..split
                    },
                }
            })
        }
    }
}
