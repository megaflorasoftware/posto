//! The connections sidebar: the accounts and storage this device can use for
//! the site. Passwords and tokens stay in the system's credential store; this
//! only learns whether there is one.

use crate::backend::run;
use crate::github::{self, Account, GitHub, SignInPanel};
use crate::media::{CredentialInput, CredentialSubmitted};
use crate::site::SiteSession;
use crate::theme::{ActiveColors as _, Token, RADIUS_LARGE};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{h_flex, v_flex, Sizable as _};
use gpui_kit::{prelude::*, *};
use posto_core::{CdnProvider, CdnSource};
use posto_engine::media::media_browser::CredentialPurpose;
use posto_engine::media::media_io::{BackendMediaIo, MediaIo as _};
use std::collections::HashMap;

/// What's known about a storage's password on this device.
#[derive(Clone, PartialEq)]
enum Saved {
    Checking,
    Yes,
    No,
    Failed(SharedString),
}

pub struct ConnectionsPanel {
    site: Entity<SiteSession>,
    github: Entity<GitHub>,
    /// By the storage's name.
    saved: HashMap<String, Saved>,
    /// The storage whose password is being entered.
    editing: Option<(String, Entity<CredentialInput>)>,
    /// The storage whose "Remove" button was pressed once.
    confirming: Option<String>,
}

impl ConnectionsPanel {
    pub fn new(site: Entity<SiteSession>, cx: &mut Context<Self>) -> Self {
        let github = github::session(cx);
        cx.observe(&github, |_, _, cx| cx.notify()).detach();
        cx.observe(&site, |this, _, cx| {
            this.check(cx);
            cx.notify();
        })
        .detach();
        let mut panel = Self {
            site,
            github,
            saved: HashMap::new(),
            editing: None,
            confirming: None,
        };
        panel.check(cx);
        panel
    }

    fn sources(&self, cx: &App) -> Vec<CdnSource> {
        let config = &self.site.read(cx).data.schemas.config;
        config.cdn_sources.clone().unwrap_or_default()
    }

    /// Finds out about each storage it hasn't yet.
    fn check(&mut self, cx: &mut Context<Self>) {
        for source in self.sources(cx) {
            if self.saved.contains_key(&source.name) {
                continue;
            }
            let name = source.name.clone();
            self.saved.insert(name.clone(), Saved::Checking);
            let found = run(cx, move |_| BackendMediaIo.credential_exists(&source));
            self.follow(name, cx, async move {
                match found.await {
                    Ok(true) => Saved::Yes,
                    Ok(false) => Saved::No,
                    Err(error) => Saved::Failed(error.into()),
                }
            });
        }
    }

