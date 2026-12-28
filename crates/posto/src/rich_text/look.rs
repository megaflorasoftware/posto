//! What a page looks like, from `posto_engine::theme::page`, as GPUI draws it.

use super::text_block::TextMetrics;
use crate::theme::{default_font, hsla, ActiveColors as _, Align, Color, Part};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{prelude::*, *};
use posto_engine::theme::page::{self, Marks, Page, Sizes, TextLook};
use posto_richtext::model::{Node, NodeKind};

pub(super) use posto_engine::theme::page::Marks as Marked;

/// How text is written, unless its marks say otherwise.
#[derive(Clone)]
pub(super) struct TextStyle {
    pub metrics: TextMetrics,
    pub font: Font,
    pub color: Hsla,
    /// What it's on, if that isn't the page. Colors are made for the page.
    pub below: Option<Color>,
}

impl TextStyle {
    /// The same for a box inside of what this is in, which is as the page.
    pub fn on_page(&self, cx: &App) -> Self {
        let mut style = self.clone();
        if style.below.take().is_some() {
            style.color = body(cx).color;
        }
        style
    }

    fn look(&self) -> TextLook {
        TextLook {
            size: self.metrics.font_size.into(),
            line: self.metrics.line_height.into(),
            weight: self.font.weight.0,
            italic: self.font.style == FontStyle::Italic,
            color: color(self.color),
            below: self.below,
        }
    }

    /// `family` is that of the text, if it isn't as around it.
    fn with(&self, look: TextLook, family: Option<SharedString>) -> Self {
        let mut style = self.clone();
        style.metrics = TextMetrics {
            font_size: px(look.size),
            line_height: px(look.line),
        };
        style.font.weight = FontWeight(look.weight);
        style.font.style = slant(look.italic);
        style.font.family = family.unwrap_or(style.font.family);
        if look.color != color(self.color) {
            style.color = hsla(look.color);
        }
        style.below = look.below;
        style
    }
}

fn slant(italic: bool) -> FontStyle {
    match italic {
        true => FontStyle::Italic,
        false => FontStyle::Normal,
    }
}

/// A color as themes have it.
fn color(color: Hsla) -> Color {
    let Rgba { r, g, b, a } = color.into();
    let [red, green, blue, alpha] = [r, g, b, a].map(|part| (part * 255.).round() as u8);
    Color {
        red,
        green,
        blue,
        alpha,
    }
}

fn page(cx: &App) -> Page<'_> {
    Page {
        colors: cx.palette(),
        look: cx.all_looks(),
        sizes: &Sizes::DESKTOP,
    }
}

/// The body of a page.
pub(super) fn body(cx: &App) -> TextStyle {
    let look = page(cx).body();
    let family = cx.font(Part::Page);
    let plain = TextStyle {
        metrics: TextMetrics {
            font_size: px(look.size),
            line_height: px(look.line),
        },
        font: font(family.unwrap_or_else(|| cx.theme().font_family.clone())),
        color: hsla(look.color),
        below: None,
    };
    plain.with(look, None)
}

/// The most a page is wide, if the theme says so.
pub(super) fn page_width(cx: &App) -> Option<Pixels> {
    page(cx).width().map(px)
}

/// The space between two blocks of a page.
pub(super) fn block_gap(cx: &App) -> Pixels {
    px(page(cx).gap())
}

/// The space before a heading, where `gap` is what's before others.
pub(super) fn heading_gap(node: &Node, gap: Pixels, cx: &App) -> Pixels {
    px(page(cx).heading_gap(level(node), gap.into()))
}

fn level(node: &Node) -> usize {
    let level = node.attrs.get("level").and_then(|level| level.as_u64());
    level.unwrap_or(1).clamp(1, 6) as usize
}

fn heading_part(node: &Node) -> Part {
    Part::HEADINGS[level(node) - 1]
}

pub(super) fn heading(node: &Node, around: &TextStyle, cx: &App) -> TextStyle {
    let look = page(cx).heading(level(node), &around.look());
    around.with(look, cx.font(heading_part(node)))
}

