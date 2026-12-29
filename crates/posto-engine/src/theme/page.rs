//! How a page is written: Posto's own sizes, gaps and lines, and what a theme makes
//! of them. Colors are made for the page, so text in a box of another color gets
//! one that can be read there.

use super::{Color, Line, Look, Part, Style, ThemeColors, Token};
use serde::Serialize;

/// Sizes in pixels or points, and lines as high as many times that.
#[derive(Clone, Copy, Debug)]
pub struct Sizes {
    pub body: f32,
    pub line: f32,
    /// Between blocks.
    pub gap: f32,
    /// How much more there is before a heading.
    pub heading_gap: f32,
    /// The size and line of each heading.
    pub headings: [(f32, f32); 6],
    pub code_block: (f32, f32),
    /// Between a quote's line and its text.
    pub quote_side: f32,
    /// Around code, above it and beside it.
    pub code_space: (f32, f32),
}

impl Sizes {
    pub const DESKTOP: Self = Self {
        body: 15.,
        line: 1.6,
        gap: 14.,
        heading_gap: 8.,
        headings: [
            (22., 30.),
            (19., 26.),
            (16.5, 24.),
            (15., 22.),
            (15., 22.),
            (15., 22.),
        ],
        code_block: (13., 20.),
        quote_side: 15.,
        code_space: (7.5, 11.25),
    };
    /// As large as text is on phones by itself.
    pub const PHONE: Self = Self {
        body: 17.,
        line: 26. / 17.,
        gap: 15.,
        heading_gap: 9.,
        headings: [
            (26., 33.),
            (22., 29.),
            (19., 26.),
            (17., 25.),
            (17., 25.),
            (17., 25.),
        ],
        code_block: (14.5, 21.),
        quote_side: 16.,
        code_space: (8., 12.),
    };
}

/// Monospaced letters look larger than the text around them.
const CODE_SIZE: f32 = 0.9;
/// Below this, text is hard to read.
const READS: f32 = 2.5;
const REGULAR: f32 = 400.;
const BOLD: f32 = 700.;

/// How text is written.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TextLook {
    pub size: f32,
    pub line: f32,
    pub weight: f32,
    pub italic: bool,
    pub color: Color,
    /// What it's on, if that isn't the page.
    #[serde(skip)]
    pub below: Option<Color>,
}

impl TextLook {
    /// A color for text in here, or that of the rest of it if that couldn't be read.
    fn readable(&self, wanted: Color) -> Color {
        match self.below {
            Some(below) if !reads(wanted, below) => self.color,
            _ => wanted,
        }
    }

    fn resize(&mut self, size: f32, line: f32) {
        self.size = size;
        self.line = (size * line).round();
    }
}

/// Whether text can be read on something.
pub fn reads(text: Color, below: Color) -> bool {
    text.over(below).contrast(below) >= READS
}

/// Marks that change how text is written.
#[derive(Clone, Copy, Debug, Default)]
pub struct Marks {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub link: bool,
}

/// A box around text, or lines beside it. All its lines have one color, that of the
/// widest.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Frame {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<Color>,
    pub radius: f32,
    /// Top, right, bottom and left, as in CSS.
    pub lines: [f32; 4],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    pub dashed: bool,
    pub padding: [f32; 4],
}

impl Frame {
    fn new(look: &Style, radius: f32, padding: [f32; 4]) -> Self {
        let sides = [look.top, look.right, look.bottom, look.left];
        // Of lines as wide as each other, the last of these counts.
        let seen = [look.left, look.bottom, look.top, look.right];
        let seen = seen.into_iter().flatten().filter(|line| line.width > 0.);
        let widest = seen.max_by(|one, other| one.width.total_cmp(&other.width));
        Self {
            background: look.background,
            radius,
            lines: sides.map(|line| line.map_or(0., |line| line.width)),
            color: widest.map(|line| line.color),
            dashed: widest.is_some_and(|line| line.dashed),
            padding,
        }
    }
}

