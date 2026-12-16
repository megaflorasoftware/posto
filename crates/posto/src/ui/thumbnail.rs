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
    /// Said instead of the icon when there's no image to show.
    missing: Option<SharedString>,
}

impl Thumbnail {
    pub fn new(path: Option<String>, resolution: u32) -> Self {
        Self {
            path,
            resolution,
            fit: ObjectFit::Cover,
            missing: None,
        }
    }

    /// Says this, rather than showing an icon, when there is no image or it
    /// can't be shown.
    pub fn missing_text(mut self, text: impl Into<SharedString>) -> Self {
        self.missing = Some(text.into());
        self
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
        let preview = self
            .path
            .map(|path| preview_image(&path, self.resolution, window, cx));
        let color = cx.theme().muted_foreground;
        let (missing, missing_text) = (self.missing.clone(), self.missing);
        let placeholder = move |gone: Option<SharedString>| {
            let face = match gone {
                Some(text) => div().text_xs().child(text).into_any_element(),
                None => Icon::new(IconName::Image).into_any_element(),
            };
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(color)
                .child(face)
                .into_any_element()
        };
        match preview {
            Some(ImagePreview::Ready(source)) => img(source)
                .size_full()
                .object_fit(self.fit)
                .with_fallback(move || placeholder(missing.clone()))
                .into_any_element(),
            Some(ImagePreview::Loading) => placeholder(None),
            Some(ImagePreview::Missing) | None => placeholder(missing_text),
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
