//! View B's inspector: the selected component's props, under the page. The
//! page itself only shows content, so nothing in it moves when this opens.

use super::body::BodyEditor;
use crate::rich_text::components::{source_block, Act, ComponentView, Facts};
use crate::rich_text::{NodeHost as _, NodeRef, INSPECTOR};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon, Selectable as _, Sizable as _};
use gpui_kit::{prelude::*, *};

impl BodyEditor {
    pub(super) fn render_inspector(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        if ComponentView::get(cx) != ComponentView::Page || cx.has_active_drag() {
            return None;
        }
        let editor = self.rich.downgrade();
        let rich = self.rich.read(cx);
        let id = rich.selected_component()?;
        let path = rich.component_path(id);
        let (_, node) = path.last()?.clone();
        let host = self.host.clone();
        let target = NodeRef {
            editor: editor.clone(),
            id,
        };
        let form = host.card_form(target.clone(), &node, window, cx);
        let last = path.len() - 1;
        let mut crumbs = h_flex().flex_1().min_w_0().gap_1().text_sm();
        for (index, (id, node)) in path.iter().enumerate() {
            let step = NodeRef {
                editor: editor.clone(),
                id: *id,
            };
            let facts: Facts = host.facts(step, node, window, cx);
            let (id, label) = (*id, facts.label(node));
            if index > 0 {
                crumbs = crumbs.child(Icon::new(IconName::ChevronRight).xsmall());
            }
            crumbs = if index == last {
                crumbs.child(
                    div()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(label),
                )
            } else {
                crumbs.child(
                    Button::new(("crumb", index))
                        .ghost()
                        .xsmall()
                        .label(label)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.rich
                                .update(cx, |rich, cx| rich.select_component(id, window, cx));
                        })),
                )
            };
        }
        let act = |name: &'static str, icon: IconName, act: Act| {
            let target = target.clone();
            Button::new(name)
                .ghost()
                .xsmall()
                .icon(icon)
                .tooltip(name)
                .accessibility_label(name)
                .on_click(move |_, _, cx| target.act(act, cx))
        };
        let showing = self.inspecting_source;
        let source = showing.then(|| source_block(host.source(&node), cx));
        let theme = cx.theme();
        let empty = form.is_none() && !showing;
        Some(
            v_flex()
                .id("inspector")
                .w_full()
                .max_h(INSPECTOR)
                .occlude()
                .bg(theme.background)
                .border_t_1()
                .border_color(theme.border)
                .shadow_lg()
                .child(
                    h_flex()
                        .flex_none()
                        .w_full()
                        .h(px(38.))
                        .px_3()
                        .gap_1()
                        .border_b_1()
                        .border_color(theme.border)
                        .child(crumbs)
                        .child(act("Move up", IconName::ArrowUp, Act::MoveUp))
                        .child(act("Move down", IconName::ArrowDown, Act::MoveDown))
                        .child(act("Duplicate", IconName::Copy, Act::Duplicate))
                        .child(act("Delete", IconName::Trash, Act::Delete))
                        .child(
                            Button::new("inspector-source")
                                .ghost()
                                .xsmall()
                                .icon(IconName::CodeXml)
                                .selected(showing)
                                .tooltip("What the file has")
                                .accessibility_label("What the file has")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.inspecting_source = !this.inspecting_source;
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    v_flex()
                        .id(("inspector-props", id.0))
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p_3()
                        .gap_3()
                        .children(source)
                        .children(form.filter(|_| !showing))
                        .when(empty, |panel| {
                            panel.child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child("This component has no props."),
                            )
                        }),
                ),
        )
    }
}
