//! The Publish dialog (`PublishModal.tsx`) and the storage password form
//! inside it (`CdnCredentialForm.tsx`).

use super::controller::SiteGit;
use crate::theme::{ActiveColors as _, Token};
use crate::ui::icon_button;
use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _};
use gpui_kit::{prelude::*, IntoElement, *};
use posto_backend::git::ChangedFile;
use posto_engine::media::media_browser::{
    credential_form, credential_from_form, CredentialPurpose,
};
use posto_engine::publish::git_sync::CredentialRequest;
use posto_engine::publish::publish_modal::{
    close_action, commit_message_to_send, left_out_note, publish_dialog, revert_label, ChangeRow,
    CloseAction, LeftOutNote, MediaNotes, PublishBody, DEFAULT_COMMIT_MESSAGE,
    DELETE_NEW_FILE_CONFIRM, IGNORE_LEFT_OUT, LEFT_OUT_REASON,
};

/// One opening of the dialog: it starts over with the default message each
/// time, as the old one did.
pub struct PublishDialog {
    git: Entity<SiteGit>,
    message: Entity<InputState>,
    list_open: bool,
    left_out_open: bool,
    /// The new file whose delete waits for a second click.
    confirming: Option<String>,
    /// Its "Delete file?" button, which takes the keyboard so that leaving
    /// it cancels, as the old one did on blur.
    confirm_focus: FocusHandle,
    form: Option<(CredentialRequest, Entity<CredentialForm>)>,
}