/// What's behind code among other text.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Pill {
    pub background: Color,
    pub radius: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<Line>,
}

/// As round as the theme has it, unless that would cut into text.
fn corner(radius: f32) -> f32 {
    radius.min(16.)
}

/// A theme's page, in light or in dark.
#[derive(Clone, Copy)]
pub struct Page<'a> {
    pub colors: &'a ThemeColors,
    pub look: &'a Look,
    pub sizes: &'a Sizes,
}

impl Page<'_> {
    pub fn body(&self) -> TextLook {
        let look = self.look.get(Part::Page);
        let mut text = TextLook {
            size: 0.,
            line: 0.,
            weight: look.weight.unwrap_or(REGULAR),
            italic: false,
            color: look.color.unwrap_or(self.colors.get(Token::TextNormal)),
            below: None,
        };
        text.resize(self.size(), look.line_height.unwrap_or(self.sizes.line));
        text
    }

    /// The size of the body's text, which other sizes are times of.
    pub fn size(&self) -> f32 {
        self.sizes.body * self.look.get(Part::Page).size.unwrap_or(1.)
    }

    /// The most a page is wide, if the theme says so.
    pub fn width(&self) -> Option<f32> {
        Some(self.size() * self.look.get(Part::Page).width?)
    }

    /// The space between two blocks of a page.
    pub fn gap(&self) -> f32 {
        let gap = self.look.get(Part::Page).gap;
        gap.map_or(self.sizes.gap, |gap| self.size() * gap)
    }

    /// The space before a heading, where `gap` is what's before others. Levels are
    /// from 1 to 6.
    pub fn heading_gap(&self, level: usize, gap: f32) -> f32 {
        let own = self.heading_look(level).gap;
        own.map_or(gap + self.sizes.heading_gap, |own| self.size() * own)
            .max(gap)
    }

    fn heading_look(&self, level: usize) -> &Style {
        self.look.get(Part::HEADINGS[level - 1])
    }

    /// What's behind text, once that is solid.
    fn below(&self, text: &TextLook) -> Color {
        text.below
            .unwrap_or(self.colors.get(Token::BackgroundPrimary))
    }

    pub fn heading(&self, level: usize, around: &TextLook) -> TextLook {
        const COLORS: [Token; 6] = [
            Token::H1Color,
            Token::H2Color,
            Token::H3Color,
            Token::H4Color,
            Token::H5Color,
            Token::H6Color,
        ];
        let look = self.heading_look(level);
        let mut text = around.clone();
        let own = look.background.and(look.color);
        text.color = own.unwrap_or_else(|| around.readable(self.colors.get(COLORS[level - 1])));
        if let Some(background) = look.background {
            text.below = Some(background.over(self.below(around)));
        }
        text.weight = look.weight.unwrap_or(BOLD);
        text.italic = look.italic.unwrap_or(text.italic);
        let (size, line) = self.sizes.headings[level - 1];
        let share = look.size.unwrap_or(size / self.sizes.body);
        text.resize(self.size() * share, look.line_height.unwrap_or(line / size));
        text
    }

    /// The box or the line a theme has for a heading.
    pub fn heading_frame(&self, level: usize) -> Frame {
        let look = self.heading_look(level);
        let size = self.size();
        let has = |line: Option<Line>| line.is_some_and(|line| line.width > 0.);
        let side = |on: bool, share: f32| if on { size * share } else { 0. };
        let padding = match look.is_box() {
            true => [size * 0.2, size * 0.6, size * 0.2, size * 0.6],
            false => [
                0.,
                0.,
                side(has(look.bottom), 0.25),
                side(has(look.left), 0.6),
            ],
        };
        Frame::new(look, look.radius.map_or(0., corner), padding)
    }

    pub fn quote(&self, around: &TextLook) -> TextLook {
        let look = self.look.get(Part::Quote);
        let mut text = around.clone();
        if let Some(background) = look.background {
            text.below = Some(background.over(self.below(around)));
        }
        text.color = look.color.unwrap_or(text.color);
        text.italic |= look.italic == Some(true);
        if let Some(size) = look.size {
            text.resize(self.size() * size, around.line / around.size);
        }
        text
    }

    pub fn quote_frame(&self) -> Frame {
        let mut look = self.look.get(Part::Quote).clone();
        let is_box = look.is_box();
        look.left.get_or_insert(Line {
            width: 3.,
            dashed: false,
            color: self.colors.get(Token::BackgroundModifierBorder),
        });
        let (side, above) = match is_box {
            true => (self.sizes.quote_side, self.size() * 0.6),
            false => (0., 0.),
        };
        let radius = look.radius.map_or(0., corner);
        Frame::new(&look, radius, [above, side, above, self.sizes.quote_side])
    }

    pub fn code_block(&self, around: &TextLook) -> TextLook {
        let look = self.look.get(Part::CodeBlock);
        let (size, line) = self.sizes.code_block;
        let mut text = TextLook {
            weight: REGULAR,
            italic: false,
            color: look.color.unwrap_or(self.colors.get(Token::CodeNormal)),
            below: None,
            ..around.clone()
        };
        text.resize(
            self.size() * look.size.unwrap_or(size / self.sizes.body),
            look.line_height.unwrap_or(line / size),
        );
        text
    }

    /// `radius` is what corners are otherwise.
    pub fn code_frame(&self, radius: f32) -> Frame {
        let look = self.look.get(Part::CodeBlock);
        let radius = look.radius.map_or(radius, corner);
        let (above, side) = self.sizes.code_space;
        let mut frame = Frame::new(look, radius, [above, side, above, side]);
        let usual = self.colors.get(Token::CodeBackground);
        frame.background.get_or_insert(usual);
        frame
    }

    /// Text with such marks, among others.
    pub fn marked(&self, marks: Marks, around: &TextLook) -> TextLook {
        let mut text = around.clone();
        if marks.bold {
            let look = self.look.get(Part::Bold);
            // A heading may be bolder already.
            text.weight = look.weight.unwrap_or(BOLD).max(text.weight);
            text.color = look.color.unwrap_or(text.color);
        }
        if marks.italic {
            let look = self.look.get(Part::Italic);
            text.italic |= look.italic != Some(false);
            text.color = look.color.unwrap_or(text.color);
        }
        if marks.code {
            let look = self.look.get(Part::Code);
            text.size *= look.size.unwrap_or(CODE_SIZE);
            text.color = look.color.unwrap_or(text.color);
            let below = self.pill().background.over(self.below(around));
            if !reads(text.color, below) {
                let usual = self.colors.get(Token::CodeNormal);
                text.color = match reads(usual, below) {
                    true => usual,
                    false => around.color,
                };
            }
        }
        if marks.link {
            let look = self.look.get(Part::Link);
            text.italic |= look.italic == Some(true);
            text.weight = look.weight.map_or(text.weight, |own| own.max(text.weight));
            text.color = self.colors.get(Token::LinkColor);
        }
        if !marks.code || marks.link {
            text.color = around.readable(text.color);
        }
        text
    }

    pub fn pill(&self) -> Pill {
        let look = self.look.get(Part::Code);
        let line = look.top.filter(|line| line.width > 0.);
        Pill {
            background: look
                .background
                .unwrap_or(self.colors.get(Token::CodeBackground)),
            radius: look.radius.map_or(4., |radius| radius.min(8.)),
            line: line.map(|line| Line {
                width: line.width.min(2.),
                ..line
            }),
        }
    }

    pub fn underlines_links(&self) -> bool {
        self.look.get(Part::Link).underline != Some(false)
    }

    /// Of a list's bullets and numbers.
    pub fn marker(&self) -> Color {
        let color = self.look.get(Part::Marker).color;
        color.unwrap_or(self.colors.get(Token::TextMuted))
    }

    /// The line between two parts of a page.
    pub fn rule(&self) -> Line {
        let line = self.look.get(Part::Rule).top;
        line.filter(|line| line.width > 0.).unwrap_or(Line {
            width: 1.,
            dashed: false,
            color: self.colors.get(Token::BackgroundModifierBorder),
        })
    }
}

