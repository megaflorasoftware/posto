//! Developer mode dialogs that change a site's schemas: a field's template
//! and rows, a collection's settings and the order of collections. Each
//! writes to `.posto`, then tells its caller, who reads the schemas again.

mod collection;
mod order;
mod template;

pub use collection::CollectionSettingsDialog;
pub use order::CollectionOrderDialog;
pub use template::{FieldTarget, RowsDialog, TemplateDialog};

use crate::theme::{ActiveColors as _, Token};
use gpui_kit::component::alert::Alert;
use gpui_kit::component::v_flex;
use gpui_kit::{prelude::*, *};
use std::rc::Rc;

/// Called once a dialog has written its file, with the file's path.
pub type OnSaved = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// A control with its label above and a description between the two, as
/// the old app's inputs had them.
fn labeled(
    label: &'static str,
    description: Option<&'static str>,
    control: impl IntoElement,
    cx: &App,
) -> Div {
    v_flex()
        .gap_1()
        .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(label))
        .children(description.map(|description| {
            div()
                .text_xs()
                .text_color(cx.color(Token::TextMuted))
                .child(description)
        }))
        .child(control)
}

fn save_error(error: Option<&SharedString>) -> Option<Alert> {
    error.map(|error| Alert::error("save-error", error.clone()))
}
