//! The deployment drawer (`DeploymentDrawer.tsx`): a shortcut to the live
//! site, GitHub sign-in when signed out, and the latest run once connected.

use super::controller::{GitEvent, SiteGit};
use super::header::{ring_hsla, ring_mark};
use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::avatar::Avatar;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::progress::ProgressCircle;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _};
use gpui_kit::{prelude::*, IntoElement, *};
use posto_core::github::deployment::DeploymentState;
use posto_engine::publish::deployment::{ring_color, ring_percent, status_text, DrawerBody};
use std::time::Duration;

pub struct DeploymentDrawer {
    git: Entity<SiteGit>,
    copied: bool,
    reset_copied: Option<Task<()>>,
}

impl DeploymentDrawer {
    pub fn new(git: Entity<SiteGit>, cx: &mut Context<Self>) -> Self {
        cx.observe(&git, |_, _, cx| cx.notify()).detach();
        Self {
            git,
            copied: false,
            reset_copied: None,
        }
    }

    fn emit(&self, event: GitEvent, cx: &mut Context<Self>) {
        self.git.update(cx, |_, cx| cx.emit(event));
    }

    fn render_sign_in(&self, cx: &mut Context<Self>) -> AnyElement {
        let git = self.git.read(cx);
        let waiting = git.deployment.signing_in && git.deployment.device.is_none();
        v_flex()
            .mt_8()
            .gap_5()
            .items_center()
            .child(feature_icon(IconName::CirclePlay, cx))
            .child(
                v_flex()
                    .gap_1()
                    .items_center()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Connect GitHub"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_center()
                            .text_color(cx.theme().muted_foreground)
                            .child("Sign in to watch this site's deployments as they run."),
                    ),
            )
            .child(
                Button::new("continue-with-github")
                    .primary()
                    .icon(IconName::FolderGit2)
                    .label("Continue with GitHub")
                    .loading(waiting)
                    .on_click(cx.listener(|this, _, _, cx| this.emit(GitEvent::SignIn, cx))),
            )
            .into_any_element()
    }

    fn render_authorizing(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let Some(device) = self.git.read(cx).deployment.device.clone() else {
            return v_flex()
                .mt_8()
                .gap_5()
                .items_center()
                .child(Spinner::new().large())
                .child(
                    div()
                        .text_sm()
                        .text_color(muted)
                        .child("Requesting a one-time sign-in code…"),
                )
                .into_any_element();
        };
        let code = device.user_code.clone();
        v_flex()
            .mt_4()
            .gap_5()
            .child(
                h_flex()
                    .justify_center()
                    .child(feature_icon(IconName::Smartphone, cx)),
            )
            .child(
                div()
                    .text_center()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Enter this code on GitHub"),
            )
            .child(
                h_flex()
                    .id("device-code")
                    .role(Role::Button)
                    .aria_label(format!("Copy code {code}"))
                    .justify_center()
                    .gap_3()
                    .py_3()
                    .rounded(cx.theme().radius_lg)
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().muted)
                    .cursor_pointer()
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_2xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(code.clone())
                    .child(Icon::new(if self.copied {
                        IconName::Check
                    } else {
                        IconName::Copy
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(code.clone()));
                        this.copied = true;
                        cx.notify();
                        this.reset_copied = Some(cx.spawn(async move |this, cx| {
                            cx.background_executor()
                                .timer(Duration::from_millis(1500))
                                .await;
                            this.update(cx, |this, cx| {
                                this.copied = false;
                                cx.notify();
                            })
                            .ok();
                        }));
                    })),
            )
            .child(
                Button::new("open-github")
                    .primary()
                    .label("Open GitHub")
                    .icon(IconName::ExternalLink)
                    .on_click(move |_, _, cx| cx.open_url(&device.verification_uri)),
            )
            .child(
                div()
                    .text_sm()
                    .text_center()
                    .text_color(muted)
                    .child("Posto continues automatically after you approve access."),
            )
            .into_any_element()
    }

    fn render_status(&self, cx: &mut Context<Self>) -> AnyElement {
        let git = self.git.read(cx);
        let deployment = &git.deployment;
        let Some(slug) = deployment.slug.clone() else {
            return Alert::new(
                "no-repository",
                "This site has no GitHub repository, so there's no deployment to track. Open a \
                 site whose origin remote points at GitHub to see its progress.",
            )
            .icon(IconName::FolderGit2)
            .into_any_element();
        };
        let ring = deployment.ring();
        let branch = deployment
            .runs_request()
            .map_or_else(|| "main".to_string(), |request| request.branch);
        let live = deployment.live_site_url(git.site_url.as_deref());
        let label = match (ring_mark(&ring, px(36.), cx), ring.state) {
            (Some(mark), _) => Some(mark),
            (None, DeploymentState::Running) => Some(
                div()
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .child(ring_percent(&ring))
                    .into_any_element(),
            ),
            _ => None,
        };
        v_flex()
            .gap_4()
            .items_center()
            .child(
                ProgressCircle::new("deployment-drawer-ring")
                    .size(px(168.))
                    .value(ring.value as f32)
                    .color(ring_hsla(ring_color(ring.state), cx))
                    .accessibility_label(status_text(&ring))
                    .children(label),
            )
            .child(
                v_flex()
                    .gap_0p5()
                    .items_center()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(status_text(&ring)),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("{}/{} · {branch}", slug.owner, slug.name)),
                    ),
            )
            .children(live.map(|url| {
                Button::new("open-site")
                    .outline()
                    .icon(IconName::Globe)
                    .label("Open Site")
                    .on_click(move |_, _, cx| cx.open_url(&url))
            }))
            .into_any_element()
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let deployment = &self.git.read(cx).deployment;
        let user = deployment.user.clone();
        let actions = deployment.actions_url();
        v_flex()
            .flex_none()
            .gap_4()
            .pt_4()
            .border_t_1()
            .border_color(cx.theme().border)
            .children(user.map(|user| {
                v_flex()
                    .items_center()
                    .gap_0p5()
                    .child(
                        Avatar::new()
                            .when(!user.avatar_url.is_empty(), |avatar| {
                                avatar.src(user.avatar_url.clone())
                            })
                            .name(user.name.clone())
                            .with_size(px(56.)),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(user.name),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(user.login),
                    )
            }))
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        Button::new("view-actions")
                            .outline()
                            .w_full()
                            .label("View on GitHub Actions")
                            .icon(IconName::ExternalLink)
                            .disabled(actions.is_none())
                            .on_click(move |_, _, cx| {
                                if let Some(url) = &actions {
                                    cx.open_url(url);
                                }
                            }),
                    )
                    .child(
                        Button::new("sign-out")
                            .outline()
                            .w_full()
                            .icon(IconName::LogOut)
                            .label("Sign out")
                            .on_click(
                                cx.listener(|this, _, _, cx| this.emit(GitEvent::SignOut, cx)),
                            ),
                    ),
            )
    }
}

