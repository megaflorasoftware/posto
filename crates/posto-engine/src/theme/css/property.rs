//! The properties of an element that make up its look: which there are, what
//! shorter ways of writing them stand for, and what their values mean.

use super::super::Color;
use super::color::{self, Around};
use super::lexer::{end_of, parts, trim, Piece};
use super::number::{read_length, Kind, Lengths};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    Top,
    Right,
    Bottom,
    Left,
}

const SIDES: [Side; 4] = [Side::Top, Side::Right, Side::Bottom, Side::Left];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Property {
    Color,
    /// What letters are filled with, if that isn't the text's color.
    Fill,
    Background,
    /// Whether what's behind it only shows through its letters.
    BehindLetters,
    FontFamily,
    FontSize,
    FontWeight,
    FontStyle,
    LineHeight,
    TextAlign,
    Decoration,
    /// Of the upper left corner, which stands for all.
    Radius,
    BorderWidth(Side),
    BorderStyle(Side),
    BorderColor(Side),
    Padding(Side),
    Margin(Side),
    MaxWidth,
}

impl Property {
    /// Whether an element has it from the one it's in.
    pub fn is_inherited(self) -> bool {
        use Property::*;
        matches!(
            self,
            Color | Fill | FontFamily | FontSize | FontWeight | FontStyle | LineHeight | TextAlign
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineStyle {
    #[default]
    None,
    Solid,
    Dashed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Decoration {
    pub underline: bool,
    pub strike: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineHeight {
    /// Times the size of the text.
    Times(f64),
    /// In pixels.
    Fixed(f64),
}

/// A value, with what it's measured by worked in.
#[derive(Clone, Debug, PartialEq)]
pub enum Computed {
    Color(Color),
    /// The text's color, whatever that is.
    TextColor,
    Families(Vec<String>),
    /// In pixels, or for a weight as it is.
    Number(f64),
    Italic(bool),
    LineHeight(LineHeight),
    Align(Align),
    Decoration(Decoration),
    Line(LineStyle),
    /// A width without a limit.
    Unlimited,
    /// Some part of how large the element is, which isn't known here.
    Share(f64),
    Yes(bool),
}

/// More than half of anything: a corner as round as it can be.
pub const ROUND: f64 = 9999.;

/// What a declaration of `name` is about, or nothing if it's of no matter here.
pub fn properties_of(name: &str) -> Vec<Property> {
    use Property::*;
    let of =
        |make: fn(Side) -> Property, sides: &[Side]| sides.iter().map(|side| make(*side)).collect();
    let borders = |sides: &[Side]| -> Vec<Property> {
        sides
            .iter()
            .flat_map(|side| [BorderWidth(*side), BorderStyle(*side), BorderColor(*side)])
            .collect()
    };
    match name {
        "color" => vec![Color],
        "-webkit-text-fill-color" => vec![Fill],
        "background" => vec![Background, BehindLetters],
        "background-color" => vec![Background],
        "background-clip" | "-webkit-background-clip" => vec![BehindLetters],
        "font" => vec![FontStyle, FontWeight, FontSize, LineHeight, FontFamily],
        "font-family" => vec![FontFamily],
        "font-size" => vec![FontSize],
        "font-weight" => vec![FontWeight],
        "font-style" => vec![FontStyle],
        "line-height" => vec![LineHeight],
        "text-align" => vec![TextAlign],
        "text-decoration" | "text-decoration-line" => vec![Decoration],
        "border-radius" | "border-top-left-radius" | "border-start-start-radius" => vec![Radius],
        "max-width" | "max-inline-size" => vec![MaxWidth],
        _ => {
            let (kind, rest) = name.split_once('-').unwrap_or((name, ""));
            let what = ["-width", "-style", "-color"]
                .iter()
                .find(|what| kind == "border" && format!("-{rest}").ends_with(**what));
            let place = match what {
                Some(what) => rest
                    .strip_suffix(&what[1..])
                    .unwrap_or("")
                    .trim_end_matches('-'),
                None => rest,
            };
            let sides: &[Side] = match place {
                "" => &SIDES,
                "top" | "block-start" => &[Side::Top],
                "right" | "inline-end" => &[Side::Right],
                "bottom" | "block-end" => &[Side::Bottom],
                "left" | "inline-start" => &[Side::Left],
                "block" => &[Side::Top, Side::Bottom],
                "inline" => &[Side::Left, Side::Right],
                _ => return Vec::new(),
            };
            match (kind, what.copied()) {
                ("border", None) => borders(sides),
                ("border", Some("-width")) => of(BorderWidth, sides),
                ("border", Some("-style")) => of(BorderStyle, sides),
                ("border", Some(_)) => of(BorderColor, sides),
                ("padding", _) => of(Padding, sides),
                ("margin", _) => of(Margin, sides),
                _ => Vec::new(),
            }
        }
    }
}

/// The part of a declaration's value that's about one property. `None` if the
/// value makes no sense for the declaration, or in it for the property.
pub fn part_of(name: &str, property: Property, value: &[Piece]) -> Option<Vec<Piece>> {
    let words = words(value);
    let ident = |word: &str| vec![Piece::Ident(word.to_string())];
    match (name, property) {
        ("font", _) => font_part(property, value),
        ("background", Property::BehindLetters) => {
            let is_text = |word: &&[Piece]| matches!(word, [Piece::Ident(name)] if name.eq_ignore_ascii_case("text"));
            let clips = words.iter().any(is_text);
            Some(ident(if clips { "text" } else { "border-box" }))
        }
        ("background", _) => {
            // Each picture may have words of its own, and the last one the color.
            let last = parts(value, ',').pop()?;
            let words = self::words(last);
            let color = words.iter().copied().find(|word| is_color(word));
            let makes_sense = |word: &&[Piece]| match word {
                [Piece::Ident(name)] => is_color(word) || is_about_picture(name),
                _ => true,
            };
            if words.is_empty() || !words.iter().all(makes_sense) {
                return None;
            }
            Some(color.map_or_else(|| ident("transparent"), <[Piece]>::to_vec))
        }
        ("text-decoration", _) => Some(value.to_vec()),
        ("border-radius", _) => words.first().map(|word| word.to_vec()),
        ("border-width" | "border-style" | "border-color" | "padding" | "margin", _) => {
            let side = side_of(property)?;
            let place = SIDES.iter().position(|other| *other == side)?;
            // Two are for top and right, three for the bottom as well.
            let place = match words.len() {
                1 => 0,
                2 => place % 2,
                3 => [0, 1, 2, 1][place],
                4 => place,
                _ => return None,
            };
            Some(words[place].to_vec())
        }
        (_, Property::BorderWidth(_) | Property::BorderStyle(_) | Property::BorderColor(_))
            if !["width", "style", "color"]
                .iter()
                .any(|end| name.ends_with(end)) =>
        {
            if words.is_empty() || words.len() > 3 {
                return None;
            }
            let find = |is: fn(&[Piece]) -> bool| words.iter().copied().find(|word| is(word));
            let found = [find(is_line_width), find(is_line_style), find(is_color)];
            if found.iter().flatten().count() != words.len() {
                return None;
            }
            let [width, style, color] = found.map(|word| word.map(<[Piece]>::to_vec));
            Some(match property {
                Property::BorderWidth(_) => width.unwrap_or_else(|| ident("medium")),
                Property::BorderStyle(_) => style.unwrap_or_else(|| ident("none")),
                _ => color.unwrap_or_else(|| ident("currentcolor")),
            })
        }
        // `border-inline-color: red blue`
        _ if name.contains("-block") || name.contains("-inline") => {
            let end = matches!(side_of(property), Some(Side::Bottom | Side::Right));
            let word = match words.len() {
                1 => words[0],
                2 => words[usize::from(end)],
                _ => return None,
            };
            Some(word.to_vec())
        }
        _ => Some(value.to_vec()),
    }
}

fn side_of(property: Property) -> Option<Side> {
    use Property::*;
    match property {
        BorderWidth(side) | BorderStyle(side) | BorderColor(side) | Padding(side)
        | Margin(side) => Some(side),
        _ => None,
    }
}

/// The parts between spaces.
fn words(value: &[Piece]) -> Vec<&[Piece]> {
    let places = places_of_words(value).into_iter();
    places.map(|place| &value[place]).collect()
}

fn places_of_words(value: &[Piece]) -> Vec<Range<usize>> {
    let mut words = Vec::new();
    let mut at = 0;
    while at < value.len() {
        let end = end_of(value, at).min(value.len());
        if value[at] != Piece::Space {
            words.push(at..end);
        }
        at = end;
    }
    words
}

fn is_color(word: &[Piece]) -> bool {
    let around = Around {
        dark: false,
        current: Some(Color::BLACK),
    };
    color::read(word, around).is_some()
}

/// Whether a word of a background is about the picture in it.
fn is_about_picture(word: &str) -> bool {
    let word = word.to_ascii_lowercase();
    word.contains("repeat")
        || word.ends_with("-box")
        || matches!(
            word.as_str(),
            "none"
                | "left"
                | "right"
                | "top"
                | "bottom"
                | "center"
                | "scroll"
                | "fixed"
                | "local"
                | "cover"
                | "contain"
                | "auto"
                | "round"
                | "space"
                | "text"
        )
}

fn is_line_style(word: &[Piece]) -> bool {
    matches!(word, [Piece::Ident(name)] if line_style(name).is_some())
}

fn is_line_width(word: &[Piece]) -> bool {
    let lengths = Lengths {
        em: 16.,
        root: 16.,
        whole: None,
    };
    line_width(word, lengths).is_some()
}

fn line_style(name: &str) -> Option<LineStyle> {
    Some(match name.to_ascii_lowercase().as_str() {
        "none" | "hidden" => LineStyle::None,
        "solid" | "double" | "groove" | "ridge" | "inset" | "outset" => LineStyle::Solid,
        "dashed" | "dotted" => LineStyle::Dashed,
        _ => return None,
    })
}

fn line_width(word: &[Piece], lengths: Lengths) -> Option<f64> {
    match word {
        [Piece::Ident(name)] => match name.to_ascii_lowercase().as_str() {
            "thin" => Some(1.),
            "medium" => Some(3.),
            "thick" => Some(5.),
            _ => None,
        },
        word => length(word, lengths).filter(|width| *width >= 0.),
    }
}

/// A length, for which `0` needs no unit.
fn length(value: &[Piece], lengths: Lengths) -> Option<f64> {
    match read_length(value, lengths)? {
        (number, Kind::Length) => Some(number),
        (0., Kind::Plain) => Some(0.),
        _ => None,
    }
}

fn font_part(property: Property, value: &[Piece]) -> Option<Vec<Piece>> {
    let places = places_of_words(value);
    let first = words(value);
    // Before the size come words for the style and weight, in any order.
    let is_size = |word: &&[Piece]| {
        let lengths = Lengths {
            em: 16.,
            root: 16.,
            whole: Some(16.),
        };
        font_size(word, lengths).is_some() && !matches!(word, [Piece::Number(_)])
    };
    let size = first.iter().position(is_size)?;
    let after = &first[size + 1..];
    let (line_height, family) = match after {
        [[Piece::Symbol('/')], height, family @ ..] => (Some(*height), family),
        family => (None, family),
    };
    // All from where the first family starts.
    let start = places.get(first.len() - family.len())?.start;
    let ident = |word: &str| vec![Piece::Ident(word.to_string())];
    let before = |is: &dyn Fn(&str) -> bool| {
        let mut words = first[..size].iter();
        words.find_map(|word| match word {
            [Piece::Ident(name)] if is(&name.to_ascii_lowercase()) => Some(word.to_vec()),
            _ => None,
        })
    };
    Some(match property {
        Property::FontSize => first[size].to_vec(),
        Property::LineHeight => line_height.map_or_else(|| ident("normal"), <[Piece]>::to_vec),
        Property::FontStyle => {
            before(&|name| matches!(name, "italic" | "oblique")).unwrap_or_else(|| ident("normal"))
        }
        Property::FontWeight => {
            let number = first[..size]
                .iter()
                .find(|word| matches!(word, [Piece::Number(_)]));
            number
                .map(|word| word.to_vec())
                .or_else(|| before(&|name| matches!(name, "bold" | "bolder" | "lighter")))
                .unwrap_or_else(|| ident("normal"))
        }
        _ => value[start..].to_vec(),
    })
}

/// The weight and size of the text around, and what else a value depends on.
#[derive(Clone, Copy, Debug)]
pub struct Context {
    pub around: Around,
    /// The size of the element's own text, or of that around it for the size itself.
    pub em: f64,
    pub root: f64,
    /// The weight of the text around it.
    pub weight: f64,
}

/// What a value comes to. `None` if it isn't one for the property.
pub fn compute(property: Property, value: &[Piece], context: &Context) -> Option<Computed> {
    let value = trim(value);
    let lengths = Lengths {
        em: context.em,
        root: context.root,
        whole: None,
    };
    let ident = match value {
        [Piece::Ident(name)] => Some(name.to_ascii_lowercase()),
        _ => None,
    };
    let ident = ident.as_deref();
    Some(match property {
        Property::Fill if ident == Some("currentcolor") => Computed::TextColor,
        Property::Color | Property::Fill | Property::Background | Property::BorderColor(_) => {
            Computed::Color(color::read(value, context.around)?)
        }
        Property::BehindLetters => Computed::Yes(ident? == "text"),
        Property::FontFamily => {
            let families: Vec<String> = parts(value, ',')
                .into_iter()
                .map(family)
                .collect::<Option<_>>()?;
            Computed::Families(families)
        }
        Property::FontSize => {
            let of_parent = Lengths {
                whole: Some(context.em),
                ..lengths
            };
            Computed::Number(font_size(value, of_parent)?)
        }
        Property::FontWeight => Computed::Number(match ident {
            Some("normal") => 400.,
            Some("bold") => 700.,
            Some("bolder") => match context.weight {
                weight if weight < 350. => 400.,
                weight if weight < 550. => 700.,
                _ => 900.,
            },
            Some("lighter") => match context.weight {
                weight if weight < 550. => 100.,
                weight if weight < 750. => 400.,
                _ => 700.,
            },
            _ => match read_length(value, lengths)? {
                // Only what's worked out may be beyond that.
                (number, Kind::Plain) if matches!(value, [Piece::Function(_), ..]) => {
                    number.clamp(1., 1000.)
                }
                (number, Kind::Plain) if (1. ..=1000.).contains(&number) => number,
                _ => return None,
            },
        }),
        Property::FontStyle => match value.first()? {
            Piece::Ident(name) => match name.to_ascii_lowercase().as_str() {
                "normal" => Computed::Italic(false),
                "italic" | "oblique" => Computed::Italic(true),
                _ => return None,
            },
            _ => return None,
        },
        Property::LineHeight => Computed::LineHeight(match ident {
            Some("normal") => LineHeight::Times(1.2),
            _ => match read_length(value, lengths)? {
                (number, Kind::Plain) if number >= 0. => LineHeight::Times(number),
                (number, Kind::Percent) if number >= 0. => {
                    LineHeight::Fixed(number / 100. * context.em)
                }
                (number, Kind::Length) if number >= 0. => LineHeight::Fixed(number),
                _ => return None,
            },
        }),
        Property::TextAlign => Computed::Align(match ident? {
            "left" | "start" | "justify" => Align::Left,
            "center" | "-webkit-center" => Align::Center,
            "right" | "end" | "-webkit-right" => Align::Right,
            _ => return None,
        }),
        Property::Decoration => {
            let mut decoration = Decoration::default();
            for word in words(value) {
                if let [Piece::Ident(name)] = word {
                    match name.to_ascii_lowercase().as_str() {
                        "underline" => decoration.underline = true,
                        "line-through" => decoration.strike = true,
                        _ => {}
                    }
                }
            }
            Computed::Decoration(decoration)
        }
        Property::Radius => match read_length(first_word(value), lengths)? {
            (number, Kind::Percent) if number >= 50. => Computed::Number(ROUND),
            (number, Kind::Percent) if number >= 0. => Computed::Share(number / 100.),
            (number, Kind::Length) if number >= 0. => Computed::Number(number.min(ROUND)),
            (0., Kind::Plain) => Computed::Number(0.),
            _ => return None,
        },
        Property::BorderStyle(_) => Computed::Line(line_style(ident?)?),
        Property::BorderWidth(_) => Computed::Number(line_width(value, lengths)?),
        // A part of the width of what it's in, which says nothing here.
        Property::Padding(Side::Left | Side::Right)
        | Property::Margin(Side::Left | Side::Right)
            if matches!(read_length(value, lengths), Some((_, Kind::Percent))) =>
        {
            Computed::Number(0.)
        }
        Property::Padding(_) => {
            Computed::Number(length(value, lengths).filter(|padding| *padding >= 0.)?)
        }
        Property::Margin(_) => Computed::Number(match ident {
            Some("auto") => 0.,
            _ => length(value, lengths)?,
        }),
        Property::MaxWidth => match ident {
            Some("none") => Computed::Unlimited,
            _ => match read_length(value, lengths)? {
                (number, Kind::Length) if number >= 0. => Computed::Number(number),
                (number, Kind::Percent) if number >= 0. => Computed::Unlimited,
                _ => return None,
            },
        },
    })
}

fn first_word(value: &[Piece]) -> &[Piece] {
    words(value).first().copied().unwrap_or_default()
}

fn font_size(value: &[Piece], lengths: Lengths) -> Option<f64> {
    if let [Piece::Ident(name)] = trim(value) {
        return Some(match name.to_ascii_lowercase().as_str() {
            "xx-small" => 9.,
            "x-small" => 10.,
            "small" => 13.,
            "medium" => 16.,
            "large" => 18.,
            "x-large" => 24.,
            "xx-large" => 32.,
            "xxx-large" => 48.,
            "smaller" => lengths.em / 1.2,
            "larger" => lengths.em * 1.2,
            _ => return None,
        });
    }
    length(value, lengths).filter(|size| *size >= 0.)
}

fn family(value: &[Piece]) -> Option<String> {
    let words = words(value);
    match words[..] {
        [] => None,
        [[Piece::Text(name)]] => Some(name.clone()),
        _ => {
            let names: Option<Vec<&str>> = words
                .iter()
                .map(|word| match word {
                    [Piece::Ident(name)] => Some(name.as_str()),
                    _ => None,
                })
                .collect();
            Some(names?.join(" "))
        }
    }
}

/// What a property is where no rule says anything, and it isn't inherited.
pub fn initial(property: Property, current: Color, dark: bool) -> Computed {
    match property {
        Property::Color => Computed::Color(if dark { Color::WHITE } else { Color::BLACK }),
        Property::Fill => Computed::TextColor,
        Property::Background => Computed::Color(Color::rgba(0)),
        Property::BehindLetters => Computed::Yes(false),
        Property::BorderColor(_) => Computed::Color(current),
        Property::FontFamily => Computed::Families(Vec::new()),
        Property::FontSize => Computed::Number(16.),
        Property::FontWeight => Computed::Number(400.),
        Property::FontStyle => Computed::Italic(false),
        Property::LineHeight => Computed::LineHeight(LineHeight::Times(1.2)),
        Property::TextAlign => Computed::Align(Align::Left),
        Property::Decoration => Computed::Decoration(Decoration::default()),
        Property::BorderStyle(_) => Computed::Line(LineStyle::None),
        Property::BorderWidth(_) => Computed::Number(3.),
        Property::Radius | Property::Padding(_) | Property::Margin(_) => Computed::Number(0.),
        Property::MaxWidth => Computed::Unlimited,
    }
}
