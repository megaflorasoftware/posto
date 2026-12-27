//! The editor's keyboard shortcuts.
//!
//! Each key goes to the document's own key handling first (lists, code blocks,
//! formatting). Keys it leaves alone do what they do in any text field.

use super::movement::Motion;
use super::view::RichText;
use crate::app::shortcut;
use gpui_kit::base::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
use gpui_kit::{prelude::*, *};
use posto_richtext::commands::Command;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TextFieldKey {
    Nothing,
    Move(Motion),
    Extend(Motion),
    Delete(Motion),
    Page(Page),
}

/// Page Up or Page Down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Page {
    pub down: bool,
    pub caret: PageCaret,
}

/// What paging does to the caret.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PageCaret {
    /// A Mac only scrolls.
    Stays,
    /// Elsewhere the caret keeps its place on the screen...
    Moves,
    /// ...and Shift selects as it goes.
    Extends,
}

/// A key press, named the way ProseMirror names it ("Mod-Shift-7").
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = posto, no_json)]
pub struct Press {
    pub key: &'static str,
    pub otherwise: TextFieldKey,
}

const CONTEXT: &str = "RichText";

pub fn init(cx: &mut App) {
    use Motion::*;
    use TextFieldKey::{Delete, Extend, Move, Nothing};

    let mac = cfg!(target_os = "macos");
    let page = |down, caret| TextFieldKey::Page(Page { down, caret });
    let mut keys = vec![
        ("enter", "Enter", Nothing),
        ("escape", "Escape", Nothing),
        ("shift-enter", "Shift-Enter", Nothing),
        ("tab", "Tab", Nothing),
        ("shift-tab", "Shift-Tab", Nothing),
        ("backspace", "Backspace", Delete(Left)),
        ("shift-backspace", "Shift-Backspace", Delete(Left)),
        ("delete", "Delete", Delete(Right)),
        ("left", "ArrowLeft", Move(Left)),
        ("right", "ArrowRight", Move(Right)),
        ("up", "ArrowUp", Move(Up)),
        ("down", "ArrowDown", Move(Down)),
        ("shift-left", "Shift-ArrowLeft", Extend(Left)),
        ("shift-right", "Shift-ArrowRight", Extend(Right)),
        ("shift-up", "Shift-ArrowUp", Extend(Up)),
        ("shift-down", "Shift-ArrowDown", Extend(Down)),
    ];
    if mac {
        keys.extend([
            ("alt-left", "Alt-ArrowLeft", Move(WordLeft)),
            ("alt-right", "Alt-ArrowRight", Move(WordRight)),
            ("alt-up", "Alt-ArrowUp", Move(BlockStart)),
            ("alt-down", "Alt-ArrowDown", Move(BlockEnd)),
            ("cmd-left", "Mod-ArrowLeft", Move(RowStart)),
            ("cmd-right", "Mod-ArrowRight", Move(RowEnd)),
            ("cmd-up", "Mod-ArrowUp", Move(DocumentStart)),
            ("cmd-down", "Mod-ArrowDown", Move(DocumentEnd)),
            ("home", "Home", Move(DocumentStart)),
            ("end", "End", Move(DocumentEnd)),
            ("alt-shift-left", "Alt-Shift-ArrowLeft", Extend(WordLeft)),
            ("alt-shift-right", "Alt-Shift-ArrowRight", Extend(WordRight)),
            ("alt-shift-up", "Alt-Shift-ArrowUp", Extend(BlockStart)),
            ("alt-shift-down", "Alt-Shift-ArrowDown", Extend(BlockEnd)),
            ("cmd-shift-left", "Mod-Shift-ArrowLeft", Extend(RowStart)),
            ("cmd-shift-right", "Mod-Shift-ArrowRight", Extend(RowEnd)),
            ("cmd-shift-up", "Mod-Shift-ArrowUp", Extend(DocumentStart)),
            ("cmd-shift-down", "Mod-Shift-ArrowDown", Extend(DocumentEnd)),
            ("shift-home", "Shift-Home", Extend(DocumentStart)),
            ("shift-end", "Shift-End", Extend(DocumentEnd)),
            ("cmd-backspace", "Mod-Backspace", Delete(RowStart)),
            ("cmd-delete", "Mod-Delete", Delete(RowEnd)),
            ("alt-backspace", "Alt-Backspace", Delete(WordLeft)),
            ("alt-delete", "Alt-Delete", Delete(WordRight)),
            ("ctrl-k", "Ctrl-k", Delete(RowEnd)),
            ("ctrl-h", "Ctrl-h", Delete(Left)),
            ("ctrl-d", "Ctrl-d", Delete(Right)),
            ("ctrl-a", "Ctrl-a", Move(BlockStart)),
            ("ctrl-e", "Ctrl-e", Move(BlockEnd)),
            ("ctrl-b", "Ctrl-b", Move(Left)),
            ("ctrl-f", "Ctrl-f", Move(Right)),
            ("ctrl-p", "Ctrl-p", Move(Up)),
            ("ctrl-n", "Ctrl-n", Move(Down)),
            ("cmd-y", "Mod-y", Nothing),
            ("pageup", "PageUp", page(false, PageCaret::Stays)),
            ("pagedown", "PageDown", page(true, PageCaret::Stays)),
        ]);
    } else {
        keys.extend([
            ("alt-up", "Alt-ArrowUp", Nothing),
            ("alt-down", "Alt-ArrowDown", Nothing),
            ("ctrl-left", "Mod-ArrowLeft", Move(WordLeft)),
            ("ctrl-right", "Mod-ArrowRight", Move(WordRight)),
            ("ctrl-home", "Mod-Home", Move(DocumentStart)),
            ("ctrl-end", "Mod-End", Move(DocumentEnd)),
            ("home", "Home", Move(RowStart)),
            ("end", "End", Move(RowEnd)),
            ("ctrl-shift-left", "Mod-Shift-ArrowLeft", Extend(WordLeft)),
            (
                "ctrl-shift-right",
                "Mod-Shift-ArrowRight",
                Extend(WordRight),
            ),
            ("ctrl-shift-home", "Mod-Shift-Home", Extend(DocumentStart)),
            ("ctrl-shift-end", "Mod-Shift-End", Extend(DocumentEnd)),
            ("shift-home", "Shift-Home", Extend(RowStart)),
            ("shift-end", "Shift-End", Extend(RowEnd)),
            ("ctrl-backspace", "Mod-Backspace", Delete(WordLeft)),
            ("ctrl-delete", "Mod-Delete", Delete(WordRight)),
            ("ctrl-y", "Mod-y", Nothing),
            ("pageup", "PageUp", page(false, PageCaret::Moves)),
            ("pagedown", "PageDown", page(true, PageCaret::Moves)),
            (
                "shift-pageup",
                "Shift-PageUp",
                page(false, PageCaret::Extends),
            ),
            (
                "shift-pagedown",
                "Shift-PageDown",
                page(true, PageCaret::Extends),
            ),
        ]);
    }
    cx.bind_keys(keys.into_iter().map(|(keystroke, key, otherwise)| {
        KeyBinding::new(keystroke, Press { key, otherwise }, Some(CONTEXT))
    }));

    let shortcuts = [
        (shortcut!("enter"), "Mod-Enter"),
        (shortcut!("b"), "Mod-b"),
        (shortcut!("i"), "Mod-i"),
        (shortcut!("e"), "Mod-e"),
        (shortcut!("k"), "Mod-k"),
        (shortcut!("shift-s"), "Mod-Shift-s"),
        (shortcut!("shift-b"), "Mod-Shift-b"),
        (shortcut!("shift-7"), "Mod-Shift-7"),
        (shortcut!("shift-8"), "Mod-Shift-8"),
        (shortcut!("alt-0"), "Mod-Alt-0"),
        (shortcut!("alt-1"), "Mod-Alt-1"),
        (shortcut!("alt-2"), "Mod-Alt-2"),
        (shortcut!("alt-3"), "Mod-Alt-3"),
        (shortcut!("alt-4"), "Mod-Alt-4"),
        (shortcut!("alt-5"), "Mod-Alt-5"),
        (shortcut!("alt-6"), "Mod-Alt-6"),
        (shortcut!("alt-c"), "Mod-Alt-c"),
    ];
    cx.bind_keys(shortcuts.map(|(keystroke, key)| {
        let press = Press {
            key,
            otherwise: Nothing,
        };
        KeyBinding::new(keystroke, press, Some(CONTEXT))
    }));
    cx.bind_keys([
        KeyBinding::new(shortcut!("a"), SelectAll, Some(CONTEXT)),
        KeyBinding::new(shortcut!("z"), Undo, Some(CONTEXT)),
        KeyBinding::new(shortcut!("shift-z"), Redo, Some(CONTEXT)),
        KeyBinding::new(shortcut!("x"), Cut, Some(CONTEXT)),
        KeyBinding::new(shortcut!("c"), Copy, Some(CONTEXT)),
        KeyBinding::new(shortcut!("v"), Paste, Some(CONTEXT)),
        KeyBinding::new(shortcut!("shift-v"), PasteAsPlainText, Some(CONTEXT)),
    ]);
}

