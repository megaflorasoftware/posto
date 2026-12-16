//! The system web view showing the site.
//!
//! On macOS GPUI composites it with its own content, so menus and dialogs draw
//! over the page. Elsewhere it is a child window above everything GPUI draws.

use gpui_kit::{prelude::*, *};

pub struct WebPreview {
    #[cfg(target_os = "macos")]
    page: wry::WebView,
    #[cfg(target_os = "macos")]
    native: NativeView,
    #[cfg(not(target_os = "macos"))]
    view: Entity<gpui_webview::WebView>,
}

impl WebPreview {
    /// The page covers whatever GPUI draws in its place.
    pub const ALWAYS_ON_TOP: bool = cfg!(not(target_os = "macos"));

    #[cfg(target_os = "macos")]
    pub fn new(window: &mut Window, cx: &mut App) -> anyhow::Result<Entity<Self>> {
        use crate::app;
        use std::ptr::NonNull;
        use wry::WebViewExtMacOS as _;

        let page = Self::builder().build_as_child(window)?;
        let view = page.webview();
        view.removeFromSuperview();
        // SAFETY: the web view is a live NSView that `page` keeps alive, and the
        // line above took it out of the hierarchy wry had put it in.
        let native = unsafe { NativeView::new(NonNull::from(&*view).cast(), window, cx)? };
        // These must work while the page has the keyboard, whatever it does with them.
        native.reserve_action::<app::ToggleSidebar>();
        native.reserve_action::<app::ToggleFullscreenEditor>();
        native.reserve_action::<app::OpenFile>();
        native.reserve_action::<app::OpenRecent>();
        native.reserve_action::<app::OpenSettings>();
        native.reserve_action::<app::CloseWindow>();
        native.reserve_action::<app::NewWindow>();
        native.reserve_action::<app::Quit>();
        Ok(cx.new(|_| Self { page, native }))
    }

    #[cfg(not(target_os = "macos"))]
    pub fn new(window: &mut Window, cx: &mut App) -> anyhow::Result<Entity<Self>> {
        let view = gpui_webview::WebView::build(Self::builder(), window, cx)?;
        let view = cx.new(|_| view);
        Ok(cx.new(|_| Self { view }))
    }

    fn builder() -> wry::WebViewBuilder<'static> {
        wry::WebViewBuilder::new()
            .with_url("about:blank")
            .with_devtools(cfg!(debug_assertions))
            .with_back_forward_navigation_gestures(true)
    }

    pub fn load(&mut self, url: &str, cx: &mut Context<Self>) {
        #[cfg(target_os = "macos")]
        if let Err(error) = self.page.load_url(url) {
            log::error!("could not load the preview: {error}");
        }
        #[cfg(not(target_os = "macos"))]
        self.view.update(cx, |view, _| view.load_url(url));
        cx.notify();
    }

    /// Hides the page while something else takes its place. On macOS a page
    /// that isn't drawn is hidden already.
    pub fn set_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        #[cfg(not(target_os = "macos"))]
        self.view.update(cx, |view, _| match shown {
            true => view.show(),
            false => view.hide(),
        });
        #[cfg(target_os = "macos")]
        let _ = shown;
        cx.notify();
    }

    /// Shown where the page hasn't caught up with a resize yet.
    #[cfg(target_os = "macos")]
    pub fn set_background(&self, color: Hsla, cx: &mut App) {
        self.native.set_background(color, cx);
    }
}

impl Render for WebPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        #[cfg(target_os = "macos")]
        return div().size_full().child(self.native.clone());
        #[cfg(not(target_os = "macos"))]
        return div().size_full().child(self.view.clone());
    }
}