/// How high a line is at the start of a block's content.
pub(super) fn first_line(parent: &Node, style: &TextStyle, cx: &App) -> Pixels {
    match parent.content.first() {
        Some(first) if first.kind == NodeKind::Heading => {
            heading(first, style, cx).metrics.line_height
        }
        _ => style.metrics.line_height,
    }
}

/// Puts a heading in the box or on the line a theme has for it.
pub(super) fn heading_frame(node: &Node, text: impl IntoElement, cx: &App) -> Div {
    framed(page(cx).heading_frame(level(node))).child(text)
}

/// How much of the room beside a heading is to its left.
pub(super) fn heading_align(node: &Node, cx: &App) -> f32 {
    match cx.look(heading_part(node)).align {
        Some(Align::Center) => 0.5,
        Some(Align::Right) => 1.,
        Some(Align::Left) | None => 0.,
    }
}

/// The lines around a part and what's behind it.
fn framed(frame: page::Frame) -> Div {
    let [top, right, bottom, left] = frame.lines.map(px);
    let [above, after, below, before] = frame.padding.map(px);
    let corner = px(frame.radius);
    div()
        .w_full()
        .when_some(frame.background, |element, color| element.bg(hsla(color)))
        .when_some(frame.color, |element, color| {
            element
                .border_t(top)
                .border_r(right)
                .border_b(bottom)
                .border_l(left)
                .border_color(hsla(color))
                .when(frame.dashed, |element| element.border_dashed())
        })
        .rounded(corner)
        .pt(above)
        .pr(after)
        .pb(below)
        .pl(before)
}

pub(super) fn quote(around: &TextStyle, cx: &App) -> TextStyle {
    around.with(page(cx).quote(&around.look()), None)
}

pub(super) fn quote_frame(cx: &App) -> Div {
    framed(page(cx).quote_frame())
}

pub(super) fn code_block(around: &TextStyle, cx: &App) -> TextStyle {
    let family = cx.font(Part::CodeBlock);
    let family = family.unwrap_or_else(|| cx.theme().mono_font_family.clone());
    around.with(page(cx).code_block(&around.look()), Some(family))
}

pub(super) fn code_block_frame(cx: &App) -> Div {
    framed(page(cx).code_frame(cx.radius().into()))
}

/// The font, color and size of text with such marks, among others.
pub(super) fn marked(marks: &Marked, around: &TextStyle, cx: &App) -> (Font, Hsla, Pixels) {
    let mut plain = around.font.clone();
    let own = [
        (marks.bold, Part::Bold),
        (marks.italic, Part::Italic),
        (marks.link, Part::Link),
    ];
    for (_, part) in own.into_iter().filter(|(on, _)| *on) {
        plain.family = cx.font(part).unwrap_or(plain.family);
    }
    let page = page(cx);
    // It's enough that a link looks like one, so only what else there is has to show.
    let link = Marks {
        link: marks.link,
        ..Marks::default()
    };
    plain.style = slant(page.marked(link, &around.look()).italic);
    let look = page.marked(*marks, &around.look());
    let written = around.with(look, Some(plain.family.clone()));
    let mut font = written.font;
    if marks.bold || marks.italic {
        // A link's weight says nothing about what else there is.
        let own = Marks {
            link: false,
            ..*marks
        };
        let weight = FontWeight(page.marked(own, &around.look()).weight);
        let seen = Font {
            weight,
            ..font.clone()
        };
        font.family = visibly(seen, &plain, cx).family;
    }
    if marks.code {
        font.family = cx.theme().mono_font_family.clone();
    }
    (font, written.color, written.metrics.font_size)
}

/// A theme may come with a font that's neither bold nor slanted. Nobody would see
/// which words are, so those are in the usual font.
fn visibly(marked: Font, plain: &Font, cx: &App) -> Font {
    let text = cx.text_system();
    let differs = || text.resolve_font(&marked) != text.resolve_font(plain);
    if marked == *plain || differs() {
        return marked;
    }
    Font {
        family: default_font(cx),
        ..marked
    }
}

/// What's behind code among other text, how round that is, and the line around
/// it.
pub(super) fn code_pill(cx: &App) -> (Hsla, Pixels, Option<(Pixels, Hsla)>) {
    let pill = page(cx).pill();
    (
        hsla(pill.background),
        px(pill.radius),
        pill.line.map(|line| (px(line.width), hsla(line.color))),
    )
}