impl PublishDialog {
    pub fn new(git: Entity<SiteGit>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&git, |_, _, cx| cx.notify()).detach();
        let message = cx.new(|cx| {
            let mut message = InputState::new(window, cx).default_value(DEFAULT_COMMIT_MESSAGE);
            crate::spelling::check_field(&mut message, cx);
            message
        });
        cx.subscribe(&message, |_, _, event: &InputEvent, cx| {
            if let InputEvent::Change = event {
                cx.notify();
            }
        })
        .detach();
        let confirm_focus = cx.focus_handle();
        cx.on_blur(&confirm_focus, window, |this, _, cx| {
            this.confirming = None;
            cx.notify();
        })
        .detach();
        Self {
            git,
            message,
            list_open: false,
            left_out_open: false,
            confirming: None,
            confirm_focus,
            form: None,
        }
    }

    /// What closing does now: nothing while a publish runs, and cancelling
    /// while it asks for a password.
    pub fn close_action(&self, cx: &App) -> CloseAction {
        let git = self.git.read(cx);
        close_action(Some(&git.sync.media), git.sync.publishing)
    }

    fn publish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let message = commit_message_to_send(&self.message.read(cx).value());
        self.git
            .update(cx, |git, cx| git.publish(message, window, cx));
    }

    fn revert(&mut self, file: ChangedFile, window: &mut Window, cx: &mut Context<Self>) {
        if file.status == "??" && self.confirming.as_deref() != Some(file.path.as_str()) {
            self.confirming = Some(file.path.clone());
            self.confirm_focus.focus(window, cx);
            cx.notify();
            return;
        }
        self.confirming = None;
        self.git.update(cx, |git, cx| git.revert(file, window, cx));
    }

    fn render_rows(
        &self,
        rows: Vec<ChangeRow>,
        publishing: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rows = rows.into_iter().enumerate().map(|(index, row)| {
            let (label, color) = row.badge.clone();
            let file = row.file.clone();
            let control =
                if !row.revertible {
                    // Rows the publish itself adds have nothing on disk to revert.
                    div().flex_none().size(px(22.)).into_any_element()
                } else if self.confirming.as_deref() == Some(file.path.as_str()) {
                    Button::new(("confirm-delete", index))
                        .track_focus(&self.confirm_focus)
                        .danger()
                        .small()
                        .compact()
                        .label(DELETE_NEW_FILE_CONFIRM)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.revert(file.clone(), window, cx)
                        }))
                        .into_any_element()
                } else {
                    icon_button(("revert", index), IconName::Undo2, revert_label(&file))
                        .with_size(px(22.))
                        .disabled(publishing)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.revert(file.clone(), window, cx)
                        }))
                        .into_any_element()
                };
            h_flex()
                .id(("change", index))
                .gap_2()
                .py_0p5()
                .child(badge(&label, color, cx))
                .child(
                    div()
                        .id(("change-path", index))
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .font_family(cx.theme().mono_font_family.clone())
                        .tooltip({
                            let path = SharedString::from(row.file.path.clone());
                            move |window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(path.clone())
                                    .build(window, cx)
                            }
                        })
                        .child(row.file.path.clone()),
                )
                .child(control)
        });
        v_flex()
            .id("publish-list")
            .mt_2()
            .max_h(px(280.))
            .overflow_y_scroll()
            .children(rows)
    }

    fn render_body(
        &self,
        body: PublishBody,
        publishing: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted = cx.color(Token::TextMuted);
        match body {
            PublishBody::Error(message) => {
                Alert::error("changes-error", message).into_any_element()
            }
            PublishBody::Loading { checking_images } => h_flex()
                .gap_2()
                .py_4()
                .justify_center()
                .child(Spinner::new())
                .when(checking_images, |row| {
                    row.child(div().text_sm().text_color(muted).child("Checking images…"))
                })
                .into_any_element(),
            PublishBody::Empty(text) => div()
                .py_4()
                .text_center()
                .text_sm()
                .text_color(muted)
                .child(text)
                .into_any_element(),
            PublishBody::Changes { toggle, rows } => {
                let open = self.list_open;
                v_flex()
                    .child(
                        fold("publish-changes-toggle", toggle, open).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.list_open = !this.list_open;
                                cx.notify();
                            },
                        )),
                    )
                    .when(open, |list| {
                        list.child(self.render_rows(rows, publishing, cx))
                    })
                    .into_any_element()
            }
        }
    }

    fn render_left_out(
        &self,
        note: LeftOutNote,
        publishing: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let muted = cx.color(Token::TextMuted);
        let mono = cx.theme().mono_font_family.clone();
        let open = self.left_out_open;
        let paths = note.paths.into_iter().map(move |path| {
            div()
                .truncate()
                .text_sm()
                .font_family(mono.clone())
                .child(path)
        });
        v_flex()
            .child(
                fold("left-out-toggle", note.toggle, open)
                    .text_color(muted)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.left_out_open = !this.left_out_open;
                        cx.notify();
                    })),
            )
            .when(open, |section| {
                section.child(
                    v_flex()
                        .mt_1()
                        .gap_2()
                        .child(
                            v_flex()
                                .id("left-out-list")
                                .max_h(px(140.))
                                .overflow_y_scroll()
                                .children(paths),
                        )
                        .child(div().text_sm().text_color(muted).child(LEFT_OUT_REASON))
                        .child(
                            h_flex().child(
                                Button::new("ignore-left-out")
                                    .outline()
                                    .small()
                                    .label(IGNORE_LEFT_OUT)
                                    .disabled(publishing)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.git
                                            .update(cx, |git, cx| git.ignore_left_out(window, cx))
                                    })),
                            ),
                        ),
                )
            })
    }

    fn render_media(&self, notes: MediaNotes) -> impl IntoElement {
        let blockers = notes
            .blockers
            .into_iter()
            .enumerate()
            .map(|(index, blocker)| Alert::error(("blocker", index), blocker));
        v_flex()
            .gap_2()
            .children(
                notes
                    .plan_error
                    .map(|error| Alert::error("plan-error", error)),
            )
            .children(
                notes
                    .uploads
                    .into_iter()
                    .map(|line| note(Icon::new(IconName::CloudUpload), line)),
            )
            .children(
                notes
                    .deletes
                    .map(|line| note(Icon::new(IconName::CloudOff), line)),
            )
            .children(blockers)
            .children(
                notes
                    .kept_copies
                    .into_iter()
                    .map(|line| note(Icon::new(IconName::Info), line)),
            )
    }

    /// One form per request, so a refusal starts over with empty fields.
    fn credential_form(
        &mut self,
        request: &CredentialRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<CredentialForm> {
        match &self.form {
            Some((shown, form)) if shown == request => form.clone(),
            _ => {
                let form =
                    cx.new(|cx| CredentialForm::new(request.clone(), self.git.clone(), window, cx));
                self.form = Some((request.clone(), form.clone()));
                form
            }
        }
    }
}

impl Render for PublishDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let git = self.git.read(cx);
        let (publishing, credential) = (
            git.sync.publishing,
            git.sync.media.credential_request.clone(),
        );
        let scope = git.scope_label();
        let left_out = left_out_note(&git.sync.left_out);
        let state = publish_dialog(
            git.sync.changes.as_deref(),
            git.sync.changes_error.as_deref(),
            Some(&git.sync.media),
            publishing,
            &self.message.read(cx).value(),
            scope.as_deref(),
        );
        let muted = cx.color(Token::TextMuted);
        let has_media = state.media_notes != MediaNotes::default();
        let bottom = match credential {
            Some(request) => {
                let form = self.credential_form(&request, window, cx);
                div().mt_4().child(form).into_any_element()
            }
            None => {
                self.form = None;
                v_flex()
                    .mt_4()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child("Commit message"),
                    )
                    .child(
                        Input::new(&self.message)
                            .aria_label("Commit message")
                            .disabled(publishing),
                    )
                    .children(state.progress.map(|(label, percent)| {
                        v_flex()
                            .mt_2()
                            .gap_1p5()
                            .children(percent.map(|percent| {
                                Progress::new("upload-progress")
                                    .value(percent as f32)
                                    .accessibility_label("Upload progress")
                            }))
                            .child(div().text_sm().text_color(muted).child(label))
                    }))
                    .child(
                        Button::new("publish-now")
                            .primary()
                            .w_full()
                            .mt_3()
                            .label("Publish")
                            .loading(publishing)
                            .disabled(!state.can_publish)
                            .on_click(cx.listener(|this, _, window, cx| this.publish(window, cx))),
                    )
                    .into_any_element()
            }
        };
        v_flex()
            .w_full()
            .children(
                state
                    .scope
                    .map(|scope| div().mb_2().text_xs().text_color(muted).child(scope)),
            )
            .child(self.render_body(state.body, publishing, cx))
            .when(has_media, |dialog| {
                dialog.child(div().mt_3().child(self.render_media(state.media_notes)))
            })
            .children(left_out.map(|note| {
                div()
                    .mt_1()
                    .child(self.render_left_out(note, publishing, cx))
            }))
            .children(
                state
                    .publish_error
                    .map(|error| div().mt_3().child(Alert::error("publish-error", error))),
            )
            .child(bottom)
    }
}

