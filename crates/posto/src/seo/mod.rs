//! The Search/Socials tab: how the page in the preview would look as a
//! Google result and as Twitter / X and Facebook cards.
//!
//! The cards come from the rendered page's `<head>`, fetched from the dev
//! server, so whatever the layout puts there is what they show. The page is
//! fetched again after each save, which autosave makes shortly after typing.

use crate::theme::{ActiveColors as _, Token};
use crate::ui::preview_image;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Sizable as _};
use gpui_kit::{prelude::*, *};
use posto_backend::devserver::DevServerSession;
use posto_core::project::routes::readable_route;
use posto_core::seo::head::{parse_seo_head, SeoData};
use posto_core::SiteConfig;
use posto_engine::seo_preview::{
    seo_image_source, seo_local_asset, SeoCards, MISSING_DESCRIPTION, MISSING_OG_DESCRIPTION,
    MISSING_OG_TITLE, MISSING_TITLE,
};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

/// Gives the dev server a moment to rebuild after a save before asking for
/// the fresh page.
const REBUILD_DELAY: Duration = Duration::from_millis(500);

/// After a save, when to ask once more. Astro's content layer can take a
/// second or two to see a changed entry, so the first answer may be stale.
const SLOW_REBUILD_DELAY: Duration = Duration::from_millis(1500);

/// What resolves the paths in the page's metadata to files.
#[derive(Clone, Default, PartialEq)]
pub struct SeoSite {
    pub root: String,
    /// Where it keeps its images.
    pub config: Arc<SiteConfig>,
    /// Public base URLs of the site's CDN media sources.
    pub cdn_public_urls: Vec<String>,
    /// Where the site is once published, if that's known.
    pub address: Option<String>,
}

/// The page a fetch is for. A fetch starts when this changes.
#[derive(Clone, PartialEq)]
struct Request {
    route: SharedString,
    port: u16,
    revision: usize,
}

struct Loaded {
    seo: SeoData,
    route: SharedString,
    port: u16,
    card_image: Option<String>,
    /// `None` hides the icon; a missing card image shows "No image".
    has_card_image: bool,
    favicon: Option<String>,
}

pub struct SeoPreview {
    session: Arc<DevServerSession>,
    site: SeoSite,
    /// The page to show, and whether the tab is showing it.
    wanted: Option<Request>,
    /// The page last fetched, or being fetched.
    requested: Option<Request>,
    /// Goes up after a save or a press of Refresh.
    revision: usize,
    /// The revision a save started, which is fetched twice.
    saved_revision: Option<usize>,
    loaded: Option<Loaded>,
    error: Option<SharedString>,
    fetching: Option<Task<()>>,
}

impl SeoPreview {
    pub fn new(session: Arc<DevServerSession>) -> Self {
        Self {
            session,
            site: SeoSite::default(),
            wanted: None,
            requested: None,
            revision: 0,
            saved_revision: None,
            loaded: None,
            error: None,
            fetching: None,
        }
    }

    pub fn set_site(&mut self, site: SeoSite, cx: &mut Context<Self>) {
        if site != self.site {
            if site.root != self.site.root {
                self.loaded = None;
                self.error = None;
            }
            self.site = site;
            self.reload(cx);
        }
    }

    /// The page the tab is about, while it shows; `None` while another tab
    /// shows or no dev server runs.
    pub fn show(&mut self, page: Option<(SharedString, u16)>, cx: &mut Context<Self>) {
        self.wanted = page.map(|(route, port)| Request {
            route,
            port,
            revision: self.revision,
        });
        self.fetch_if_needed(cx);
    }

    /// The open file was saved, so the page may have changed.
    pub fn file_saved(&mut self, cx: &mut Context<Self>) {
        self.saved_revision = Some(self.revision + 1);
        self.reload(cx);
    }