pub(super) fn underlines_links(cx: &App) -> bool {
    page(cx).underlines_links()
}

pub(super) fn marker_color(cx: &App) -> Hsla {
    hsla(page(cx).marker())
}

/// The line between two parts of a page.
pub(super) fn rule(cx: &App) -> Div {
    let line = page(cx).rule();
    div()
        .w_full()
        .border_t(px(line.width))
        .border_color(hsla(line.color))
        .when(line.dashed, |rule| rule.border_dashed())
}

#[cfg(test)]
mod tests {
    use super::{block_gap, body, code_block, heading, heading_gap, marked, page_width};
    use super::{code_block_frame, color, quote_frame, Marked, TextStyle};
    use crate::rich_text::text_block::TextMetrics;
    use crate::theme::{hsla, ActiveColors as _, Color, Token};
    use gpui_kit::{px, FontWeight, TestAppContext};
    use posto_engine::theme::page::{reads, Sizes};
    use posto_richtext::model::{Node, NodeKind};
    use serde_json::json;

    /// Themes only change what they say, so without one it's all as it was made.
    #[gpui_kit::test]
    fn a_page_has_its_own_sizes_without_a_theme(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            let sizes = |style: &TextStyle| {
                let TextMetrics {
                    font_size,
                    line_height,
                } = style.metrics;
                (f32::from(font_size), f32::from(line_height))
            };
            let body = body(cx);
            assert_eq!(sizes(&body), (15., 24.));
            for (level, expected) in (1..).zip(Sizes::DESKTOP.headings) {
                let attrs = [("level".to_string(), json!(level))].into_iter().collect();
                let node = Node::new(NodeKind::Heading, attrs, Vec::new());
                let heading = heading(&node, &body, cx);
                assert_eq!(sizes(&heading), expected);
                assert_eq!(heading.font.weight, FontWeight::BOLD);
                assert_eq!(heading_gap(&node, block_gap(cx), cx), px(22.));
            }
            assert_eq!(sizes(&code_block(&body, cx)), (13., 20.));
            let code = Marked {
                code: true,
                ..Marked::default()
            };
            let (_, color, size) = marked(&code, &body, cx);
            assert_eq!((color, size), (body.color, px(13.5)));
            assert_eq!(page_width(cx), None);
        });
    }

    /// Colors are made for the page, and a theme may have something else behind text.
    #[gpui_kit::test]
    fn text_in_a_box_can_be_read(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            let dark = Color::parse("#202020").unwrap();
            let mut style = body(cx);
            style.color = hsla(Color::WHITE);
            style.below = Some(dark);
            let node = |level: u32| {
                let attrs = [("level".to_string(), json!(level))].into_iter().collect();
                Node::new(NodeKind::Heading, attrs, Vec::new())
            };
            assert!(reads(color(heading(&node(1), &style, cx).color), dark));
            // A box in there is as the page again.
            let own = style.on_page(cx);
            assert_eq!((own.color, own.below), (body(cx).color, None));
            for (code, link) in [(false, true), (true, false)] {
                let marks = Marked {
                    code,
                    link,
                    ..Marked::default()
                };
                let (_, text, _) = marked(&marks, &style, cx);
                let below = match code {
                    true => cx.palette().get(Token::CodeBackground),
                    false => dark,
                };
                assert!(reads(color(text), below), "{:?} {code}", color(text));
            }
        });
    }

    #[gpui_kit::test]
    fn frames_keep_their_distance_from_text(cx: &mut TestAppContext) {
        use gpui_kit::{DefiniteLength, Styled as _};
        cx.update(|cx| {
            gpui_kit::init(cx);
            let left = |mut frame: gpui_kit::Div| match frame.style().padding.left {
                Some(DefiniteLength::Absolute(length)) => length.to_pixels(px(15.)),
                other => panic!("{other:?}"),
            };
            let insets = (left(quote_frame(cx)), left(code_block_frame(cx)));
            assert_eq!(insets, (px(15.), px(11.25)));
        });
    }
}
