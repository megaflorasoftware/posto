//! Media dropped or picked into the body: the path the markdown stores and
//! the node that goes into the document (`packages/editor/src/markdownMedia.ts`).

use super::json::{to_model, JMark, JNode};
use crate::model::Node;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaKind {
    Image,
    Audio,
    Video,
    Link,
}

/// A picked file, ready to insert.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaPick {
    /// The path the document stores.
    pub output_path: String,
    pub label: String,
    pub kind: MediaKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alt: Option<String>,
}

const IMAGE_EXTENSIONS: &[&str] = &[
    "apng", "avif", "bmp", "gif", "ico", "jfif", "jpeg", "jpg", "pjp", "pjpeg", "png", "svg",
    "tif", "tiff", "webp",
];
const AUDIO_EXTENSIONS: &[&str] = &["aac", "flac", "m4a", "mp3", "oga", "ogg", "opus", "wav"];
const VIDEO_EXTENSIONS: &[&str] = &[
    "avi", "m4v", "mkv", "mov", "mp4", "mpeg", "mpg", "ogv", "webm",
];

fn extension(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or("");
    name.rsplit_once('.')
        .map_or(String::new(), |(_, ext)| ext.to_lowercase())
}

/// What a file becomes in markdown: a native image, an audio or video
/// embed, or a link.
pub fn media_kind(path: &str) -> MediaKind {
    let ext = extension(path);
    if IMAGE_EXTENSIONS.contains(&ext.as_str()) {
        MediaKind::Image
    } else if AUDIO_EXTENSIONS.contains(&ext.as_str()) {
        MediaKind::Audio
    } else if VIDEO_EXTENSIONS.contains(&ext.as_str()) {
        MediaKind::Video
    } else {
        MediaKind::Link
    }
}

fn escape_html_attribute(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Raw HTML for audio and video, which markdown has no syntax for.
pub fn media_html(pick: &MediaPick) -> Option<String> {
    let src = escape_html_attribute(&pick.output_path);
    match pick.kind {
        MediaKind::Audio => Some(format!("<audio controls src=\"{src}\"></audio>")),
        MediaKind::Video => Some(format!("<video controls src=\"{src}\"></video>")),
        _ => None,
    }
}

/// The node to insert for a pick: an inline image, an HTML block, or the
/// label as link text. `None` for a link with an empty label, which has no
/// text to carry the link.
pub fn media_node(pick: &MediaPick) -> Option<Arc<Node>> {
    let mut attrs = Map::new();
    let node = if pick.kind == MediaKind::Image {
        attrs.insert("src".into(), Value::from(pick.output_path.as_str()));
        let alt = pick.alt.as_deref().unwrap_or(&pick.label);
        attrs.insert("alt".into(), Value::from(alt));
        JNode::create("image", Some(attrs), None)
    } else if let Some(html) = media_html(pick) {
        attrs.insert("source".into(), Value::from(html));
        JNode::create("htmlBlock", Some(attrs), None)
    } else {
        attrs.insert("href".into(), Value::from(pick.output_path.as_str()));
        let mut text = JNode::text(pick.label.as_str());
        text.marks.push(JMark {
            kind: "link".into(),
            attrs: Some(attrs),
        });
        text
    };
    to_model(&node).ok()
}
