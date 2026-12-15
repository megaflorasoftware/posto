//! The clipboard with its HTML, which GPUI's own doesn't carry. It's how
//! formatting moves between the editor and browsers or word processors.

use gpui_kit::{App, Global};
use posto_richtext::clipboard::{ClipboardData, PasteInput};

/// Kept open: on Linux, what was copied is gone once its owner closes.
#[derive(Default)]
struct RichClipboard(Option<arboard::Clipboard>);

impl Global for RichClipboard {}

fn with_clipboard<T>(
    cx: &mut App,
    f: impl FnOnce(&mut arboard::Clipboard) -> Result<T, arboard::Error>,
) -> Option<T> {
    let shared = cx.default_global::<RichClipboard>();
    if shared.0.is_none() {
        shared.0 = arboard::Clipboard::new()
            .inspect_err(|error| log::error!("could not open the clipboard: {error}"))
            .ok();
    }
    match f(shared.0.as_mut()?) {
        Ok(value) => Some(value),
        Err(arboard::Error::ContentNotAvailable) => None,
        Err(error) => {
            log::error!("clipboard: {error}");
            None
        }
    }
}

pub fn write(data: ClipboardData, cx: &mut App) {
    with_clipboard(cx, |clipboard| {
        clipboard.set_html(data.html, Some(data.text))
    });
}

pub fn read(plain: bool, cx: &mut App) -> PasteInput {
    let html = with_clipboard(cx, |clipboard| clipboard.get().html());
    let text = with_clipboard(cx, |clipboard| clipboard.get_text());
    PasteInput { text, html, plain }
}
