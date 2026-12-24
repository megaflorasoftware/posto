//! The Settings dialog. Ported from the `Modal` at the end of `App.tsx`.

use crate::preferences::{self, Preferences};
use crate::ui::notify_error;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::WindowExt as _;
use gpui_kit::{prelude::*, *};

pub fn open(window: &mut Window, cx: &mut App) {
    let view = cx.new(SettingsView::new);
    window.open_dialog(cx, move |dialog, _, _| {
        dialog.title("Settings").w(px(440.)).child(view.clone())
    });
}

struct SettingsView {
    _preferences: Subscription,
}

impl SettingsView {
    fn new(cx: &mut Context<Self>) -> Self {
        // Another window may change the setting while this one shows it.
        let preferences = cx.observe_global::<Preferences>(|_, cx| cx.notify());
        Self {
            _preferences: preferences,
        }
    }
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().pb_2().child(
            Switch::new("developer-mode")
                .label("Enable developer mode")
                .checked(preferences::developer_mode(cx))
                .on_change(|enabled, window, cx| {
                    let saved = preferences::set_developer_mode(*enabled, cx);
                    window
                        .spawn(cx, async move |cx| {
                            if let Err(error) = saved.await {
                                let message = format!("Could not save settings: {error}");
                                cx.update(|window, cx| notify_error(message, window, cx))
                                    .ok();
                            }
                        })
                        .detach();
                }),
        )
    }
}