    /// Fetches the page again.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.revision += 1;
        if let Some(wanted) = &mut self.wanted {
            wanted.revision = self.revision;
        }
        self.fetch_if_needed(cx);
    }

    fn fetch_if_needed(&mut self, cx: &mut Context<Self>) {
        let Some(request) = self.wanted.clone() else {
            return;
        };
        if self.requested.as_ref() == Some(&request) {
            return;
        }
        self.requested = Some(request.clone());
        let delays = if self.saved_revision == Some(request.revision) {
            vec![REBUILD_DELAY, SLOW_REBUILD_DELAY]
        } else {
            vec![REBUILD_DELAY]
        };
        let (session, site) = (self.session.clone(), self.site.clone());
        let executor = cx.background_executor().clone();
        // Replacing the task drops a fetch whose answer is no longer wanted.
        self.fetching = Some(cx.spawn(async move |this, cx| {
            for delay in delays {
                executor.timer(delay).await;
                let fetched = executor.spawn({
                    let (session, site, request) = (session.clone(), site.clone(), request.clone());
                    async move { load(&session, &site, &request) }
                });
                let fetched = fetched.await;
                let applied = this.update(cx, |this, cx| {
                    match fetched {
                        Ok(loaded) => {
                            this.loaded = Some(loaded);
                            this.error = None;
                        }
                        Err(error) => this.error = Some(error.into()),
                    }
                    cx.notify();
                });
                if applied.is_err() {
                    return;
                }
            }
            this.update(cx, |this, _| this.fetching = None).ok();
        }));
    }

    fn render_loaded(&self, loaded: &Loaded, window: &mut Window, cx: &mut App) -> Div {
        let cards = SeoCards::new(
            &loaded.seo,
            &loaded.route,
            loaded.port,
            self.site.address.as_deref(),
        );
        let host = cards.url.host.clone();
        let note = cards.twitter_card_note.clone().map(|card| {
            div()
                .pl_1p5()
                .font_weight(FontWeight::NORMAL)
                .text_color(cx.color(Token::TextWarning))
                .child(format!("(twitter:card is \"{card}\")"))
        });
        let image = |large: bool, radius: f32, window: &mut Window, cx: &mut App| {
            card_image(
                loaded.card_image.as_deref(),
                loaded.has_card_image,
                large,
                px(radius - 1.),
                window,
                cx,
            )
        };

        let google = v_flex()
            .max_w(px(600.))
            .px_4()
            .py_3()
            .gap_1()
            .rounded(px(8.))
            .border_1()
            .border_color(cx.color(Token::BackgroundModifierBorder))
            .bg(white())
            .text_color(rgb(0x202124))
            .child(
                h_flex()
                    .gap_2p5()
                    .pb_0p5()
                    .children(loaded.favicon.as_deref().and_then(|favicon| {
                        let source = preview_image(favicon, 64, window, cx).ready()?;
                        Some(
                            div()
                                .flex_none()
                                .size(px(26.))
                                .p_1()
                                .rounded_full()
                                .bg(rgb(0xf1f3f4))
                                .child(img(source).size_full().object_fit(ObjectFit::Contain)),
                        )
                    }))
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(div().text_size(px(13.6)).child(cards.site_name.clone()))
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(rgb(0x4d5156))
                                    .child(cards.url.breadcrumb.clone()),
                            ),
                    ),
            )
            .child(
                div()
                    .text_size(px(18.4))
                    .line_height(relative(1.3))
                    .text_color(rgb(0x1a0dab))
                    .child(text_or_missing(cards.google_title.clone(), MISSING_TITLE)),
            )
            .child(
                div()
                    .text_size(px(13.6))
                    .line_height(relative(1.45))
                    .text_color(rgb(0x4d5156))
                    .child(text_or_missing(
                        cards.google_description.clone(),
                        MISSING_DESCRIPTION,
                    )),
            );

        let twitter_text = || {
            card_text()
                .child(
                    div()
                        .text_size(px(12.8))
                        .text_color(rgb(0x536471))
                        .child(host.clone()),
                )
                .child(
                    div()
                        .text_size(px(14.4))
                        .font_weight(FontWeight::MEDIUM)
                        .line_height(relative(1.3))
                        .child(text_or_missing(cards.card_title.clone(), MISSING_OG_TITLE)),
                )
                .child(card_description(text_or_missing(
                    cards.card_description.clone(),
                    MISSING_OG_DESCRIPTION,
                )))
        };
        let large = card(px(16.), rgb(0xcfd9de))
            .child(image(true, 16., window, cx))
            .child(twitter_text());
        let small = card(px(12.), rgb(0xcfd9de))
            .flex()
            .flex_row()
            .child(image(false, 12., window, cx))
            .child(twitter_text().flex_1());
        let facebook = card(px(0.), rgb(0xdadde1))
            .child(image(true, 1., window, cx))
            .child(
                card_text()
                    .bg(rgb(0xf2f3f5))
                    .child(
                        div()
                            .text_size(px(11.2))
                            .text_color(rgb(0x606770))
                            .child(host.to_uppercase()),
                    )
                    .child(
                        div()
                            .text_size(px(15.2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0x1d2129))
                            .child(text_or_missing(
                                cards.facebook_title.clone(),
                                MISSING_OG_TITLE,
                            )),
                    )
                    .child(card_description(text_or_missing(
                        cards.facebook_description.clone(),
                        MISSING_OG_DESCRIPTION,
                    ))),
            );

        v_flex()
            .gap_4()
            .child(section("Google", None, google, cx))
            .child(section("Twitter / X — large card", note, large, cx))
            .child(section("Twitter / X — small card", None, small, cx))
            .child(section("Facebook / Open Graph", None, facebook, cx))
    }
}