actions!(posto, [PasteAsPlainText]);

/// Connects the shortcuts, and the Edit menu, to an editor.
pub fn handlers<E: InteractiveElement>(element: E, cx: &mut Context<RichText>) -> E {
    let element = on(element, cx, |this, press: &Press, cx| {
        this.press_key(press, cx)
    });
    let element = on(element, cx, |this, _: &SelectAll, cx| {
        this.run(&Command::SelectAll, cx);
    });
    let element = on(element, cx, |this, _: &Undo, cx| {
        this.run(&Command::Undo, cx);
    });
    let element = on(element, cx, |this, _: &Redo, cx| {
        this.run(&Command::Redo, cx);
    });
    let element = on(element, cx, |this, _: &Cut, cx| this.cut(cx));
    let element = on(element, cx, |this, _: &Copy, cx| this.copy(cx));
    let element = on(element, cx, |this, _: &Paste, cx| this.paste(false, cx));
    on(element, cx, |this, _: &PasteAsPlainText, cx| {
        this.paste(true, cx)
    })
}

/// Handles an action while the text itself has the keyboard. The fields on a
/// component's card are inside the editor too, and theirs must not reach it.
fn on<E: InteractiveElement, A: Action>(
    element: E,
    cx: &mut Context<RichText>,
    handle: impl Fn(&mut RichText, &A, &mut Context<RichText>) + 'static,
) -> E {
    element.on_action(cx.listener(move |this, action: &A, window, cx| {
        if this.focus_handle(cx).is_focused(window) {
            handle(this, action, cx);
        } else {
            cx.propagate();
        }
    }))
}
