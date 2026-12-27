//! View B: the page reads as text. A component is a region of it with a line
//! down its side, and an inspector below the page has the props of the one
//! that's selected.

use crate::rich_text::document::{Frame, TextStyle};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _};
use gpui_kit::{prelude::*, *};
use posto_richtext::model::Node;

impl Frame<'_> {
    pub(in crate::rich_text) fn page_component(
        &self,
        node: &Node,
        position: usize,
        style: &TextStyle,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let part = self.part(node, position, window, cx);
        let content = part
            .takes_content()
            .then(|| self.slots(&part, style, px(12.), part.selected, window, cx));
        let theme = cx.theme();
        let (ring, border) = (theme.ring, theme.border);
        let tint = theme.primary.opacity(0.06);
        let group = part.key("region");
        let actions = h_flex()
            .flex_none()
            .gap_1()
            .child(part.grip(cx))
            .child(part.menu())
            .when(!part.selected, |actions| {
                actions
                    .invisible()
                    .group_hover(group.clone(), |actions| actions.visible())
            });
        let heading = h_flex()
            .id(part.key("heading"))
            .relative()
            .w_full()
            .min_h(px(24.))
            .gap_2()
            .cursor_grab()
            .on_drag(part.drag(), |dragged, _, _, cx| cx.new(|_| dragged.clone()))
            .child(self.nodes.record(position, true))
            .child(part.heading(cx))
            .child(div().flex_1())
            .child(actions);
        let picture = part.picture(relative(1.).into(), px(180.), cx);
        let shell = v_flex()
            .id(part.key("part"))
            .group(group)
            .relative()
            .w_full()
            .gap_1p5()
            .pl_3()
            .pr_1()
            .py_1()
            .border_l_2()
            .border_color(if part.selected { ring } else { border })
            .rounded_r(px(6.))
            .when(part.selected, |region| region.bg(tint))
            .when(part.dragged, |region| region.opacity(0.35))
            .child(self.nodes.record(position, false))
            .child(heading)
            .children(picture)
            .children(part.values(cx))
            .children(content);
        self.pressable(&part, shell).into_any_element()
    }
}