    fn follow(
        &self,
        name: String,
        cx: &mut Context<Self>,
        outcome: impl std::future::Future<Output = Saved> + 'static,
    ) {
        cx.spawn(async move |this, cx| {
            let saved = outcome.await;
            this.update(cx, |this, cx| {
                this.saved.insert(name, saved);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn edit(&mut self, source: CdnSource, window: &mut Window, cx: &mut Context<Self>) {
        let name = source.name.clone();
        let input = cx.new(|cx| {
            let purpose = CredentialPurpose::Connect;
            CredentialInput::new(source.clone(), purpose, None, window, cx)
        });
        cx.subscribe(&input, move |this, input, event, cx| {
            let CredentialSubmitted(credential) = event;
            let Some(credential) = credential.clone() else {
                this.editing = None;
                return cx.notify();
            };
            input.update(cx, |input, cx| input.set_pending(true, cx));
            let source = source.clone();
            let name = source.name.clone();
            // It's tried on the storage before it's saved.
            let tried = run(cx, move |_| {
                let prefix = source.prefix.clone().unwrap_or_default();
                BackendMediaIo.save_credential(&source, &credential, &prefix)
            });
            cx.spawn(async move |this, cx| {
                let result = tried.await;
                this.update(cx, |this, cx| {
                    match result {
                        Ok(()) => {
                            this.saved.insert(name, Saved::Yes);
                            this.editing = None;
                        }
                        Err(error) => input.update(cx, |input, cx| input.refused(Some(error), cx)),
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
        })
        .detach();
        self.confirming = None;
        self.editing = Some((name, input));
        cx.notify();
    }

    fn remove(&mut self, source: CdnSource, cx: &mut Context<Self>) {
        let name = source.name.clone();
        if self.confirming.as_ref() != Some(&name) {
            self.confirming = Some(name);
            return cx.notify();
        }
        self.confirming = None;
        self.saved.insert(name.clone(), Saved::Checking);
        let removed = run(cx, move |_| BackendMediaIo.delete_credential(&source));
        self.follow(name, cx, async move {
            match removed.await {
                Ok(()) => Saved::No,
                Err(error) => Saved::Failed(error.into()),
            }
        });
        cx.notify();
    }

    fn render_source(&self, source: CdnSource, cx: &mut Context<Self>) -> AnyElement {
        let name = source.name.clone();
        let saved = self.saved.get(&name).cloned().unwrap_or(Saved::Checking);
        let provider = match source.provider {
            CdnProvider::Bunny => "Bunny Storage",
            CdnProvider::S3 => "S3",
        };
        let faint = cx.color(Token::TextFaint);
        let (muted, danger) = (cx.color(Token::TextMuted), cx.color(Token::TextError));
        let (color, status): (Hsla, SharedString) = match &saved {
            Saved::Checking => (faint, "Checking…".into()),
            Saved::Yes => (
                cx.color(Token::TextSuccess),
                "Connected on this device".into(),
            ),
            Saved::No => (faint, "Not connected".into()),
            Saved::Failed(error) => (danger, error.clone()),
        };
        let connected = saved == Saved::Yes;
        let id = |what: &str| SharedString::from(format!("{what}:{name}"));
        let input = self
            .editing
            .as_ref()
            .filter(|(editing, _)| *editing == name)
            .map(|(_, input)| input.clone());
        let buttons = (input.is_none() && saved != Saved::Checking).then(|| {
            let connect = Button::new(id("connect"))
                .small()
                .label(if connected { "Replace" } else { "Connect" })
                .on_click(cx.listener({
                    let source = source.clone();
                    move |this, _, window, cx| this.edit(source.clone(), window, cx)
                }));
            let connect = match connected {
                true => connect.outline(),
                false => connect.primary(),
            };
            let confirming = self.confirming.as_ref() == Some(&name);
            h_flex().gap_2().child(connect).when(connected, |row| {
                let remove = Button::new(id("remove"))
                    .small()
                    .label(if confirming { "Remove?" } else { "Remove" })
                    .on_click(cx.listener({
                        let source = source.clone();
                        move |this, _, _, cx| this.remove(source.clone(), cx)
                    }));
                row.child(match confirming {
                    true => remove.danger(),
                    false => remove.outline(),
                })
            })
        });
        card(cx)
            .child(
                v_flex()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(source.label.clone().unwrap_or(source.name.clone())),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(muted)
                            .child(format!("{provider} · {}", source.bucket)),
                    ),
            )
            .child(
                h_flex()
                    .gap_1p5()
                    .items_start()
                    .text_xs()
                    .child(
                        div()
                            .flex_none()
                            .mt(px(5.))
                            .size(px(7.))
                            .rounded_full()
                            .bg(color),
                    )
                    .child(div().flex_1().min_w_0().child(status)),
            )
            .children(input)
            .children(buttons)
            .into_any_element()
    }
}

impl Render for ConnectionsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sources = self.sources(cx);
        let storage: Vec<_> = sources
            .into_iter()
            .map(|source| self.render_source(source, cx))
            .collect();
        let muted = cx.color(Token::TextMuted);
        let no_storage = storage.is_empty().then(|| {
            div().text_sm().text_color(muted).child(
                "This site doesn't use any image storage. Storage is set up in its \
                 .posto/index.json, under media.sources.",
            )
        });
        let github = self.github.read(cx);
        let signed_in = github.signed_in();
        let state = github.state();
        let to_say = !signed_in || state.error.is_some() || state.credential_error.is_some();
        v_flex()
            .id("connections")
            .size_full()
            .overflow_y_scroll()
            .pb_3()
            .gap_4()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Connections"),
            )
            .child(
                section("GitHub", cx).child(
                    card(cx)
                        .when(to_say, |card| {
                            card.child(SignInPanel::new(self.github.clone()))
                        })
                        .when(signed_in, |card| {
                            card.child(Account::new(self.github.clone()))
                        }),
                ),
            )
            .child(
                section("Image storage", cx)
                    .children(storage)
                    .children(no_storage),
            )
    }
}

fn section(title: &'static str, cx: &App) -> Div {
    v_flex().flex_none().w_full().gap_1p5().child(
        div()
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(cx.color(Token::TextMuted))
            .child(title),
    )
}

fn card(cx: &App) -> Div {
    v_flex()
        .w_full()
        .p_3()
        .gap_2p5()
        .rounded(RADIUS_LARGE)
        .border_1()
        .border_color(cx.color(Token::BackgroundModifierBorder))
        .bg(cx.color(Token::BackgroundPrimary))
}
