use crate::theme::{hsla, ActiveColors as _, Part};
use gpui_kit::*;

/// Gives a text field what a theme has for those beside the kit's own colors.
pub trait ThemedField: Styled {
    fn themed(self, cx: &App) -> Self {
        let look = cx.look(Part::Input);
        let field = match look.background {
            Some(background) => self.bg(hsla(background)),
            None => self,
        };
        match look.color {
            Some(color) => field.text_color(hsla(color)),
            None => field,
        }
    }
}

impl<T: Styled> ThemedField for T {}