/// How round corners are around the page.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Corners {
    pub small: f32,
    pub controls: f32,
    pub rows: f32,
    pub large: f32,
}

impl Corners {
    pub const OWN: Self = Self {
        small: 4.,
        controls: 6.,
        rows: 6.,
        large: 10.,
    };
    /// Beyond these, what's in a corner would be cut off.
    const MOST: Self = Self {
        small: 4.,
        controls: 14.,
        rows: 14.,
        large: 20.,
    };

    pub fn new(look: &Look) -> Self {
        let first = |parts: &[Part], own: f32, most: f32| {
            let mut set = parts.iter().filter_map(|part| look.get(*part).radius);
            set.next().map_or(own, |radius| radius.min(most))
        };
        let (own, most) = (Self::OWN, Self::MOST);
        let controls = first(&[Part::Button, Part::Input], own.controls, most.controls);
        Self {
            small: controls.min(most.small),
            controls,
            rows: first(&[Part::Row], own.rows, most.rows),
            large: first(&[Part::Dialog, Part::Menu], own.large, most.large),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::bundled;

    fn page<R>(look: Look, sizes: &Sizes, test: impl FnOnce(Page) -> R) -> R {
        let colors = bundled()[0].colors(false).unwrap();
        test(Page {
            colors: &colors,
            look: &look,
            sizes,
        })
    }

    /// Themes only change what they say, so without one it's all as it was made.
    #[test]
    fn a_page_has_its_own_sizes_without_a_theme() {
        for sizes in [Sizes::DESKTOP, Sizes::PHONE] {
            page(Look::default(), &sizes, |page| {
                let body = page.body();
                assert_eq!(body.size, sizes.body);
                for (level, expected) in (1..).zip(sizes.headings) {
                    let heading = page.heading(level, &body);
                    assert_eq!((heading.size, heading.line), expected);
                    assert_eq!(heading.weight, BOLD);
                    let gap = page.heading_gap(level, page.gap());
                    assert_eq!(gap, sizes.gap + sizes.heading_gap);
                }
                let code = page.code_block(&body);
                assert_eq!((code.size, code.line), sizes.code_block);
                assert_eq!(page.quote_frame().lines, [0., 0., 0., 3.]);
                assert_eq!(page.width(), None);
            });
        }
    }

    #[test]
    fn text_in_a_box_can_be_read() {
        let dark = Color::parse("#202020").unwrap();
        page(Look::default(), &Sizes::DESKTOP, |page| {
            let mut around = page.body();
            around.color = Color::WHITE;
            around.below = Some(dark);
            assert!(reads(page.heading(1, &around).color, dark));
            for (code, link) in [(false, true), (true, false)] {
                let marks = Marks {
                    code,
                    link,
                    ..Marks::default()
                };
                let below = match code {
                    true => page.pill().background,
                    false => dark,
                };
                assert!(reads(page.marked(marks, &around).color, below), "{code}");
            }
        });
    }

    #[test]
    fn corners_never_cut_into_what_is_in_them() {
        let look: Look = serde_json::from_str(r#"{"button":{"radius":999}}"#).unwrap();
        let corners = Corners::new(&look);
        assert_eq!((corners.small, corners.controls), (4., 14.));
        assert_eq!(corners.large, Corners::OWN.large);
    }

    #[test]
    fn of_equal_lines_the_last_one_counts() {
        let look = r##"{"h1": {
            "left": {"width": 2, "color": "#ff0000"},
            "bottom": {"width": 2, "dashed": true, "color": "#0000ff"}
        }}"##;
        page(
            serde_json::from_str(look).unwrap(),
            &Sizes::DESKTOP,
            |page| {
                let frame = page.heading_frame(1);
                let expected = (Color::parse("#0000ff"), true);
                assert_eq!((frame.color, frame.dashed), expected);
            },
        );
    }
}
