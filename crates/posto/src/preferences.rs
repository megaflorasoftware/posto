//! Settings every window follows.
//!
//! Views that depend on one observe [`Preferences`] with
//! `cx.observe_global::<Preferences>`, so a change reaches every open window.

use crate::backend::{backend, run};
use gpui_kit::{App, Global, Task};
use posto_backend::settings;

pub struct Preferences {
    developer_mode: bool,
}

impl Global for Preferences {}

pub fn init(cx: &mut App) {
    let developer_mode = settings::get_developer_mode(&backend(cx));
    cx.set_global(Preferences { developer_mode });
}

/// Shows the raw editor and the controls that change a site's schemas.
pub fn developer_mode(cx: &App) -> bool {
    cx.global::<Preferences>().developer_mode
}

/// Turns developer mode on or off in every window at once, then saves it.
/// If saving fails, the windows go back and the error comes back.
pub fn set_developer_mode(enabled: bool, cx: &mut App) -> Task<Result<(), String>> {
    apply_developer_mode(enabled, cx);
    let saved = run(cx, move |backend| {
        settings::set_developer_mode(&backend, enabled)
    });
    cx.spawn(async move |cx| {
        let result = saved.await;
        if result.is_err() {
            cx.update(|cx| apply_developer_mode(!enabled, cx));
        }
        result
    })
}

fn apply_developer_mode(enabled: bool, cx: &mut App) {
    if developer_mode(cx) != enabled {
        cx.global_mut::<Preferences>().developer_mode = enabled;
    }
}
