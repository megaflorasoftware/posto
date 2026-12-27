//! View B: components drawn as content, in the arrangement the page gives
//! them. Nothing around them until they're pointed at; an inspector below the
//! page edits the one that's selected.

use super::parts::Part;
use super::{is_container, is_pill, Arrange};
use crate::rich_text::document::{Frame, TextStyle};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _};
use gpui_kit::{prelude::*, *};
use posto_richtext::model::{Node, NodeKind};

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
        if is_pill(node) && part.facts.title.is_none() {
            return self.pill(&part, style, window, cx);
        }
        let container = is_container(node);
        let around = self.arrangement_around(position);
        let content = if container {
            let gap = match self.host.arrange(&part.facts.name) {
                Arrange::Stack => px(6.),
                _ => px(10.),
            };
            self.arranged(&part, style, gap, window, cx)
        } else if part.label() == part.facts.name && node.content.is_empty() {
            opaque(&part, cx)
        } else {
            self.content(&part, around, style, window, cx)
        };
        let theme = cx.theme();
        let ring = theme.ring;
        let group = part.key("page-part");
        let outline = div()
            .absolute()
            .inset(px(-5.))
            .rounded(px(10.))
            .border_1()
            .border_color(if part.selected { ring } else { theme.border })
            .when(part.selected, |outline| outline.border_2())
            .when(!part.selected, |outline| {
                outline
                    .invisible()
                    .group_hover(group.clone(), |outline| outline.visible())
            });
        // Its name and handle: in the corner of a tile, else in a strip above,
        // where the pointer stays on the component on its way there.
        let tile = !container && !matches!(around, Some(Arrange::Stack));
        let tag = h_flex()
            .absolute()
            .top(if tile { px(6.) } else { px(0.) })
            .right(if tile { px(6.) } else { px(0.) })
            .h(px(24.))
            .gap_1()
            .px_1()
            .occlude()
            .rounded(theme.radius)
            .border_1()
            .border_color(if part.selected { ring } else { theme.border })
            .bg(theme.popover)
            .child(part.grip(cx))
            .child(part.type_name(cx))
            .child(part.menu())
            .when(!part.selected, |tag| {
                tag.invisible()
                    .group_hover(group.clone(), |tag| tag.visible())
            });
        let shell = div()
            .id(part.key("part"))
            .group(group)
            .relative()
            .w_full()
            .when(!tile, |shell| shell.pt(px(24.)))
            .child(self.nodes.record(position, false))
            .when(part.dragged, |shell| shell.opacity(0.35))
            .child(outline)
            .child(content)
            .child(tag);
        self.pressable(&part, shell).into_any_element()
    }

    /// How what holds this component places it.
    pub(super) fn arrangement_around(&self, position: usize) -> Option<Arrange> {
        let resolved = self.doc.resolve(position).ok()?;
        let depth = resolved.depth().checked_sub(1)?;
        let holder = resolved.node(depth);
        let name = holder.attrs.get("name")?.as_str()?;
        (holder.kind == NodeKind::MdxComponent).then(|| self.host.arrange(name))
    }

    fn content(
        &self,
        part: &Part,
        around: Option<Arrange>,
        style: &TextStyle,
        window: &mut Window,
        cx: &mut App,
    ) -> Div {
        // One of a stack stands on the page itself; a tile has edges.
        let tile = !matches!(around, Some(Arrange::Stack));
        let tall = if tile { px(150.) } else { px(240.) };
        // The picture and the title are handles too.
        let handle = |name: &str, element: Div| {
            element
                .id(part.key(name))
                .cursor_grab()
                .on_drag(part.drag(), |dragged, _, _, cx| cx.new(|_| dragged.clone()))
        };
        let picture = part.picture(relative(1.).into(), tall, tile, cx);
        let picture = picture.map(|picture| handle("drag-picture", picture));
        let text =
            (!part.node.content.is_empty()).then(|| self.arranged(part, style, px(8.), window, cx));
        let muted = cx.theme().muted_foreground;
        let title = part.facts.title.clone().map(|title| {
            div()
                .min_w_0()
                .text_size(px(16.))
                .font_weight(FontWeight::BOLD)
                .child(title)
        });
        let subtitle = part.facts.subtitle.clone().map(|subtitle| {
            div()
                .flex_none()
                .text_sm()
                .text_color(muted)
                .child(subtitle)
        });
        let head = match tile {
            true => v_flex()
                .gap_1()
                .children(part.icon(px(20.)))
                .children(title)
                .children(subtitle),
            false => h_flex()
                .w_full()
                .gap_2()
                .children(part.icon(px(18.)))
                .children(title)
                .child(div().flex_1())
                .children(subtitle),
        };
        let head = handle("drag-title", head);
        let words = v_flex()
            .w_full()
            .gap_2()
            .when(tile, |words| words.p_3())
            .child(head)
            .children(text)
            .children(part.entries(cx))
            .children(part.links(cx));
        v_flex()
            .size_full()
            .overflow_hidden()
            .when(tile, |shell| {
                shell
                    .border_1()
                    .border_color(cx.theme().border)
                    .rounded(px(8.))
            })
            .children(picture)
            .child(words)
    }
}

/// A component with nothing in the file but its name.
fn opaque(part: &Part, cx: &App) -> Div {
    let theme = cx.theme();
    let (border, muted) = (theme.border, theme.muted_foreground);
    let hint = match part.facts.has_props {
        true => "Select it to set its props.",
        false => "Your site draws this one. There's nothing to edit here.",
    };
    v_flex()
        .w_full()
        .items_center()
        .gap_0p5()
        .py_4()
        .border_1()
        .border_dashed()
        .border_color(border)
        .rounded(px(8.))
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .child(part.label()),
        )
        .child(div().text_xs().text_color(muted).child(hint))
}
