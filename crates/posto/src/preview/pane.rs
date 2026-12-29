use super::browser::BrowserToolbar;
use super::page_width::{device_buttons, fitted, resizable, PageWidth};
use super::{DevServer, ServerStatus, SetupStep, StepId, StepStatus, WebPreview};
use crate::seo::{SeoPreview, SeoSite};
use crate::theme::{ActiveColors as _, Token, GUTTER};
use crate::ui::{icon_button, icon_toggle, pane_frame};
use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _};
use gpui_kit::{prelude::*, *};
use posto_backend::devserver::DevServerSession;
use posto_core::project::routes::{readable_route, routes_equal, FileRoute};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long a page can take before it's no longer counted on. The page may have
/// given up without saying so.
const LOADING_TIMEOUT: Duration = Duration::from_secs(20);

pub enum PreviewEvent {
    /// The user followed a link in the page.
    RouteOpened(String),
    /// [`PreviewPane::leaving_for`] changed.
    Leaving,
    /// The site's dev server runs, perhaps again.
    ServerStarted,
    /// The user trusts the site.
    Trusted,
    /// The user wants to see the file, given in full, that keeps the site's
    /// dev server from starting.
    OpenFailed(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PreviewTab {
    Site,
    Seo,
}

pub struct PreviewPane {
    server: Entity<DevServer>,
    /// Port of the server the page was loaded from.
    port: Option<u16>,
    tab: PreviewTab,
    /// Where the site is once published, if that's known.
    host: Option<SharedString>,
    /// The route the open file implies.
    route: SharedString,
    /// Where the open file's page may be, for once there's a server to ask.
    wanted: Vec<FileRoute>,
    /// The route the page is really on, once the dev server has served one.
    served_route: Option<SharedString>,
    /// The route it's loading.
    coming: Option<String>,
    /// Stops counting on it.
    giving_up: Option<Task<()>>,
    page: Option<Entity<WebPreview>>,
    page_width: Entity<PageWidth>,
    /// The empty space left of the frame.
    margin: Pixels,
    #[cfg(target_os = "windows")]
    creating_page: Option<Task<()>>,
    seo: Entity<SeoPreview>,
    page_error: Option<SharedString>,
    /// Something is drawn where the page is, or nothing is: this pane is
    /// out of the window.
    covered: bool,
    /// The failed server's output, once asked for.
    logs: Option<SharedString>,
    route_check: Option<Task<()>>,
    following: Option<Task<()>>,
}

impl EventEmitter<PreviewEvent> for PreviewPane {}

impl PreviewPane {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let server = cx.new(DevServer::new);
        cx.observe_in(&server, window, Self::server_changed)
            .detach();
        let page_width = cx.new(|_| PageWidth::default());
        cx.observe(&page_width, |_, _, cx| cx.notify()).detach();
        let session = server.read(cx).session().clone();
        let seo = cx.new(|_| SeoPreview::new(session));
        Self {
            server,
            port: None,
            tab: PreviewTab::Site,
            host: None,
            route: "/".into(),
            wanted: Vec::new(),
            served_route: None,
            coming: None,
            giving_up: None,
            page: None,
            page_width,
            margin: GUTTER,
            #[cfg(target_os = "windows")]
            creating_page: None,
            seo,
            page_error: None,
            covered: false,
            logs: None,
            route_check: None,
            following: None,
        }
    }

    /// Sets the empty space left of the frame for the next frame.
    pub fn set_margin(&mut self, margin: Pixels) {
        self.margin = margin;
    }

    /// Says how wide the frame will be once this pane stops moving, if it is,
    /// for the page to be ready for it. Call it for each frame.
    pub fn expect_width(&self, coming: Option<Pixels>, cx: &mut App) {
        self.page_width.update(cx, |width, _| width.expect(coming));
    }

    /// Says whether the page is shown without the editor beside it. Call it
    /// after [`Self::expect_width`], for each frame.
    pub fn set_alone(&self, alone: bool, cx: &mut App) {
        let glide = !cx.reduce_motion();
        self.page_width
            .update(cx, |width, _| width.set_alone(alone, glide, Instant::now()));
    }

    /// Sets whether the page's edges can be dragged, from the next frame on.
    pub fn set_draggable(&self, draggable: bool, cx: &mut App) {
        self.page_width
            .update(cx, |width, _| width.set_draggable(draggable));
    }

    /// Restarts the dev server, as after switching branches.
    pub fn restart_server(&mut self, cx: &mut Context<Self>) {
        self.server.update(cx, |server, cx| server.restart(cx));
    }

    /// Starts over at the root of another site.
    pub fn open_site(&mut self, root: String, cx: &mut Context<Self>) {
        self.leave_page(cx);
        self.server.update(cx, |server, cx| server.start(root, cx));
    }

    /// Is done with the site's page. Every site is previewed at the same address,
    /// so one left there would come back as soon as the next site's server is
    /// up, at the route it had.
    fn leave_page(&mut self, cx: &mut Context<Self>) {
        self.route = "/".into();
        self.wanted.clear();
        self.served_route = None;
        self.route_check = None;
        self.following = None;
        self.set_coming(None, cx);
        self.page = None;
        // The next page is loaded once there's a server for it.
        self.port = None;
        cx.notify();
    }

    pub fn close_site(&mut self, cx: &mut Context<Self>) {
        self.leave_page(cx);
        self.server.update(cx, |server, cx| server.stop(cx));
    }

    /// What the Search/Socials tab needs to find the page's images.
    pub fn set_seo_site(&mut self, site: SeoSite, cx: &mut Context<Self>) {
        self.seo.update(cx, |seo, cx| seo.set_site(site, cx));
    }

    /// Shows pages as at this host.
    pub fn set_host(&mut self, host: Option<String>, cx: &mut Context<Self>) {
        let host = host.map(SharedString::from);
        if self.host != host {
            self.host = host;
            cx.notify();
        }
    }

    /// The open file was saved, so its page may read differently now.
    pub fn file_saved(&mut self, cx: &mut Context<Self>) {
        self.seo.update(cx, SeoPreview::file_saved);
    }

    /// Files of the site changed. A dev server tells its pages itself, but one
    /// that a file kept from starting has to be started again.
    pub fn files_changed(&mut self, paths: &[String], cx: &mut Context<Self>) {
        let failed = self.server.read(cx).failed_file();
        if failed.is_some_and(|failed| paths.contains(&failed)) {
            self.logs = None;
            self.server.update(cx, |server, cx| server.restart(cx));
            return;
        }
        let session = self.server.read(cx).session();
        if self.port.is_none() || !session.serves_files() {
            return;
        }
        if let Some(page) = &self.page {
            page.update(cx, |page, cx| page.reload(cx));
        }
        self.seo.update(cx, |seo, cx| seo.reload(cx));
    }

    fn set_tab(&mut self, tab: PreviewTab, cx: &mut Context<Self>) {
        self.tab = tab;
        self.update_page_shown(cx);
        cx.notify();
    }

    /// Whether a dialog or a menu is open over the page, or the pane
    /// isn't in the window at all. Where the page is always on top it makes
    /// way, or what's there couldn't be seen or used.
    pub fn set_covered(&mut self, covered: bool, cx: &mut Context<Self>) {
        if WebPreview::ALWAYS_ON_TOP && self.covered != covered {
            self.covered = covered;
            self.update_page_shown(cx);
        }
    }

    fn page_shown(&self) -> bool {
        self.tab == PreviewTab::Site && self.port.is_some() && !self.covered
    }

    fn update_page_shown(&self, cx: &mut Context<Self>) {
        let shown = self.page_shown();
        if let Some(page) = &self.page {
            page.update(cx, |page, cx| page.set_shown(shown, cx));
        }
    }

    fn server_changed(
        &mut self,
        server: Entity<DevServer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let port = server.read(cx).status().port();
        if port != self.port {
            self.port = port;
            self.served_route = None;
            self.following = None;
            self.logs = None;
            if port.is_some() {
                self.navigate(self.route.clone(), window, cx);
                self.follow_page(cx);
                let wanted = std::mem::take(&mut self.wanted);
                self.show_file(wanted, window, cx);
                cx.emit(PreviewEvent::ServerStarted);
            }
            self.update_page_shown(cx);
        }
        cx.notify();
    }

    /// Loads a route even if it is already the current one, because the page
    /// may have moved on by itself.
    fn navigate(&mut self, route: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        self.route = route.clone();
        cx.notify();
        let Some(port) = self.port else { return };
        if self.page.is_none() {
            #[cfg(target_os = "windows")]
            return self.create_page(window, cx);
            #[cfg(not(target_os = "windows"))]
            {
                let page = WebPreview::new(window, cx);
                self.page_created(page, cx);
            }
        }
        if let Some(page) = &self.page {
            #[cfg(target_os = "macos")]
            {
                let background = cx.color(Token::BackgroundPrimary);
                page.update(cx, |page, cx| page.set_background(background, cx));
            }
            let url = self.server.read(cx).session().page_url(port, &route);
            page.update(cx, |page, cx| page.load(&url, cx));
        }
    }

    fn page_created(&mut self, page: anyhow::Result<Entity<WebPreview>>, cx: &mut Context<Self>) {
        match page {
            Ok(page) => {
                let shown = self.page_shown();
                page.update(cx, |page, cx| page.set_shown(shown, cx));
                self.page = Some(page);
            }
            Err(error) => {
                self.page_error = Some(format!("Could not create the preview: {error}").into());
            }
        }
    }

    /// Creates the page, then goes to what is the current route by then.
    #[cfg(target_os = "windows")]
    fn create_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.creating_page.is_some() || self.page_error.is_some() {
            return;
        }
        self.creating_page = Some(cx.spawn_in(window, async move |this, cx| {
            let page = WebPreview::create(cx).await;
            this.update_in(cx, |this, window, cx| {
                this.creating_page = None;
                this.page_created(page, cx);
                if this.page.is_some() {
                    this.navigate(this.route.clone(), window, cx);
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Shows the page of an opened file: the first of these that the running
    /// server has. When it has none of them, the preview stays where it is, and
    /// also when it shows one of them already.
    pub fn show_file(
        &mut self,
        pages: Vec<FileRoute>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.route_check = None;
        self.wanted.clear();
        let shown = |page: &FileRoute| routes_equal(&page.route, &self.route);
        if pages.is_empty() || pages.iter().any(shown) {
            return;
        }
        if self.port.is_none() {
            match pages.first() {
                Some(page) if page.certain => self.route = page.route.clone().into(),
                _ => self.wanted = pages,
            }
            cx.notify();
            return;
        }
        let session = self.server.read(cx).session().clone();
        let served = cx.background_executor().spawn(async move {
            pages.into_iter().find_map(|page| {
                let served = session.fetch_page(page.route.clone()).ok()?.route;
                // A page that isn't there may lead to one that is.
                (page.certain || routes_equal(&served, &page.route)).then_some(served)
            })
        });
        self.route_check = Some(cx.spawn_in(window, async move |this, cx| {
            if let Some(route) = served.await {
                this.update_in(cx, |this, window, cx| {
                    this.navigate(route.into(), window, cx)
                })
                .ok();
            }
        }));
    }

    /// Goes to one of the site's pages, unless it's there.
    pub fn open_page(&mut self, route: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        self.route_check = None;
        if !routes_equal(&route, &self.route) {
            self.navigate(route, window, cx);
        }
    }

    /// The route of the page shown, once there's a server for it.
    pub fn page(&self) -> Option<SharedString> {
        self.port.map(|_| self.route.clone())
    }

    pub fn session(&self, cx: &App) -> Arc<DevServerSession> {
        self.server.read(cx).session().clone()
    }

    /// Where the user is going inside the page, until the page is there.
    pub fn leaving_for(&self) -> Option<&str> {
        let coming = self.coming.as_deref()?;
        // Otherwise it was sent there, or is only reloading.
        (!routes_equal(coming, &self.route)).then_some(coming)
    }

    fn set_coming(&mut self, coming: Option<String>, cx: &mut Context<Self>) {
        if self.coming == coming {
            return;
        }
        self.giving_up = coming.is_some().then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(LOADING_TIMEOUT).await;
                this.update(cx, |this, cx| {
                    this.coming = None;
                    cx.emit(PreviewEvent::Leaving);
                })
                .ok();
            })
        });
        self.coming = coming;
        cx.emit(PreviewEvent::Leaving);
    }

    /// Notices when the user moves around inside the page. It's in another
    /// process, but gets its pages through the server's proxy.
    fn follow_page(&mut self, cx: &mut Context<Self>) {
        let session = self.server.read(cx).session().clone();
        // One waiting is enough to look again.
        let (changed, changes) = async_channel::bounded(1);
        session.on_route_change(move || {
            changed.try_send(()).ok();
        });
        self.set_coming(None, cx);
        self.following = Some(cx.spawn(async move |this, cx| {
            let mut last = None;
            loop {
                let routes = session.routes();
                let handled = this.update(cx, |this, cx| {
                    if let Some(route) = routes.shown.clone().filter(|_| routes.shown != last) {
                        this.served_route = Some(route.clone().into());
                        if !routes_equal(&route, &this.route) {
                            this.route = route.clone().into();
                            cx.emit(PreviewEvent::RouteOpened(route));
                        }
                        cx.notify();
                    }
                    this.set_coming(routes.coming, cx);
                });
                last = routes.shown;
                if handled.is_err() || changes.recv().await.is_err() {
                    return;
                }
            }
        }));
    }

    fn render_views(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = |id, icon, label, tab, cx: &mut Context<Self>| {
            icon_toggle(id, icon, label, self.tab == tab, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.set_tab(tab, cx)))
        };
        h_flex()
            .flex_none()
            .gap_0p5()
            .child(view(
                "show-site",
                IconName::Eye,
                "Preview",
                PreviewTab::Site,
                cx,
            ))
            .child(view(
                "show-seo",
                IconName::Search,
                "Search/Socials",
                PreviewTab::Seo,
                cx,
            ))
    }

    /// The browser window around `page`, with some room around it.
    fn render_window(&mut self, page: AnyElement, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.color(Token::TextMuted);
        let in_setup = matches!(self.server.read(cx).status(), ServerStatus::Setup { .. });
        let refresh = icon_button("restart-preview", IconName::RotateCw, "Restart Preview")
            .text_color(muted)
            .disabled(in_setup)
            .on_click(cx.listener(|this, _, _, cx| {
                this.server.update(cx, |server, cx| server.restart(cx))
            }));
        let home = icon_button("preview-home", IconName::House, "Return to site root")
            .text_color(muted)
            .disabled(self.port.is_none())
            .on_click(cx.listener(|this, _, window, cx| {
                this.served_route = Some("/".into());
                this.navigate("/".into(), window, cx)
            }));
        let page_width = self.page_width.read(cx);
        // During a resize, the address makes way for the page's size.
        let (host, route) = match page_width.dragged_size() {
            Some(size) => (None, size),
            None => (
                self.host.clone().filter(|_| !page_width.is_narrow()),
                self.served_route
                    .clone()
                    .unwrap_or_else(|| self.route.clone()),
            ),
        };
        let toolbar = BrowserToolbar {
            views: self.render_views(cx).into_any_element(),
            home: home.into_any_element(),
            host,
            route: readable_route(&route).into(),
            refresh: refresh.into_any_element(),
            devices: device_buttons(&self.page_width, cx).into_any_element(),
        };
        let page = fitted(&self.page_width, page, cx);
        let backdrop = cx.color(Token::BackgroundSecondary);
        // A page that is always on top would cover rounded corners.
        let round = !WebPreview::ALWAYS_ON_TOP;
        let window = pane_frame(toolbar.render(cx), page, backdrop, round, cx);
        div()
            .size_full()
            .p(GUTTER)
            .pl(self.margin)
            .bg(backdrop)
            .child(resizable(&self.page_width, window, cx))
    }

    fn render_page(&self, cx: &mut Context<Self>) -> AnyElement {
        if let Some(error) = &self.page_error {
            return placeholder()
                .child(Alert::error("preview-error", error.clone()))
                .into_any_element();
        }
        match self.server.read(cx).status().clone() {
            ServerStatus::Idle => div().into_any_element(),
            ServerStatus::Untrusted => placeholder()
                .child(
                    Button::new("trust")
                        .primary()
                        .small()
                        .label("Trust site")
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(PreviewEvent::Trusted))),
                )
                .into_any_element(),
            ServerStatus::Setup {
                steps,
                awaiting_install,
            } => self
                .render_setup(&steps, awaiting_install, cx)
                .into_any_element(),
            ServerStatus::Running { .. } => div()
                .size_full()
                .children(self.page.clone())
                .into_any_element(),
        }
    }

