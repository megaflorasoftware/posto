use gpui_kit::*;

/// Enter presses the button that has the keyboard. Dialogs would otherwise take
/// it for their main button, whichever one that is. Call it after
/// `gpui_kit::init`, whose key this takes back.
pub fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("enter", NoAction, Some("Dialog"))]);
}
