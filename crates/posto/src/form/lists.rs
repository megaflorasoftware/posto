//! Fields that repeat: rows to add, remove and drag into order.

use super::fields::FieldForm;
use crate::theme::{ActiveColors as _, Token, RADIUS, RADIUS_SMALL};
use crate::ui::Thumbnail;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    h_flex, v_flex, Disableable as _, Icon, Sizable as _, Size as FieldSize, StyleSized as _,
};
use gpui_kit::{prelude::*, *};
use posto_engine::form::{FieldRow, ListControl, ListItem};

/// A row on its way to another place in its list.
#[derive(Clone)]
struct DraggedRow {
    form: EntityId,
    list: String,
    index: usize,
    label: SharedString,
}

impl Render for DraggedRow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .gap_2()
            .px_2()
            .py_1()
            .max_w(px(260.))
            .rounded(RADIUS)
            .border_1()
            .border_color(cx.color(Token::InteractiveAccent))
            .bg(cx.color(Token::ModalBackground))
            .shadow_md()
            .text_sm()
            .child(Icon::new(IconName::GripVertical).small())
            .child(div().truncate().child(self.label.clone()))
    }
}

impl FieldForm {
    pub(super) fn list(
        &mut self,
        row: &FieldRow,
        id: &str,
        list: &ListControl,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let items: Vec<_> = list
            .items
            .iter()
            .map(|item| self.item(row, id, list, item, window, cx))
            .collect();
        let path = row.path.clone();
        v_flex()
            .w_full()
            .gap_2()
            .children(items)
            .child(
                h_flex().child(
                    Button::new(SharedString::from(format!("add-{id}")))
                        .outline()
                        .small()
                        .label("Add item")
                        .disabled(!list.can_add)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.edit(cx, |form| form.list_append(&path));
                        })),
                ),
            )
            .into_any_element()
    }

    fn item(
        &mut self,
        row: &FieldRow,
        list_id: &str,
        list: &ListControl,
        item: &ListItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = format!("{list_id}#{}", item.id);
        let index = item.index;
        let content = match &item.row {
            Some(row) => self.row(row, id.clone(), window, cx),
            None => h_flex()
                .gap_2()
                .when(list.thumbnails, |summary| {
                    summary.child(
                        div()
                            .size(px(32.))
                            .flex_none()
                            .overflow_hidden()
                            .rounded(RADIUS_SMALL)
                            .bg(cx.color(Token::BackgroundPrimaryAlt))
                            .child(Thumbnail::new(item.thumbnail.clone(), 96)),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .child(item.summary.clone()),
                )
                .into_any_element(),
        };
        let summarized = item.row.is_none();

        let action = |name: &str, icon: IconName, label: &'static str| {
            Button::new(SharedString::from(format!("{name}-{id}")))
                .ghost()
                .xsmall()
                .icon(icon)
                .tooltip(label)
                .accessibility_label(label)
        };
        let expand = {
            let path = row.path.clone();
            cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.update_form(cx, |form| form.set_item_expanded(&path, index, summarized));
            })
        };
        let remove = {
            let path = row.path.clone();
            action("remove", IconName::X, "Remove")
                .disabled(!list.can_remove)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.edit(cx, |form| form.list_remove(&path, index));
                }))
        };
        let actions = match (list.objects, summarized) {
            (true, false) => {
                h_flex().child(action("done", IconName::Check, "Done").on_click(expand))
            }
            (true, true) => h_flex()
                .child(action("edit", IconName::Pencil, "Edit").on_click(expand))
                .child(remove),
            _ => {
                let open = item.row.as_ref();
                let open = open.and_then(|row| self.open_media(row, &id, cx));
                h_flex().children(open).child(remove)
            }
        };

        let dragged = DraggedRow {
            form: cx.entity_id(),
            list: list_id.to_string(),
            index,
            label: match item.summary.as_str() {
                "" => format!("Item {}", index + 1).into(),
                summary => summary.to_string().into(),
            },
        };
        let same_list = {
            let (form, list) = (dragged.form, dragged.list.clone());
            move |row: &DraggedRow| row.form == form && row.list == list
        };
        let accent = cx.color(Token::InteractiveAccent);
        let chosen = cx.color(Token::BackgroundModifierActiveHover);
        // Level with the first field, however tall the rest is.
        let beside_field = |controls: Div| match summarized {
            true => controls,
            false => controls.input_h(FieldSize::Medium),
        };
        h_flex()
            .id(SharedString::from(format!("item-{id}")))
            .w_full()
            .gap_1()
            .when(!summarized, |row| row.items_start())
            .px_1p5()
            .py(if summarized { px(4.) } else { px(7.) })
            .border_1()
            .border_color(cx.color(Token::BackgroundModifierBorder))
            .rounded(RADIUS)
            .can_drop({
                let same_list = same_list.clone();
                move |row, _, _| row.downcast_ref().is_some_and(&same_list)
            })
            .drag_over::<DraggedRow>(move |style, row, _, _| match same_list(row) {
                true => style.border_color(accent).bg(chosen),
                false => style,
            })
            .on_drop(cx.listener({
                let path = row.path.clone();
                move |this, row: &DraggedRow, _, cx| {
                    if row.index != index {
                        this.edit(cx, |form| form.list_move(&path, row.index, index));
                    }
                }
            }))
            .child(
                div()
                    .map(beside_field)
                    .id(SharedString::from(format!("handle-{id}")))
                    .flex_none()
                    .flex()
                    .items_center()
                    .cursor_grab()
                    .text_color(cx.color(Token::TextMuted))
                    .tooltip(|window, cx| Tooltip::new("Drag to reorder").build(window, cx))
                    .on_drag(dragged, |row, _, _, cx| cx.new(|_| row.clone()))
                    .child(Icon::new(IconName::GripVertical).small()),
            )
            .child(div().flex_1().min_w_0().child(content))
            .child(actions.flex_none().map(beside_field))
            .into_any_element()
    }
}
