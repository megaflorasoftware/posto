use crate::backend::backend;
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon};
use gpui_kit::{prelude::*, IntoElement, *};
use posto_backend::fs::image_thumbnail;
use posto_core::media::sources::is_remote_media_url;
use std::future::Future;
use std::path::PathBuf;
use std::time::SystemTime;

/// A small preview of an image file, or of an image on the web.
///
/// Fills its parent. Until the preview is ready, and when there isn't one, it
/// shows a picture icon.
#[derive(IntoElement)]
pub struct Thumbnail {
    path: Option<String>,
    /// The longest side to prepare, in image pixels.
    resolution: u32,
    fit: ObjectFit,
}

impl Thumbnail {
    pub fn new(path: Option<String>, resolution: u32) -> Self {
        Self {
            path,
            resolution,
            fit: ObjectFit::Cover,
        }
    }

    /// Shows the whole image instead of filling the space.
    pub fn contain(mut self) -> Self {
        self.fit = ObjectFit::Contain;
        self
    }
}

pub enum ImagePreview {
    /// A file's preview, or an image on the web.
    Ready(ImageSource),
    /// The file's preview is being made.
    Loading,
    /// There is no such file.
    Missing,
}

impl ImagePreview {
    pub fn ready(self) -> Option<ImageSource> {
        match self {
            Self::Ready(source) => Some(source),
            Self::Loading | Self::Missing => None,
        }
    }
}

pub fn preview_image(
    path: &str,
    resolution: u32,
    window: &mut Window,
    cx: &mut App,
) -> ImagePreview {
    if is_remote_media_url(path) {
        return ImagePreview::Ready(SharedString::from(path.to_string()).into());
    }
    // A changed file is a new source, so its preview is made again.
    let modified = std::fs::metadata(path).and_then(|file| file.modified());
    let Ok(modified) = modified else {
        return ImagePreview::Missing;
    };
    window
        .use_asset::<Preview>(&(path.to_string(), resolution, modified), cx)
        .map_or(ImagePreview::Loading, |preview| {
            ImagePreview::Ready(preview.into())
        })
}

impl RenderOnce for Thumbnail {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let source = self
            .path
            .and_then(|path| preview_image(&path, self.resolution, window, cx).ready());
        let color = cx.theme().muted_foreground;
        let placeholder = move || {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new(IconName::Image).text_color(color))
                .into_any_element()
        };
        match source {
            Some(source) => img(source)
                .size_full()
                .object_fit(self.fit)
                .with_fallback(placeholder)
                .into_any_element(),
            None => placeholder(),
        }
    }
}

enum Preview {}

impl Asset for Preview {
    type Source = (String, u32, SystemTime);
    type Output = PathBuf;

    fn load(
        (path, resolution, _): Self::Source,
        cx: &mut App,
    ) -> impl Future<Output = PathBuf> + Send + 'static {
        let backend = backend(cx);
        cx.background_executor().spawn(async move {
            // Formats the thumbnailer can't read may still display as they are.
            image_thumbnail(&backend, path.clone(), resolution, resolution)
                .map_or_else(|_| path.into(), PathBuf::from)
        })
    }
}
