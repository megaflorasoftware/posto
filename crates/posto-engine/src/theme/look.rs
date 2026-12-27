//! What a theme changes beside colors: fonts, sizes, corners, lines and the like,
//! for each part of the app that has them. A part that a theme leaves alone isn't
//! in here, and stays as Posto has it.

use super::{Color, ThemeColors, Token};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;

/// What can have a look of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Part {
    /// All text that isn't in a page.
    Interface,
    /// The body of a page, and what's in it unless that says otherwise.
    Page,
    H1,
    H2,
    H3,
    H4,
    H5,
    H6,
    Bold,
    Italic,
    Link,
    /// Code among other text.
    Code,
    CodeBlock,
    Quote,
    /// A list's bullets and numbers.
    Marker,
    /// A task that's done.
    DoneTask,
    /// The line between two parts of a page.
    Rule,
    /// Its lines on the right and at the bottom are those between cells.
    Table,
    TableHeader,
    TableRow,
    /// Every other row, starting from the second.
    TableRowAlt,
    Image,
    Button,
    /// The button that does what one came for.
    MainButton,
    Checkbox,
    /// A text field.
    Input,
    /// A row in a list to choose from, as files are.
    Row,
    Menu,
    Dialog,
}

impl Part {
    pub const HEADINGS: [Self; 6] = [Self::H1, Self::H2, Self::H3, Self::H4, Self::H5, Self::H6];

    /// Whether something is behind it unless a theme takes that away.
    fn is_filled(self) -> bool {
        matches!(
            self,
            Self::Code | Self::CodeBlock | Self::Button | Self::Input
        )
    }

    /// What's below its text, and what that looks like, if a theme doesn't say.
    fn colors(self) -> (Token, Token) {
        match self {
            Self::Code | Self::CodeBlock => (Token::CodeBackground, Token::CodeNormal),
            Self::Button => (Token::InteractiveNormal, Token::TextNormal),
            Self::MainButton => (Token::InteractiveAccent, Token::TextOnAccent),
            Self::Checkbox => (Token::InteractiveAccent, Token::TextOnAccent),
            Self::Link => (Token::BackgroundPrimary, Token::LinkColor),
            Self::H1 => (Token::BackgroundPrimary, Token::H1Color),
            Self::H2 => (Token::BackgroundPrimary, Token::H2Color),
            Self::H3 => (Token::BackgroundPrimary, Token::H3Color),
            Self::H4 => (Token::BackgroundPrimary, Token::H4Color),
            Self::H5 => (Token::BackgroundPrimary, Token::H5Color),
            Self::H6 => (Token::BackgroundPrimary, Token::H6Color),
            _ => (Token::BackgroundPrimary, Token::TextNormal),
        }
    }
}

/// A line along one side.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Line {
    /// In pixels. None at all if it's 0.
    pub width: f32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dashed: bool,
    pub color: Color,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Align {
    Left,
    Center,
    Right,
}

/// What a theme says of a part. Where it says nothing, it's as Posto has it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Style {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<Color>,
    /// The first of these that there is.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub font: Vec<String>,
    /// Times that of the page's text. For the page, times what's usual.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weight: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub underline: Option<bool>,
    /// Times the size of its text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_height: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align: Option<Align>,
    /// Of its corners, in pixels.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub radius: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top: Option<Line>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right: Option<Line>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bottom: Option<Line>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left: Option<Line>,
    /// Between this and what's before it, in sizes of the page's text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gap: Option<f32>,
    /// The most there may be, in sizes of the page's text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
}

impl Style {
    fn lines(&mut self) -> [&mut Option<Line>; 4] {
        [
            &mut self.top,
            &mut self.right,
            &mut self.bottom,
            &mut self.left,
        ]
    }

    /// Whether it's a box of its own, which text needs a distance from.
    pub fn is_box(&self) -> bool {
        let around = [self.top, self.right];
        let has_line = around.iter().flatten().any(|line| line.width > 0.);
        has_line || self.background.is_some()
    }

