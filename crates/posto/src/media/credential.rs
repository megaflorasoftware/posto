//! Asking for the password to an image storage.

use super::manage::labeled;
use super::problem;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit::{prelude::*, *};
use posto_core::CdnSource;
use posto_engine::media::media_browser::{
    credential_form, credential_from_form, CredentialPurpose,
};
use posto_engine::media::media_io::MediaCredential;

/// `None` when the user declined.
pub struct CredentialSubmitted(pub Option<MediaCredential>);

pub struct CredentialInput {
    source: CdnSource,
    purpose: CredentialPurpose,
    error: Option<String>,
    key_id: Entity<InputState>,
    secret: Entity<InputState>,
}

impl EventEmitter<CredentialSubmitted> for CredentialInput {}

impl CredentialInput {
    pub fn new(
        source: CdnSource,
        purpose: CredentialPurpose,
        error: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let key_id = cx.new(|cx| InputState::new(window, cx));
        let secret = cx.new(|cx| InputState::new(window, cx).masked(true));
        for input in [&key_id, &secret] {
            cx.subscribe(input, |this, _, event, cx| match event {
                InputEvent::PressEnter { .. } => this.submit(cx),
                _ => cx.notify(),
            })
            .detach();
        }
        Self {
            source,
            purpose,
            error,
            key_id,
            secret,
        }
    }

    fn credential(&self, cx: &App) -> Option<MediaCredential> {
        let (key_id, secret) = (self.key_id.read(cx).value(), self.secret.read(cx).value());
        credential_from_form(&self.source, &key_id, &secret)
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if let Some(credential) = self.credential(cx) {
            cx.emit(CredentialSubmitted(Some(credential)));
        }
    }
}

impl Render for CredentialInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let form = credential_form(&self.source, self.purpose);
        let ready = self.credential(cx).is_some();
        v_flex()
            .gap_3()
            .child(div().text_sm().child(form.prompt))
            .children(
                self.error
                    .clone()
                    .map(|error| problem("credential-error", error)),
            )
            .when(form.needs_key_id, |fields| {
                let input = Input::new(&self.key_id).small();
                fields.child(labeled("Access key ID", input, None, cx))
            })
            .child(labeled(
                form.secret_label,
                Input::new(&self.secret).small(),
                None,
                cx,
            ))
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("decline")
                            .outline()
                            .small()
                            .label("Cancel")
                            .on_click(
                                cx.listener(|_, _, _, cx| cx.emit(CredentialSubmitted(None))),
                            ),
                    )
                    .child(
                        Button::new("submit-credential")
                            .primary()
                            .small()
                            .label(form.submit_label)
                            .disabled(!ready)
                            .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
                    ),
            )
    }
}
