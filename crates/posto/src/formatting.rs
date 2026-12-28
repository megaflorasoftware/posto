//! Telling the user when a site's formatter doesn't work.

use crate::backend::run;
use crate::ui::notify_error;
use gpui_kit::component::dialog::DialogButtonProps;
use gpui_kit::component::WindowExt as _;
use gpui_kit::*;
use posto_backend::format::{self, Trouble};

/// Says what's wrong, or asks whether to install what's missing for the site at
/// `root`.
pub fn tell(trouble: &Trouble, root: String, window: &mut Window, cx: &mut App) {
    let (label, packages) = match trouble {
        Trouble::Failed(error) => return notify_error(error.clone(), window, cx),
        Trouble::Missing { label, packages } => (label, packages.join(", ")),
    };
    let title = format!("Install {label}?");
    let description = format!(
        "This site formats its files with {label}. Posto would download these Python \
         packages: {packages}."
    );
    window.open_alert_dialog(cx, move |dialog, _, _| {
        let root = root.clone();
        dialog
            .title(title.clone())
            .description(description.clone())
            .button_props(
                DialogButtonProps::default()
                    .show_cancel(true)
                    .cancel_text("Not now")
                    .ok_text("Install"),
            )
            .on_ok(move |_, window, cx| {
                let root = root.clone();
                let installed = run(cx, move |backend| format::install(&backend, &root));
                window
                    .spawn(cx, async move |cx| {
                        if let Err(error) = installed.await {
                            cx.update(|window, cx| notify_error(error, window, cx)).ok();
                        }
                    })
                    .detach();
                true
            })
    });
}