    /// Leaves out what can't be read or would break the app.
    fn sound(mut self, part: Part, colors: &ThemeColors) -> Self {
        let page = colors.get(Token::BackgroundPrimary);
        let (below, text) = part.colors();
        let below = colors.get(below).over(page);
        let reads =
            |text: Color, below: Color, least: f32| text.over(below).contrast(below) >= least;
        self.background = self.background.filter(|background| {
            let background = background.over(page);
            let text = self.color.unwrap_or(colors.get(text));
            (background != page || part.is_filled()) && reads(text, background, UNREADABLE)
        });
        let below = self.background.map_or(below, |own| own.over(page));
        self.color = self.color.filter(|color| reads(*color, below, INVISIBLE));

        let clamp = |value: &mut Option<f32>, least: f32, most: f32| {
            *value = value
                .filter(|value| value.is_finite())
                .map(|value| value.clamp(least, most));
        };
        let is_page = part == Part::Page;
        match part {
            Part::Page => clamp(&mut self.size, 0.8, 1.5),
            _ => clamp(&mut self.size, 0.7, 3.),
        }
        clamp(&mut self.line_height, if is_page { 1.2 } else { 1. }, 2.4);
        clamp(&mut self.weight, 100., 900.);
        clamp(&mut self.radius, 0., 999.);
        clamp(&mut self.gap, 0.25, 3.);
        clamp(&mut self.width, 28., 200.);
        self.font.truncate(MOST_FONTS);
        for line in self.lines().into_iter().flatten() {
            line.width = match line.width.is_finite() && line.color.alpha > 0 {
                // Less than a pixel is still one.
                true if line.width > 0. => line.width.clamp(1., 8.).round(),
                _ => 0.,
            };
        }
        self
    }
}

/// Below this, text can't be told from what's below it.
const INVISIBLE: f32 = 1.35;
/// Below this, it's too hard to read for a theme to have meant it.
const UNREADABLE: f32 = 2.5;
/// How many fonts to look for.
pub(super) const MOST_FONTS: usize = 24;

/// What a theme changes, by what it changes it of.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Look(BTreeMap<Part, Style>);

impl Look {
    pub fn get(&self, part: Part) -> &Style {
        static NONE: Style = Style {
            color: None,
            background: None,
            font: Vec::new(),
            size: None,
            weight: None,
            italic: None,
            underline: None,
            line_height: None,
            align: None,
            radius: None,
            top: None,
            right: None,
            bottom: None,
            left: None,
            gap: None,
            width: None,
        };
        self.0.get(&part).unwrap_or(&NONE)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn set(&mut self, part: Part, style: Style) {
        if style != Style::default() {
            self.0.insert(part, style);
        }
    }

    pub fn parts(&self) -> impl Iterator<Item = (Part, &Style)> {
        self.0.iter().map(|(part, style)| (*part, style))
    }

    /// The same without what can't be read with these colors, or would break the
    /// app: a file can say anything.
    pub fn sound(self, colors: &ThemeColors) -> Self {
        let mut sound = Self::default();
        for (part, style) in self.0 {
            sound.set(part, style.sound(part, colors));
        }
        sound
    }
}

impl Serialize for Color {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).ok_or_else(|| serde::de::Error::custom("not a color in hex"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::bundled;

    fn sound(part: &str, json: &str) -> Style {
        let look: Look = serde_json::from_str(&format!("{{\"{part}\": {json}}}")).unwrap();
        let colors = bundled()[0].colors(false).unwrap();
        let sound = look.sound(&colors);
        let style = sound.parts().next().map(|(_, style)| style.clone());
        style.unwrap_or_default()
    }

    #[test]
    fn keeps_what_can_be_read() {
        let quote = sound("quote", r##"{"color":"#ffffff","background":"#202020"}"##);
        assert!(quote.color.is_some() && quote.background.is_some());
        // Light on light, unless it's on something dark.
        assert_eq!(sound("quote", r##"{"color":"#fefefe"}"##).color, None);
        // The text stays dark.
        let quote = sound("quote", r##"{"background":"#202020"}"##);
        assert_eq!(quote.background, None);
        // Nothing to see.
        let quote = sound("quote", r##"{"background":"#ff000000"}"##);
        assert_eq!(quote.background, None);
    }

    #[test]
    fn keeps_sizes_within_reason() {
        let page = sound("page", r#"{"size":9,"line-height":0,"radius":1e9}"#);
        assert_eq!(page.size, Some(1.5));
        assert_eq!(page.line_height, Some(1.2));
        assert_eq!(page.radius, Some(999.));
        let line = |line: &str| {
            sound("quote", &format!("{{\"left\":{line}}}"))
                .left
                .unwrap()
        };
        assert_eq!(line(r##"{"width":0.5,"color":"#123"}"##).width, 1.);
        assert_eq!(line(r##"{"width":90,"color":"#123"}"##).width, 8.);
        assert_eq!(line(r##"{"width":2,"color":"#12345600"}"##).width, 0.);
    }

    #[test]
    fn a_file_says_only_what_changes() {
        let mut look = Look::default();
        look.set(Part::Quote, Style::default());
        assert!(look.is_empty());
        let style = Style {
            italic: Some(true),
            top: Some(Line {
                width: 1.,
                dashed: false,
                color: Color::BLACK,
            }),
            ..Style::default()
        };
        look.set(Part::CodeBlock, style);
        let text = serde_json::to_string(&look).unwrap();
        let expected = r##"{"code-block":{"italic":true,"top":{"width":1.0,"color":"#000000"}}}"##;
        assert_eq!(text, expected);
        assert_eq!(serde_json::from_str::<Look>(&text).unwrap(), look);
    }
}
