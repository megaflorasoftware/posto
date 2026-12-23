//! The deployments sidebar (`DeploymentDrawer.tsx`): a shortcut to the live
//! site, GitHub sign-in when signed out, and the latest run once connected.

use super::controller::SiteGit;
use super::header::{ring_hsla, ring_mark};
use crate::github::{self, AccountFooter, GitHub, SignInPanel};
use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::Button;
use gpui_kit::component::progress::ProgressCircle;
use gpui_kit::component::{v_flex, ActiveTheme as _, Disableable as _};
use gpui_kit::{prelude::*, IntoElement, *};
use posto_core::github::deployment::DeploymentState;
use posto_engine::publish::deployment::{ring_color, ring_percent, status_text, DRAWER_TITLE};

pub struct DeploymentPanel {
    git: Entity<SiteGit>,
    github: Entity<GitHub>,
}

impl DeploymentPanel {
    pub fn new(git: Entity<SiteGit>, cx: &mut Context<Self>) -> Self {
        let github = github::session(cx);
        cx.observe(&git, |_, _, cx| cx.notify()).detach();
        cx.observe(&github, |_, _, cx| cx.notify()).detach();
        Self { git, github }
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
        let label = match (ring_mark(&ring, px(28.), cx), ring.state) {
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
                ProgressCircle::new("deployments-ring")
                    .size(px(112.))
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
}

impl Render for DeploymentPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let deployment = &self.git.read(cx).deployment;
        let error = deployment.error.clone();
        let actions = deployment.actions_url();
        let signed_in = self.github.read(cx).signed_in();
        v_flex()
            .size_full()
            .px_3()
            .pb_4()
            .gap_4()
            .child(
                div()
                    .flex_none()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(DRAWER_TITLE),
            )
            .child(
                v_flex()
                    .id("deployments-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .gap_4()
                    .child(SignInPanel::new(self.github.clone()))
                    .children(error.map(|error| Alert::error("deployment-error", error)))
                    .when(signed_in, |body| body.child(self.render_status(cx))),
            )
            .when(signed_in, |panel| {
                let view_actions = Button::new("view-actions")
                    .outline()
                    .w_full()
                    .label("View on GitHub Actions")
                    .icon(IconName::ExternalLink)
                    .disabled(actions.is_none())
                    .on_click(move |_, _, cx| {
                        if let Some(url) = &actions {
                            cx.open_url(url);
                        }
                    });
                panel.child(
                    div()
                        .flex_none()
                        .pt_4()
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .child(AccountFooter::new(self.github.clone()).action(view_actions)),
                )
            })
    }
}
