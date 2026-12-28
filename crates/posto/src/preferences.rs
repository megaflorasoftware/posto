//! Settings every window follows.
//!
//! Views that depend on one observe [`Preferences`] with
//! `cx.observe_global::<Preferences>`, so a change reaches every open window.

use crate::backend::{backend, run};
use gpui_kit::{App, Global, Task};
use posto_backend::{settings, Backend};

#[derive(Clone, Copy, PartialEq)]
pub struct Preferences {
    developer_mode: bool,
    format_on_save: bool,
}

impl Global for Preferences {}

pub fn init(cx: &mut App) {
    let backend = backend(cx);
    cx.set_global(Preferences {
        developer_mode: settings::get_developer_mode(&backend),
        format_on_save: settings::get_format_on_save(&backend),
    });
}

/// Shows the raw editor and the controls that change a site's schemas.
pub fn developer_mode(cx: &App) -> bool {
    cx.global::<Preferences>().developer_mode
}

/// Formats files when they're saved.
pub fn format_on_save(cx: &App) -> bool {
    cx.global::<Preferences>().format_on_save
}

pub fn set_developer_mode(enabled: bool, cx: &mut App) -> Task<Result<(), String>> {
    let save = settings::set_developer_mode;
    set(enabled, |all| &mut all.developer_mode, save, cx)
}

pub fn set_format_on_save(enabled: bool, cx: &mut App) -> Task<Result<(), String>> {
    let save = settings::set_format_on_save;
    set(enabled, |all| &mut all.format_on_save, save, cx)
}

/// Turns something on or off in every window at once, then saves it. If saving
/// fails, the windows go back and the error comes back.
fn set(
    enabled: bool,
    of: fn(&mut Preferences) -> &mut bool,
    save: fn(&Backend, bool) -> Result<(), String>,
    cx: &mut App,
) -> Task<Result<(), String>> {
    apply(enabled, of, cx);
    let saved = run(cx, move |backend| save(&backend, enabled));
    cx.spawn(async move |cx| {
        let result = saved.await;
        if result.is_err() {
            cx.update(|cx| apply(!enabled, of, cx));
        }
        result
    })
}

fn apply(enabled: bool, of: fn(&mut Preferences) -> &mut bool, cx: &mut App) {
    let mut all = *cx.global::<Preferences>();
    *of(&mut all) = enabled;
    if all != *cx.global::<Preferences>() {
        cx.set_global(all);
    }
}