/// Shows or hides what's under it. Lined up with the notes, icon over icon.
fn fold(id: &'static str, label: String, open: bool) -> Button {
    Button::new(id)
        .ghost()
        .small()
        .px_0()
        // As wide as its label, or that would be in the middle of the dialog.
        .self_start()
        .icon(Icon::new(if open {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        }))
        .label(label)
        .aria_expanded(open)
}

/// A line with an icon that stays beside its first line when it wraps.
fn note(icon: Icon, text: impl Into<SharedString>) -> Div {
    h_flex()
        .gap_2()
        .items_start()
        .child(div().flex_none().mt(px(2.)).child(icon.with_size(px(16.))))
        .child(div().flex_1().min_w_0().text_sm().child(text.into()))
}

/// A change's status.
fn badge(label: &str, color: &str, cx: &App) -> Tag {
    let color = cx.color(match color {
        "green" => Token::TextSuccess,
        "yellow" => Token::TextWarning,
        "red" => Token::TextError,
        "blue" => Token::TextAccent,
        _ => Token::TextMuted,
    });
    // The color is behind the text, which it may be too light for.
    Tag::custom(
        color.opacity(0.22),
        cx.color(Token::TextNormal),
        transparent_black(),
    )
    .small()
    .flex_none()
    .child(label.to_string())
}

/// Asks for the storage password that lets this device upload to a CDN
/// source. It's saved in the keychain, never in the site's files.
pub struct CredentialForm {
    request: CredentialRequest,
    git: Entity<SiteGit>,
    key_id: Entity<InputState>,
    secret: Entity<InputState>,
}

impl CredentialForm {
    fn new(
        request: CredentialRequest,
        git: Entity<SiteGit>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let key_id = cx.new(|cx| InputState::new(window, cx));
        let secret = cx.new(|cx| InputState::new(window, cx).masked(true));
        for input in [&key_id, &secret] {
            cx.subscribe_in(input, window, |this, _, event, window, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => this.submit(window, cx),
                _ => {}
            })
            .detach();
        }
        let first = match credential_form(&request.source, CredentialPurpose::Upload).needs_key_id {
            true => &key_id,
            false => &secret,
        };
        first.update(cx, |input, cx| input.focus(window, cx));
        Self {
            request,
            git,
            key_id,
            secret,
        }
    }

    fn credential(&self, cx: &App) -> Option<posto_engine::media::media_io::MediaCredential> {
        credential_from_form(
            &self.request.source,
            &self.key_id.read(cx).value(),
            &self.secret.read(cx).value(),
        )
    }

    fn submit(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(credential) = self.credential(cx) {
            self.git
                .update(cx, |git, cx| git.submit_credential(Some(credential), cx));
        }
    }
}

impl Render for CredentialForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let form = credential_form(&self.request.source, CredentialPurpose::Upload);
        let ready = self.credential(cx).is_some();
        let field = |label: &'static str, input: Input| {
            v_flex()
                .gap_1()
                .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(label))
                .child(input.aria_label(label))
        };
        v_flex()
            .gap_2()
            .child(div().text_sm().child(form.prompt.clone()))
            .children(
                self.request
                    .error
                    .clone()
                    .map(|error| Alert::error("credential-error", error)),
            )
            .when(form.needs_key_id, |form| {
                form.child(field("Access key ID", Input::new(&self.key_id)))
            })
            .child(field(
                form.secret_label,
                Input::new(&self.secret).mask_toggle(),
            ))
            .child(
                h_flex()
                    .mt_1()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("cancel-credential")
                            .outline()
                            .small()
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.git
                                    .update(cx, |git, cx| git.submit_credential(None, cx))
                            })),
                    )
                    .child(
                        Button::new("save-credential")
                            .primary()
                            .small()
                            .label(form.submit_label)
                            .disabled(!ready)
                            .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                    ),
            )
    }
}
