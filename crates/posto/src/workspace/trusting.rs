//! Asking whether a site may run something on this computer.

use super::{path_string, Workspace};
use crate::backend::run;
use crate::ui::notify_error;
use gpui_kit::component::dialog::DialogButtonProps;
use gpui_kit::component::WindowExt as _;
use gpui_kit::{App, Context, Window};
use posto_backend::trust;
use std::rc::Rc;

/// Asks about the site called `name`, and runs `trust` only for that button.
fn ask(
    name: &str,
    trust: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let description = format!(
        "\u{201c}{name}\u{201d} can run its own code on this computer to show a preview and \
         format files. Only trust sites from people you know."
    );
    let trust = Rc::new(trust);
    window.open_alert_dialog(cx, move |dialog, _, _| {
        let trust = trust.clone();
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
                trust(window, cx);
                true
            })
    });
}

impl Workspace {
    /// Asks about the open site. If the answer is no, the preview still offers it.
    pub(super) fn ask_for_trust(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(site) = &self.site else { return };
        let name = site.read(cx).site.name();
        let (this, site) = (cx.weak_entity(), site.downgrade());
        let trust = move |window: &mut Window, cx: &mut App| {
            this.update(cx, |this, cx| {
                // Another can be open by now.
                if this.site.as_ref().map(|open| open.downgrade()) == Some(site.clone()) {
                    this.trust_site(window, cx);
                }
            })
            .ok();
        };
        ask(&name, trust, window, cx);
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

#[cfg(test)]
mod tests {
    use super::ask;
    use gpui_kit::component::{Root, WindowExt as _};
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        div, prelude::*, App, Context, IntoElement, KeyUpEvent, Keystroke, Render, TestAppContext,
        VisualTestContext, Window,
    };
    use std::cell::Cell;
    use std::rc::Rc;

    struct Blank;

    impl Render for Blank {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full()
        }
    }

    /// How often the site is trusted after `answer`, which has to close the question.
    fn trusted(cx: &mut TestAppContext, answer: impl FnOnce(&mut VisualTestContext)) -> usize {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::ui::dialog::init(cx);
        });
        let (_, cx) = cx.add_window_view(|window, cx| {
            let blank = cx.new(|_| Blank);
            Root::new(blank, window, cx)
        });
        let count = Rc::new(Cell::new(0));
        let counted = count.clone();
        cx.update(|window, cx| {
            let trust = move |_: &mut Window, _: &mut App| counted.set(counted.get() + 1);
            ask("site", trust, window, cx);
        });
        cx.run_until_parked();
        assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
        answer(cx);
        cx.run_until_parked();
        assert!(!cx.update(|window, cx| window.has_active_dialog(cx)));
        count.get()
    }

    fn press(keys: &'static str) -> impl FnOnce(&mut VisualTestContext) {
        move |cx| {
            for key in keys.split(' ') {
                // A button is pressed when the key comes up again.
                cx.simulate_keystrokes(key);
                let keystroke = Keystroke::parse(key).unwrap();
                cx.simulate_event(KeyUpEvent { keystroke });
                cx.run_until_parked();
            }
        }
    }

    fn click(button: &'static str) -> impl FnOnce(&mut VisualTestContext) {
        move |cx| cx.update(|window, cx| window.click(button, cx))
    }

    #[gpui_kit::test]
    fn only_its_button_trusts_a_site(cx: &mut TestAppContext) {
        assert_eq!(trusted(cx, click("ok")), 1);
        for _ in 0..25 {
            assert_eq!(trusted(cx, click("cancel")), 0);
        }
        // Whoever was typing when the question came up hasn't answered it: "Not now" has
        // the keyboard.
        for keys in ["escape", "enter", "space", "a b enter"] {
            assert_eq!(trusted(cx, press(keys)), 0, "{keys}");
        }
        assert_eq!(trusted(cx, press("tab enter")), 1);
    }
}