/// Fetches and reads the page, and finds its images. Blocks.
fn load(session: &DevServerSession, site: &SeoSite, request: &Request) -> Result<Loaded, String> {
    let html = session.fetch_page(request.route.to_string())?.html;
    let seo = parse_seo_head(&html);
    let cards = SeoCards::new(&seo, &request.route, request.port, site.address.as_deref());
    let resolve = |src: Option<&str>| {
        let asset = seo_local_asset(
            src,
            &site.root,
            &site.config,
            request.port,
            &site.cdn_public_urls,
        );
        let has_source = asset.path.is_some() || asset.fallback_src.is_some();
        let source = seo_image_source(&asset, |path| Path::new(path).is_file());
        (source, has_source)
    };
    let (card_image, has_card_image) = resolve(cards.card_image.as_deref());
    let (favicon, _) = resolve(Some(&cards.favicon));
    Ok(Loaded {
        seo,
        route: request.route.clone(),
        port: request.port,
        card_image,
        has_card_image,
        favicon,
    })
}

fn text_or_missing(text: Option<String>, missing: &'static str) -> AnyElement {
    match text {
        Some(text) => div().child(text).into_any_element(),
        None => div()
            .italic()
            .text_color(rgb(0xb04a3a))
            .child(missing)
            .into_any_element(),
    }
}

/// A titled group of one card. The cards keep the light colors of the real
/// surfaces whatever the app's appearance.
fn section(
    title: &'static str,
    note: Option<Div>,
    content: impl IntoElement,
    cx: &App,
) -> impl IntoElement {
    v_flex()
        .gap_1p5()
        .child(
            h_flex()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(cx.color(Token::TextMuted))
                .child(title.to_uppercase())
                .children(note),
        )
        .child(content)
}

fn card(radius: Pixels, border: Rgba) -> Div {
    div()
        .max_w(px(480.))
        .overflow_hidden()
        .rounded(radius)
        .border_1()
        .border_color(border)
        .bg(white())
        .text_color(rgb(0x0f1419))
}

fn card_text() -> Div {
    v_flex()
        .min_w_0()
        .px_3()
        .py(px(9.6))
        .gap(px(2.4))
        .justify_center()
}

fn card_description(text: AnyElement) -> Div {
    div()
        .text_size(px(13.6))
        .line_height(relative(1.35))
        .text_color(rgb(0x536471))
        .child(text)
}

/// The card's picture: wide on the large cards, square on the small one.
fn card_image(
    source: Option<&str>,
    has_source: bool,
    large: bool,
    radius: Pixels,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let frame = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .bg(rgb(0xe7ecf0))
        .text_color(rgb(0x536471))
        .text_size(px(12.8))
        // Children aren't clipped to their card's rounded corners, so the
        // picture rounds its own.
        .map(|frame| match large {
            true => frame.w_full().aspect_ratio(1.91).rounded_t(radius),
            false => frame.w(px(96.)).min_h(px(96.)).rounded_l(radius),
        });
    let image = source.and_then(|source| preview_image(source, 640, window, cx).ready());
    match image {
        Some(image) => frame.child(
            img(image)
                .size_full()
                .map(|image| match large {
                    true => image.rounded_t(radius),
                    false => image.rounded_l(radius),
                })
                .object_fit(ObjectFit::Cover)
                .with_fallback(|| div().into_any_element()),
        ),
        // While an image loads, or when it can't be read, the frame stays
        // empty; only a page without one says so.
        None if has_source => frame,
        None => frame.child("No image"),
    }
}

impl Render for SeoPreview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let route = self
            .wanted
            .as_ref()
            .map(|wanted| readable_route(&wanted.route))
            .unwrap_or_default();
        let loaded = self
            .loaded
            .as_ref()
            .map(|loaded| self.render_loaded(loaded, window, cx));
        div()
            .id("seo-preview")
            .size_full()
            .overflow_y_scroll()
            .child(
                v_flex()
                    .p_3()
                    .gap_4()
                    .child(
                        h_flex()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_xs()
                                    .text_color(cx.color(Token::TextMuted))
                                    .child(route),
                            )
                            .child(
                                Button::new("refresh-seo")
                                    .ghost()
                                    .xsmall()
                                    .label("Refresh")
                                    .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                            ),
                    )
                    .children(self.error.clone().map(|error| {
                        Alert::warning(
                            "seo-error",
                            format!("Could not load page metadata: {error}"),
                        )
                    }))
                    .children(loaded),
            )
    }
}
