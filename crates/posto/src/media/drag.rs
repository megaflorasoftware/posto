use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{prelude::*, *};
use posto_engine::media::media_browser::{MarkdownMediaPick, MediaDragItem, MediaDragSelection};
use posto_richtext::markdown::media::MediaKind;
use std::rc::Rc;

/// Media being dragged out of the sidebar, to a folder, a field or the body.
#[derive(Clone)]
pub struct MediaDrag(Rc<DragContents>);

pub struct DragContents {
    pub selection: MediaDragSelection,
    /// The sidebar tab it came from. Folders only take items from their own.
    pub scope: String,
    /// The library and entry it is, when it's a single library image.
    pub entry: Option<(String, String)>,
}

impl MediaDrag {
    pub fn new(contents: DragContents) -> Self {
        Self(Rc::new(contents))
    }

    /// An image dragged out of the body, which a field can also show.
    pub fn body_image(src: &str, alt: &str, label: &str) -> Self {
        Self::new(DragContents {
            selection: MediaDragSelection {
                media: vec![MarkdownMediaPick {
                    output_path: src.to_string(),
                    source_path: None,
                    label: label.to_string(),
                    kind: MediaKind::Image,
                    alt: Some(alt.to_string()),
                }],
                items: vec![MediaDragItem {
                    id: src.to_string(),
                    kind: Some(MediaKind::Image),
                }],
                from_sidebar: false,
            },
            scope: String::new(),
            entry: None,
        })
    }
}

impl std::ops::Deref for MediaDrag {
    type Target = DragContents;

    fn deref(&self) -> &DragContents {
        &self.0
    }
}

/// The label that follows the pointer.
impl Render for MediaDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let items = &self.selection.items;
        let label = match (items.as_slice(), self.selection.media.as_slice()) {
            ([_], [media]) => media.label.clone(),
            ([item], _) if item.kind.is_none() => "1 folder".to_string(),
            ([item], _) => item.id.rsplit('/').next().unwrap_or_default().to_string(),
            _ => format!("{} items", items.len()),
        };
        let icon = if items.iter().all(|item| item.kind.is_none()) {
            IconName::Folder
        } else if items.iter().all(|item| item.kind == Some(MediaKind::Image)) {
            IconName::Image
        } else {
            IconName::Blocks
        };
        drag_label(icon, label, cx)
    }
}

fn drag_label(icon: IconName, label: impl Into<SharedString>, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    h_flex()
        .max_w(px(240.))
        .gap_1p5()
        .px_2p5()
        .py_1p5()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.primary)
        .bg(theme.popover)
        .text_color(theme.popover_foreground)
        .shadow_md()
        .text_sm()
        .font_weight(FontWeight::MEDIUM)
        .child(Icon::new(icon).small())
        .child(div().truncate().child(label.into()))
}
