//! Signing in to GitHub: "Connect GitHub", the device code, and the signed-in
//! account. Ported from `SignIn`, `Authorizing` and the footer in
//! `DeploymentDrawer.tsx`.
//!
//! Both elements read a [`GitHub`] entity; the view holding them observes it
//! so they redraw when it changes.

use super::GitHub;
use crate::theme::{ActiveColors as _, Token, RADIUS, RADIUS_LARGE};
use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::avatar::Avatar;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{prelude::*, IntoElement, *};
use posto_engine::github_session::AccountScreen;

/// Credential and sign-in errors, then "Connect GitHub" or the device code.
/// Signed in, it shows only the errors.
#[derive(IntoElement)]
pub struct SignInPanel {
    github: Entity<GitHub>,
}

impl SignInPanel {
    pub fn new(github: Entity<GitHub>) -> Self {
        Self { github }
    }
}

impl RenderOnce for SignInPanel {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let github = self.github.read(cx);
        let state = github.state();
        let credential_error = state.credential_error.is_some().then(|| {
            let retrying = state.retrying_credential_access;
            let entity = self.github.clone();
            v_flex()
                .gap_2()
                .items_start()
                .child(
                    Alert::warning(
                        "github-credential-error",
                        "If you denied the system credential request by accident, approve \
                         the next request and try again.",
                    )
                    .title("Couldn't access your GitHub session"),
                )
                .child(
                    Button::new("approve-github-access")
                        .warning()
                        .small()
                        .icon(IconName::RotateCcw)
                        .label("Approve GitHub Access")
                        .loading(retrying)
                        .on_click(move |_, _, cx| {
                            entity.update(cx, GitHub::retry_credential_access)
                        }),
                )
        });
        let error = state
            .error
            .clone()
            .map(|error| Alert::error("github-error", error));
        let screen = match github.screen() {
            AccountScreen::SignIn => Some(sign_in(&self.github, cx).into_any_element()),
            AccountScreen::RequestingCode => Some(requesting(cx).into_any_element()),
            AccountScreen::EnterCode(device) => Some(
                enter_code(&self.github, &device.user_code, github.copied(), cx).into_any_element(),
            ),
            AccountScreen::SignedIn(_) => None,
        };
        v_flex()
            .gap_4()
            .children(credential_error)
            .children(error)
            .children(screen)
    }
}

/// A large tinted icon, Mantine's light `ThemeIcon`.
fn badge(icon: IconName, cx: &App) -> Div {
    div()
        .size(px(56.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(RADIUS_LARGE)
        .bg(cx.color(Token::BackgroundModifierActiveHover))
        .text_color(cx.color(Token::TextAccent))
        .child(Icon::new(icon).with_size(px(30.)))
}

fn sign_in(github: &Entity<GitHub>, cx: &App) -> impl IntoElement {
    let github = github.clone();
    v_flex()
        .mt_8()
        .gap_5()
        .items_center()
        .child(badge(IconName::CirclePlay, cx))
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
                        .text_color(cx.color(Token::TextMuted))
                        .child("Sign in to watch this site's deployments as they run."),
                ),
        )
        .child(
            Button::new("continue-with-github")
                .primary()
                .icon(IconName::FolderGit2)
                .label("Continue with GitHub")
                .on_click(move |_, _, cx| github.update(cx, GitHub::sign_in)),
        )
}

fn requesting(cx: &App) -> impl IntoElement {
    v_flex()
        .mt_8()
        .gap_5()
        .items_center()
        .child(Spinner::new().large().color(cx.color(Token::TextAccent)))
        .child(
            div()
                .text_sm()
                .text_color(cx.color(Token::TextMuted))
                .child("Requesting a one-time sign-in code…"),
        )
}

fn enter_code(github: &Entity<GitHub>, code: &str, copied: bool, cx: &App) -> impl IntoElement {
    let (copy, open) = (github.clone(), github.clone());
    let link = cx.color(Token::TextAccent);
    let copy_icon = if copied {
        IconName::Check
    } else {
        IconName::Copy
    };
    let code_label = if copied {
        format!("Copied {code}")
    } else {
        format!("Copy code {code}")
    };
    v_flex()
        .mt_4()
        .gap_5()
        .child(
            h_flex()
                .justify_center()
                .child(badge(IconName::Smartphone, cx)),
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
                .aria_label(code_label)
                .w_full()
                .min_h(px(72.))
                .gap_2()
                .justify_center()
                .border_1()
                .border_color(link)
                .rounded(RADIUS)
                .bg(cx.color(Token::BackgroundModifierActiveHover))
                .text_color(link)
                .cursor_pointer()
                .child(
                    div()
                        .text_2xl()
                        .font_weight(FontWeight::BOLD)
                        .font_family(cx.theme().mono_font_family.clone())
                        .child(code.to_string()),
                )
                .child(Icon::new(copy_icon).with_size(px(20.)))
                .on_click(move |_, _, cx| copy.update(cx, GitHub::copy_code)),
        )
        .child(
            Button::new("open-github")
                .primary()
                .w_full()
                .label("Open GitHub")
                .child(Icon::new(IconName::ExternalLink).small())
                .on_click(move |_, _, cx| GitHub::open_verification(&open, cx)),
        )
        .child(
            div()
                .text_sm()
                .text_center()
                .text_color(cx.color(Token::TextMuted))
                .child("Posto continues automatically after you approve access."),
        )
}

/// The signed-in account and "Sign out". Nothing while signed out.
#[derive(IntoElement)]
pub struct Account {
    github: Entity<GitHub>,
}

impl Account {
    pub fn new(github: Entity<GitHub>) -> Self {
        Self { github }
    }
}

impl RenderOnce for Account {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let github = self.github.read(cx);
        let AccountScreen::SignedIn(user) = github.screen() else {
            return div().into_any_element();
        };
        let entity = self.github.clone();
        let muted = cx.color(Token::TextMuted);
        h_flex()
            .flex_wrap()
            .gap_2()
            .children(user.map(|user| {
                let avatar = Avatar::new()
                    .name(user.name.clone())
                    .with_size(px(32.))
                    .when(!user.avatar_url.is_empty(), |avatar| {
                        avatar.src(SharedString::from(user.avatar_url.clone()))
                    });
                h_flex()
                    .flex_1()
                    .min_w(px(110.))
                    .gap_2()
                    .child(avatar)
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(user.name),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(user.login),
                            ),
                    )
            }))
            .child(
                Button::new("sign-out")
                    .outline()
                    .small()
                    .label("Sign out")
                    .on_click(move |_, _, cx| entity.update(cx, GitHub::sign_out)),
            )
            .into_any_element()
    }
}
