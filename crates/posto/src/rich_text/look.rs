//! What a page looks like: Posto's own sizes and lines, and what a theme makes of
//! them.

use super::text_block::TextMetrics;
use crate::theme::{default_font, hsla, ActiveColors as _, Align, Color, Line, Part, Style, Token};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{prelude::*, *};
use posto_richtext::model::{Node, NodeKind};

const BODY_SIZE: Pixels = px(15.);
/// Times the size of the text.
const BODY_LINE: f32 = 1.6;
/// Space between top-level blocks.
const BLOCK_GAP: Pixels = px(14.);
/// How much more there is before a heading.
const HEADING_GAP: Pixels = px(8.);
/// The sizes and lines of headings, with the body at [`BODY_SIZE`].
const HEADINGS: [(f32, f32); 6] = [
    (22., 30.),
    (19., 26.),
    (16.5, 24.),
    (15., 22.),
    (15., 22.),
    (15., 22.),
];
const CODE_BLOCK_SIZE: f32 = 13. / 15.;
const CODE_BLOCK_LINE: f32 = 20. / 13.;
/// Monospaced letters look larger than the text around them.
const CODE_SIZE: f32 = 0.9;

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

    /// A color for text in here, or that of the rest of it if that couldn't be read.
    fn readable(&self, wanted: Hsla) -> Hsla {
        match self.below {
            Some(below) if !reads(wanted, below) => self.color,
            _ => wanted,
        }
    }

    /// Another size, with lines that are this many times as high.
    fn resize(&mut self, size: Pixels, line: f32) {
        self.metrics = TextMetrics {
            font_size: size,
            line_height: (size * line).round(),
        };
    }
}

