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
        native.reserve_action::<app::ShowEditor>();
        native.reserve_action::<app::ShowCombined>();
        native.reserve_action::<app::ShowPreview>();
        native.reserve_action::<app::ExpandPane>();
        native.reserve_action::<app::ToggleFullScreen>();
        native.reserve_action::<app::OpenFile>();
        native.reserve_action::<app::OpenRecent>();
        native.reserve_action::<app::OpenSettings>();
        native.reserve_action::<app::CloseWindow>();
        native.reserve_action::<app::NewWindow>();
        native.reserve_action::<app::Quit>();
        Ok(cx.new(|_| Self { page, native }))
    }

    /// Starting a page takes a while, in which Windows hands the window's
    /// messages to GPUI. That must be outside of any update, or GPUI couldn't
    /// handle them, and what's typed meanwhile would be lost.
    #[cfg(target_os = "windows")]
    pub async fn create(cx: &mut AsyncWindowContext) -> anyhow::Result<Entity<Self>> {
        let page = Self::builder().build_as_child(&Parent::of(cx)?)?;
        cx.update(|window, cx| {
            let view = gpui_webview::WebView::new(page, window, cx);
            let view = cx.new(|_| view);
            cx.new(|_| Self { view })
        })
    }

    #[cfg(target_os = "linux")]
    pub fn new(window: &mut Window, cx: &mut App) -> anyhow::Result<Entity<Self>> {
        let view = gpui_webview::WebView::build(Self::builder(), window, cx)?;
        x_errors::outlive_closed_windows();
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

    /// Loads the page it's on again.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        #[cfg(target_os = "macos")]
        let reloaded = self.page.reload();
        #[cfg(not(target_os = "macos"))]
        let reloaded = self.view.read(cx).raw().reload();
        if let Err(error) = reloaded {
            log::error!("could not reload the preview: {error}");
        }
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

    /// Makes that the page's own background, which hides that the page is moved
    /// a moment before what's drawn around it.
    #[cfg(target_os = "macos")]
    pub fn match_background(&self, cx: &mut App) {
        use objc2::rc::Retained;
        use objc2_app_kit::{NSColor, NSColorSpace};
        use wry::WebViewExtMacOS as _;

        let page = self.page.webview();
        // SAFETY: WebKit declares this property as an `NSColor` that may be nil.
        let color: Option<Retained<NSColor>> =
            unsafe { objc2::msg_send![&*page, underPageBackgroundColor] };
        let color =
            color.and_then(|color| color.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace()));
        if let Some(color) = color.filter(|color| color.alphaComponent() == 1.) {
            let color = Rgba {
                r: color.redComponent() as f32,
                g: color.greenComponent() as f32,
                b: color.blueComponent() as f32,
                a: 1.,
            };
            self.set_background(color.into(), cx);
        }
    }
}

/// A window by its handle, to put a page in it outside of any update.
#[cfg(target_os = "windows")]
struct Parent(wry::raw_window_handle::RawWindowHandle);

#[cfg(target_os = "windows")]
impl Parent {
    fn of(cx: &mut AsyncWindowContext) -> anyhow::Result<Self> {
        use wry::raw_window_handle::HasWindowHandle;

        let handle = cx.update(|window, _| {
            HasWindowHandle::window_handle(window).map(|handle| Self(handle.as_raw()))
        })??;
        Ok(handle)
    }
}

#[cfg(target_os = "windows")]
impl wry::raw_window_handle::HasWindowHandle for Parent {
    fn window_handle(
        &self,
    ) -> Result<wry::raw_window_handle::WindowHandle<'_>, wry::raw_window_handle::HandleError> {
        // SAFETY: the handle is only looked up, which fails should the window
        // have closed.
        Ok(unsafe { wry::raw_window_handle::WindowHandle::borrow_raw(self.0) })
    }
}

/// How long a page may take to answer. The largest themes take well under a
/// second, but starting a browser on a slow computer can take a few.
const ANSWER_TIME: std::time::Duration = std::time::Duration::from_secs(20);

/// Runs a script in a page that's never shown, and returns the first message it
/// posts. The page is gone after that.
pub async fn ask_page(
    html: &'static str,
    script: &str,
    cx: &mut AsyncWindowContext,
) -> anyhow::Result<String> {
    use futures::future::{select, Either};

    enum Said {
        Loaded,
        Answer(String),
    }

    let (say, said) = async_channel::unbounded();
    let answer = say.clone();
    let builder = wry::WebViewBuilder::new()
        .with_html(html)
        .with_visible(false)
        .with_incognito(true)
        .with_on_page_load_handler(move |event, _| {
            if matches!(event, wry::PageLoadEvent::Finished) {
                say.try_send(Said::Loaded).ok();
            }
        })
        .with_ipc_handler(move |request| {
            answer.try_send(Said::Answer(request.into_body())).ok();
        });
    #[cfg(target_os = "macos")]
    let page = cx.update(|window, _| builder.build_as_child(window))??;
    #[cfg(target_os = "windows")]
    let page = builder.build_as_child(&Parent::of(cx)?)?;
    #[cfg(target_os = "linux")]
    let page = cx.update(|window, cx| {
        let page = gpui_webview::WebView::build(builder, window, cx);
        x_errors::outlive_closed_windows();
        page
    })??;
    let conversation = async {
        let mut asked = false;
        loop {
            match said.recv().await? {
                Said::Loaded if !asked => {
                    asked = true;
                    #[cfg(target_os = "linux")]
                    page.raw().evaluate_script(script)?;
                    #[cfg(not(target_os = "linux"))]
                    page.evaluate_script(script)?;
                }
                Said::Loaded => {}
                Said::Answer(answer) => return Ok(answer),
            }
        }
    };
    let timer = cx.background_executor().timer(ANSWER_TIME);
    let first = select(Box::pin(conversation), timer).await;
    match first {
        Either::Left((answer, _)) => answer,
        Either::Right(_) => anyhow::bail!("the page didn't answer"),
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

/// GTK ends the program at any X error it didn't expect.
#[cfg(target_os = "linux")]
mod x_errors {
    use std::ffi::c_int;
    use std::sync::OnceLock;
    use x11::xlib::{BadDrawable, BadWindow, Display, XErrorEvent, XSetErrorHandler};

    type Handler = unsafe extern "C" fn(*mut Display, *mut XErrorEvent) -> c_int;

    static GTK: OnceLock<Option<Handler>> = OnceLock::new();

    /// Closing a window closes the page's window inside it, through another
    /// connection than GTK's. What GTK still asks of the page's window then
    /// fails, which must not take the other windows and their edits along.
    /// Call once GTK runs, as it sets its own handler then.
    pub fn outlive_closed_windows() {
        GTK.get_or_init(|| {
            // SAFETY: `handle` may be called at any time from here on.
            unsafe { XSetErrorHandler(Some(handle)) }
        });
    }

    unsafe extern "C" fn handle(display: *mut Display, event: *mut XErrorEvent) -> c_int {
        // SAFETY: Xlib passes a valid event.
        let code = unsafe { (*event).error_code };
        if code == BadWindow || code == BadDrawable {
            log::debug!("ignored an X error ({code}) about a window that has closed");
            return 0;
        }
        match GTK.get().copied().flatten() {
            // SAFETY: the handler this one replaced, with what it was to get.
            Some(gtk) => unsafe { gtk(display, event) },
            None => 0,
        }
    }
}
