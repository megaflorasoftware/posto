//! Asking before a window closes on what couldn't be saved. Everything else is
//! saved on the way out.

use super::Workspace;
use gpui_kit::component::button::ButtonVariant;
use gpui_kit::component::dialog::DialogButtonProps;
use gpui_kit::component::WindowExt as _;
use gpui_kit::{prelude::*, *};
use posto_core::project::layout::SiteLayout;
use posto_engine::editor_pane::lost_notice;
use posto_engine::form::Unsaved;
use std::rc::Rc;

/// Every window's workspace, to ask on quitting.
#[derive(Default)]
struct Workspaces(Vec<(AnyWindowHandle, WeakEntity<Workspace>)>);

impl Global for Workspaces {}

/// Quits by way of `quit`, unless values would be lost and the user would
/// rather keep them. Call it with no window busy.
pub fn quit_with(cx: &mut App, quit: impl Fn(&mut App) + 'static) {
    let workspaces = &mut cx.default_global::<Workspaces>().0;
    workspaces.retain(|(_, workspace)| workspace.upgrade().is_some());
    let losing: Vec<_> = workspaces
        .clone()
        .into_iter()
        .filter_map(|(window, workspace)| {
            let workspace = workspace.upgrade()?;
            let losses = workspace.read(cx).losses(cx);
            (!losses.is_empty()).then_some((window, workspace, losses))
        })
        .collect();
    let mut all = Losses::default();
    for (_, _, losses) in &losing {
        all.values.extend(losses.values.clone());
        all.unwritten.extend(losses.unwritten.clone());
    }
    let (Some(notice), Some((window, workspace, _))) = (all.notice(), losing.first()) else {
        return quit(cx);
    };
    cx.activate(true);
    let asked = window.update(cx, |_, window, cx| {
        window.activate_window();
        workspace.update(cx, |workspace, cx| {
            workspace.ask_to_lose(
                notice,
                "Discard and quit",
                move |_, cx| quit(cx),
                window,
                cx,
            )
        });
    });
    if let Err(error) = asked {
        log::warn!("could not ask before quitting: {error}");
    }
}

/// Quits, asking first if values would be lost.
pub fn quit(cx: &mut App) {
    quit_with(cx, |cx| cx.quit());
}

/// What would be gone with a window.
#[derive(Default)]
struct Losses {
    /// Which files go by the name of their folder.
    layout: SiteLayout,
    /// By file, those that couldn't be saved.
    values: Vec<(String, Vec<Unsaved>)>,
    /// Files that couldn't be written, such as read-only ones.
    unwritten: Vec<String>,
}

impl Losses {
    fn is_empty(&self) -> bool {
        self.values.is_empty() && self.unwritten.is_empty()
    }

    fn notice(&self) -> Option<String> {
        lost_notice(&self.layout, &self.values, &self.unwritten)
    }
}

impl Workspace {
    fn losses(&self, cx: &App) -> Losses {
        let file = self.session.read(cx).file();
        let unwritten = file.file_path().filter(|_| file.could_not_save());
        let site = self.site.as_ref().map(|site| site.read(cx));
        let layout = site.map(|site| site.data.schemas.config.layout.clone());
        Losses {
            layout: layout.unwrap_or_default(),
            values: self.editor.read(cx).unsaved(cx),
            unwritten: unwritten
                .map(str::to_string)
                .into_iter()
                .chain(self.unwritten_entries(cx))
                .collect(),
        }
    }

    fn unwritten_entries(&self, cx: &App) -> Vec<String> {
        let site = self.site.as_ref();
        site.map(|site| site.read(cx).media.read(cx).unwritten())
            .unwrap_or_default()
    }