    fn render_setup(
        &self,
        steps: &[SetupStep],
        awaiting_install: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let muted = cx.color(Token::TextMuted);
        let failed = steps.iter().any(|step| step.status == StepStatus::Error);
        let server_failed = steps
            .iter()
            .any(|step| step.id == StepId::Server && step.status == StepStatus::Error);
        placeholder()
            .child(
                v_flex()
                    .gap_2()
                    .w(px(380.))
                    .max_w_full()
                    .children(steps.iter().map(|step| {
                        let icon = match step.status {
                            StepStatus::Active => Spinner::new().small().into_any_element(),
                            StepStatus::Done => Icon::new(IconName::Check)
                                .small()
                                .text_color(cx.color(Token::TextSuccess))
                                .into_any_element(),
                            StepStatus::Error => Icon::new(IconName::X)
                                .small()
                                .text_color(cx.color(Token::TextError))
                                .into_any_element(),
                            StepStatus::Pending => div().into_any_element(),
                        };
                        h_flex()
                            .gap_2()
                            .text_sm()
                            .items_start()
                            .when(step.status == StepStatus::Pending, |row| {
                                row.text_color(muted)
                            })
                            .child(h_flex().flex_none().size_5().justify_center().child(icon))
                            .child(div().flex_none().child(step.label.clone()))
                            .children(step.detail.clone().map(|detail| {
                                let color = if step.status == StepStatus::Error {
                                    cx.color(Token::TextError)
                                } else {
                                    muted
                                };
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_right()
                                    .text_color(color)
                                    .child(detail)
                            }))
                    })),
            )
            .when(awaiting_install, |pane| {
                pane.child(
                    Button::new("install")
                        .primary()
                        .small()
                        .label("Install")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.server.update(cx, |server, cx| server.install(cx))
                        })),
                )
            })
            .when(failed, |pane| {
                let file = self.server.read(cx).failed_file();
                let open = file.map(|file| {
                    let name = file.rsplit('/').next().unwrap_or(&file).to_string();
                    Button::new("open-failed")
                        .primary()
                        .small()
                        .label(format!("Open {name}"))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(PreviewEvent::OpenFailed(file.clone()))
                        }))
                });
                let waits = open.is_some();
                pane.child(
                    h_flex().gap_2().children(open).child(
                        Button::new("retry")
                            .small()
                            .label("Retry")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.server.update(cx, |server, cx| server.restart(cx))
                            })),
                    ),
                )
                .when(waits, |pane| {
                    pane.child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child("The preview starts again once the file is saved."),
                    )
                })
            })
            // There is output only once the server has been launched.
            .when(server_failed, |pane| pane.child(self.render_logs(cx)))
    }

    fn render_logs(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(logs) = self.logs.clone() else {
            return Button::new("show-logs")
                .ghost()
                .small()
                .label("Show info for developers")
                .on_click(cx.listener(|this, _, _, cx| {
                    let lines = this.server.read(cx).session().get_dev_server_logs();
                    this.logs = Some(lines.join("\n").into());
                    cx.notify();
                }))
                .into_any_element();
        };
        let text = if logs.is_empty() {
            "The dev server produced no output.".into()
        } else {
            logs.clone()
        };
        div()
            .relative()
            .w_full()
            .max_w(px(720.))
            .child(
                div()
                    .id("dev-server-logs")
                    .max_h(px(320.))
                    .overflow_y_scroll()
                    .p_3()
                    .rounded(cx.radius())
                    .border_1()
                    .border_color(cx.color(Token::BackgroundModifierBorder))
                    .bg(cx.color(Token::BackgroundPrimaryAlt))
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_xs()
                    .child(text),
            )
            .child(div().absolute().top_2().right_2().child(
                icon_button("copy-logs", IconName::Copy, "Copy logs").on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(logs.to_string()))
                }),
            ))
            .into_any_element()
    }
}

