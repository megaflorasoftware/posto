//! The dialogs and the drawer, opened over the window.

use super::controller::SiteGit;
use super::dialog::PublishDialog;
use super::drawer::DeploymentDrawer;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::{v_flex, ActiveTheme as _, WindowExt as _};
use gpui_kit::{prelude::*, *};
use posto_engine::publish::branches::conflict_dialog;
use posto_engine::publish::publish_modal::{CloseAction, TITLE};

impl SiteGit {
    pub(super) fn show_publish_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.publish_dialog.is_some() {
            return;
        }
        let git = cx.entity();
        let dialog = cx.new(|cx| PublishDialog::new(git.clone(), window, cx));
        let id = window.open_dialog(cx, move |modal, _, cx| {
            // Nothing dismisses it while an upload or a push runs. While it
            // asks for the storage password, dismissing it cancels that
            // instead, and the dialog stays.
            let dismissable = dialog.read(cx).close_action(cx) != CloseAction::Stay;
            let (git, asking) = (git.clone(), git.clone());
            let shown = dialog.clone();
            modal
                .title(TITLE)
                .w(px(460.))
                .close_button(dismissable)
                .keyboard(dismissable)
                .overlay_closable(dismissable)
                .on_cancel(move |_, _, cx| match shown.read(cx).close_action(cx) {
                    CloseAction::Close => true,
                    CloseAction::Stay => false,
                    CloseAction::CancelCredential => {
                        asking.update(cx, |git, cx| git.submit_credential(None, cx));
                        false
                    }
                })
                .on_close(move |_, _, cx| {
                    git.update(cx, |git, _| git.publish_dialog = None);
                })
                .child(dialog.clone())
        });
        self.publish_dialog = Some(id);
    }

    pub(super) fn close_publish_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.publish_dialog.take() {
            window.close_dialog_by_id(id, cx);
        }
    }

    pub(super) fn show_branch_conflict(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(conflict) = self.branches.conflict.clone() else {
            return;
        };
        let git = cx.entity();
        window.open_dialog(cx, move |modal, _, cx| {
            let muted = cx.theme().muted_foreground;
            let (cancel, discard) = (git.clone(), git.clone());
            let on_close = git.clone();
            modal
                .title(conflict_dialog::TITLE)
                .w(px(460.))
                .on_close(move |_, _, cx| {
                    on_close.update(cx, |git, cx| git.clear_conflict(cx));
                })
                .child(
                    v_flex()
                        .gap_3()
                        .text_sm()
                        .child(conflict_dialog::explanation(&conflict))
                        .child(v_flex().pl_4().gap_1().children(conflict.files.iter().map(
                            |file| {
                                div()
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .child(format!("• {file}"))
                            },
                        )))
                        .child(div().text_color(muted).child(conflict_dialog::ADVICE)),
                )
                .footer(
                    DialogFooter::new()
                        .child(
                            Button::new("conflict-cancel")
                                .outline()
                                .label(conflict_dialog::CANCEL)
                                .on_click(move |_, window, cx| {
                                    cancel.update(cx, |git, cx| git.clear_conflict(cx));
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            // Filled red, as the old app's; the kit's danger button is a tint.
                            Button::new("conflict-discard")
                                .danger()
                                .bg(cx.theme().danger)
                                .text_color(cx.theme().danger_foreground)
                                .label(conflict_dialog::DISCARD)
                                .on_click(move |_, window, cx| {
                                    discard.update(cx, |git, cx| git.force_switch(window, cx));
                                    window.close_dialog(cx);
                                }),
                        ),
                )
        });
    }

    pub fn open_drawer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let git = cx.entity();
        let drawer = cx.new(|cx| DeploymentDrawer::new(git, cx));
        window.open_sheet(cx, move |sheet, _, _| {
            sheet
                .title(posto_engine::publish::deployment::DRAWER_TITLE)
                .size(px(360.))
                .child(drawer.clone())
        });
    }
}