    /// Goes on to another site, or to none. Edits are saved first, and if some
    /// can't be, the user is asked before they're lost.
    pub(super) fn leave_site(
        &mut self,
        go: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(site) = &self.site else {
            return go(self, window, cx);
        };
        let media = site.read(cx).media.clone();
        media.update(cx, |media, cx| media.save_entries(cx));
        let saved = self.session.update(cx, |session, cx| session.flush(cx));
        cx.spawn_in(window, async move |this, cx| {
            saved.await;
            this.update_in(cx, |this, window, cx| {
                let losses = Losses {
                    values: this.editor.read(cx).unsaved_in_site(cx),
                    ..this.losses(cx)
                };
                let Some(notice) = losses.notice() else {
                    return go(this, window, cx);
                };
                let workspace = cx.weak_entity();
                let go = std::cell::Cell::new(Some(go));
                let leave = move |window: &mut Window, cx: &mut App| {
                    if let Some(go) = go.take() {
                        workspace.update(cx, |this, cx| go(this, window, cx)).ok();
                    }
                };
                this.ask_to_lose(notice, "Discard and leave", leave, window, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Asks for this window too when the app quits, or its close button is
    /// pressed.
    pub(super) fn watch_closing(window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let window_handle = window.window_handle();
        let workspaces = &mut cx.default_global::<Workspaces>().0;
        workspaces.push((window_handle, this.clone()));
        window.on_window_should_close(cx, move |window, cx| {
            this.update(cx, |this, cx| this.may_close(window, cx))
                .unwrap_or(true)
        });
    }

    pub(super) fn close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.may_close(window, cx) {
            window.remove_window();
        }
    }

    /// Whether nothing would be lost with the window. If something would, asks,
    /// and closes it when that's all right.
    fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(notice) = self.losses(cx).notice() else {
            return true;
        };
        let close = |window: &mut Window, _: &mut App| window.remove_window();
        self.ask_to_lose(notice, "Discard and close", close, window, cx);
        false
    }

    fn ask_to_lose(
        &mut self,
        notice: String,
        discard_text: &'static str,
        discard: impl Fn(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Pressing the shortcut again doesn't ask twice.
        if std::mem::replace(&mut self.asking, true) {
            return;
        }
        let this = cx.weak_entity();
        let asked = move |cx: &mut App| {
            this.update(cx, |this, _| this.asking = false).ok();
        };
        confirm_loss(notice, discard_text, discard, asked, window, cx);
    }
}

/// Asks before edits are lost. `asked` runs whatever the answer is.
pub(super) fn confirm_loss(
    notice: impl Into<SharedString>,
    discard_text: &'static str,
    discard: impl Fn(&mut Window, &mut App) + 'static,
    asked: impl Fn(&mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let notice = notice.into();
    let (discard, asked) = (Rc::new(discard), Rc::new(asked));
    window.open_alert_dialog(cx, move |dialog, _, _| {
        let (discard, asked) = (discard.clone(), asked.clone());
        dialog
            .title("Discard unsaved changes?")
            .description(notice.clone())
            .button_props(
                DialogButtonProps::default()
                    .show_cancel(true)
                    .cancel_text("Keep editing")
                    .ok_variant(ButtonVariant::Danger)
                    .ok_text(discard_text),
            )
            .on_ok(move |_, window, cx| {
                discard(window, cx);
                true
            })
            .on_close(move |_, _, cx| asked(cx))
    });
}

#[cfg(test)]
mod tests {
    use super::confirm_loss;
    use gpui_kit::component::{Root, WindowExt as _};
    use gpui_kit::{
        div, prelude::*, App, Context, IntoElement, KeyUpEvent, Keystroke, Render, TestAppContext,
        Window,
    };
    use std::cell::Cell;
    use std::rc::Rc;

    struct Blank;

    impl Render for Blank {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full()
        }
    }

    /// Asks, presses keys, and says what ran: the discarding, and the end of the
    /// question.
    fn answer(keys: &'static str, cx: &mut TestAppContext) -> (bool, bool) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::ui::dialog::init(cx);
        });
        let (_, cx) = cx.add_window_view(|window, cx| {
            let blank = cx.new(|_| Blank);
            Root::new(blank, window, cx)
        });
        let (discarded, asked) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
        let (discard, done) = (discarded.clone(), asked.clone());
        cx.update(|window, cx| {
            let discard = move |_: &mut Window, _: &mut App| discard.set(true);
            let done = move |_: &mut App| done.set(true);
            confirm_loss("a.md: Price", "Discard and quit", discard, done, window, cx);
        });
        cx.run_until_parked();
        assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
        for key in keys.split(' ') {
            // A button is pressed when the key comes up again.
            cx.simulate_keystrokes(key);
            let keystroke = Keystroke::parse(key).unwrap();
            cx.simulate_event(KeyUpEvent { keystroke });
            cx.run_until_parked();
        }
        (discarded.get(), asked.get())
    }

    #[gpui_kit::test]
    fn values_are_only_lost_when_the_user_says_so(cx: &mut TestAppContext) {
        assert_eq!(answer("escape", cx), (false, true));
        // "Keep editing" has the keyboard.
        assert_eq!(answer("enter", cx), (false, true));
        assert_eq!(answer("tab enter", cx), (true, true));
    }
}