/// Centered content for a pane with nothing to show yet.
fn placeholder() -> Div {
    v_flex()
        .size_full()
        .p_6()
        .gap_4()
        .items_center()
        .justify_center()
}

impl Render for PreviewPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let gliding = self
            .page_width
            .update(cx, |width, _| width.advance(Instant::now()));
        if gliding {
            window.request_animation_frame();
        }
        #[cfg(target_os = "macos")]
        if self.page_width.read(cx).is_changing() {
            if let Some(page) = &self.page {
                page.update(cx, |page, cx| page.match_background(cx));
            }
        }
        let content = match self.tab {
            PreviewTab::Site => self.render_page(cx),
            PreviewTab::Seo if self.port.is_some() => self.seo.clone().into_any_element(),
            PreviewTab::Seo => placeholder()
                .text_sm()
                .text_color(cx.color(Token::TextMuted))
                .child("Search/social previews need the dev server running.")
                .into_any_element(),
        };
        let seo_page = self
            .port
            .filter(|_| self.tab == PreviewTab::Seo)
            .map(|port| (self.route.clone(), port));
        self.seo.update(cx, |seo, cx| seo.show(seo_page, cx));
        self.render_window(content, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::{PreviewEvent, PreviewPane, ServerStatus};
    use gpui_kit::component::Root;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{prelude::*, TestAppContext};
    use std::cell::Cell;
    use std::rc::Rc;

    #[gpui_kit::test]
    fn a_site_that_isnt_trusted_only_gets_a_button(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::backend::init_in(&dir.path().join("app"), cx);
        });
        let root = dir.path().join("site");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("index.html"), "Hi").unwrap();
        let mut shown = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let pane = cx.new(|cx| PreviewPane::new(window, cx));
            shown = Some(pane.clone());
            Root::new(pane, window, cx)
        });
        let pane = shown.unwrap();
        let asked = Rc::new(Cell::new(0));
        let count = asked.clone();
        cx.update(|_, cx| {
            cx.subscribe(&pane, move |_, event: &PreviewEvent, _| {
                if matches!(event, PreviewEvent::Trusted) {
                    count.set(count.get() + 1);
                }
            })
            .detach();
        });
        pane.update(cx, |pane, cx| {
            pane.open_site(root.to_string_lossy().into_owned(), cx)
        });
        cx.run_until_parked();
        pane.read_with(cx, |pane, cx| {
            assert_eq!(pane.server.read(cx).status(), &ServerStatus::Untrusted);
        });
        assert_eq!(asked.get(), 0);
        cx.update(|window, cx| window.click("trust", cx));
        assert_eq!(asked.get(), 1);
    }
}