fn feature_icon(icon: IconName, cx: &App) -> impl IntoElement {
    div()
        .size(px(56.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(cx.theme().radius_lg)
        .bg(cx.theme().primary.opacity(0.12))
        .text_color(cx.theme().link)
        .child(Icon::new(icon).with_size(px(30.)))
}

impl Render for DeploymentDrawer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let deployment = &self.git.read(cx).deployment;
        let (body, signed_in) = (deployment.drawer_body(), deployment.signed_in);
        let credential_error = deployment.credential_error.is_some();
        let retrying = deployment.retrying_credential_access;
        let error = deployment.error.clone();
        let content = match body {
            DrawerBody::Status => self.render_status(cx),
            DrawerBody::Authorizing => self.render_authorizing(cx),
            DrawerBody::SignIn => self.render_sign_in(cx),
        };
        v_flex()
            .size_full()
            .pb_4()
            .gap_4()
            .child(
                v_flex()
                    .id("deployment-drawer-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .gap_4()
                    .when(credential_error, |body| {
                        body.child(
                            v_flex()
                                .gap_2()
                                .p_3()
                                .rounded(cx.theme().radius)
                                .bg(cx.theme().warning.opacity(0.12))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child("Couldn't access your GitHub session"),
                                )
                                .child(div().text_sm().child(
                                    "If you denied the system credential request by accident, \
                                     approve the next request and try again.",
                                ))
                                .child(
                                    Button::new("approve-github-access")
                                        .warning()
                                        .small()
                                        .icon(IconName::RotateCcw)
                                        .label("Approve GitHub Access")
                                        .loading(retrying)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.emit(GitEvent::RetryCredentialAccess, cx)
                                        })),
                                ),
                        )
                    })
                    .children(error.map(|error| Alert::error("deployment-error", error)))
                    .child(content),
            )
            .when(signed_in, |drawer| drawer.child(self.render_footer(cx)))
    }
}