/// Whether text can be read on something.
fn reads(text: Hsla, below: Color) -> bool {
    color(text).over(below).contrast(below) >= 2.5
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

/// The body of a page.
pub(super) fn body(cx: &App) -> TextStyle {
    let look = cx.look(Part::Page);
    let family = cx.font(Part::Page);
    let mut style = TextStyle {
        metrics: TextMetrics {
            font_size: BODY_SIZE,
            line_height: BODY_SIZE,
        },
        font: font(family.unwrap_or_else(|| cx.theme().font_family.clone())),
        color: look.color.map_or(cx.color(Token::TextNormal), hsla),
        below: None,
    };
    if let Some(weight) = look.weight {
        style.font.weight = FontWeight(weight);
    }
    let size = BODY_SIZE * look.size.unwrap_or(1.);
    style.resize(size, look.line_height.unwrap_or(BODY_LINE));
    style
}

/// The size of the body's text, which other sizes are times of.
fn body_size(cx: &App) -> Pixels {
    BODY_SIZE * cx.look(Part::Page).size.unwrap_or(1.)
}

/// The most a page is wide, if the theme says so.
pub(super) fn page_width(cx: &App) -> Option<Pixels> {
    let width = cx.look(Part::Page).width?;
    Some(body_size(cx) * width)
}

/// The space between two blocks of a page.
pub(super) fn block_gap(cx: &App) -> Pixels {
    let gap = cx.look(Part::Page).gap;
    gap.map_or(BLOCK_GAP, |gap| body_size(cx) * gap)
}

/// The space before a heading, where `gap` is what's before others.
pub(super) fn heading_gap(node: &Node, gap: Pixels, cx: &App) -> Pixels {
    let own = cx.look(heading_part(node)).gap;
    own.map_or(gap + HEADING_GAP, |own| body_size(cx) * own)
        .max(gap)
}

fn level(node: &Node) -> usize {
    let level = node.attrs.get("level").and_then(|level| level.as_u64());
    level.unwrap_or(1).clamp(1, 6) as usize
}

fn heading_part(node: &Node) -> Part {
    Part::HEADINGS[level(node) - 1]
}

pub(super) fn heading(node: &Node, around: &TextStyle, cx: &App) -> TextStyle {
    const COLORS: [Token; 6] = [
        Token::H1Color,
        Token::H2Color,
        Token::H3Color,
        Token::H4Color,
        Token::H5Color,
        Token::H6Color,
    ];
    let index = level(node) - 1;
    let part = heading_part(node);
    let look = cx.look(part);
    let mut style = around.clone();
    let own = look.background.and(look.color).map(hsla);
    style.color = own.unwrap_or_else(|| around.readable(cx.color(COLORS[index])));
    if let Some(background) = look.background {
        style.below = Some(background.over(page_color(around, cx)));
    }
    style.font.weight = look.weight.map_or(FontWeight::BOLD, FontWeight);
    if let Some(family) = cx.font(part) {
        style.font.family = family;
    }
    match look.italic {
        Some(true) => style.font.style = FontStyle::Italic,
        Some(false) => style.font.style = FontStyle::Normal,
        None => {}
    }
    let (size, line) = HEADINGS[index];
    let share = look.size.unwrap_or(size / f32::from(BODY_SIZE));
    style.resize(
        body_size(cx) * share,
        look.line_height.unwrap_or(line / size),
    );
    style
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

/// What's behind text, once that is solid.
fn page_color(style: &TextStyle, cx: &App) -> Color {
    let page = cx.palette().get(Token::BackgroundPrimary);
    style.below.unwrap_or(page)
}

/// Puts a heading in the box or on the line a theme has for it.
pub(super) fn heading_frame(node: &Node, text: impl IntoElement, cx: &App) -> Div {
    let look = cx.look(heading_part(node));
    let size = body_size(cx);
    let has = |line: Option<Line>| line.is_some_and(|line| line.width > 0.);
    let frame = framed(div().w_full(), look)
        .when_some(look.radius, |frame, radius| frame.rounded(corner(radius)));
    let frame = match look.is_box() {
        true => frame.px(size * 0.6).py(size * 0.2),
        false => frame
            .when(has(look.left), |frame| frame.pl(size * 0.6))
            .when(has(look.bottom), |frame| frame.pb(size * 0.25)),
    };
    frame.child(text)
}

/// How much of the room beside a heading is to its left.
pub(super) fn heading_align(node: &Node, cx: &App) -> f32 {
    match cx.look(heading_part(node)).align {
        Some(Align::Center) => 0.5,
        Some(Align::Right) => 1.,
        Some(Align::Left) | None => 0.,
    }
}

/// The lines around a part and what's behind it. All its lines have one color,
/// that of the widest.
fn framed(element: Div, look: &Style) -> Div {
    let width = |line: Option<Line>| px(line.map_or(0., |line| line.width));
    let lines = [look.left, look.bottom, look.top, look.right];
    let seen = lines.into_iter().flatten().filter(|line| line.width > 0.);
    let widest = seen.max_by(|one, other| one.width.total_cmp(&other.width));
    element
        .when_some(look.background, |element, color| element.bg(hsla(color)))
        .when_some(widest, |element, line| {
            element
                .border_t(width(look.top))
                .border_r(width(look.right))
                .border_b(width(look.bottom))
                .border_l(width(look.left))
                .border_color(hsla(line.color))
                .when(line.dashed, |element| element.border_dashed())
        })
}

/// As round as the theme has it, unless that would cut into text.
fn corner(radius: f32) -> Pixels {
    px(radius.min(16.))
}

pub(super) fn quote(around: &TextStyle, cx: &App) -> TextStyle {
    let look = cx.look(Part::Quote);
    let mut style = around.clone();
    if let Some(background) = look.background {
        style.below = Some(background.over(page_color(around, cx)));
    }
    if let Some(color) = look.color {
        style.color = hsla(color);
    }
    if look.italic == Some(true) {
        style.font.style = FontStyle::Italic;
    }
    if let Some(size) = look.size {
        let line = around.metrics.line_height / around.metrics.font_size;
        style.resize(body_size(cx) * size, line);
    }
    style
}

pub(super) fn quote_frame(cx: &App) -> Div {
    let look = cx.look(Part::Quote);
    let size = body_size(cx);
    let own = |look: &Style| {
        let mut look = look.clone();
        look.left.get_or_insert(Line {
            width: 3.,
            dashed: false,
            color: cx.palette().get(Token::BackgroundModifierBorder),
        });
        look
    };
    framed(div().w_full(), &own(look))
        .pl_4()
        .when(look.is_box(), |quote| quote.pr_4().py(size * 0.6))
        .when_some(look.radius, |quote, radius| quote.rounded(corner(radius)))
}

pub(super) fn code_block(around: &TextStyle, cx: &App) -> TextStyle {
    let look = cx.look(Part::CodeBlock);
    let mut style = around.clone();
    let family = cx.font(Part::CodeBlock);
    style.font = font(family.unwrap_or_else(|| cx.theme().mono_font_family.clone()));
    style.color = look.color.map_or(cx.color(Token::CodeNormal), hsla);
    style.below = None;
    style.resize(
        body_size(cx) * look.size.unwrap_or(CODE_BLOCK_SIZE),
        look.line_height.unwrap_or(CODE_BLOCK_LINE),
    );
    style
}

pub(super) fn code_block_frame(cx: &App) -> Div {
    let look = cx.look(Part::CodeBlock);
    let background = cx.color(Token::CodeBackground);
    let radius = look.radius.map_or(cx.radius(), corner);
    framed(div().w_full().px_3().py_2().bg(background), look).rounded(radius)
}

/// Marks that change how text is written.
#[derive(Default)]
pub(super) struct Marked {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub link: bool,
}

/// The font, color and size of text with such marks, among others.
pub(super) fn marked(marks: &Marked, around: &TextStyle, cx: &App) -> (Font, Hsla, Pixels) {
    let (mut font, mut color) = (around.font.clone(), around.color);
    let mut size = around.metrics.font_size;
    let own = [
        (marks.bold, Part::Bold),
        (marks.italic, Part::Italic),
        (marks.link, Part::Link),
    ];
    for (_, part) in own.into_iter().filter(|(on, _)| *on) {
        font.family = cx.font(part).unwrap_or(font.family);
    }
    let mut plain = font.clone();
    if marks.bold {
        let look = cx.look(Part::Bold);
        let weight = look.weight.map_or(FontWeight::BOLD, FontWeight);
        // A heading may be bolder already.
        font.weight = FontWeight(weight.0.max(font.weight.0));
        color = look.color.map_or(color, hsla);
    }
    if marks.italic {
        let look = cx.look(Part::Italic);
        if look.italic != Some(false) {
            font.style = FontStyle::Italic;
        }
        color = look.color.map_or(color, hsla);
    }
    if marks.link && cx.look(Part::Link).italic == Some(true) {
        font.style = FontStyle::Italic;
        // It's enough that a link looks like one.
        plain.style = FontStyle::Italic;
    }
    font = visibly(font, &plain, cx);
    if marks.code {
        let look = cx.look(Part::Code);
        font.family = cx.theme().mono_font_family.clone();
        size *= look.size.unwrap_or(CODE_SIZE);
        color = look.color.map_or(color, hsla);
        let (pill, ..) = code_pill(cx);
        let below = self::color(pill).over(page_color(around, cx));
        if !reads(color, below) {
            let usual = cx.color(Token::CodeNormal);
            color = if reads(usual, below) {
                usual
            } else {
                around.color
            };
        }
    }
    if marks.link {
        if let Some(weight) = cx.look(Part::Link).weight {
            font.weight = FontWeight(weight.max(font.weight.0));
        }
        color = cx.color(Token::LinkColor);
    }
    if !marks.code || marks.link {
        color = around.readable(color);
    }
    (font, color, size)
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
    let look = cx.look(Part::Code);
    let line = look.top.filter(|line| line.width > 0.);
    (
        look.background
            .map_or(cx.color(Token::CodeBackground), hsla),
        look.radius.map_or(px(4.), |radius| px(radius.min(8.))),
        line.map(|line| (px(line.width.min(2.)), hsla(line.color))),
    )
}

pub(super) fn underlines_links(cx: &App) -> bool {
    cx.look(Part::Link).underline != Some(false)
}

pub(super) fn marker_color(cx: &App) -> Hsla {
    let color = cx.look(Part::Marker).color;
    color.map_or(cx.color(Token::TextMuted), hsla)
}

/// The line between two parts of a page.
pub(super) fn rule(cx: &App) -> Div {
    let line = cx.look(Part::Rule).top.filter(|line| line.width > 0.);
    let line = line.unwrap_or(Line {
        width: 1.,
        dashed: false,
        color: cx.palette().get(Token::BackgroundModifierBorder),
    });
    div()
        .w_full()
        .border_t(px(line.width))
        .border_color(hsla(line.color))
        .when(line.dashed, |rule| rule.border_dashed())
}

#[cfg(test)]
mod tests {
    use super::{block_gap, body, code_block, heading, heading_gap, marked, page_width};
    use super::{color, reads, Marked, TextStyle, HEADINGS};
    use crate::rich_text::text_block::TextMetrics;
    use crate::theme::{hsla, ActiveColors as _, Color, Token};
    use gpui_kit::{px, FontWeight, TestAppContext};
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
            for (level, expected) in (1..).zip(HEADINGS) {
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
            assert!(reads(heading(&node(1), &style, cx).color, dark));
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
                assert!(reads(text, below), "{:?} {code}", color(text));
            }
        });
    }
}
