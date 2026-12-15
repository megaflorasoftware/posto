//! Dropping media into the body and dragging nodes around it, ported from
//! `insertMediaAtLocation` and `bodyNodeMoveTransaction` in BodyEditor.tsx
//! and `markdownMediaEditorContent` in markdownMedia.ts.

use super::{run_chain, Command, Content, InsertOptions};
use crate::model::content::create_and_fill;
use crate::model::{Attrs, NodeKind};
use crate::state::{EditorState, Transaction};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaKind {
    Image,
    Audio,
    Video,
    Link,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaLibraryRef {
    pub collection: String,
    #[serde(rename = "entryId")]
    pub entry_id: String,
}

/// A media file picked or dropped for the body (TS `MarkdownMediaPick`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaPick {
    /// The path the document stores.
    pub output_path: String,
    /// The file on disk, when the pick came from one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_path: Option<String>,
    pub label: String,
    pub kind: MediaKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library: Option<MediaLibraryRef>,
}

fn escape_html_attribute(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// `markdownMediaHtml`: the HTML Markdown stores for audio and video.
pub fn media_html(pick: &MediaPick) -> Option<String> {
    let src = escape_html_attribute(&pick.output_path);
    match pick.kind {
        MediaKind::Audio => Some(format!("<audio controls src=\"{src}\"></audio>")),
        MediaKind::Video => Some(format!("<video controls src=\"{src}\"></video>")),
        _ => None,
    }
}

/// `markdownMediaEditorContent`: an inline image, an HTML block for audio
/// and video, or a link with the file's label.
pub fn media_editor_content(pick: &MediaPick) -> Value {
    if pick.kind == MediaKind::Image {
        let alt = pick.alt.clone().unwrap_or_else(|| pick.label.clone());
        return json!({"type": "image", "attrs": {"src": pick.output_path, "alt": alt}});
    }
    if let Some(html) = media_html(pick) {
        return json!({"type": "htmlBlock", "attrs": {"source": html}});
    }
    json!({
        "type": "text",
        "text": pick.label,
        "marks": [{"type": "link", "attrs": {"href": pick.output_path}}],
    })
}

/// Inserts `pick` at `pos`, as a block image when dropped between blocks,
/// and returns the new state and the position for the next pick, so a batch
/// keeps its order.
///
/// Differs from the TypeScript on purpose: there, a block-boundary drop
/// turned audio, video and file links into empty block images, and the next
/// position after a file link landed inside the link. Here only images
/// become block images, and the next position follows the inserted text.
pub fn insert_media_at_location(
    state: &EditorState,
    pick: &MediaPick,
    pos: usize,
    block_boundary: bool,
) -> (EditorState, usize) {
    let mut content = media_editor_content(pick);
    if block_boundary && pick.kind == MediaKind::Image {
        content["type"] = Value::from("blockImage");
    }
    let (_, tr) = run_chain(
        state,
        &[
            Command::Focus { pos: None },
            Command::InsertContentAt {
                from: pos,
                to: pos,
                content: Content::Json(content),
                options: InsertOptions {
                    update_selection: true,
                },
            },
        ],
    );
    let next = match pick.kind {
        MediaKind::Image | MediaKind::Audio | MediaKind::Video => pos + 1,
        MediaKind::Link => pos + pick.label.len(),
    };
    let state = match tr {
        Some(tr) => state.apply(tr),
        None => state.clone(),
    };
    (state, next)
}

/// Node types the body lets you drag.
pub fn is_draggable_body_node(kind: NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::Image
            | NodeKind::BlockImage
            | NodeKind::MdxComponent
            | NodeKind::MdxRawInline
            | NodeKind::HtmlBlock
            | NodeKind::HtmlInline
    )
}

/// `bodyNodeMoveTransaction`: moves the draggable node at `source` to
/// `pos`. Dropped between blocks, an inline node travels in its own
/// paragraph (or takes its sole-child paragraph along).
pub fn body_node_move_transaction(
    state: &EditorState,
    source: usize,
    pos: usize,
    block_boundary: bool,
) -> Option<Transaction> {
    let source_node = state.doc.node_at(source)?.clone();
    if !is_draggable_body_node(source_node.kind) {
        return None;
    }
    let mut from = source;
    let mut to = source + source_node.node_size();
    let mut moved = source_node.clone();
    let resolved = state.doc.resolve(source).ok()?;
    let parent = resolved.parent();
    let sole_child = parent.kind == NodeKind::Paragraph
        && parent.child_count() == 1
        && parent
            .first_child()
            .is_some_and(|first| Arc::ptr_eq(first, &source_node));
    if block_boundary && sole_child {
        from = resolved.before(resolved.depth());
        to = resolved.after(resolved.depth());
        moved = parent.clone();
    } else if block_boundary && source_node.is_inline() {
        moved = create_and_fill(
            NodeKind::Paragraph,
            &Attrs::new(),
            vec![source_node.clone()],
        )?;
    }
    if !block_boundary && source_node.is_block() {
        return None;
    }
    if pos >= from && pos <= to {
        return None;
    }
    let mut tr = state.tr();
    tr.delete(from, to).ok()?;
    let target = tr.mapping.map(pos, 1);
    if block_boundary {
        tr.insert(target, vec![moved]).ok()?;
    } else {
        tr.replace_range_with(target, target, moved).ok()?;
    }
    if !tr.doc_changed() {
        return None;
    }
    tr.scroll_into_view();
    Some(tr)
}
