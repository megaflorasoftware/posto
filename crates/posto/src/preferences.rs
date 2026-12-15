//! Settings every window follows.

use crate::backend::backend;
use gpui_kit::{App, Global};
use posto_backend::settings;

struct Preferences {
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
