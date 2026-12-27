use crate::theme::{ActiveColors as _, Token};
use gpui_kit::{prelude::*, *};

/// How a row of any list shows that it's the one that's open or selected, and
/// otherwise that the pointer is on it.
pub trait RowStates: Sized {
    fn row_states(self, on: bool, cx: &App) -> Self;
}

impl RowStates for Stateful<Div> {
    fn row_states(self, on: bool, cx: &App) -> Self {
        let hover = cx.color(Token::BackgroundModifierHover);
        match on {
            true => self
                .bg(cx.color(Token::NavItemBackgroundActive))
                .text_color(cx.color(Token::NavItemColorActive)),
            false => self.hover(move |row| row.bg(hover)),
        }
    }
}

/// For what's quieter than the name in such a row, as its icon.
pub fn row_muted(on: bool, cx: &App) -> Hsla {
    cx.color(match on {
        true => Token::NavItemColorActive,
        false => Token::TextMuted,
    })
}
