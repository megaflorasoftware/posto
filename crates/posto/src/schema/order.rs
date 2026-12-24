//! The order of collections in the sidebar, saved to `.posto/index.json`.
//! Ported from `CollectionOrderDialog.tsx`.

use super::{save_error, OnSaved};
use crate::backend::run;
use crate::ui::icon_button;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _, WindowExt as _};
use gpui_kit::{prelude::*, *};
use posto_core::posto::config::POSTO_INDEX_PATH;
use posto_core::ContentEntry;
use posto_engine::collection_settings::CollectionOrder;

pub struct CollectionOrderDialog {
    root: String,
    order: CollectionOrder,
    /// Saving waits until `.posto/index.json` has been read, so the keys
    /// this dialog doesn't own survive.
    loaded: bool,
    saving: bool,
    error: Option<SharedString>,
    on_saved: OnSaved,
}

impl CollectionOrderDialog {
    /// `collections` are in the order the sidebar shows them.
    pub fn open(
        root: String,
        collections: Vec<ContentEntry>,
        on_saved: OnSaved,
        window: &mut Window,
        cx: &mut App,
    ) {
        let dialog = cx.new(|_| Self {
            root: root.clone(),
            order: CollectionOrder::from_source(None, &collections),
            loaded: false,
            saving: false,
            error: None,
            on_saved,
        });
        window.open_dialog(cx, {
            let dialog = dialog.clone();
            move |modal, _, _| {
                modal
                    .title("Collection order")
                    .w(px(400.))
                    .child(dialog.clone())
            }
        });
        let loaded = run(cx, move |_| CollectionOrder::load(&root, &collections));
        window
            .spawn(cx, async move |cx| {
                let order = loaded.await;
                dialog.update(cx, |dialog, cx| {
                    // Moves made while it was read carry over.
                    let mut order = order;
                    order.order = std::mem::take(&mut dialog.order.order);
                    dialog.order = order;
                    dialog.loaded = true;
                    cx.notify();
                });
            })
            .detach();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving || !self.loaded {
            return;
        }
        let order = self.order.clone();
        self.saving = true;
        self.error = None;
        let path = format!("{}/{POSTO_INDEX_PATH}", self.root);
        let root = self.root.clone();
        let written = run(cx, move |_| order.save(&root));
        let on_saved = self.on_saved.clone();
        cx.spawn_in(window, async move |this, cx| {
            let written = written.await;
            this.update_in(cx, |this, window, cx| {
                match written {
                    Ok(()) => {
                        window.close_dialog(cx);
                        on_saved(path, window, cx);
                    }
                    Err(error) => {
                        this.error = Some(error.into());
                        this.saving = false;
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

impl CollectionOrderDialog {
    fn move_item(&mut self, index: usize, delta: isize, cx: &mut Context<Self>) {
        self.order.move_item(index, delta);
        cx.notify();
    }
}

impl Render for CollectionOrderDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let last = self.order.order.len().saturating_sub(1);
        let rows = self.order.order.iter().enumerate().map(|(index, name)| {
            let label = self.order.label(name).to_string();
            h_flex()
                .gap_1()
                .py_1()
                .text_sm()
                .child(div().flex_1().min_w_0().truncate().child(label.clone()))
                .child(
                    icon_button(
                        ("move-up", index),
                        IconName::ChevronUp,
                        format!("Move {label} up"),
                    )
                    .disabled(index == 0)
                    .on_click(cx.listener(move |this, _, _, cx| this.move_item(index, -1, cx))),
                )
                .child(
                    icon_button(
                        ("move-down", index),
                        IconName::ChevronDown,
                        format!("Move {label} down"),
                    )
                    .disabled(index == last)
                    .on_click(cx.listener(move |this, _, _, cx| this.move_item(index, 1, cx))),
                )
        });
        v_flex()
            .gap_3()
            .children(save_error(self.error.as_ref()))
            .child(v_flex().children(rows))
            .child(
                Button::new("save-collection-order")
                    .primary()
                    .small()
                    .w_full()
                    .label("Save")
                    .disabled(self.saving || !self.loaded)
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            )
    }
}
