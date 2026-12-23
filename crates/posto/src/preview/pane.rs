use super::browser::{browser_toolbar, browser_window};
use super::page_width::{device_buttons, fitted, resizable, PageWidth};
use super::{DevServer, ServerStatus, SetupStep, StepId, StepStatus, WebPreview};
use crate::seo::{SeoPreview, SeoSite};
use crate::ui::{header, header_button, icon_button};
use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _};
use gpui_kit::{prelude::*, *};
use posto_core::project::adapter::{routes_equal, FileRoute};
use std::time::{Duration, Instant};

/// How often to ask which page the preview is on. The page is in another
/// process and can't be relied on to report moves within the site.
const ROUTE_INTERVAL: Duration = Duration::from_millis(700);

/// Below this width the header's controls get shorter, so that Publish stays
/// in the window. Leaves room for a long branch name.
const COMPACT_WIDTH: Pixels = px(580.);

pub enum PreviewEvent {
    /// The user followed a link in the page.
    RouteOpened(String),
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
    /// The route the open file implies.
    route: SharedString,
    /// The route the page is really on, once the dev server has served one.
    served_route: Option<SharedString>,
    page: Option<Entity<WebPreview>>,
    page_width: Entity<PageWidth>,
    /// The pane is narrower than [`COMPACT_WIDTH`].
    compact: bool,
    #[cfg(target_os = "windows")]
    creating_page: Option<Task<()>>,
    seo: Entity<SeoPreview>,
    page_error: Option<SharedString>,
    /// Something is drawn where the page is, or nothing is: this pane is
    /// out of the window.
    covered: bool,
    /// The failed server's output, once asked for.
    logs: Option<SharedString>,
    header_leading: Option<AnyElement>,
    /// Git controls: before and after the header's own button.
    git_controls: Option<(AnyView, AnyView)>,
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
            route: "/".into(),
            served_route: None,
            page: None,
            page_width,
            compact: false,
            #[cfg(target_os = "windows")]
            creating_page: None,
            seo,
            page_error: None,
            covered: false,
            logs: None,
            header_leading: None,
            git_controls: None,
            route_check: None,
            following: None,
        }
    }

    /// Controls the window puts at the start of this header for the next frame.
    pub fn set_header_leading(&mut self, leading: Option<impl IntoElement>) {
        self.header_leading = leading.map(IntoElement::into_any_element);
    }

    /// The deployment and branch controls, and the Publish button.
    pub fn set_git_controls(&mut self, status: AnyView, action: AnyView) {
        self.git_controls = Some((status, action));
    }

    /// Restarts the dev server, as after switching branches.
    pub fn restart_server(&mut self, cx: &mut Context<Self>) {
        self.server.update(cx, |server, cx| server.restart(cx));
    }

    /// Starts over at the root of another site.
    pub fn open_site(&mut self, root: String, cx: &mut Context<Self>) {
        self.route = "/".into();
        self.served_route = None;
        self.route_check = None;
        self.server.update(cx, |server, cx| server.start(root, cx));
    }

    pub fn close_site(&mut self, cx: &mut Context<Self>) {
        self.server.update(cx, |server, cx| server.stop(cx));
    }

    /// What the Search/Socials tab needs to find the page's images.
    pub fn set_seo_site(&mut self, site: SeoSite, cx: &mut Context<Self>) {
        self.seo.update(cx, |seo, cx| seo.set_site(site, cx));
    }

    /// The open file was saved, so its page may read differently now.
    pub fn file_saved(&mut self, cx: &mut Context<Self>) {
        self.seo.update(cx, SeoPreview::file_saved);
    }

    fn set_tab(&mut self, tab: PreviewTab, cx: &mut Context<Self>) {
        self.tab = tab;
        self.update_page_shown(cx);
        cx.notify();
    }

    /// Whether a dialog, a drawer or a menu is open over the page, or the pane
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
                let background = cx.theme().background;
                page.update(cx, |page, cx| page.set_background(background, cx));
            }
            let url = format!("http://localhost:{port}{route}");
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

    /// Shows the page an opened file implies, but only when it's sure to
    /// exist. A guess (a collection entry's route) has to be served by the
    /// running server first; a wrong one leaves the preview where it is.
    pub fn show_file(&mut self, target: FileRoute, window: &mut Window, cx: &mut Context<Self>) {
        self.route_check = None;
        if routes_equal(&target.route, &self.route) {
            return;
        }
        let route = SharedString::from(target.route.clone());
        if self.port.is_none() {
            if target.certain {
                self.route = route;
                cx.notify();
            }
            return;
        }
        let session = self.server.read(cx).session().clone();
        let fetch = cx
            .background_executor()
            .spawn(async move { session.fetch_page(target.route) });
        self.route_check = Some(cx.spawn_in(window, async move |this, cx| {
            if fetch.await.is_ok() {
                this.update_in(cx, |this, window, cx| this.navigate(route, window, cx))
                    .ok();
            }
        }));
    }

    /// Notices when the user moves around inside the page.
    fn follow_page(&mut self, cx: &mut Context<Self>) {
        let session = self.server.read(cx).session().clone();
        self.following = Some(cx.spawn(async move |this, cx| {
            let mut last = None;
            loop {
                cx.background_executor().timer(ROUTE_INTERVAL).await;
                let route = session.get_last_route();
                if route == last {
                    continue;
                }
                last = route.clone();
                let Some(route) = route else { continue };
                let handled = this.update(cx, |this, cx| {
                    this.served_route = Some(route.clone().into());
                    if !routes_equal(&route, &this.route) {
                        this.route = route.clone().into();
                        cx.emit(PreviewEvent::RouteOpened(route));
                    }
                    cx.notify();
                });
                if handled.is_err() {
                    return;
                }
            }
        }));
    }

    fn render_header(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let in_setup = matches!(self.server.read(cx).status(), ServerStatus::Setup { .. });
        header("preview-header", cx)
            .children(self.header_leading.take())
            .child(self.render_tabs(cx))
            .child(div().flex_1())
            .children(self.git_controls.as_ref().map(|(status, _)| status.clone()))
            .child(
                match self.compact {
                    true => icon_button("restart-preview", IconName::RotateCw, "Restart Preview"),
                    false => header_button("restart-preview", "Restart Preview").outline(),
                }
                .disabled(in_setup)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.server.update(cx, |server, cx| server.restart(cx))
                })),
            )
            .children(self.git_controls.as_ref().map(|(_, action)| action.clone()))
    }

    /// Finds out whether the pane has become narrow or wide.
    fn measure(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        let was_compact = self.compact;
        canvas(
            move |bounds, _, cx| {
                let compact = bounds.size.width < COMPACT_WIDTH;
                if compact != was_compact {
                    // Not while the window is being drawn.
                    cx.defer(move |cx| {
                        this.update(cx, |this, cx| {
                            this.compact = compact;
                            cx.notify();
                        })
                        .ok();
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        // Pressing a tab must not move the window, as pressing the header does.
        div().flex_none().occlude().child(
            TabBar::new("preview-tabs")
                .segmented()
                .small()
                .selected_index(self.tab as usize)
                .child(Tab::new().label("Preview"))
                .child(Tab::new().label(match self.compact {
                    true => "SEO",
                    false => "Search/Socials",
                }))
                .on_click(cx.listener(|this, index: &usize, _, cx| {
                    let tab = if *index == 0 {
                        PreviewTab::Site
                    } else {
                        PreviewTab::Seo
                    };
                    this.set_tab(tab, cx);
                })),
        )
    }

    /// The page in its browser window, with some room around it.
    fn render_site(&self, cx: &mut Context<Self>) -> AnyElement {
        let home = icon_button("preview-home", IconName::House, "Return to site root")
            .disabled(self.port.is_none())
            .on_click(cx.listener(|this, _, window, cx| {
                this.served_route = Some("/".into());
                this.navigate("/".into(), window, cx)
            }));
        // During a resize, the address makes way for the page's size.
        let page_width = self.page_width.read(cx);
        let (host, route) = match page_width.dragged_size() {
            Some(size) => (None, size),
            None => (
                self.port
                    .filter(|_| !page_width.is_narrow())
                    .map(|port| format!("localhost:{port}").into()),
                self.served_route
                    .clone()
                    .unwrap_or_else(|| self.route.clone()),
            ),
        };
        let toolbar = browser_toolbar(home, host, route, device_buttons(&self.page_width, cx), cx);
        let page = self.render_page(cx);
        let page = fitted(&self.page_width, page, cx);
        let backdrop = cx.theme().sidebar;
        div()
            .size_full()
            .p_3()
            .bg(backdrop)
            .child(resizable(
                &self.page_width,
                browser_window(toolbar, page, backdrop, cx),
                cx,
            ))
            .into_any_element()
    }

    fn render_page(&self, cx: &mut Context<Self>) -> AnyElement {
        if let Some(error) = &self.page_error {
            return placeholder()
                .child(Alert::error("preview-error", error.clone()))
                .into_any_element();
        }
        match self.server.read(cx).status().clone() {
            ServerStatus::Idle => div().into_any_element(),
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
        let muted = cx.theme().muted_foreground;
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
                                .text_color(cx.theme().success)
                                .into_any_element(),
                            StepStatus::Error => Icon::new(IconName::X)
                                .small()
                                .text_color(cx.theme().danger)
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
                                    cx.theme().danger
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
                pane.child(
                    Button::new("retry")
                        .outline()
                        .small()
                        .label("Retry")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.server.update(cx, |server, cx| server.restart(cx))
                        })),
                )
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
                    .rounded(cx.theme().radius)
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().muted)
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
        let content = match self.tab {
            PreviewTab::Site => self.render_site(cx),
            PreviewTab::Seo if self.port.is_some() => self.seo.clone().into_any_element(),
            PreviewTab::Seo => placeholder()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child("Search/social previews need the dev server running.")
                .into_any_element(),
        };
        let seo_page = self
            .port
            .filter(|_| self.tab == PreviewTab::Seo)
            .map(|port| (self.route.clone(), port));
        self.seo.update(cx, |seo, cx| seo.show(seo_page, cx));
        v_flex()
            .relative()
            .size_full()
            .child(self.measure(cx))
            .child(self.render_header(cx))
            .child(div().flex_1().min_h_0().child(content))
    }
}
