//! Asking whether a site may run something on this computer.

use super::{path_string, Workspace};
use crate::backend::run;
use crate::ui::notify_error;
use gpui_kit::component::dialog::DialogButtonProps;
use gpui_kit::component::WindowExt as _;
use gpui_kit::{Context, Window};
use posto_backend::trust;

impl Workspace {
    /// Asks about the open site. If the answer is no, the preview still offers it.
    pub(super) fn ask_for_trust(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(site) = &self.site else { return };
        let name = site.read(cx).site.name();
        let description = format!(
            "\u{201c}{name}\u{201d} can run its own code on this computer to show a preview and \
             format files. Only trust sites from people you know."
        );
        let (this, site) = (cx.weak_entity(), site.downgrade());
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let (this, site) = (this.clone(), site.clone());
            dialog
                .title("Do you trust this site?")
                .description(description.clone())
                .button_props(
                    DialogButtonProps::default()
                        .show_cancel(true)
                        .cancel_text("Not now")
                        .ok_text("Trust site"),
                )
                .on_ok(move |_, window, cx| {
                    this.update(cx, |this, cx| {
                        // Another can be open by now.
                        if this.site.as_ref().map(|open| open.downgrade()) == Some(site.clone()) {
                            this.trust_site(window, cx);
                        }
                    })
                    .ok();
                    true
                })
        });
    }

    /// Trusts the open site, and starts what waited for that.
    pub(super) fn trust_site(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(site) = self.site.clone() else {
            return;
        };
        let trusted = run(cx, {
            let opened = site.read(cx).site.clone();
            let (opened, root) = (path_string(&opened.repo_root), path_string(&opened.root));
            move |backend| trust::trust(&backend, &opened, &root)
        });
        cx.spawn_in(window, async move |this, cx| {
            let trusted = trusted.await;
            this.update_in(cx, |this, window, cx| {
                if let Err(error) = trusted {
                    return notify_error(format!("Could not trust the site: {error}"), window, cx);
                }
                if this.site.as_ref() == Some(&site) {
                    site.update(cx, |site, cx| site.trusted(cx));
                    this.preview
                        .update(cx, |preview, cx| preview.restart_server(cx));
                }
            })
            .ok();
        })
        .detach();
    }
}
