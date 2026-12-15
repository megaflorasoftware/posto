use super::{ServerStatus, SetupStep, StepStatus, WebPreview};
use crate::ui::{header, header_button, header_title, icon_button};
use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _};
use gpui_kit::{prelude::*, *};

/// What the pane asks its window to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewEvent {
    Install,
    Retry,
    Restart,
    OpenPublish,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PreviewTab {
    Site,
    Seo,
}

pub struct PreviewPane {
    server: ServerStatus,
    tab: PreviewTab,
    /// The route the open file implies.
    route: SharedString,
    /// The route the page is really on, once the dev server has served one.
    served_route: Option<SharedString>,
    page: Option<Entity<WebPreview>>,
    header_leading: Option<AnyElement>,
}

impl EventEmitter<PreviewEvent> for PreviewPane {}

impl PreviewPane {
    pub fn new(_: &mut Window, _: &mut Context<Self>) -> Self {
        Self {
            server: ServerStatus::Idle,
            tab: PreviewTab::Site,
            route: "/".into(),
            served_route: None,
            page: None,
            header_leading: None,
        }
    }

    /// Controls the window puts at the start of this header for the next frame.
    pub fn set_header_leading(&mut self, leading: Option<impl IntoElement>) {
        self.header_leading = leading.map(IntoElement::into_any_element);
    }

    pub fn set_server(
        &mut self,
        server: ServerStatus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let started = server.port().is_some() && server != self.server;
        self.server = server;
        if started {
            self.served_route = None;
            let route = self.route.clone();
            self.navigate(route, window, cx);
        }
        cx.notify();
    }

    /// Loads a route even if it is already the current one, because the page
    /// may have moved on by itself.
    pub fn navigate(&mut self, route: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        self.route = route.clone();
        let Some(port) = self.server.port() else {
            return cx.notify();
        };
        if self.page.is_none() {
            match WebPreview::new(window, cx) {
                Ok(page) => self.page = Some(page),
                Err(error) => {
                    self.server = ServerStatus::Error(
                        format!("Could not create the preview: {error}").into(),
                    );
                    return cx.notify();
                }
            }
        }
        if let Some(page) = &self.page {
            let url = format!("http://localhost:{port}{route}");
            page.update(cx, |page, cx| page.load(&url, cx));
        }
        cx.notify();
    }

    fn render_header(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let running = self.server.port().is_some();
        let in_setup = matches!(self.server, ServerStatus::Setup { .. });
        let title = self
            .served_route
            .clone()
            .unwrap_or_else(|| self.route.clone());
        header("preview-header", cx)
            .children(self.header_leading.take())
            .child(
                icon_button("preview-home", IconName::House, "Return to site root")
                    .disabled(!running)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.served_route = Some("/".into());
                        this.navigate("/".into(), window, cx)
                    })),
            )
            .child(header_title(title))
            .child(
                header_button("restart-preview", "Restart Preview")
                    .outline()
                    .disabled(in_setup)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(PreviewEvent::Restart))),
            )
            .child(
                header_button("publish", "Publish…")
                    .primary()
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(PreviewEvent::OpenPublish))),
            )
    }

    fn render_site(&self, cx: &mut Context<Self>) -> AnyElement {
        match &self.server {
            ServerStatus::Idle => div().into_any_element(),
            ServerStatus::Setup {
                steps,
                awaiting_install,
            } => self
                .render_setup(steps, *awaiting_install, cx)
                .into_any_element(),
            ServerStatus::Running { .. } => div()
                .size_full()
                .children(self.page.clone())
                .into_any_element(),
            ServerStatus::Error(message) => placeholder()
                .child(Alert::error("preview-error", message.clone()))
                .child(retry_button(cx))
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
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(PreviewEvent::Install))),
                )
            })
            .when(failed, |pane| pane.child(retry_button(cx)))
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

fn retry_button(cx: &mut Context<PreviewPane>) -> Button {
    Button::new("retry")
        .outline()
        .small()
        .label("Retry")
        .on_click(cx.listener(|_, _, _, cx| cx.emit(PreviewEvent::Retry)))
}

impl Render for PreviewPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match self.tab {
            PreviewTab::Site => self.render_site(cx),
            PreviewTab::Seo => placeholder()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child("Search/social previews need the dev server running.")
                .into_any_element(),
        };
        v_flex()
            .size_full()
            .child(self.render_header(cx))
            .child(
                h_flex()
                    .flex_none()
                    .justify_center()
                    .py_1p5()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        TabBar::new("preview-tabs")
                            .segmented()
                            .small()
                            .selected_index(self.tab as usize)
                            .child(Tab::new().label("Preview"))
                            .child(Tab::new().label("Search/Socials"))
                            .on_click(cx.listener(|this, index: &usize, _, cx| {
                                this.tab = if *index == 0 {
                                    PreviewTab::Site
                                } else {
                                    PreviewTab::Seo
                                };
                                cx.notify();
                            })),
                    ),
            )
            .child(div().flex_1().min_h_0().child(content))
    }
}
